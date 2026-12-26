// SPDX-License-Identifier: Apache-2.0

//! Where an archive's files are written: one folder, and nothing outside it whatever
//! the archive says. What is in an archive is untrusted: names, links, modes, sizes.
//!
//! - A name is cut at its slashes. Empty parts, "." and a leading "/" go; a part ".."
//!   or a NUL byte refuses the whole archive (`Unsafe`). A part over 255 bytes is
//!   shortened. More than `MAX_DEPTH` parts are refused (`TooMuch`).
//! - Every folder is opened from the one above it, by descriptor and never through a
//!   link, so nothing already there and nothing swapped in leads elsewhere.
//! - Files are made with O_EXCL: a name taken (twice in the archive, differing only in
//!   case on a disk that does not tell, equal once cleaned) gets a number.
//! - Links are made last, when no file is written any more, and only those that stay
//!   inside. Their target may go up only first and then down, so a chain of them stays
//!   inside too. The others are left out and counted, as devices and pipes are.
//! - Files keep their mode's rwx bits less the umask; set-user-id, set-group-id and
//!   sticky never. The owner can always read and write what comes out.
//! - The disk is never filled to its end (`Room`).

use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
};

use nix::{
    fcntl::{AtFlags, OFlag, openat},
    sys::{
        stat::{Mode, fchmod, futimens, mkdirat},
        statvfs::fstatvfs,
        time::TimeSpec,
    },
    unistd::{linkat, symlinkat},
};

use crate::ops::{Error, NAME_MAX, numbered};

/// Folders within folders.
pub const MAX_DEPTH: usize = 128;
/// A whole name.
pub const MAX_NAME: usize = 64 * 1024;
/// Files, folders and links.
pub const MAX_ENTRIES: usize = 500_000;
/// A link's target.
pub const MAX_TARGET: usize = 4095;
/// Bytes between two looks at the disk's room, and files.
const ROOM_BYTES: u64 = 64 << 20;
const ROOM_FILES: u32 = 1024;
const BUFFER: usize = 256 << 10;
const FREE_TRIES: u32 = 9999;

/// What went wrong: with the disk, or while reading the archive.
#[derive(Debug)]
pub enum Fail {
    Op(Error),
    Read(io::Error),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Fail::Op(e)
    }
}

fn os(e: nix::errno::Errno) -> Error {
    io::Error::from(e).into()
}

/// The room on the disk that is left alone: 1 GiB, or a twentieth of a small disk, or a
/// quarter of what is free when that is less still.
pub struct Room {
    keep: u64,
    bytes: u64,
    files: u32,
}

/// What is free, and the disk's size, in bytes.
fn free(dir: BorrowedFd<'_>) -> Option<(u64, u64)> {
    let s = fstatvfs(dir).ok()?;
    let unit = s.fragment_size();
    Some((
        s.blocks_available().saturating_mul(unit),
        s.blocks().saturating_mul(unit),
    ))
}

impl Room {
    pub fn new(dir: BorrowedFd<'_>) -> Self {
        let keep = free(dir).map_or(0, |(free, all)| (1 << 30).min(all / 20).min(free / 4));
        Self {
            keep,
            bytes: 0,
            files: 0,
        }
    }

    /// Whether `bytes` more fit.
    pub fn fits(&self, dir: BorrowedFd<'_>, bytes: u64) -> bool {
        free(dir).is_none_or(|(free, _)| free.saturating_sub(self.keep) >= bytes)
    }

    /// `bytes` were written: looks at the disk now and then.
    pub fn written(&mut self, dir: BorrowedFd<'_>, bytes: u64) -> Result<(), Error> {
        self.bytes += bytes;
        if self.bytes < ROOM_BYTES {
            return Ok(());
        }
        self.look(dir)
    }

    fn file(&mut self, dir: BorrowedFd<'_>) -> Result<(), Error> {
        self.files += 1;
        if self.files < ROOM_FILES {
            return Ok(());
        }
        self.look(dir)
    }

    fn look(&mut self, dir: BorrowedFd<'_>) -> Result<(), Error> {
        (self.bytes, self.files) = (0, 0);
        if self.fits(dir, 1) {
            Ok(())
        } else {
            Err(Error::NoSpace)
        }
    }
}

