// SPDX-License-Identifier: Apache-2.0

//! Reading and writing files (CLAUDE.md "Text Editor"): UTF-8 text up to 16 MiB, only
//! regular files (a FIFO or a device is never read), and saving atomically: a new file
//! beside the target, written, synced, given the target's mode and renamed over it, so
//! a crash leaves the old file or the new one, never half of one. A symbolic link is
//! written through (its target is replaced). Paths and contents are never logged.
//!
//! Known limits: a file with several hard links is replaced by a new file under this
//! name (the other names keep the old text); the new file belongs to the user saving
//! it (another owner's file keeps its mode, not its owner).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// The largest file opened (CLAUDE.md "Text Editor": a size cap).
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Why a file was not opened (the message says why; no path in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Missing,
    NotAFile,
    TooLarge,
    NotText,
    Unreadable,
}

impl LoadError {
    /// The message after the file's name ("notes.md is not text").
    pub fn reason(self) -> &'static str {
        match self {
            LoadError::Missing => "does not exist",
            LoadError::NotAFile => "is not a file",
            LoadError::TooLarge => "is larger than 16 MB",
            LoadError::NotText => "is not text",
            LoadError::Unreadable => "could not be read",
        }
    }
}

/// What the file was when it was read or written (to see that it changed since).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    ino: u64,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
            ino: meta.ino(),
        }
    }
}

/// The file's stamp now, None if it is gone.
pub fn stamp(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().map(|m| Stamp::of(&m))
}

/// A file's text.
pub struct Loaded {
    pub text: String,
    pub stamp: Stamp,
}

/// Reads `path`: a regular file (links followed) of valid UTF-8 without NUL bytes, at
/// most [`MAX_BYTES`].
pub fn load(path: &Path) -> Result<Loaded, LoadError> {
    load_capped(path, MAX_BYTES)
}

fn load_capped(path: &Path, cap: u64) -> Result<Loaded, LoadError> {
    let meta = fs::metadata(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => LoadError::Missing,
        _ => LoadError::Unreadable,
    })?;
    if !meta.is_file() {
        return Err(LoadError::NotAFile);
    }
    // Non-blocking: if a FIFO took the file's place since, opening does not wait.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
        .open(path)
        .map_err(|_| LoadError::Unreadable)?;
    let meta = file.metadata().map_err(|_| LoadError::Unreadable)?;
    if !meta.is_file() {
        return Err(LoadError::NotAFile);
    }
    if meta.len() > cap {
        return Err(LoadError::TooLarge);
    }
    let mut bytes = Vec::new();
    // Never more than the cap, whatever the size said.
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| LoadError::Unreadable)?;
    if bytes.len() as u64 > cap {
        return Err(LoadError::TooLarge);
    }
    if bytes.contains(&0) {
        return Err(LoadError::NotText);
    }
    let text = String::from_utf8(bytes).map_err(|_| LoadError::NotText)?;
    Ok(Loaded {
        text,
        stamp: Stamp::of(&meta),
    })
}

/// Why a save failed (no path in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The folder does not exist.
    NoFolder,
    /// Not allowed to write there.
    Denied,
    /// The disk is full.
    Full,
    Other,
}

impl SaveError {
    fn of(e: &io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => SaveError::NoFolder,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                SaveError::Denied
            }
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => SaveError::Full,
            _ => SaveError::Other,
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            SaveError::NoFolder => "its folder does not exist",
            SaveError::Denied => "you are not allowed to write there",
            SaveError::Full => "the disk is full",
            SaveError::Other => "the file could not be written",
        }
    }
}

