// SPDX-License-Identifier: Apache-2.0

//! The sidebar's Favourites, kept in the shared GTK bookmarks file (owner, 2026-12-17):
//! `$XDG_CONFIG_HOME/gtk-3.0/bookmarks`, so other apps' file dialogs show the same
//! folders and theirs show in Files.
//!
//! The file is one entry per line, `URI` or `URI label` (the label after the first
//! space). Only local `file://` URIs of absolute paths that are valid UTF-8 are
//! understood (`uri::from_uri`); every other line (sftp://, smb://, garbage, lines that
//! are not UTF-8) is kept exactly as it was, in its place, when Files writes the file.
//! Lines Files understood keep their own bytes too: only a folder Files adds is
//! written in its own spelling. The file is read with a size cap and a line cap; a
//! file past either is never written. Nothing in it is ever opened or followed by
//! itself. Paths and labels are client text: never logged or recorded (no Debug).

use std::{
    io::{Read as _, Write as _},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::uri;

/// The file is never read past this size (a larger one is shown as missing entries
/// and never written).
pub const MAX_FILE: u64 = 64 * 1024;
/// A file of more lines than this is not used (never written).
pub const MAX_LINES: usize = 4096;
/// The most favourites shown; the rest stay in the file.
pub const MAX_SHOWN: usize = 34;
/// The file's name, in `gtk-3.0` under the config folder.
pub const FILE: &str = "bookmarks";

/// The bookmarks file under a config folder.
pub fn path_in(config: &Path) -> PathBuf {
    config.join("gtk-3.0").join(FILE)
}

/// The session's bookmarks file: under `$XDG_CONFIG_HOME` when it is absolute, else
/// `home/.config` (the real session only: tests pass their own).
pub fn session_path(home: &Path) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    path_in(&config)
}

/// One line of the file.
#[derive(Clone, PartialEq, Eq)]
enum Line {
    /// A local folder: its path, its label, and the line's own bytes.
    Folder {
        path: PathBuf,
        label: Option<String>,
        raw: Vec<u8>,
    },
    /// Anything else, kept as it was.
    Other(Vec<u8>),
}

/// A line taken out of the file (a favourite removed), to put back on Undo.
#[derive(Clone, PartialEq, Eq)]
pub struct Taken(Line);

impl Taken {
    pub fn path(&self) -> &Path {
        match &self.0 {
            Line::Folder { path, .. } => path,
            Line::Other(_) => Path::new(""),
        }
    }
}

/// The file's lines, in order.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Bookmarks {
    lines: Vec<Line>,
}

/// Paths are client text: says how many lines, never which.
impl std::fmt::Debug for Bookmarks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bookmarks({} lines)", self.lines.len())
    }
}

fn parse_line(raw: &[u8]) -> Line {
    let other = || Line::Other(raw.to_vec());
    let text = raw.strip_suffix(b"\r").unwrap_or(raw);
    let Ok(text) = std::str::from_utf8(text) else {
        return other();
    };
    let (uri_part, label) = match text.split_once(' ') {
        Some((u, l)) => (u, Some(l)),
        None => (text, None),
    };
    let Some(path) = uri::from_uri(uri_part) else {
        return other();
    };
    // Shown as text: the path must be UTF-8.
    if path.to_str().is_none() {
        return other();
    }
    let label = label.filter(|l| !l.trim().is_empty()).map(|l| l.to_owned());
    Line::Folder {
        path,
        label,
        raw: raw.to_vec(),
    }
}

