// SPDX-License-Identifier: Apache-2.0

//! File operations (F2): new folder, rename, copy, move, the Trash (the freedesktop
//! Trash specification 1.0), restore, delete for good, and the undo of each. Pure
//! file code with no UI, run on Files' operations thread.
//!
//! The rules every function keeps:
//! - Nothing is ever overwritten: files are created with O_EXCL, renames refuse an
//!   existing target (renameat2 with RENAME_NOREPLACE, else a hard link and an unlink
//!   for a file), and a name already taken gets the next free one ("name 2.txt").
//! - Links are never followed: a link is copied, moved and trashed as a link, and a
//!   removal walks the tree without following any (std's remove_dir_all, which uses
//!   openat and unlinkat with no follow).
//! - A folder is never copied or moved into itself or into a folder inside it.
//! - A copy that fails or is cancelled removes only what it created; a move across
//!   file systems removes the source only after the whole copy succeeded.
//! - Names are bytes (a name that is not UTF-8 still copies, moves and trashes).
//! - Every root (the Trash, the home, the user id) comes from the caller; nothing is
//!   read from the environment, so a test can never reach the user's own files.
//! - Errors carry a kind only, never a path or a name (names are never logged).

use std::{
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

/// The longest name most Linux file systems take, in bytes.
pub const NAME_MAX: usize = 255;
/// A .trashinfo file larger than this is not read (the spec's files are a few lines).
pub const INFO_MAX: u64 = 64 * 1024;
/// "name 2" up to "name 9999", then the operation gives up with `Exists`.
const FREE_TRIES: u32 = 9999;
/// Copies run in chunks this big, so a cancel is seen within one chunk.
const CHUNK: usize = 1 << 20;

/// Why an operation failed: a kind only (never a path or a name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A name that is empty, ".", "..", has a "/" or a NUL byte, or is too long.
    InvalidName,
    /// The name is taken (and no free one was found).
    Exists,
    NotFound,
    Denied,
    NoSpace,
    /// A folder into itself or into a folder inside it.
    IntoItself,
    /// No Trash on this file system can take it (the item is left where it was).
    NoTrash,
    Cancelled,
    /// A .trashinfo file that is missing, too large or not in the spec's form.
    BadInfo,
    /// An archive (archive.rs): it has a password; the one given is not it.
    Locked,
    WrongPassword,
    /// It is not what it says, or cut off.
    Damaged,
    EndsEarly,
    /// A kind of it Files does not open.
    Unsupported,
    /// Something in it would be written outside the folder.
    Unsafe,
    /// More in it than Files takes (names, folders in folders, memory).
    TooMuch,
    /// A file got shorter while it was read.
    Changed,
    Other,
}