/// Writes `text` to `path` atomically, keeping an existing file's mode (new files get
/// 0644); a link is written through to its target. Returns the new stamp.
pub fn save(path: &Path, text: &str) -> Result<Stamp, SaveError> {
    let target = resolve(path);
    let mode = fs::metadata(&target)
        .ok()
        .filter(fs::Metadata::is_file)
        .map(|m| m.permissions().mode() & 0o7777);
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (temp, mut file) = temp_file(&dir, &name).map_err(|e| SaveError::of(&e))?;
    let written = (|| {
        file.write_all(text.as_bytes())?;
        file.set_permissions(fs::Permissions::from_mode(mode.unwrap_or(0o644)))?;
        file.sync_all()?;
        fs::rename(&temp, &target)?;
        // The rename itself on disk.
        if let Ok(d) = File::open(&dir) {
            let _ = d.sync_all();
        }
        Ok::<_, io::Error>(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&temp);
        return Err(SaveError::of(&e));
    }
    stamp(&target).ok_or(SaveError::Other)
}

/// The file a path names once links are followed (the path itself when it does not
/// exist yet, or its link points nowhere).
fn resolve(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A new file beside the target, created exclusively, readable by the user only until
/// it gets the target's mode.
fn temp_file(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let seed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos())
        ^ std::process::id();
    for i in 0..64u32 {
        let candidate = dir.join(format!(
            ".{}.{:08x}.sash-save",
            name.chars().take(64).collect::<String>(),
            seed.wrapping_add(i.wrapping_mul(0x9e37_79b9))
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name"))
}

/// The folder Save As starts in: the file's own, else ~/Documents if it exists, else
/// home.
pub fn save_folder(current: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = current.and_then(Path::parent) {
        return Some(dir.to_path_buf());
    }
    let home = home?;
    let docs = home.join("Documents");
    Some(if docs.is_dir() {
        docs
    } else {
        home.to_path_buf()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "sash-editor-file-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_utf8_text_under_the_cap_is_opened() {
        let d = dir();
        let ok = d.join("ok.md");
        fs::write(&ok, "# Title\næøå\n").unwrap();
        assert_eq!(
            load(&ok).ok().map(|l| l.text),
            Some("# Title\næøå\n".into())
        );
        let nul = d.join("nul");
        fs::write(&nul, b"abc\0def").unwrap();
        assert_eq!(load(&nul).err(), Some(LoadError::NotText));
        let latin1 = d.join("latin1");
        fs::write(&latin1, b"caf\xe9").unwrap();
        assert_eq!(load(&latin1).err(), Some(LoadError::NotText));
        assert_eq!(load(&d).err(), Some(LoadError::NotAFile));
        assert_eq!(load(&d.join("none")).err(), Some(LoadError::Missing));
        let big = d.join("big");
        fs::write(&big, vec![b'a'; 101]).unwrap();
        assert_eq!(load_capped(&big, 100).err(), Some(LoadError::TooLarge));
        assert!(load_capped(&big, 101).is_ok());
        // A FIFO is never read (it would block).
        let fifo = d.join("fifo");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        assert_eq!(load(&fifo).err(), Some(LoadError::NotAFile));
        // /proc files say 0 bytes: still capped by what is read.
        if Path::new("/proc/self/status").exists() {
            assert!(load_capped(Path::new("/proc/self/status"), 4).is_err());
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn saving_is_atomic_keeps_the_mode_and_writes_through_links() {
        let d = dir();
        let f = d.join("script.sh");
        fs::write(&f, "old\n").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o750)).unwrap();
        let link = d.join("link.sh");
        std::os::unix::fs::symlink(&f, &link).unwrap();
        save(&link, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new\n");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o7777,
            0o750
        );
        // A new file: 0644; nothing else is left in the folder.
        let fresh = d.join("fresh.txt");
        save(&fresh, "x").unwrap();
        assert_eq!(
            fs::metadata(&fresh).unwrap().permissions().mode() & 0o7777,
            0o644
        );
        let mut names: Vec<_> = fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["fresh.txt", "link.sh", "script.sh"]);
        // A folder that does not exist.
        assert_eq!(
            save(&d.join("no/such/file"), "x").err(),
            Some(SaveError::NoFolder)
        );
        // The stamp sees a change made by someone else.
        let before = stamp(&f).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&f, "someone else\n").unwrap();
        assert_ne!(stamp(&f).unwrap(), before);
        fs::remove_dir_all(&d).unwrap();
    }
}