impl Bookmarks {
    /// The file's bytes; None past MAX_LINES lines.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut pieces: Vec<&[u8]> = bytes.split(|&b| b == b'\n').collect();
        // The piece after the last line's end.
        if pieces.last().is_some_and(|p| p.is_empty()) {
            pieces.pop();
        }
        if pieces.len() > MAX_LINES {
            return None;
        }
        Some(Self {
            lines: pieces.into_iter().map(parse_line).collect(),
        })
    }

    /// The file's bytes, every line ended by "\n".
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for line in &self.lines {
            match line {
                Line::Folder { raw, .. } | Line::Other(raw) => out.extend_from_slice(raw),
            }
            out.push(b'\n');
        }
        out
    }

    /// A file of these folders (the defaults, written with the first change).
    pub fn of(folders: &[PathBuf]) -> Self {
        let mut out = Self::default();
        for f in folders {
            out.insert(f, None);
        }
        out
    }

    /// The folders, in order, each once (its first line), at most MAX_SHOWN, without
    /// `skip` (the home folder, which the sidebar shows first anyway).
    pub fn folders(&self, skip: Option<&Path>) -> Vec<(PathBuf, Option<String>)> {
        let mut out: Vec<(PathBuf, Option<String>)> = Vec::new();
        for line in &self.lines {
            if let Line::Folder { path, label, .. } = line
                && Some(path.as_path()) != skip
                && !out.iter().any(|(p, _)| p == path)
            {
                out.push((path.clone(), label.clone()));
                if out.len() == MAX_SHOWN {
                    break;
                }
            }
        }
        out
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.lines
            .iter()
            .any(|l| matches!(l, Line::Folder { path: p, .. } if p == path))
    }

    /// Where a line goes before the first line of `before` (None, or a folder that is
    /// not there: right after the last folder line, else at the end).
    fn index_before(&self, before: Option<&Path>) -> usize {
        if let Some(b) = before
            && let Some(i) = self
                .lines
                .iter()
                .position(|l| matches!(l, Line::Folder { path, .. } if path == b))
        {
            return i;
        }
        self.lines
            .iter()
            .rposition(|l| matches!(l, Line::Folder { .. }))
            .map_or(self.lines.len(), |i| i + 1)
    }

    /// Adds `path` (spelled as a file:// URI, no label) before `before`; false when it
    /// is there already or is not UTF-8.
    pub fn insert(&mut self, path: &Path, before: Option<&Path>) -> bool {
        if self.contains(path) || path.to_str().is_none() || !path.is_absolute() {
            return false;
        }
        let raw = uri::to_uri(path).into_bytes();
        let at = self.index_before(before);
        self.lines.insert(
            at,
            Line::Folder {
                path: path.to_path_buf(),
                label: None,
                raw,
            },
        );
        true
    }

    /// Takes every line of `path` out; the first one comes back (None: not there).
    pub fn take(&mut self, path: &Path) -> Option<Taken> {
        let first = self
            .lines
            .iter()
            .position(|l| matches!(l, Line::Folder { path: p, .. } if p == path))?;
        let line = self.lines.remove(first);
        self.lines
            .retain(|l| !matches!(l, Line::Folder { path: p, .. } if p == path));
        Some(Taken(line))
    }

    /// Puts a taken line back before `before` (false when its folder is there again).
    pub fn put(&mut self, taken: Taken, before: Option<&Path>) -> bool {
        if self.contains(taken.path()) {
            return false;
        }
        let at = self.index_before(before);
        self.lines.insert(at, taken.0);
        true
    }

    /// Moves `path` (its line keeps its bytes and label) before `before`; false when
    /// nothing changed.
    pub fn move_before(&mut self, path: &Path, before: Option<&Path>) -> bool {
        if before == Some(path) {
            return false;
        }
        let old = self.clone();
        let Some(taken) = self.take(path) else {
            return false;
        };
        self.put(taken, before);
        *self != old
    }
}

/// What reading the file found.
pub enum Read {
    /// No file: the defaults show; the first change writes them with it.
    Missing,
    Found(Bookmarks),
    /// Too large, too many lines, not a file or not readable: the defaults show and
    /// nothing is ever written to it.
    Unusable,
}

