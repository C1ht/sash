// SPDX-License-Identifier: Apache-2.0

//! polkit-agent-helper-1 and its line protocol (polkit 126 to 128).
//!
//! - Socket mode (polkit 127 and later, socket-activated, no setuid bit): connect to
//!   /run/polkit/agent-helper.socket, write `<user>\n` and `<cookie>\n`.
//! - Spawn mode (polkit 126, setuid): run `/usr/lib/polkit-1/polkit-agent-helper-1
//!   <user>` with an empty environment, stdin and stdout piped, stderr discarded, and
//!   write `<cookie>\n` on its stdin.
//!
//! Then both ways: the helper writes `PAM_PROMPT_ECHO_OFF <text>`,
//! `PAM_PROMPT_ECHO_ON <text>`, `PAM_ERROR_MSG <text>` or `PAM_TEXT_INFO <text>` (the
//! text escaped by g_strescape) and ends with `SUCCESS` or `FAILURE`; the agent answers
//! a prompt with the response and a newline. The helper itself tells polkitd the
//! result; the agent never does.
//!
//! Nothing read from or written to the helper is logged.

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc::Sender},
    time::Duration,
};

use super::{Input, MAX_LINE};

pub const SOCKET: &str = "/run/polkit/agent-helper.socket";
pub const PROGRAM: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";

#[cfg(test)]
use std::path::PathBuf;

/// One line from the helper, decoded. The text stays bytes until the agent turns it
/// into client text.
#[derive(Clone, PartialEq, Eq)]
pub enum Line {
    Prompt {
        text: Vec<u8>,
        echo: bool,
    },
    Message {
        text: Vec<u8>,
        error: bool,
    },
    Success,
    /// FAILURE, any other line, an overlong line or the end of the stream.
    Failure,
}

/// Which helper to use.
#[derive(Clone)]
pub enum Mode {
    /// The socket if it exists and accepts, else the program.
    Auto,
    /// Tests only: this socket and nothing else.
    #[cfg(test)]
    Socket(PathBuf),
    /// Tests only: this program and nothing else.
    #[cfg(test)]
    Spawn(PathBuf),
}

impl Mode {
    /// Whether there is a helper to start.
    pub fn is_there(&self) -> bool {
        match self {
            Mode::Auto => Path::new(SOCKET).exists() || Path::new(PROGRAM).exists(),
            #[cfg(test)]
            Mode::Socket(path) | Mode::Spawn(path) => path.exists(),
        }
    }
}

/// Parses one line (without its newline).
pub fn parse(line: &[u8]) -> Line {
    let text = |prefix: &[u8]| line.strip_prefix(prefix).map(compress);
    if let Some(text) = text(b"PAM_PROMPT_ECHO_OFF ") {
        Line::Prompt { text, echo: false }
    } else if let Some(text) = text(b"PAM_PROMPT_ECHO_ON ") {
        Line::Prompt { text, echo: true }
    } else if let Some(text) = text(b"PAM_ERROR_MSG ") {
        Line::Message { text, error: true }
    } else if let Some(text) = text(b"PAM_TEXT_INFO ") {
        Line::Message { text, error: false }
    } else if line.starts_with(b"SUCCESS") {
        Line::Success
    } else {
        // FAILURE and anything unknown.
        Line::Failure
    }
}

/// Undoes GLib's g_strescape as g_strcompress does: `\b \f \n \r \t \v`, up to three
/// octal digits, and any other escaped byte as itself; a lone trailing backslash ends
/// the text.
pub fn compress(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let b = text[i];
        i += 1;
        if b != b'\\' {
            out.push(b);
            continue;
        }
        let Some(&next) = text.get(i) else {
            break;
        };
        i += 1;
        match next {
            b'0'..=b'7' => {
                let mut value = u32::from(next - b'0');
                for _ in 0..2 {
                    match text.get(i) {
                        Some(&d @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(d - b'0');
                            i += 1;
                        }
                        _ => break,
                    }
                }
                out.push((value & 0xFF) as u8);
            }
            b'b' => out.push(0x08),
            b'f' => out.push(0x0C),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0B),
            other => out.push(other),
        }
    }
    out
}

/// Reads one line of at most MAX_LINE bytes (its newline, and a "\r" before it, taken
/// off). None at the end of the stream, on an error, or for an overlong line.
pub fn read_line(reader: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    let n = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut line)
        .ok()?;
    if n == 0 {
        return None;
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
    } else if line.len() > MAX_LINE {
        return None;
    } else {
        // The stream ended inside a line: polkit reads it as the end.
        return None;
    }
    (line.len() <= MAX_LINE).then_some(line)
}

/// How a session's reader is stopped.
enum Closer {
    Socket(UnixStream),
    Child(Arc<Mutex<Child>>),
}

/// A running helper conversation.
pub struct Session {
    writer: Box<dyn Write + Send>,
    closer: Closer,
}