impl Error {
    fn of(e: &io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Error::NotFound,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => Error::Denied,
            io::ErrorKind::AlreadyExists => Error::Exists,
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Error::NoSpace,
            _ => Error::Other,
        }
    }

    /// The text the status bar shows (no names in it).
    pub fn text(self) -> &'static str {
        match self {
            Error::InvalidName => "That name cannot be used",
            Error::Exists => "That name is already taken",
            Error::NotFound => "The item is no longer there",
            Error::Denied => "You do not have permission",
            Error::NoSpace => "There is not enough space",
            Error::IntoItself => "A folder cannot go inside itself",
            Error::NoTrash => "This item cannot be moved to the Trash",
            Error::Cancelled => "Cancelled",
            Error::BadInfo => "The Trash entry is damaged",
            Error::Locked => "This archive is locked",
            Error::WrongPassword => "That password didn’t work",
            Error::Damaged | Error::EndsEarly => "This archive is damaged",
            Error::Unsupported => "Files cannot open this kind of archive",
            Error::Unsafe => "This archive is not safe to extract",
            Error::TooMuch => "There is too much in this archive",
            Error::Changed => "A file changed while it was read",
            Error::Other => "The operation failed",
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::of(&e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Checks a name typed for a rename or a new folder.
pub fn valid_name(name: &OsStr) -> Result<()> {
    let b = name.as_bytes();
    if b.is_empty() || b == b"." || b == b".." || b.len() > NAME_MAX {
        return Err(Error::InvalidName);
    }
    if b.iter().any(|&c| c == b'/' || c == 0) {
        return Err(Error::InvalidName);
    }
    Ok(())
}

/// The `n`th candidate for `name`: the name itself, then "stem 2.ext", "stem 3.ext".
/// A folder (or a name with no dot, or one starting with a dot) gets the number at
/// its end. Kept within NAME_MAX bytes by shortening the stem.
pub fn numbered(name: &OsStr, n: u32, folder: bool) -> OsString {
    if n <= 1 {
        return name.to_os_string();
    }
    let b = name.as_bytes();
    let dot = if folder {
        None
    } else {
        b.iter().rposition(|&c| c == b'.').filter(|&i| i > 0)
    };
    let (stem, ext) = match dot {
        Some(i) => (&b[..i], &b[i..]),
        None => (b, &b[b.len()..]),
    };
    let suffix = format!(" {n}");
    let room = NAME_MAX.saturating_sub(suffix.len() + ext.len());
    let mut stem = &stem[..stem.len().min(room)];
    // Never cut a UTF-8 sequence in half (for names that are UTF-8).
    while !stem.is_empty() && std::str::from_utf8(stem).is_err() && name.to_str().is_some() {
        stem = &stem[..stem.len() - 1];
    }
    let mut out = stem.to_vec();
    out.extend_from_slice(suffix.as_bytes());
    out.extend_from_slice(ext);
    OsString::from_vec(out)
}

/// Whether anything (a broken link too) has this path.
fn taken(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The first free path for `name` in `dir` (only a hint: creation still refuses an
/// existing name).
pub fn free_path(dir: &Path, name: &OsStr, folder: bool) -> Result<PathBuf> {
    for n in 1..=FREE_TRIES {
        let path = dir.join(numbered(name, n, folder));
        if !taken(&path) {
            return Ok(path);
        }
    }
    Err(Error::Exists)
}

/// Renames `from` to `to`, refusing to replace anything at `to`.
pub fn rename_noreplace(from: &Path, to: &Path) -> Result<()> {
    use nix::fcntl::{AT_FDCWD, RenameFlags, renameat2};
    match renameat2(AT_FDCWD, from, AT_FDCWD, to, RenameFlags::RENAME_NOREPLACE) {
        Ok(()) => Ok(()),
        Err(nix::errno::Errno::EINVAL | nix::errno::Errno::ENOSYS) => {
            // The file system does not take the flag. A file: a hard link refuses an
            // existing target; then the old name goes. A folder or a link: check, then
            // rename (a short race, only on such file systems).
            let meta = fs::symlink_metadata(from)?;
            if meta.file_type().is_file() {
                match fs::hard_link(from, to) {
                    Ok(()) => {
                        fs::remove_file(from)?;
                        return Ok(());
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(Error::Exists);
                    }
                    Err(_) => {}
                }
            }
            if taken(to) {
                return Err(Error::Exists);
            }
            fs::rename(from, to).map_err(Error::from)
        }
        Err(nix::errno::Errno::EXDEV) => Err(Error::Other),
        Err(e) => Err(Error::from(io::Error::from(e))),
    }
}

/// Whether a rename between the two would cross file systems.
fn same_device(a: &Path, b: &Path) -> bool {
    match (fs::symlink_metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// A new folder "New folder" (or the next free number) in `dir`.
pub fn new_folder(dir: &Path) -> Result<PathBuf> {
    for n in 1..=FREE_TRIES {
        let path = dir.join(numbered(OsStr::new("New folder"), n, true));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Exists)
}

/// Renames `path` within its folder to `name`.
pub fn rename(path: &Path, name: &OsStr) -> Result<PathBuf> {
    valid_name(name)?;
    let parent = path.parent().ok_or(Error::InvalidName)?;
    let to = parent.join(name);
    if to == path {
        return Ok(to);
    }
    rename_noreplace(path, &to)?;
    Ok(to)
}

/// Whether `dest` is `src` or inside it (by their real paths; links resolved).
fn inside(src: &Path, dest: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(src) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    match (fs::canonicalize(src), fs::canonicalize(dest)) {
        (Ok(s), Ok(d)) => d.starts_with(s),
        _ => false,
    }
}

/// Progress reports: bytes and items done so far.
pub trait Progress {
    fn advance(&mut self, bytes: u64);
    /// One of the items asked for is finished.
    fn item(&mut self) {}
    fn cancelled(&self) -> bool;
}

/// A progress that never cancels (tests and small operations).
pub struct Quiet;

impl Progress for Quiet {
    fn advance(&mut self, _: u64) {}
    fn cancelled(&self) -> bool {
        false
    }
}

/// A progress cancelled through a shared flag.
/// `report` gets the bytes done, or None for a whole item finished.
pub struct Flag<'a, F: FnMut(Option<u64>)> {
    pub cancel: &'a AtomicBool,
    pub report: F,
}

impl<F: FnMut(Option<u64>)> Progress for Flag<'_, F> {
    fn advance(&mut self, bytes: u64) {
        (self.report)(Some(bytes));
    }
    fn item(&mut self) {
        (self.report)(None);
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// The bytes and items under `path`, links not followed (for the progress bar).
pub fn measure(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (meta.len(), 1);
    }
    let mut total = (0, 1);
    if let Ok(read) = fs::read_dir(path) {
        for entry in read.flatten() {
            let (b, n) = measure(&entry.path());
            total.0 += b;
            total.1 += n;
        }
    }
    total
}

/// Copies one tree to `to` (which must not exist); links stay links, other special
/// files (pipes, sockets, devices) are skipped. On a failure or a cancel the part
/// already made is removed by the caller.
fn copy_tree(from: &Path, to: &Path, progress: &mut dyn Progress) -> Result<()> {
    if progress.cancelled() {
        return Err(Error::Cancelled);
    }
    let meta = fs::symlink_metadata(from)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(from)?;
        std::os::unix::fs::symlink(target, to)?;
        progress.advance(0);
    } else if kind.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), progress)?;
        }
        // The folder's own mode last, so a read-only folder could be filled first.
        fs::set_permissions(to, fs::Permissions::from_mode(meta.mode() & 0o7777))?;
    } else if kind.is_file() {
        // It may have turned into a link or a pipe since it was looked at.
        let mut src = sash_ui::plain::open_itself(from)?;
        let mut dst = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(meta.mode() & 0o7777)
            .open(to)?;
        let mut buf = vec![0u8; CHUNK];
        loop {
            if progress.cancelled() {
                return Err(Error::Cancelled);
            }
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
            progress.advance(n as u64);
        }
        dst.sync_all()?;
        if let Ok(time) = meta.modified() {
            let _ = dst.set_modified(time);
        }
    }
    Ok(())
}