/// Reads the bookmarks file at `path` (following a link to it: the user's own).
pub fn read(path: &Path) -> Read {
    // Looked at before it is opened: a pipe or a device there is never opened (it
    // could block the window).
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() <= MAX_FILE => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
        _ => return Read::Unusable,
    }
    let file = match sash_ui::plain::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
        Err(_) => return Read::Unusable,
    };
    match file.metadata() {
        Ok(m) if m.is_file() && m.len() <= MAX_FILE => {}
        _ => return Read::Unusable,
    }
    let mut bytes = Vec::new();
    if file.take(MAX_FILE + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_FILE {
        return Read::Unusable;
    }
    match Bookmarks::parse(&bytes) {
        Some(b) => Read::Found(b),
        None => Read::Unusable,
    }
}

/// Why the file was not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// The file is a link (it is never replaced by a file of its own).
    Link,
    /// Past the caps, or not a regular file.
    Unusable,
    Io(std::io::ErrorKind),
}

static TMP_COUNT: AtomicU64 = AtomicU64::new(0);

/// Writes `bookmarks` to `path` atomically: a temporary file in the same folder
/// (the file's mode, else 0600), fsync, rename over it, fsync the folder. The folder
/// is made (0700) when missing. Nothing is written when the file already holds these
/// bytes (Ok(false)).
pub fn write(path: &Path, bookmarks: &Bookmarks) -> Result<bool, WriteError> {
    let io = |e: std::io::Error| WriteError::Io(e.kind());
    let bytes = bookmarks.to_bytes();
    if bytes.len() as u64 > MAX_FILE || bookmarks.lines.len() > MAX_LINES {
        return Err(WriteError::Unusable);
    }
    let dir = path
        .parent()
        .ok_or(WriteError::Io(std::io::ErrorKind::InvalidInput))?;
    let mode = match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => return Err(WriteError::Link),
        Ok(m) if !m.is_file() => return Err(WriteError::Unusable),
        Ok(m) => {
            if m.len() == bytes.len() as u64
                && sash_ui::plain::read(path, MAX_FILE).is_ok_and(|b| b == bytes)
            {
                return Ok(false);
            }
            m.permissions().mode() & 0o7777
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0o600,
        Err(e) => return Err(io(e)),
    };
    if !dir.is_dir() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io)?;
    }
    let n = TMP_COUNT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{FILE}.sash-{}-{n}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        // The umask may have taken bits away: the mode exactly.
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        // Closed before the rename: closing it afterwards would tell every watcher a
        // second time, under the file's own name.
        drop(file);
        std::fs::rename(&tmp, path)?;
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(true),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(io(e))
        }
    }
}

/// Watching the bookmarks file's folder (inotify through nix, as the shell watches the
/// desktop folder): a thread blocks on the descriptor and, after a batch with an event
/// naming the file, sets `changed` and wakes the app. Event names are compared with
/// the file's name only, never kept or logged. Stopping removes the watch (the kernel
/// sends IN_IGNORED, which ends the blocked read).
pub struct Watch {
    inotify: Arc<nix::sys::inotify::Inotify>,
    watch: nix::sys::inotify::WatchDescriptor,
    stop: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    gone: Arc<AtomicBool>,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Watch")
    }
}