impl Session {
    /// Starts the helper for `user`, sends what it needs first, and starts the
    /// "sash-polkit-helper" thread that hands its lines to the worker as
    /// `Input::Helper { id, generation, .. }`. None when no helper could be started.
    pub fn start(
        mode: &Mode,
        user: &str,
        cookie: &str,
        id: u64,
        generation: u64,
        inbox: Sender<Input>,
    ) -> Option<Session> {
        match mode {
            Mode::Auto => {
                let socket = Path::new(SOCKET);
                if socket.exists()
                    && let Some(s) = Self::socket(socket, user, cookie, id, generation, &inbox)
                {
                    return Some(s);
                }
                Self::spawn(Path::new(PROGRAM), user, cookie, id, generation, inbox)
            }
            #[cfg(test)]
            Mode::Socket(path) => Self::socket(path, user, cookie, id, generation, &inbox),
            #[cfg(test)]
            Mode::Spawn(path) => Self::spawn(path, user, cookie, id, generation, inbox),
        }
    }

    fn socket(
        path: &Path,
        user: &str,
        cookie: &str,
        id: u64,
        generation: u64,
        inbox: &Sender<Input>,
    ) -> Option<Session> {
        let mut stream = UnixStream::connect(path).ok()?;
        // A helper that stops reading never blocks the worker for long.
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let first = [user.as_bytes(), b"\n", cookie.as_bytes(), b"\n"].concat();
        stream.write_all(&first).ok()?;
        let reader = stream.try_clone().ok()?;
        let closer = stream.try_clone().ok()?;
        let inbox = inbox.clone();
        std::thread::Builder::new()
            .name("sash-polkit-helper".into())
            .spawn(move || relay(BufReader::new(reader), id, generation, &inbox))
            .ok()?;
        Some(Session {
            writer: Box::new(stream),
            closer: Closer::Socket(closer),
        })
    }

    fn spawn(
        program: &Path,
        user: &str,
        cookie: &str,
        id: u64,
        generation: u64,
        inbox: Sender<Input>,
    ) -> Option<Session> {
        let mut child = Command::new(program)
            .arg(user)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let child = Arc::new(Mutex::new(child));
        let written = stdin
            .write_all(cookie.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"));
        let reaper = child.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-polkit-helper".into())
            .spawn(move || {
                relay(BufReader::new(stdout), id, generation, &inbox);
                reap(&reaper);
            });
        if written.is_err() || spawned.is_err() {
            let session = Session {
                writer: Box::new(stdin),
                closer: Closer::Child(child.clone()),
            };
            session.close(false);
            if spawned.is_err() {
                reap(&child);
            }
            return None;
        }
        Some(Session {
            writer: Box::new(stdin),
            closer: Closer::Child(child),
        })
    }

    /// Writes `secret` and a newline. The caller has checked it holds neither '\n'
    /// nor '\0'. Two writes, so no second copy of the secret is made.
    pub fn respond(&mut self, secret: &[u8]) -> bool {
        self.writer
            .write_all(secret)
            .and_then(|()| self.writer.write_all(b"\n"))
            .and_then(|()| self.writer.flush())
            .is_ok()
    }

    /// Ends the conversation: the socket is shut down, or the helper this agent
    /// started is killed (by its own handle, never by name); its reader thread then
    /// reaps it. One that was `answered` is not killed: PAM looks at that password to
    /// the end, so a wrong one is counted however fast the prompt was closed.
    pub fn close(self, answered: bool) {
        match &self.closer {
            Closer::Socket(s) => {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
            Closer::Child(_) if answered => {}
            Closer::Child(child) => {
                let _ = child.lock().unwrap().kill();
            }
        }
        drop(self.writer);
    }
}

/// Hands every line to the worker until the conversation ends (SUCCESS, FAILURE, an
/// unknown or overlong line, or the end of the stream).
fn relay(mut reader: impl BufRead, id: u64, generation: u64, inbox: &Sender<Input>) {
    loop {
        let line = read_line(&mut reader).map_or(Line::Failure, |l| parse(&l));
        let last = matches!(line, Line::Success | Line::Failure);
        if inbox
            .send(Input::Helper {
                id,
                generation,
                line,
            })
            .is_err()
            || last
        {
            return;
        }
    }
}

/// Waits for the helper this agent started (its output has ended): given a second to
/// exit by itself, then killed by its own handle; polled, so the lock the worker
/// uses to kill it is never held for long.
fn reap(child: &Mutex<Child>) {
    let started = std::time::Instant::now();
    let mut killed = false;
    let mut pause = Duration::from_millis(1);
    loop {
        match child.lock().unwrap().try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => {}
        }
        if !killed && started.elapsed() >= Duration::from_secs(1) {
            let _ = child.lock().unwrap().kill();
            killed = true;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
    }
}