/// Removes a tree without following links (a link is removed, not its target).
pub fn remove_tree(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)?;
    } else {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// Copies `sources` into `dest`; each gets a free name there (a copy into its own
/// folder becomes "name 2"). Returns the paths made, in order. On an error the item
/// being copied is removed again; the ones finished before it stay (and are returned
/// with the error, so an undo can take them away).
pub fn copy_into(
    sources: &[PathBuf],
    dest: &Path,
    progress: &mut dyn Progress,
) -> (Vec<PathBuf>, Option<Error>) {
    let mut made = Vec::new();
    for src in sources {
        match copy_one(src, dest, progress) {
            Ok(to) => {
                made.push(to);
                progress.item();
            }
            Err(e) => return (made, Some(e)),
        }
    }
    (made, None)
}

fn copy_one(src: &Path, dest: &Path, progress: &mut dyn Progress) -> Result<PathBuf> {
    if inside(src, dest) {
        return Err(Error::IntoItself);
    }
    let name = src.file_name().ok_or(Error::InvalidName)?;
    let folder = fs::symlink_metadata(src)?.is_dir();
    for n in 1..=FREE_TRIES {
        let to = dest.join(numbered(name, n, folder));
        if taken(&to) {
            continue;
        }
        return match copy_tree(src, &to, progress) {
            Ok(()) => Ok(to),
            Err(Error::Exists) if n < FREE_TRIES && !progress.cancelled() => {
                // Taken between the check and the create: nothing of ours is there.
                continue;
            }
            Err(e) => {
                let _ = remove_tree(&to);
                Err(e)
            }
        };
    }
    Err(Error::Exists)
}

/// One move done: where it was and where it is now.
#[derive(Clone, PartialEq, Eq)]
pub struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Moves `sources` into `dest` (a free name there if taken). Within a file system a
/// rename; across file systems a copy, then the source removed. An item already in
/// `dest` stays where it is.
pub fn move_into(
    sources: &[PathBuf],
    dest: &Path,
    progress: &mut dyn Progress,
) -> (Vec<Moved>, Option<Error>) {
    let mut done = Vec::new();
    for src in sources {
        if src.parent() == Some(dest) {
            continue;
        }
        match move_one(src, dest, progress) {
            Ok(to) => {
                done.push(Moved {
                    from: src.clone(),
                    to,
                });
                progress.item();
            }
            Err(e) => return (done, Some(e)),
        }
    }
    (done, None)
}

fn move_one(src: &Path, dest: &Path, progress: &mut dyn Progress) -> Result<PathBuf> {
    if inside(src, dest) {
        return Err(Error::IntoItself);
    }
    let name = src.file_name().ok_or(Error::InvalidName)?;
    let meta = fs::symlink_metadata(src)?;
    if same_device(src, dest) {
        for n in 1..=FREE_TRIES {
            let to = dest.join(numbered(name, n, meta.is_dir()));
            match rename_noreplace(src, &to) {
                Ok(()) => {
                    progress.advance(meta.len());
                    return Ok(to);
                }
                Err(Error::Exists) => continue,
                Err(e) => return Err(e),
            }
        }
        return Err(Error::Exists);
    }
    let to = copy_one(src, dest, progress)?;
    // The copy is complete; if the source cannot go, both exist and that is reported.
    remove_tree(src)?;
    Ok(to)
}

/// Moves each back from `to` to `from` (an undo); a `from` now taken gets a free name.
pub fn move_back(moves: &[Moved]) -> Result<()> {
    let mut first = None;
    for m in moves.iter().rev() {
        let (Some(dir), Some(name)) = (m.from.parent(), m.from.file_name()) else {
            continue;
        };
        let result = (|| -> Result<()> {
            let folder = fs::symlink_metadata(&m.to)?.is_dir();
            if same_device(&m.to, dir) {
                for n in 1..=FREE_TRIES {
                    match rename_noreplace(&m.to, &dir.join(numbered(name, n, folder))) {
                        Ok(()) => return Ok(()),
                        Err(Error::Exists) => continue,
                        Err(e) => return Err(e),
                    }
                }
                return Err(Error::Exists);
            }
            move_one(&m.to, dir, &mut Quiet).map(|_| ())
        })();
        if let Err(e) = result {
            first.get_or_insert(e);
        }
    }
    first.map_or(Ok(()), Err)
}

/// Where an item went in a Trash.
#[derive(Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Where it was.
    pub original: PathBuf,
    /// The Trash it went to (its `files/` and `info/` are inside).
    pub trash: PathBuf,
    /// Its name in the Trash's `files/` (and `info/<name>.trashinfo`).
    pub name: OsString,
}

impl Trashed {
    pub fn file(&self) -> PathBuf {
        self.trash.join("files").join(&self.name)
    }
    pub fn info(&self) -> PathBuf {
        info_path(&self.trash, &self.name)
    }
}

fn info_path(trash: &Path, name: &OsStr) -> PathBuf {
    let mut info = name.to_os_string();
    info.push(".trashinfo");
    trash.join("info").join(info)
}

/// The Trash roots an operation may use: the home Trash and the user id (the spec's
/// `$uid` for the per-volume Trash folders).
#[derive(Clone)]
pub struct Roots {
    /// The home Trash (`$XDG_DATA_HOME/Trash` in a session).
    pub home_trash: PathBuf,
    pub uid: u32,
}

/// Makes a folder with mode 0700 if it is not there; refuses a link or a non-folder.
fn private_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(Error::NoTrash),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(Error::from),
        Err(e) => Err(e.into()),
    }
}

/// The top folder of the file system holding `path` (its mount point): the last
/// parent with the same device.
fn top_dir(path: &Path) -> Option<PathBuf> {
    let dev = fs::symlink_metadata(path).ok()?.dev();
    let mut top = path.parent()?.to_path_buf();
    while let Some(up) = top.parent() {
        match fs::metadata(up) {
            Ok(m) if m.dev() == dev => top = up.to_path_buf(),
            _ => break,
        }
    }
    Some(top)
}

/// The Trash for an item on another file system than the home Trash (the spec's
/// `$topdir/.Trash/$uid`, used only when `.Trash` is a real folder with the sticky
/// bit, else `$topdir/.Trash-$uid`).
pub fn volume_trash(top: &Path, uid: u32) -> Result<PathBuf> {
    let shared = top.join(".Trash");
    if let Ok(m) = fs::symlink_metadata(&shared)
        && m.is_dir()
        && m.mode() & 0o1000 != 0
    {
        let own = shared.join(uid.to_string());
        if private_dir(&own).is_ok() && owned_by(&own, uid) {
            return Ok(own);
        }
    }
    let own = top.join(format!(".Trash-{uid}"));
    private_dir(&own)?;
    if !owned_by(&own, uid) {
        return Err(Error::NoTrash);
    }
    Ok(own)
}

