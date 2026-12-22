// SPDX-License-Identifier: Apache-2.0

//! The session's own log (owner, 2026-12-22). The login manager keeps only the last
//! session's output and overwrites it at the next login, so a freeze left nothing to
//! read. When sash-wm runs the session (DRM, never the login screen, nested or tests)
//! everything it logs, and what the shell writes to stderr, also goes to
//! `$XDG_STATE_HOME/sash/logs/session.log` (default `~/.local/state/sash/logs/`), mode
//! 0600. The sessions before it are `session-1.log` (the last one) to
//! `session-4.log`; older ones are deleted.
//!
//! - Written by a thread of its own: a busy disk never holds the main loop, and lines
//!   already logged are written even when the main loop hangs. Synced at most every
//!   SYNC_EVERY while lines come, so a hard reset loses little.
//! - A file never grows past MAX_FILE: then its middle goes; the start (the GPU, the
//!   displays) and the newest lines (what led to a freeze) stay.
//! - Client text is never logged. A panic is logged by its place only: a formatted
//!   message can quote the text it was about.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::OwnedFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// Sessions kept, this one included.
const KEPT: usize = 5;
/// The file's size cap, and what stays of it when it is reached.
const MAX_FILE: u64 = 4 * 1024 * 1024;
const KEEP_HEAD: u64 = 512 * 1024;
const KEEP_TAIL: u64 = 2 * 1024 * 1024;
/// Lines waiting for the thread at most; more are dropped (and counted).
const QUEUE: usize = 4096;
const SYNC_EVERY: Duration = Duration::from_secs(2);
/// A line of the shell's longer than this is cut into pieces.
const MAX_LINE: usize = 4096;

enum Message {
    Line(Vec<u8>),
    Finish,
}

/// Writes lines to the session's log; cheap to clone.
#[derive(Clone)]
pub struct Handle(SyncSender<Message>);

impl Handle {
    /// Queues `line`; never waits (a full queue drops it).
    pub fn line(&self, line: Vec<u8>) {
        let _ = self.0.try_send(Message::Line(line));
    }

    /// A pipe for a child's stderr: each line goes to sash-wm's stdout (as before) and
    /// to the log.
    pub fn child_stderr(&self) -> io::Result<OwnedFd> {
        let (reader, writer) = io::pipe()?;
        let log = self.clone();
        std::thread::Builder::new()
            .name("shell-log".into())
            .spawn(move || {
                forward(reader, |line| {
                    log.line(line.to_vec());
                    let _ = io::stdout().write_all(line);
                })
            })?;
        Ok(writer.into())
    }
}

/// Calls `each` with every line of `from` (its newline included), until it ends.
fn forward(from: impl Read, mut each: impl FnMut(&[u8])) {
    use std::io::BufRead;
    let mut from = io::BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut from)
            .take(MAX_LINE as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !line.ends_with(b"\n") {
            line.push(b'\n');
        }
        each(&line);
    }
}

/// tracing's writer: one event is one line, sent whole when it is dropped.
pub struct LineWriter {
    log: Handle,
    line: Vec<u8>,
}