/// The only thing at the top: its name, and whether it is a folder.
pub type One = (Box<[u8]>, bool);

struct Dir {
    above: u32,
    name: Box<[u8]>,
    depth: usize,
}

enum Is {
    Dir(u32),
    /// The name it has on the disk.
    File(Box<[u8]>),
}

struct Link {
    dir: u32,
    name: Box<[u8]>,
    target: Box<[u8]>,
}

/// What one entry of an archive is, besides its bytes.
#[derive(Clone, Copy, Default)]
pub struct About {
    pub mode: Option<u32>,
    /// Seconds since 1970.
    pub modified: Option<i64>,
}

pub struct Tree<'a> {
    root: BorrowedFd<'a>,
    room: Room,
    dirs: Vec<Dir>,
    /// By the folder and the part of the name as the archive has it.
    names: HashMap<(u32, Box<[u8]>), Is>,
    links: Vec<Link>,
    /// The folder used last, still open.
    open: Option<(u32, OwnedFd)>,
    entries: usize,
    left_out: usize,
    buffer: Vec<u8>,
}

/// A name's parts, cleaned (none: the folder itself).
pub fn parts(raw: &[u8]) -> Result<Vec<&[u8]>, Error> {
    if raw.len() > MAX_NAME {
        return Err(Error::TooMuch);
    }
    if raw.contains(&0) {
        return Err(Error::Unsafe);
    }
    let mut out = Vec::new();
    for part in raw.split(|&b| b == b'/') {
        match part {
            b"" | b"." => {}
            b".." => return Err(Error::Unsafe),
            _ if out.len() == MAX_DEPTH => return Err(Error::TooMuch),
            _ => out.push(part),
        }
    }
    Ok(out)
}

/// The `n`th name to try for a part (shortened when it is too long; its ending stays).
fn candidate(part: &[u8], n: u32, folder: bool) -> Box<[u8]> {
    let mut part = part;
    let short;
    if part.len() > NAME_MAX {
        let end = part
            .iter()
            .rposition(|&b| b == b'.')
            .filter(|&at| at > 0 && part.len() - at <= 21)
            .map_or(&part[part.len()..], |at| &part[at..]);
        let mut stem = &part[..NAME_MAX - end.len()];
        // Never half a character (of names that are UTF-8).
        if std::str::from_utf8(part).is_ok() {
            while std::str::from_utf8(stem).is_err() {
                stem = &stem[..stem.len() - 1];
            }
        }
        short = [stem, end].concat();
        part = &short;
    }
    numbered(OsStr::from_bytes(part), n, folder)
        .as_bytes()
        .into()
}

/// Whether a link `depth` folders below the one nothing may leave stays inside: its
/// target goes up at most that far, only at its start, then down.
fn stays(target: &[u8], depth: usize) -> bool {
    if target.is_empty() || target.len() > MAX_TARGET || target[0] == b'/' || target.contains(&0) {
        return false;
    }
    let (mut up, mut down) = (0, false);
    for part in target.split(|&b| b == b'/') {
        match part {
            b"" | b"." => {}
            b".." if down => return false,
            b".." => up += 1,
            _ => down = true,
        }
    }
    up <= depth
}

impl<'a> Tree<'a> {
    pub fn new(root: BorrowedFd<'a>) -> Self {
        Self {
            root,
            room: Room::new(root),
            dirs: vec![Dir {
                above: 0,
                name: Box::default(),
                depth: 0,
            }],
            names: HashMap::new(),
            links: Vec::new(),
            open: None,
            entries: 0,
            left_out: 0,
            buffer: vec![0; BUFFER],
        }
    }

    /// The bytes the archive says it holds: refused at once when they do not fit.
    pub fn expect(&self, bytes: u64) -> Result<(), Error> {
        if self.room.fits(self.root, bytes) {
            Ok(())
        } else {
            Err(Error::NoSpace)
        }
    }