fn owned_by(path: &Path, uid: u32) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.uid() == uid && m.is_dir())
}

/// Moves `path` to the Trash: the home Trash when it is on the same file system,
/// else the volume's. The .trashinfo is written first (O_EXCL), then the item is
/// renamed into `files/`; if that fails the info goes again and the item stays.
pub fn trash(path: &Path, roots: &Roots, deleted_at: i64) -> Result<Trashed> {
    let meta = fs::symlink_metadata(path)?;
    let original = absolute(path)?;
    let (trash, recorded) = {
        private_dir_all(&roots.home_trash)?;
        if fs::metadata(&roots.home_trash).is_ok_and(|t| t.dev() == meta.dev()) {
            (roots.home_trash.clone(), original.clone())
        } else {
            let top = top_dir(&original).ok_or(Error::NoTrash)?;
            let trash = volume_trash(&top, roots.uid)?;
            let relative = original
                .strip_prefix(&top)
                .map_err(|_| Error::NoTrash)?
                .to_path_buf();
            (trash, relative)
        }
    };
    private_dir(&trash.join("files"))?;
    private_dir(&trash.join("info"))?;
    let name = original.file_name().ok_or(Error::InvalidName)?;
    let text = info_text(&recorded, deleted_at);
    for n in 1..=FREE_TRIES {
        let candidate = numbered(name, n, meta.is_dir());
        if taken(&trash.join("files").join(&candidate)) {
            continue;
        }
        let info = info_path(&trash, &candidate);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info)
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        if let Err(e) = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
        {
            let _ = fs::remove_file(&info);
            return Err(e.into());
        }
        let to = trash.join("files").join(&candidate);
        match rename_noreplace(&original, &to) {
            Ok(()) => {
                return Ok(Trashed {
                    original,
                    trash,
                    name: candidate,
                });
            }
            Err(Error::Exists) => {
                let _ = fs::remove_file(&info);
                continue;
            }
            Err(e) => {
                let _ = fs::remove_file(&info);
                return Err(if e == Error::Other { Error::NoTrash } else { e });
            }
        }
    }
    Err(Error::Exists)
}

/// The home Trash and its parents (mode 0700 for the ones made here).
fn private_dir_all(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    private_dir(path)
}

/// `path` made absolute against the current folder, without resolving links (the
/// item itself may be a link) and without "." or "..".
fn absolute(path: &Path) -> Result<PathBuf> {
    let base = if path.is_absolute() {
        PathBuf::new()
    } else {
        std::env::current_dir()?
    };
    let mut out = base;
    for c in path.components() {
        match c {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            Component::Prefix(_) => return Err(Error::Other),
        }
    }
    Ok(out)
}

/// The .trashinfo text: the path percent-encoded (RFC 2396 as the spec says, bytes
/// outside the unreserved set and "/" escaped) and the local deletion time.
pub fn info_text(path: &Path, deleted_at: i64) -> String {
    let date = sash_ui::clock::local(deleted_at)
        .map(|t| {
            format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                t.year,
                t.month + 1,
                t.day,
                t.hour,
                t.minute,
                t.second
            )
        })
        .unwrap_or_else(|| "1970-01-01T00:00:00".into());
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        encode(path.as_os_str().as_bytes())
    )
}

fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-decoding to bytes; None for a broken escape.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// A Trash entry's info: where it came from, as recorded (absolute for the home
/// Trash; for a volume Trash relative to the volume's top folder, the Trash's parent's
/// parent or parent).
#[derive(Clone, PartialEq, Eq)]
pub struct Info {
    pub original: PathBuf,
    /// The deletion time as written ("2026-12-13T14:20:05").
    pub deleted: String,
}

/// Reads the info of `name` in `trash`.
pub fn read_info(trash: &Path, name: &OsStr) -> Result<Info> {
    let path = info_path(trash, name);
    let file = sash_ui::plain::open(&path).map_err(|_| Error::BadInfo)?;
    if file.metadata().map_err(|_| Error::BadInfo)?.len() > INFO_MAX {
        return Err(Error::BadInfo);
    }
    let mut text = String::new();
    file.take(INFO_MAX)
        .read_to_string(&mut text)
        .map_err(|_| Error::BadInfo)?;
    let mut lines = text.lines().map(str::trim_end);
    if lines.by_ref().find(|l| !l.is_empty()) != Some("[Trash Info]") {
        return Err(Error::BadInfo);
    }
    let mut original = None;
    let mut deleted = String::new();
    for line in lines {
        if line.starts_with('[') {
            break;
        }
        if let Some(v) = line.strip_prefix("Path=") {
            original = decode(v).map(|b| PathBuf::from(OsString::from_vec(b)));
        } else if let Some(v) = line.strip_prefix("DeletionDate=") {
            deleted = v.chars().take(32).collect();
        }
    }
    let mut original = original.ok_or(Error::BadInfo)?;
    if original.as_os_str().is_empty()
        || original
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(Error::BadInfo);
    }
    if original.is_relative() {
        // A volume Trash: $top/.Trash/$uid or $top/.Trash-$uid.
        let top = if trash
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == ".Trash")
        {
            trash.parent().and_then(Path::parent)
        } else {
            trash.parent()
        };
        original = top.ok_or(Error::BadInfo)?.join(original);
    }
    Ok(Info { original, deleted })
}

