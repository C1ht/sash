// SPDX-License-Identifier: Apache-2.0

//! The hidden folder an archive's work happens in, beside where the result goes: made
//! with mode 0700, held open and locked while the work runs, removed with everything in
//! it when it goes, whatever the reason. The folder the user chose is held by a
//! descriptor from the start, so a folder swapped for a link meanwhile leads nowhere
//! else.
//!
//! What a crash or a power cut leaves behind is such a folder that nobody holds:
//! `sweep` removes those when Files reads the folder they are in.

use std::{
    fs::{self, File, OpenOptions},
    hash::{BuildHasher, Hasher},
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use nix::{
    fcntl::{Flock, FlockArg, OFlag, openat},
    sys::stat::{Mode, mkdirat},
};

use crate::ops::{Error, Result};

const PREFIX: &str = ".sash-work-";
/// The random part's length.
const RANDOM: usize = 16;
/// A folder younger than this is never swept (its maker may not hold it yet).
const SWEEP_AFTER: Duration = Duration::from_secs(60);

/// Where an open folder is, by its descriptor.
fn at(dir: BorrowedFd<'_>, name: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}/{name}", dir.as_raw_fd()))
}

/// How a folder of ours is opened: never through a link.
fn folder() -> OFlag {
    OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC
}

pub struct Stage {
    dest: File,
    name: String,
    /// Open and, where the file system can, locked.
    dir: Held,
}

enum Held {
    Locked(Flock<File>),
    Plain(File),
}

impl Held {
    fn file(&self) -> &File {
        match self {
            Held::Locked(l) => l,
            Held::Plain(f) => f,
        }
    }
}

impl Stage {
    /// A new one in `dest`.
    pub fn new(dest: &Path) -> Result<Self> {
        let dest = OpenOptions::new()
            .read(true)
            .custom_flags(OFlag::O_DIRECTORY.bits())
            .open(dest)?;
        for _ in 0..32 {
            let name = format!("{PREFIX}{:016x}", random());
            match mkdirat(&dest, name.as_str(), Mode::S_IRWXU) {
                Ok(()) => {}
                Err(nix::errno::Errno::EEXIST) => continue,
                Err(e) => return Err(io::Error::from(e).into()),
            }
            let dir = File::from(
                openat(&dest, name.as_str(), folder(), Mode::empty()).map_err(io::Error::from)?,
            );
            let dir = match Flock::lock(dir, FlockArg::LockExclusiveNonblock) {
                Ok(l) => Held::Locked(l),
                Err((f, _)) => Held::Plain(f),
            };
            return Ok(Self { dest, name, dir });
        }
        Err(Error::Other)
    }

    /// The folder itself.
    pub fn dir(&self) -> BorrowedFd<'_> {
        self.dir.file().as_fd()
    }

    /// Moves `from` (inside) out as `name`, never over anything: `Exists` when taken.
    pub fn out(
        &self,
        from: BorrowedFd<'_>,
        inner: &std::ffi::OsStr,
        name: &std::ffi::OsStr,
    ) -> Result<()> {
        let from = at(from, "").join(inner);
        crate::ops::rename_noreplace(&from, &at(self.dest.as_fd(), "").join(name))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Links in it are removed, never followed (std's remove_dir_all).
        let _ = fs::remove_dir_all(at(self.dest.as_fd(), &self.name));
    }
}

/// Not a secret, only unlikely to be taken (the folder is made only when it is not).
fn random() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

fn ours(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|r| {
        r.len() == RANDOM
            && r.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Removes what work that never ended left in `dir`: folders with our name and mode,
/// the user's own, that nobody holds and that are over a minute old. Returns how many.
pub fn sweep(dir: &Path, uid: u32) -> usize {
    let Ok(read) = fs::read_dir(dir) else {
        return 0;
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| ours(n))
        .collect();
    if names.is_empty() {
        return 0;
    }
    // A folder, or nothing (never a wait for a pipe in its place).
    let Ok(dir) = OpenOptions::new()
        .read(true)
        .custom_flags(OFlag::O_DIRECTORY.bits())
        .open(dir)
    else {
        return 0;
    };
    names.retain(|name| {
        let Ok(left) = openat(&dir, name.as_str(), folder(), Mode::empty()).map(File::from) else {
            return false;
        };
        let Ok(meta) = left.metadata() else {
            return false;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age >= SWEEP_AFTER);
        if meta.uid() != uid || meta.mode() & 0o7777 != 0o700 || !old {
            return false;
        }
        // Held by work that still runs (or the file system cannot say): left alone.
        let Ok(_held) = Flock::lock(left, FlockArg::LockExclusiveNonblock) else {
            return false;
        };
        fs::remove_dir_all(at(dir.as_fd(), name)).is_ok()
    });
    names.len()
}