    fn count(&mut self) -> Result<(), Error> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(Error::TooMuch);
        }
        self.room.file(self.root)
    }

    /// Something that is not made (a device, a pipe, a link that leads outside).
    pub fn leave_out(&mut self) -> Result<(), Error> {
        self.left_out += 1;
        self.count()
    }

    /// Opens a folder made before, from the top, never through a link.
    fn dir(&mut self, id: u32) -> Result<BorrowedFd<'_>, Error> {
        if self.open.as_ref().is_none_or(|(o, _)| *o != id) {
            let mut way = Vec::new();
            let mut at = id;
            while at != 0 {
                let d = &self.dirs[at as usize];
                way.push(&d.name);
                at = d.above;
            }
            let mut fd = openat(self.root, ".", folder(), Mode::empty()).map_err(os)?;
            for name in way.iter().rev() {
                fd = openat(&fd, OsStr::from_bytes(name), folder(), Mode::empty()).map_err(os)?;
            }
            self.open = Some((id, fd));
        }
        Ok(self.open.as_ref().expect("just opened").1.as_fd())
    }

    /// Makes something in `dir` with the first free name for `part`.
    fn make<T>(
        &mut self,
        dir: u32,
        part: &[u8],
        folder: bool,
        mut one: impl FnMut(BorrowedFd<'_>, &OsStr) -> nix::Result<T>,
    ) -> Result<(Box<[u8]>, T), Error> {
        let fd = self.dir(dir)?;
        for n in 1..=FREE_TRIES {
            let name = candidate(part, n, folder);
            match one(fd, OsStr::from_bytes(&name)) {
                Ok(made) => return Ok((name, made)),
                Err(nix::errno::Errno::EEXIST) => {}
                Err(e) => return Err(os(e)),
            }
        }
        Err(Error::Exists)
    }

    /// The folder `parts` leads to, made where it is missing.
    fn folder_at(&mut self, parts: &[&[u8]], mode: Option<u32>) -> Result<u32, Error> {
        let mut dir = 0;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let key = (dir, Box::from(*part));
            if let Some(Is::Dir(id)) = self.names.get(&key) {
                dir = *id;
                if let (true, Some(mode)) = (last, mode) {
                    self.only_take_away(dir, mode)?;
                }
                continue;
            }
            // Made for a file in it before its own entry: that one still has its say.
            let mode = match mode {
                Some(m) if last => Mode::from_bits_truncate(m & 0o777) | Mode::S_IRWXU,
                _ => Mode::from_bits_truncate(0o777),
            };
            let (name, ()) = self.make(dir, part, true, |fd, name| mkdirat(fd, name, mode))?;
            // The folders above count too: an archive of deep names is no way around.
            self.count()?;
            let id = u32::try_from(self.dirs.len()).map_err(|_| Error::TooMuch)?;
            let depth = self.dirs[dir as usize].depth + 1;
            self.dirs.push(Dir {
                above: dir,
                name,
                depth,
            });
            self.names.insert(key, Is::Dir(id));
            dir = id;
        }
        Ok(dir)
    }

    /// A folder that is there already gets no more rights than its entry says.
    fn only_take_away(&mut self, dir: u32, mode: u32) -> Result<(), Error> {
        let fd = self.dir(dir)?;
        let now = nix::sys::stat::fstat(fd).map_err(os)?.st_mode & 0o777;
        let then = now & (mode & 0o777 | 0o700);
        if then != now {
            fchmod(fd, Mode::from_bits_truncate(then)).map_err(os)?;
        }
        Ok(())
    }

    pub fn folder(&mut self, name: &[u8], about: About) -> Result<(), Error> {
        let parts = parts(name)?;
        self.count()?;
        self.folder_at(&parts, about.mode).map(|_| ())
    }

    /// Writes a file; `progress` hears of the bytes and says when to stop.
    pub fn file(
        &mut self,
        name: &[u8],
        about: About,
        from: &mut dyn Read,
        progress: &mut dyn FnMut(u64) -> Result<(), Error>,
    ) -> Result<(), Fail> {
        let parts = parts(name)?;
        self.count()?;
        let Some((last, above)) = parts.split_last() else {
            // A file with no name.
            self.left_out += 1;
            return Ok(());
        };
        let dir = self.folder_at(above, None)?;
        let mode = Mode::from_bits_truncate(about.mode.unwrap_or(0o666) & 0o777 | 0o600);
        let (name, fd) = self.make(dir, last, false, |fd, name| {
            openat(fd, name, new_file(), mode)
        })?;
        let mut file = File::from(fd);
        self.names.insert((dir, Box::from(*last)), Is::File(name));
        loop {
            progress(0)?;
            let n = match from.read(&mut self.buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Fail::Read(e)),
            };
            file.write_all(&self.buffer[..n]).map_err(Error::from)?;
            self.room.written(self.root, n as u64)?;
            progress(n as u64)?;
        }
        if let Some(at) = about.modified {
            // A date the disk does not take is no reason to stop.
            let at = TimeSpec::new(at, 0);
            let _ = futimens(&file, &at, &at);
        }
        Ok(())
    }

    /// A link: made by `finish`, or left out.
    pub fn link(&mut self, name: &[u8], target: &[u8]) -> Result<(), Error> {
        let parts = parts(name)?;
        self.count()?;
        match parts.split_last() {
            Some((last, above)) if target.len() <= MAX_TARGET => {
                let dir = self.folder_at(above, None)?;
                self.links.push(Link {
                    dir,
                    name: Box::from(*last),
                    target: target.into(),
                });
            }
            _ => self.left_out += 1,
        }
        Ok(())
    }

    /// A second name for a file that came out before (tar's hard links): only ever one
    /// of this archive's own.
    pub fn same_as(
        &mut self,
        name: &[u8],
        other: &[u8],
        progress: &mut dyn FnMut(u64) -> Result<(), Error>,
    ) -> Result<(), Fail> {
        let Some((dir, real)) = self.find(other) else {
            return Ok(self.leave_out()?);
        };
        let target = parts(name)?;
        let Some((last, above)) = target.split_last() else {
            return Ok(self.leave_out()?);
        };
        let from = self.dir(dir)?.try_clone_to_owned().map_err(Error::from)?;
        let into = self.folder_at(above, None)?;
        let real = OsStr::from_bytes(&real);
        let made = self.make(into, last, false, |fd, name| {
            match linkat(&from, real, fd, name, AtFlags::empty()) {
                Ok(()) => Ok(true),
                Err(nix::errno::Errno::EEXIST) => Err(nix::errno::Errno::EEXIST),
                // A disk without them, or too many of this one: a copy.
                Err(_) => Ok(false),
            }
        })?;
        if made.1 {
            self.count()?;
            self.names
                .insert((into, Box::from(*last)), Is::File(made.0));
            return Ok(());
        }
        let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
        let mut file = File::from(openat(&from, real, flags, Mode::empty()).map_err(os)?);
        let mode = file.metadata().map_err(Error::from)?;
        let about = About {
            mode: Some(std::os::unix::fs::MetadataExt::mode(&mode)),
            modified: None,
        };
        self.file(name, about, &mut file, progress)
    }

    /// The file an entry's name stands for.
    fn find(&self, name: &[u8]) -> Option<(u32, Box<[u8]>)> {
        let parts = parts(name).ok()?;
        let (last, above) = parts.split_last()?;
        let mut dir = 0;
        for part in above {
            match self.names.get(&(dir, Box::from(*part)))? {
                Is::Dir(id) => dir = *id,
                Is::File(_) => return None,
            }
        }
        match self.names.get(&(dir, Box::from(*last)))? {
            Is::File(real) => Some((dir, real.clone())),
            Is::Dir(_) => None,
        }
    }

    /// Makes the links. Returns the one thing at the top (its name on the disk, and
    /// whether it is a folder) when there is only one, and how many were left out.
    pub fn finish(mut self) -> Result<(Option<One>, usize), Error> {
        let mut top: Vec<(Box<[u8]>, bool)> = Vec::new();
        for (key, is) in &self.names {
            if key.0 == 0 && top.len() < 2 {
                top.push(match is {
                    Is::Dir(id) => (self.dirs[*id as usize].name.clone(), true),
                    Is::File(name) => (name.clone(), false),
                });
            }
        }
        let links = std::mem::take(&mut self.links);
        // A file that came twice stands in `names` once: the disk is asked.
        let one = top.len() == 1 && links.iter().all(|l| l.dir != 0) && self.count_top()? == 1;
        // What is alone at the top comes out by itself: nothing may lead out of it.
        let floor = usize::from(one);
        for link in links {
            let depth = self.dirs[link.dir as usize].depth;
            if depth < floor || !stays(&link.target, depth - floor) {
                self.left_out += 1;
                continue;
            }
            let target = OsStr::from_bytes(&link.target);
            let made = self.make(link.dir, &link.name, false, |fd, name| {
                match symlinkat(target, fd, name) {
                    // A disk without links.
                    Err(nix::errno::Errno::EPERM | nix::errno::Errno::EOPNOTSUPP) => Ok(false),
                    other => other.map(|()| true),
                }
            })?;
            self.left_out += usize::from(!made.1);
        }
        Ok((top.pop().filter(|_| one), self.left_out))
    }

    /// How many things are at the top (3 stands for more).
    fn count_top(&self) -> Result<usize, Error> {
        let path = format!(
            "/proc/self/fd/{}",
            std::os::fd::AsRawFd::as_raw_fd(&self.root)
        );
        Ok(std::fs::read_dir(path)?.take(3).count())
    }
}