/// Puts a Trash entry back where it came from (its folder made again if it is gone);
/// a taken name gets the next free one. Returns where it went.
pub fn restore(trash: &Path, name: &OsStr) -> Result<PathBuf> {
    let info = read_info(trash, name)?;
    let file = trash.join("files").join(name);
    let folder = fs::symlink_metadata(&file)?.is_dir();
    let (Some(dir), Some(base)) = (info.original.parent(), info.original.file_name()) else {
        return Err(Error::BadInfo);
    };
    fs::create_dir_all(dir)?;
    for n in 1..=FREE_TRIES {
        let to = dir.join(numbered(base, n, folder));
        match rename_noreplace(&file, &to) {
            Ok(()) => {
                let _ = fs::remove_file(info_path(trash, name));
                return Ok(to);
            }
            Err(Error::Exists) => continue,
            Err(Error::Other) if !same_device(&file, dir) => {
                // Restoring across file systems (a volume Trash never needs it; a home
                // Trash entry whose folder is now elsewhere might): copy, then remove.
                let to = copy_one(&file, dir, &mut Quiet)?;
                remove_tree(&file)?;
                let _ = fs::remove_file(info_path(trash, name));
                return Ok(to);
            }
            Err(e) => return Err(e),
        }
    }
    Err(Error::Exists)
}

/// Deletes a Trash entry for good (its file and its info).
pub fn delete_from_trash(trash: &Path, name: &OsStr) -> Result<()> {
    remove_tree(&trash.join("files").join(name))?;
    let _ = fs::remove_file(info_path(trash, name));
    Ok(())
}

/// Empties a Trash: every entry of `files/` and every info. Returns how many entries
/// could not be removed.
pub fn empty_trash(trash: &Path) -> usize {
    let mut left = 0;
    if let Ok(read) = fs::read_dir(trash.join("files")) {
        for entry in read.flatten() {
            if remove_tree(&entry.path()).is_err() {
                left += 1;
            }
        }
    }
    if let Ok(read) = fs::read_dir(trash.join("info")) {
        for entry in read.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
    left
}

/// What an operation did, for its undo.
#[derive(Clone, PartialEq, Eq)]
pub enum Done {
    Trashed(Vec<Trashed>),
    Moved(Vec<Moved>),
    Renamed(Moved),
    NewFolder(PathBuf),
    /// Copies made: their undo moves them to the Trash (never deletes them).
    Copied(Vec<PathBuf>),
    Restored(Vec<(Trashed, PathBuf)>),
    /// Permissions changed: the modes they had.
    Permissions(crate::rights::Changed),
}

// Paths are client text: these Debug outputs say what kind and how many, never
// which (CLAUDE.md "Files").
macro_rules! debug_without_paths {
    ($($ty:ty => $name:literal),* $(,)?) => {$(
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str($name)
            }
        }
    )*};
}

debug_without_paths!(Moved => "Moved(..)", Trashed => "Trashed(..)", Roots => "Roots(..)", Info => "Info(..)");

impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Done::Trashed(v) => write!(f, "Trashed({} items)", v.len()),
            Done::Moved(v) => write!(f, "Moved({} items)", v.len()),
            Done::Renamed(_) => f.write_str("Renamed"),
            Done::NewFolder(_) => f.write_str("NewFolder"),
            Done::Copied(v) => write!(f, "Copied({} items)", v.len()),
            Done::Restored(v) => write!(f, "Restored({} items)", v.len()),
            Done::Permissions(v) => write!(f, "Permissions({} items)", v.len()),
        }
    }
}