impl Write for LineWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.line.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter {
    fn drop(&mut self) {
        if !self.line.is_empty() {
            self.log.line(std::mem::take(&mut self.line));
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Handle {
    type Writer = LineWriter;

    fn make_writer(&'a self) -> LineWriter {
        LineWriter {
            log: self.clone(),
            line: Vec::new(),
        }
    }
}

/// The log's thread; dropping it writes what waits and syncs the file.
pub struct SessionLog {
    handle: Handle,
    thread: Option<JoinHandle<()>>,
}

impl SessionLog {
    /// Moves the earlier sessions' files on and starts this one's in `dir`.
    pub fn start(dir: &Path) -> io::Result<Self> {
        let file = open(dir)?;
        let (to_thread, lines) = sync_channel(QUEUE);
        let thread = std::thread::Builder::new()
            .name("session-log".into())
            .spawn(move || run(file, &lines))?;
        Ok(Self {
            handle: Handle(to_thread),
            thread: Some(thread),
        })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

impl Drop for SessionLog {
    fn drop(&mut self) {
        // The logger keeps a sender for good, so the end is a message.
        let _ = self.handle.0.send(Message::Finish);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// `$XDG_STATE_HOME/sash/logs`.
pub fn dir() -> Option<PathBuf> {
    Some(crate::settings::state_path()?.parent()?.join("logs"))
}

fn name(age: usize) -> String {
    match age {
        0 => "session.log".into(),
        n => format!("session-{n}.log"),
    }
}

fn open(dir: &Path) -> io::Result<File> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    // Renaming over the oldest deletes it. A session still running elsewhere (another
    // console) keeps writing to its own file under the new name.
    for age in (0..KEPT - 1).rev() {
        match std::fs::rename(dir.join(name(age)), dir.join(name(age + 1))) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    OpenOptions::new()
        .read(true)
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(name(0)))
}

/// The thread: writes lines as they come, syncs every SYNC_EVERY while there are any.
fn run(mut file: File, lines: &Receiver<Message>) {
    let mut unsynced: Option<Instant> = None;
    loop {
        let message = match unsynced {
            None => lines.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(since) => lines.recv_timeout(SYNC_EVERY.saturating_sub(since.elapsed())),
        };
        match message {
            Ok(Message::Line(line)) => {
                // A full disk loses lines, never the session.
                let _ = file.write_all(&line);
                let _ = trim(&mut file, MAX_FILE, KEEP_HEAD, KEEP_TAIL);
                let since = *unsynced.get_or_insert_with(Instant::now);
                if since.elapsed() >= SYNC_EVERY {
                    let _ = file.sync_data();
                    unsynced = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let _ = file.sync_data();
                unsynced = None;
            }
            Ok(Message::Finish) | Err(RecvTimeoutError::Disconnected) => {
                let _ = file.sync_data();
                return;
            }
        }
    }
}

/// Past `max` bytes, keeps the first `head` and the last `tail` (whole lines).
fn trim(file: &mut File, max: u64, head: u64, tail: u64) -> io::Result<()> {
    let len = file.metadata()?.size();
    if len <= max {
        return Ok(());
    }
    let mut end = Vec::new();
    file.seek(SeekFrom::Start(len - tail))?;
    file.read_to_end(&mut end)?;
    let from = end.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
    file.set_len(head)?;
    // The file is in append mode: these go after the head.
    file.write_all(b"\n[lines left out here: the log reached its size limit]\n")?;
    file.write_all(&end[from..])
}

/// The logger's layer for the file: plain text, no colours.
pub fn layer<S>(log: Handle) -> impl tracing_subscriber::Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(log)
}

/// Panics are written by their place (and a message only when it is fixed text), to
/// stderr and the session's log. At most `MAX_PANICS`: some are caught and could repeat.
pub fn log_panics(log: Option<Handle>) {
    use std::sync::atomic::{AtomicU32, Ordering};
    const MAX_PANICS: u32 = 34;
    static COUNT: AtomicU32 = AtomicU32::new(0);
    std::panic::set_hook(Box::new(move |info| {
        if COUNT.fetch_add(1, Ordering::Relaxed) >= MAX_PANICS {
            return;
        }
        let thread = std::thread::current();
        let line = panic_line(
            thread.name().unwrap_or("unnamed"),
            info.location().map(|l| (l.file(), l.line())),
            info.payload().downcast_ref::<&'static str>().copied(),
        );
        let _ = io::stderr().write_all(line.as_bytes());
        if let Some(log) = &log {
            log.line(line.into_bytes());
        }
    }));
}

fn panic_line(thread: &str, place: Option<(&str, u32)>, fixed: Option<&str>) -> String {
    let (file, line) = place.unwrap_or(("unknown", 0));
    let message = fixed.unwrap_or("(message left out)");
    format!("sash-wm: panic in thread {thread} at {file}:{line}: {message}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(what: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sash-log-{what}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.0.join(name)).unwrap_or_default()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_last_sessions_are_kept_and_older_ones_deleted() {
        let dir = Dir::new("rotate");
        let logs = dir.0.join("sash/logs");
        for n in 0..KEPT + 2 {
            let log = SessionLog::start(&logs).expect("a log");
            log.handle().line(format!("session {n}\n").into_bytes());
        }
        let mut names: Vec<String> = std::fs::read_dir(&logs)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "session-1.log",
                "session-2.log",
                "session-3.log",
                "session-4.log",
                "session.log"
            ]
        );
        assert_eq!(dir.read("sash/logs/session.log"), "session 6\n");
        assert_eq!(dir.read("sash/logs/session-1.log"), "session 5\n");
        assert_eq!(dir.read("sash/logs/session-4.log"), "session 2\n");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&logs), 0o700);
        assert_eq!(mode(&logs.join("session.log")), 0o600);
        assert_eq!(mode(&logs.join("session-4.log")), 0o600);
    }

    #[test]
    fn lines_reach_the_file_while_the_session_still_runs() {
        let dir = Dir::new("live");
        let log = SessionLog::start(&dir.0).expect("a log");
        log.handle().line(b"before the freeze\n".to_vec());
        let deadline = Instant::now() + Duration::from_secs(10);
        while dir.read("session.log").is_empty() {
            assert!(Instant::now() < deadline, "the line was never written");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dir.read("session.log"), "before the freeze\n");
    }

    #[test]
    fn a_full_file_keeps_its_start_and_its_newest_lines() {
        let dir = Dir::new("trim");
        let mut file = open(&dir.0).expect("a file");
        for n in 0..1000 {
            writeln!(file, "line {n:04}").unwrap();
            trim(&mut file, 2000, 200, 1000).unwrap();
            assert!(file.metadata().unwrap().len() <= 2010);
        }
        let text = dir.read("session.log");
        assert!(text.starts_with("line 0000\nline 0001\n"));
        assert!(text.ends_with("line 0998\nline 0999\n"));
        assert!(text.contains("[lines left out here"));
        // Whole lines only after the cut.
        for line in text
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('['))
        {
            assert_eq!(line.len(), 9, "{line:?}");
        }
    }

    #[test]
    fn events_are_logged_without_colours() {
        use tracing_subscriber::layer::SubscriberExt;
        let dir = Dir::new("events");
        let log = SessionLog::start(&dir.0).expect("a log");
        let subscriber = tracing_subscriber::registry().with(layer(log.handle()));
        tracing::subscriber::with_default(subscriber, || tracing::info!(n = 5, "hello"));
        drop(log);
        let text = dir.read("session.log");
        assert!(text.contains("hello n=5"), "{text:?}");
        assert!(!text.contains('\u{1b}'));
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn a_childs_lines_are_passed_on_whole_and_capped() {
        let mut got = Vec::new();
        let input = format!("one\n{}\nend", "x".repeat(MAX_LINE + 10));
        forward(input.as_bytes(), |l| got.push(l.to_vec()));
        assert_eq!(got[0], b"one\n");
        assert!(
            got.iter()
                .all(|l| l.len() <= MAX_LINE + 1 && l.ends_with(b"\n"))
        );
        assert_eq!(got.last().unwrap(), b"end\n");
    }

    #[test]
    fn a_panics_formatted_message_is_left_out() {
        assert_eq!(
            panic_line("main", Some(("a.rs", 3)), None),
            "sash-wm: panic in thread main at a.rs:3: (message left out)\n"
        );
        assert!(panic_line("main", None, Some("fixed text")).ends_with("fixed text\n"));
    }
}