impl Watch {
    /// Watches the folder of `file`; None when it cannot be (no folder yet: then the
    /// file is read again when the window gains focus).
    pub fn start(file: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        use nix::{
            errno::Errno,
            sys::inotify::{AddWatchFlags, InitFlags, Inotify},
        };
        let dir = file.parent()?;
        let name = file.file_name()?.to_owned();
        let inotify = Arc::new(Inotify::init(InitFlags::IN_CLOEXEC).ok()?);
        let flags = AddWatchFlags::IN_CREATE
            | AddWatchFlags::IN_DELETE
            | AddWatchFlags::IN_MOVED_FROM
            | AddWatchFlags::IN_MOVED_TO
            | AddWatchFlags::IN_CLOSE_WRITE
            | AddWatchFlags::IN_ATTRIB
            | AddWatchFlags::IN_MOVE_SELF
            | AddWatchFlags::IN_ONLYDIR;
        let watch = inotify.add_watch(dir, flags).ok()?;
        let stop = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(AtomicBool::new(false));
        let gone = Arc::new(AtomicBool::new(false));
        let (reader, stopped, flag) = (inotify.clone(), stop.clone(), changed.clone());
        let lost = gone.clone();
        std::thread::Builder::new()
            .name("files-bookmarks".into())
            .spawn(move || {
                loop {
                    match reader.read_events() {
                        Ok(events) => {
                            if stopped.load(Ordering::Acquire) {
                                return;
                            }
                            // The folder itself was removed or moved: this watch sees
                            // nothing more.
                            let ended = events.iter().any(|e| {
                                e.mask.intersects(
                                    AddWatchFlags::IN_IGNORED | AddWatchFlags::IN_MOVE_SELF,
                                )
                            });
                            // Events were dropped: the file's may be among them.
                            let dropped = events
                                .iter()
                                .any(|e| e.mask.contains(AddWatchFlags::IN_Q_OVERFLOW));
                            let named = events.iter().any(|e| e.name.as_deref() == Some(&*name));
                            if ended {
                                lost.store(true, Ordering::Release);
                            }
                            if ended || dropped || named {
                                flag.store(true, Ordering::Release);
                                wake();
                            }
                            if ended {
                                return;
                            }
                        }
                        Err(Errno::EINTR) => {}
                        Err(_) => return,
                    }
                }
            })
            .ok()?;
        Some(Self {
            inotify,
            watch,
            stop,
            changed,
            gone,
        })
    }