/// Undoes `done`. A trash is restored to its exact place (a free name if taken), a
/// move or rename goes back, a new folder goes only while it is empty, copies go to
/// the Trash, a restore goes back to the Trash. Returns what the undo did (a copy's
/// undo is itself a trash).
pub fn undo(done: &Done, roots: &Roots, now: i64) -> Result<Option<Done>> {
    match done {
        Done::Trashed(items) => {
            let mut first = None;
            for t in items.iter().rev() {
                if let Err(e) = restore(&t.trash, &t.name) {
                    first.get_or_insert(e);
                }
            }
            first.map_or(Ok(None), Err)
        }
        Done::Moved(moves) => move_back(moves).map(|()| None),
        Done::Renamed(m) => {
            rename_noreplace(&m.to, &m.from)?;
            Ok(None)
        }
        Done::NewFolder(path) => {
            // Only while empty: remove_dir refuses a folder with anything in it.
            fs::remove_dir(path)?;
            Ok(None)
        }
        Done::Copied(made) => {
            let mut trashed = Vec::new();
            for path in made {
                trashed.push(trash(path, roots, now)?);
            }
            Ok(Some(Done::Trashed(trashed)))
        }
        Done::Restored(items) => {
            let mut trashed = Vec::new();
            for (_, at) in items {
                trashed.push(trash(at, roots, now)?);
            }
            Ok(Some(Done::Trashed(trashed)))
        }
        Done::Permissions(changed) => crate::rights::put_back(changed, roots.uid).map(|()| None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("sash-files-ops-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn roots(&self) -> Roots {
            Roots {
                home_trash: self.0.join("data/Trash"),
                uid: me(),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Make anything made read-only removable again first.
            fn open_up(p: &Path) {
                if let Ok(m) = fs::symlink_metadata(p)
                    && m.is_dir()
                {
                    let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o700));
                    if let Ok(r) = fs::read_dir(p) {
                        for e in r.flatten() {
                            open_up(&e.path());
                        }
                    }
                }
            }
            open_up(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The test's user id (the owner of its own /proc entry, as the app finds it).
    fn me() -> u32 {
        fs::metadata("/proc/self").unwrap().uid()
    }

    fn os(s: &str) -> &OsStr {
        OsStr::new(s)
    }

    #[test]
    fn names_are_checked_and_numbered() {
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert_eq!(valid_name(os(bad)), Err(Error::InvalidName), "{bad:?}");
        }
        assert!(valid_name(&OsString::from_vec(vec![b'x'; 256])).is_err());
        assert!(valid_name(&OsString::from_vec(vec![b'x'; 255])).is_ok());
        assert!(valid_name(&OsString::from_vec(vec![0xff, 0xfe])).is_ok());
        assert_eq!(numbered(os("a.txt"), 1, false), "a.txt");
        assert_eq!(numbered(os("a.txt"), 2, false), "a 2.txt");
        assert_eq!(numbered(os("a.tar.gz"), 3, false), "a.tar 3.gz");
        assert_eq!(numbered(os(".bashrc"), 2, false), ".bashrc 2");
        assert_eq!(
            numbered(os("v1.2"), 2, true),
            "v1.2 2",
            "folders: no extension"
        );
        let long = OsString::from(format!("{}.txt", "é".repeat(130)));
        let n = numbered(&long, 12, false);
        assert!(n.len() <= NAME_MAX);
        assert!(n.to_str().is_some(), "UTF-8 kept whole");
        assert!(n.to_str().unwrap().ends_with(" 12.txt"));
    }

    #[test]
    fn rename_never_replaces() {
        let s = Scratch::new("rename");
        fs::write(s.0.join("a"), b"a").unwrap();
        fs::write(s.0.join("b"), b"b").unwrap();
        assert_eq!(rename(&s.0.join("a"), os("b")), Err(Error::Exists));
        assert_eq!(fs::read(s.0.join("b")).unwrap(), b"b", "b untouched");
        assert_eq!(rename(&s.0.join("a"), os("x/y")), Err(Error::InvalidName));
        let to = rename(&s.0.join("a"), os("c")).unwrap();
        assert_eq!(fs::read(to).unwrap(), b"a");
        // A broken link counts as taken.
        std::os::unix::fs::symlink(s.0.join("nowhere"), s.0.join("dead")).unwrap();
        assert_eq!(rename(&s.0.join("c"), os("dead")), Err(Error::Exists));
        // Folders too.
        fs::create_dir(s.0.join("d1")).unwrap();
        fs::create_dir(s.0.join("d2")).unwrap();
        assert_eq!(rename(&s.0.join("d1"), os("d2")), Err(Error::Exists));
    }

    #[test]
    fn new_folders_take_the_next_number() {
        let s = Scratch::new("newfolder");
        let a = new_folder(&s.0).unwrap();
        let b = new_folder(&s.0).unwrap();
        assert_eq!(a.file_name().unwrap(), "New folder");
        assert_eq!(b.file_name().unwrap(), "New folder 2");
        let done = Done::NewFolder(b.clone());
        fs::write(b.join("kept"), b"x").unwrap();
        assert!(undo(&done, &s.roots(), 0).is_err(), "not empty: stays");
        assert!(b.join("kept").exists());
        assert_eq!(undo(&Done::NewFolder(a.clone()), &s.roots(), 0), Ok(None));
        assert!(!a.exists());
    }

    #[test]
    fn copies_keep_links_as_links_and_never_overwrite() {
        let s = Scratch::new("copy");
        let src = s.0.join("src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("sub/file.txt"), b"hello").unwrap();
        fs::set_permissions(src.join("sub/file.txt"), fs::Permissions::from_mode(0o640)).unwrap();
        let outside = s.0.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret"), b"secret").unwrap();
        // A link out of the tree, a loop, and a broken link.
        std::os::unix::fs::symlink(&outside, src.join("out")).unwrap();
        std::os::unix::fs::symlink(&src, src.join("sub/loop")).unwrap();
        std::os::unix::fs::symlink("nowhere", src.join("dead")).unwrap();
        let dest = s.0.join("dest");
        fs::create_dir(&dest).unwrap();
        fs::create_dir(dest.join("src")).unwrap();
        let (made, err) = copy_into(std::slice::from_ref(&src), &dest, &mut Quiet);
        assert_eq!(err, None);
        assert_eq!(
            made,
            [dest.join("src 2")],
            "a free name, the old one untouched"
        );
        let copy = &made[0];
        assert_eq!(fs::read(copy.join("sub/file.txt")).unwrap(), b"hello");
        let mode = fs::metadata(copy.join("sub/file.txt")).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o640);
        for link in ["out", "sub/loop", "dead"] {
            let m = fs::symlink_metadata(copy.join(link)).unwrap();
            assert!(m.file_type().is_symlink(), "{link} stays a link");
        }
        assert_eq!(
            fs::read_dir(&outside).unwrap().count(),
            1,
            "nothing copied outside"
        );
        // Into its own folder: a free name beside it.
        let (made, _) = copy_into(std::slice::from_ref(&src), &s.0, &mut Quiet);
        assert_eq!(made, [s.0.join("src 2")]);
    }

    #[test]
    fn a_folder_never_goes_inside_itself() {
        let s = Scratch::new("itself");
        let a = s.0.join("a");
        fs::create_dir_all(a.join("b/c")).unwrap();
        let (made, err) = copy_into(std::slice::from_ref(&a), &a.join("b/c"), &mut Quiet);
        assert!(made.is_empty());
        assert_eq!(err, Some(Error::IntoItself));
        let (moved, err) = move_into(std::slice::from_ref(&a), &a, &mut Quiet);
        assert!(moved.is_empty());
        assert_eq!(err, Some(Error::IntoItself));
        // Through a link to a folder inside it, too.
        std::os::unix::fs::symlink(a.join("b"), s.0.join("to-b")).unwrap();
        let (_, err) = copy_into(std::slice::from_ref(&a), &s.0.join("to-b"), &mut Quiet);
        assert_eq!(err, Some(Error::IntoItself));
        assert_eq!(fs::read_dir(a.join("b/c")).unwrap().count(), 0);
    }

    struct CancelAfter(u64, u64);

    impl Progress for CancelAfter {
        fn advance(&mut self, bytes: u64) {
            self.0 += bytes;
        }
        fn cancelled(&self) -> bool {
            self.0 >= self.1
        }
    }

    #[test]
    fn a_cancelled_copy_removes_only_what_it_made() {
        let s = Scratch::new("cancel");
        let src = s.0.join("big");
        fs::create_dir(&src).unwrap();
        for i in 0..4 {
            fs::write(src.join(format!("f{i}")), vec![7u8; CHUNK + 10]).unwrap();
        }
        let dest = s.0.join("dest");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("mine"), b"mine").unwrap();
        let mut progress = CancelAfter(0, 2 * CHUNK as u64);
        let (made, err) = copy_into(std::slice::from_ref(&src), &dest, &mut progress);
        assert_eq!(err, Some(Error::Cancelled));
        assert!(made.is_empty());
        let left: Vec<_> = fs::read_dir(&dest)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            left,
            ["mine"],
            "the partial copy is gone, the rest untouched"
        );
        assert_eq!(
            fs::read_dir(&src).unwrap().count(),
            4,
            "the source untouched"
        );
    }

    #[test]
    fn a_read_only_destination_fails_cleanly() {
        if me() == 0 {
            eprintln!("skipped: root ignores permissions");
            return;
        }
        let s = Scratch::new("readonly");
        fs::write(s.0.join("a"), b"a").unwrap();
        let ro = s.0.join("ro");
        fs::create_dir(&ro).unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o500)).unwrap();
        let (made, err) = copy_into(&[s.0.join("a")], &ro, &mut Quiet);
        assert!(made.is_empty());
        assert_eq!(err, Some(Error::Denied));
        let (moved, err) = move_into(&[s.0.join("a")], &ro, &mut Quiet);
        assert!(moved.is_empty());
        assert_eq!(err, Some(Error::Denied));
        assert!(s.0.join("a").exists(), "the source stays");
    }

    #[test]
    fn moves_and_their_undo() {
        let s = Scratch::new("move");
        let (a, b) = (s.0.join("a"), s.0.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("x.txt"), b"x").unwrap();
        fs::write(b.join("x.txt"), b"other").unwrap();
        let (moved, err) = move_into(&[a.join("x.txt")], &b, &mut Quiet);
        assert_eq!(err, None);
        assert_eq!(moved[0].to, b.join("x 2.txt"));
        assert_eq!(
            fs::read(b.join("x.txt")).unwrap(),
            b"other",
            "never overwritten"
        );
        assert_eq!(undo(&Done::Moved(moved), &s.roots(), 0), Ok(None));
        assert_eq!(fs::read(a.join("x.txt")).unwrap(), b"x");
        assert!(!b.join("x 2.txt").exists());
        // Moving into the folder it is in does nothing.
        let (moved, err) = move_into(&[a.join("x.txt")], &a, &mut Quiet);
        assert!(moved.is_empty() && err.is_none());
    }

    #[test]
    fn the_trash_follows_the_spec_and_undo_restores() {
        let s = Scratch::new("trash");
        let roots = s.roots();
        let docs = s.0.join("home/Docs");
        fs::create_dir_all(&docs).unwrap();
        let odd = OsString::from_vec(b"odd %\xff name.txt".to_vec());
        fs::write(docs.join(&odd), b"1").unwrap();
        fs::write(docs.join("plain.txt"), b"2").unwrap();
        let t1 = trash(&docs.join(&odd), &roots, 1_765_000_000).unwrap();
        // Another item with the same name later: the Trash keeps both.
        let t0 = trash(&docs.join("plain.txt"), &roots, 1_765_000_000).unwrap();
        fs::write(docs.join("plain.txt"), b"3").unwrap();
        let t2 = trash(&docs.join("plain.txt"), &roots, 1_765_000_000).unwrap();
        assert_eq!(t0.name, "plain.txt");
        assert_eq!(t2.name, "plain 2.txt");
        for t in [&t0, &t1, &t2] {
            assert!(t.file().exists(), "in files/");
            let mode = fs::metadata(t.info()).unwrap().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let mode = fs::metadata(&roots.home_trash).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o700);
        let text = fs::read_to_string(t1.info()).unwrap();
        assert!(text.starts_with("[Trash Info]\nPath=/"), "{text:?}");
        assert!(text.contains("odd%20%25%FF%20name.txt"), "{text:?}");
        assert!(
            text.contains("\nDeletionDate=2025-12-"),
            "local time, {text:?}"
        );
        let info = read_info(&roots.home_trash, &t1.name).unwrap();
        assert_eq!(info.original, docs.join(&odd));
        // Undo: back to the exact place.
        assert_eq!(undo(&Done::Trashed(vec![t1.clone()]), &roots, 0), Ok(None));
        assert_eq!(fs::read(docs.join(&odd)).unwrap(), b"1");
        assert!(!t1.info().exists());
        // Restore of the first plain.txt while a newer one is there: a free name.
        let at = restore(&t0.trash, &t0.name).unwrap();
        assert_eq!(at, docs.join("plain.txt"));
        let at2 = restore(&t2.trash, &t2.name).unwrap();
        assert_eq!(at2, docs.join("plain 2.txt"));
        assert_eq!(fs::read(&at2).unwrap(), b"3");
        // A restore whose folder has gone makes it again.
        let t3 = trash(&at2, &roots, 0).unwrap();
        fs::remove_dir_all(&docs).unwrap();
        assert_eq!(
            restore(&t3.trash, &t3.name).unwrap(),
            docs.join("plain 2.txt")
        );
    }

    #[test]
    fn the_trash_moves_links_not_their_targets() {
        let s = Scratch::new("trashlink");
        let roots = s.roots();
        let target = s.0.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep"), b"k").unwrap();
        std::os::unix::fs::symlink(&target, s.0.join("link")).unwrap();
        let t = trash(&s.0.join("link"), &roots, 0).unwrap();
        assert!(
            fs::symlink_metadata(t.file())
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(target.join("keep").exists());
        delete_from_trash(&t.trash, &t.name).unwrap();
        assert!(
            target.join("keep").exists(),
            "deleting the link kept its target"
        );
        // Emptying a Trash holding a link to a folder keeps that folder's contents.
        std::os::unix::fs::symlink(&target, s.0.join("link2")).unwrap();
        fs::create_dir(s.0.join("dir")).unwrap();
        std::os::unix::fs::symlink(&target, s.0.join("dir/inner")).unwrap();
        trash(&s.0.join("link2"), &roots, 0).unwrap();
        trash(&s.0.join("dir"), &roots, 0).unwrap();
        assert_eq!(empty_trash(&roots.home_trash), 0);
        assert_eq!(
            fs::read_dir(roots.home_trash.join("files"))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(
            fs::read_dir(roots.home_trash.join("info")).unwrap().count(),
            0
        );
        assert!(target.join("keep").exists());
    }

    #[test]
    fn volume_trash_folders_follow_the_spec() {
        let s = Scratch::new("volume");
        let uid = me();
        // No .Trash: .Trash-$uid, made 0700.
        let t = volume_trash(&s.0, uid).unwrap();
        assert_eq!(t, s.0.join(format!(".Trash-{uid}")));
        assert_eq!(fs::metadata(&t).unwrap().mode() & 0o777, 0o700);
        fs::remove_dir(&t).unwrap();
        // A .Trash without the sticky bit is not used.
        fs::create_dir(s.0.join(".Trash")).unwrap();
        assert_eq!(volume_trash(&s.0, uid).unwrap(), t);
        fs::remove_dir(&t).unwrap();
        // With the sticky bit: .Trash/$uid.
        fs::set_permissions(s.0.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(
            volume_trash(&s.0, uid).unwrap(),
            s.0.join(format!(".Trash/{uid}"))
        );
        // A .Trash that is a link is never used.
        let s2 = Scratch::new("volume2");
        fs::create_dir(s2.0.join("elsewhere")).unwrap();
        fs::set_permissions(s2.0.join("elsewhere"), fs::Permissions::from_mode(0o1777)).unwrap();
        std::os::unix::fs::symlink(s2.0.join("elsewhere"), s2.0.join(".Trash")).unwrap();
        assert_eq!(
            volume_trash(&s2.0, uid).unwrap(),
            s2.0.join(format!(".Trash-{uid}"))
        );
        // A .Trash-$uid that is a link is refused.
        let s3 = Scratch::new("volume3");
        fs::create_dir(s3.0.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(s3.0.join("elsewhere"), s3.0.join(format!(".Trash-{uid}")))
            .unwrap();
        assert_eq!(volume_trash(&s3.0, uid), Err(Error::NoTrash));
        // A relative Path in a volume Trash resolves against its top folder.
        let trash = s.0.join(format!(".Trash/{uid}"));
        fs::create_dir_all(trash.join("info")).unwrap();
        fs::write(
            trash.join("info/x.trashinfo"),
            "[Trash Info]\nPath=Music/a%20b.ogg\nDeletionDate=2026-01-01T00:00:00\n",
        )
        .unwrap();
        assert_eq!(
            read_info(&trash, os("x")).unwrap().original,
            s.0.join("Music/a b.ogg")
        );
    }

    #[test]
    fn bad_trash_info_is_refused() {
        let s = Scratch::new("badinfo");
        let trash = s.0.join("Trash");
        fs::create_dir_all(trash.join("info")).unwrap();
        fs::create_dir_all(trash.join("files")).unwrap();
        for (name, text) in [
            ("none", "Path=/a\n"),
            ("dotdot", "[Trash Info]\nPath=/a/../../etc/x\n"),
            ("broken", "[Trash Info]\nPath=/a%zz\n"),
            ("empty", "[Trash Info]\nPath=\n"),
            ("missing", "[Trash Info]\nDeletionDate=x\n"),
        ] {
            fs::write(trash.join(format!("info/{name}.trashinfo")), text).unwrap();
            assert_eq!(read_info(&trash, os(name)), Err(Error::BadInfo), "{name}");
        }
        fs::write(
            trash.join("info/huge.trashinfo"),
            vec![b'x'; INFO_MAX as usize + 1],
        )
        .unwrap();
        assert_eq!(read_info(&trash, os("huge")), Err(Error::BadInfo));
        assert_eq!(read_info(&trash, os("absent")), Err(Error::BadInfo));
        assert_eq!(decode("a%2Fb"), Some(b"a/b".to_vec()));
        assert_eq!(decode("%4"), None);
    }

    #[test]
    fn undoing_a_copy_trashes_it_and_never_deletes() {
        let s = Scratch::new("undocopy");
        let roots = s.roots();
        fs::write(s.0.join("a.txt"), b"a").unwrap();
        let (made, _) = copy_into(&[s.0.join("a.txt")], &s.0, &mut Quiet);
        assert_eq!(made, [s.0.join("a 2.txt")]);
        let again = undo(&Done::Copied(made), &roots, 0).unwrap();
        let Some(Done::Trashed(t)) = again else {
            panic!("a copy's undo is a trash");
        };
        assert!(!s.0.join("a 2.txt").exists());
        assert!(t[0].file().exists(), "in the Trash, not deleted");
        assert!(s.0.join("a.txt").exists());
    }

    #[test]
    fn renames_undo() {
        let s = Scratch::new("undorename");
        fs::write(s.0.join("a"), b"a").unwrap();
        let to = rename(&s.0.join("a"), os("b")).unwrap();
        let done = Done::Renamed(Moved {
            from: s.0.join("a"),
            to,
        });
        assert_eq!(undo(&done, &s.roots(), 0), Ok(None));
        assert!(s.0.join("a").exists());
    }

    #[test]
    fn errors_carry_no_names() {
        for e in [
            Error::InvalidName,
            Error::Exists,
            Error::NotFound,
            Error::Denied,
            Error::NoSpace,
            Error::IntoItself,
            Error::NoTrash,
            Error::Cancelled,
            Error::BadInfo,
            Error::Other,
        ] {
            assert!(!e.text().contains('/'));
            assert!(!format!("{e:?}").contains('/'));
        }
    }
}