fn folder() -> OFlag {
    OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC
}

pub fn new_file() -> OFlag {
    OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_or_refused() {
        let ok = |s: &str| {
            parts(s.as_bytes())
                .unwrap()
                .iter()
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect::<Vec<_>>()
                .join("|")
        };
        assert_eq!(ok("a/b.txt"), "a|b.txt");
        assert_eq!(ok("/etc/passwd"), "etc|passwd");
        assert_eq!(ok("./a//./b/"), "a|b");
        assert_eq!(ok("a..b/..."), "a..b|...");
        assert_eq!(ok("./"), "");
        for bad in ["..", "../a", "a/../../b", "a/..", "a\0b", "/../x"] {
            assert_eq!(parts(bad.as_bytes()), Err(Error::Unsafe), "{bad:?}");
        }
        assert!(parts("a/".repeat(MAX_DEPTH).as_bytes()).is_ok());
        assert_eq!(
            parts("a/".repeat(MAX_DEPTH + 1).as_bytes()),
            Err(Error::TooMuch)
        );
        assert_eq!(parts(&vec![b'a'; MAX_NAME + 1]), Err(Error::TooMuch));
    }

    #[test]
    fn a_long_part_is_shortened_and_keeps_its_ending() {
        let long = format!("{}.txt", "æ".repeat(200));
        let short = candidate(long.as_bytes(), 1, false);
        assert!(short.len() <= NAME_MAX && short.ends_with(b".txt"));
        assert!(std::str::from_utf8(&short).is_ok());
        let two = candidate(long.as_bytes(), 2, false);
        assert!(two.len() <= NAME_MAX && two.ends_with(b" 2.txt"));
        assert!(std::str::from_utf8(&two).is_ok());
        assert_eq!(&*candidate(b"a.txt", 1, false), b"a.txt");
        // An ending longer than an ending is part of the name.
        let odd = format!("a.{}", "x".repeat(400));
        assert_eq!(candidate(odd.as_bytes(), 1, false).len(), NAME_MAX);
    }

    #[test]
    fn links_stay_inside() {
        for (target, depth) in [
            ("b", 0),
            ("a/b", 0),
            ("./b", 0),
            ("../b", 1),
            ("../../x/y", 2),
        ] {
            assert!(stays(target.as_bytes(), depth), "{target}");
        }
        for (target, depth) in [
            ("/etc", 5),
            ("..", 0),
            ("../b", 0),
            ("../../b", 1),
            // Through another link this could come out anywhere.
            ("a/../b", 5),
            ("", 0),
            ("a\0", 0),
        ] {
            assert!(!stays(target.as_bytes(), depth), "{target}");
        }
        assert!(!stays(&vec![b'a'; MAX_TARGET + 1], 0));
    }
}