    /// Whether the folder was removed or moved, so this watch sees nothing more.
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Whether the file changed since the last call.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.inotify.rm_watch(self.watch);
    }
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt, sync::mpsc, time::Duration};

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sash-files-bookmarks-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn parses_folders_labels_and_keeps_the_rest() {
        let text = b"file:///home/alex/Documents\n\
                     file:///home/alex/Work%20Stuff Work\n\
                     sftp://server/home/alex Server\n\
                     \n\
                     file:///home/alex/%C3%A6%C3%B8%C3%A5 \n\
                     not a uri at all\n\
                     file:///home/alex/odd%FF\n\
                     file:///home/alex/../etc\n\
                     file:///home/alex/Documents Again\n\
                     \xff\xfe garbage\n\
                     file:///home/alex/Music Two words\r\n";
        let b = Bookmarks::parse(text).unwrap();
        assert_eq!(
            b.folders(None),
            [
                (p("/home/alex/Documents"), None),
                (p("/home/alex/Work Stuff"), Some("Work".to_owned())),
                (p("/home/alex/æøå"), None),
                (p("/home/alex/Music"), Some("Two words".to_owned())),
            ]
        );
        // Byte for byte when nothing changed.
        assert_eq!(b.to_bytes(), text);
        // The home folder is left out (the sidebar shows it first anyway).
        assert_eq!(b.folders(Some(Path::new("/home/alex/Documents"))).len(), 3);
    }

    #[test]
    fn a_line_without_its_end_gets_one() {
        let b = Bookmarks::parse(b"file:///a").unwrap();
        assert_eq!(b.to_bytes(), b"file:///a\n");
        assert_eq!(Bookmarks::parse(b"").unwrap().to_bytes(), b"");
    }

    #[test]
    fn percent_encoding_round_trips() {
        for name in [
            "/home/alex/a b%c",
            "/home/alex/æøå/日本",
            "/home/alex/tab\there",
            "/home/alex/#?;",
        ] {
            let mut b = Bookmarks::default();
            assert!(b.insert(Path::new(name), None));
            let bytes = b.to_bytes();
            assert!(bytes.is_ascii(), "{name}");
            assert!(!bytes[..bytes.len() - 1].contains(&b' '));
            assert!(!bytes[..bytes.len() - 1].contains(&b'\n'));
            let again = Bookmarks::parse(&bytes).unwrap();
            assert_eq!(again.folders(None), [(p(name), None)]);
        }
        // A path that is not UTF-8 is never added.
        let odd = PathBuf::from(OsString::from_vec(b"/home/\xff".to_vec()));
        assert!(!Bookmarks::default().insert(&odd, None));
    }

    #[test]
    fn edits_keep_other_lines_in_place() {
        let text = b"file:///a\nsmb://nas/share NAS\nfile:///b B!\n# what\nfile:///c\n";
        let mut b = Bookmarks::parse(text).unwrap();
        // Added after the last folder, before what follows it.
        assert!(b.insert(Path::new("/d"), None));
        assert_eq!(
            b.to_bytes(),
            b"file:///a\nsmb://nas/share NAS\nfile:///b B!\n# what\nfile:///c\nfile:///d\n"
        );
        assert!(!b.insert(Path::new("/a"), None), "already there");
        // Moved: its own bytes (and label) go with it.
        assert!(b.move_before(Path::new("/b"), Some(Path::new("/a"))));
        assert_eq!(
            b.to_bytes(),
            b"file:///b B!\nfile:///a\nsmb://nas/share NAS\n# what\nfile:///c\nfile:///d\n"
        );
        assert!(
            !b.move_before(Path::new("/b"), Some(Path::new("/a"))),
            "no change"
        );
        assert!(!b.move_before(Path::new("/x"), None), "not there");
        // Taken and put back where it was.
        let taken = b.take(Path::new("/c")).unwrap();
        assert_eq!(
            b.to_bytes(),
            b"file:///b B!\nfile:///a\nsmb://nas/share NAS\n# what\nfile:///d\n"
        );
        assert!(b.put(taken.clone(), Some(Path::new("/d"))));
        assert!(!b.put(taken, None), "already back");
        assert_eq!(
            b.to_bytes(),
            b"file:///b B!\nfile:///a\nsmb://nas/share NAS\n# what\nfile:///c\nfile:///d\n"
        );
        // Every line of a folder in twice goes.
        let mut twice = Bookmarks::parse(b"file:///a\nfile:///b\nfile:///a A\n").unwrap();
        assert!(twice.take(Path::new("/a")).is_some());
        assert_eq!(twice.to_bytes(), b"file:///b\n");
        // Inserted into a file with no folders: at the end.
        let mut none = Bookmarks::parse(b"sftp://x/y\n").unwrap();
        none.insert(Path::new("/z"), Some(Path::new("/missing")));
        assert_eq!(none.to_bytes(), b"sftp://x/y\nfile:///z\n");
    }

    #[test]
    fn caps_and_garbage() {
        let many: Vec<u8> = (0..MAX_LINES + 1)
            .flat_map(|i| format!("file:///f{i}\n").into_bytes())
            .collect();
        assert!(Bookmarks::parse(&many).is_none());
        let shown: Vec<u8> = (0..MAX_SHOWN + 10)
            .flat_map(|i| format!("file:///f{i}\n").into_bytes())
            .collect();
        let b = Bookmarks::parse(&shown).unwrap();
        assert_eq!(b.folders(None).len(), MAX_SHOWN);
        assert_eq!(b.to_bytes(), shown, "the rest are kept");
        // Every prefix of hostile input parses and writes back the same bytes.
        let hostile: &[u8] = b"file:///%%%\r\n\xff\nfile://\x00/ x\nfile:///a%2\n \n\r\r\n";
        for end in 0..=hostile.len() {
            let input = &hostile[..end];
            let b = Bookmarks::parse(input).unwrap();
            let mut want = input.to_vec();
            if !want.is_empty() && !want.ends_with(b"\n") {
                want.push(b'\n');
            }
            assert_eq!(b.to_bytes(), want);
        }
    }

    #[test]
    fn reads_and_writes_atomically_with_the_mode() {
        let s = Scratch::new("write");
        let path = path_in(&s.0.join("config"));
        assert!(matches!(read(&path), Read::Missing));
        let b = Bookmarks::of(&[p("/home/a/Documents"), p("/home/a/Pictures")]);
        assert_eq!(write(&path, &b), Ok(true));
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"file:///home/a/Documents\nfile:///home/a/Pictures\n"
        );
        // Nothing changed: nothing written (the file is the same inode).
        let ino = |p: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap());
        let before = ino(&path);
        assert_eq!(write(&path, &b), Ok(false));
        assert_eq!(ino(&path), before);
        // An existing file keeps its mode; unknown lines stay in place.
        std::fs::write(&path, b"sftp://x/y Server\nfile:///home/a/Documents\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let Read::Found(mut found) = read(&path) else {
            panic!("read")
        };
        found.insert(Path::new("/home/a/New"), None);
        assert_eq!(write(&path, &found), Ok(true));
        assert_ne!(ino(&path), before, "replaced by a rename");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"sftp://x/y Server\nfile:///home/a/Documents\nfile:///home/a/New\n"
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o640);
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name() != FILE)
            .collect();
        assert!(left.is_empty());
        // Too large: not used, never written.
        std::fs::write(&path, vec![b'x'; MAX_FILE as usize + 1]).unwrap();
        assert!(matches!(read(&path), Read::Unusable));
        // A link is never replaced.
        let target = s.0.join("elsewhere");
        std::fs::write(&target, b"file:///a\n").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(matches!(read(&path), Read::Found(_)));
        assert_eq!(write(&path, &b), Err(WriteError::Link));
        assert_eq!(std::fs::read(&target).unwrap(), b"file:///a\n");
    }

    #[test]
    fn a_write_is_one_event_for_the_file() {
        use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};
        let s = Scratch::new("one-event");
        let path = path_in(&s.0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let inotify = Inotify::init(InitFlags::IN_CLOEXEC | InitFlags::IN_NONBLOCK).unwrap();
        let flags = AddWatchFlags::IN_ALL_EVENTS & !AddWatchFlags::IN_OPEN;
        inotify.add_watch(path.parent().unwrap(), flags).unwrap();
        for folder in ["/a", "/b"] {
            write(&path, &Bookmarks::of(&[p(folder)])).unwrap();
            let mut named = Vec::new();
            while let Ok(events) = inotify.read_events() {
                named.extend(
                    events
                        .iter()
                        .filter(|e| e.name.as_deref() == path.file_name())
                        .map(|e| e.mask)
                        // Reading the old file to compare is no change.
                        .filter(|m| {
                            !m.intersects(
                                AddWatchFlags::IN_ACCESS | AddWatchFlags::IN_CLOSE_NOWRITE,
                            )
                        }),
                );
            }
            assert_eq!(named, [AddWatchFlags::IN_MOVED_TO]);
        }
    }

    #[test]
    fn the_watch_says_when_its_folder_is_gone() {
        for moved in [false, true] {
            let s = Scratch::new(if moved { "moved" } else { "removed" });
            let path = path_in(&s.0);
            let dir = path.parent().unwrap();
            std::fs::create_dir_all(dir).unwrap();
            let (tx, rx) = mpsc::channel();
            let watch = Watch::start(&path, move || {
                let _ = tx.send(());
            })
            .expect("watched");
            assert!(!watch.is_gone());
            if moved {
                std::fs::rename(dir, s.0.join("elsewhere")).unwrap();
            } else {
                std::fs::remove_dir(dir).unwrap();
            }
            rx.recv_timeout(Duration::from_secs(5)).expect("woken");
            assert!(watch.is_gone());
            assert!(watch.take_changed());
        }
    }

    #[test]
    fn the_watch_wakes_only_for_the_file() {
        let s = Scratch::new("watch");
        let path = path_in(&s.0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let (tx, rx) = mpsc::channel();
        let watch = Watch::start(&path, move || {
            let _ = tx.send(());
        })
        .expect("watched");
        std::fs::write(path.parent().unwrap().join("other"), b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(!watch.take_changed());
        write(&path, &Bookmarks::of(&[p("/a")])).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).expect("woken");
        assert!(watch.take_changed());
        assert!(!watch.take_changed());
        drop(watch);
        std::fs::write(&path, b"file:///b\n").unwrap();
        while rx.try_recv().is_ok() {}
        match rx.recv_timeout(Duration::from_secs(5)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
            other => panic!("the watcher kept running: {other:?}"),
        }
    }
}
