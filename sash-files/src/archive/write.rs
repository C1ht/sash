// SPDX-License-Identifier: Apache-2.0

//! Making archives: .zip (deflate, AES-256 when locked), .tar.xz and .7z (LZMA2,
//! AES-256 with the names locked too). Links go in as links; devices, pipes and sockets
//! are left out. Of the user only the files are in it: no user or group names.

use std::{
    cell::Cell,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    num::NonZeroU64,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use sevenz_rust2 as seven;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::tree::{MAX_DEPTH, MAX_ENTRIES, Room};
use crate::{
    ops::{Error, numbered},
    pack::{Pack, Secret},
};

/// How hard xz and 7z press (0 to 9): 4 is a third faster than 6 for 7% more bytes
/// (docs/plan.md has the measurements).
const LEVEL: u32 = 4;
/// Threads that press at once, and how much each takes.
const THREADS: usize = 4;
const BLOCK: u64 = 8 << 20;
/// Small files are pressed together in 7z, up to this much or this many.
const TOGETHER: u64 = 64 << 20;
const TOGETHER_FILES: usize = 4096;

/// Something that goes in.
struct Item {
    path: PathBuf,
    /// Its name in the archive.
    name: Vec<u8>,
    kind: Kind,
    size: u64,
    mode: u32,
    modified: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    Link,
}

/// What goes in, folders before what is in them, by name.
fn items(sources: &[PathBuf], not: &dyn Fn(&fs::Metadata) -> bool) -> Result<Vec<Item>, Error> {
    let mut out = Vec::new();
    let mut taken = std::collections::HashSet::new();
    let mut waiting: Vec<(PathBuf, Vec<u8>, usize)> = Vec::new();
    for path in sources {
        let name = path.file_name().ok_or(Error::InvalidName)?;
        // Two of one name (out of a search) both go in.
        let name = (1..)
            .map(|n| numbered(name, n, false))
            .find(|n| taken.insert(n.clone()))
            .ok_or(Error::Exists)?;
        waiting.push((path.clone(), name.as_bytes().to_vec(), 1));
    }
    waiting.reverse();
    while let Some((path, name, depth)) = waiting.pop() {
        let meta = fs::symlink_metadata(&path)?;
        let is = meta.file_type();
        let kind = if is.is_dir() {
            Kind::Folder
        } else if is.is_file() {
            Kind::File
        } else if is.is_symlink() {
            Kind::Link
        } else {
            continue;
        };
        if not(&meta) {
            continue;
        }
        if out.len() == MAX_ENTRIES || depth > MAX_DEPTH {
            return Err(Error::TooMuch);
        }
        if kind == Kind::Folder {
            let mut inside = fs::read_dir(&path)?.collect::<io::Result<Vec<_>>>()?;
            // The last is taken first.
            inside.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
            for entry in inside {
                let name = [&name[..], b"/", entry.file_name().as_bytes()].concat();
                waiting.push((entry.path(), name, depth + 1));
            }
        }
        out.push(Item {
            path,
            name,
            kind,
            size: if kind == Kind::File { meta.len() } else { 0 },
            mode: meta.mode() & 0o777,
            modified: meta.mtime(),
        });
    }
    Ok(out)
}

/// Why the crates' writers and readers stopped, told by ours.
type Why = Cell<Option<Error>>;

/// The archive on the disk: looks at the room there is.
struct Out<'a> {
    file: BufWriter<File>,
    dir: OwnedFd,
    room: Room,
    why: &'a Why,
}

impl Out<'_> {
    fn note<T>(&self, r: io::Result<T>) -> io::Result<T> {
        r.map_err(|e| {
            let kind = e.kind();
            self.why.set(Some(e.into()));
            kind.into()
        })
    }
}

impl Write for Out<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let r = self.file.write(buf);
        let n = self.note(r)?;
        if let Err(e) = self.room.written(self.dir.as_fd(), n as u64) {
            self.why.set(Some(e));
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        let r = self.file.flush();
        self.note(r)
    }
}

impl Seek for Out<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let r = self.file.seek(to);
        self.note(r)
    }
}

/// How the work goes on: the bytes read so far, and whether to stop.
pub struct Going<'a> {
    pub cancel: &'a Arc<AtomicBool>,
    pub read: Cell<u64>,
    pub tell: &'a dyn Fn(u64),
}

/// One file on its way in: opened when it is its turn, exactly as long as it was when
/// it was listed (a file that got shorter stops the work, one that grew is cut).
struct Input<'a> {
    path: &'a Path,
    file: Option<File>,
    left: u64,
    why: &'a Why,
    going: &'a Going<'a>,
}

impl<'a> Input<'a> {
    fn new(item: &'a Item, why: &'a Why, going: &'a Going<'a>) -> Self {
        Self {
            path: &item.path,
            file: None,
            left: item.size,
            why,
            going,
        }
    }

    fn some(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        if self.going.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if self.left == 0 {
            // Closed at its end: there may be many of them.
            self.file = None;
            return Ok(0);
        }
        if self.file.is_none() {
            let flags = nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(flags)
                .open(self.path)?;
            if !file.metadata()?.is_file() {
                return Err(Error::Other);
            }
            self.file = Some(file);
        }
        let file = self.file.as_mut().expect("just opened");
        let most = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = loop {
            match file.read(&mut buf[..most]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                r => break r?,
            }
        };
        if n == 0 && most > 0 {
            return Err(Error::Changed);
        }
        self.left -= n as u64;
        self.going.read.set(self.going.read.get() + n as u64);
        (self.going.tell)(self.going.read.get());
        Ok(n)
    }
}

impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.some(buf).map_err(|e| {
            self.why.set(Some(e));
            io::Error::from(io::ErrorKind::Other)
        })
    }
}

/// Writes `sources` as an archive into `file`, a new one in `dir`. `not` says what is
/// never put in (the archive's own folder).
#[allow(clippy::too_many_arguments)]
pub fn pack(
    sources: &[PathBuf],
    kind: Pack,
    password: Option<&Secret>,
    file: File,
    dir: OwnedFd,
    not: &dyn Fn(&fs::Metadata) -> bool,
    going: &Going<'_>,
) -> Result<(), Error> {
    let items = items(sources, not)?;
    let why = Why::default();
    let out = Out {
        file: BufWriter::with_capacity(256 << 10, file),
        room: Room::new(dir.as_fd()),
        dir,
        why: &why,
    };
    let done = match kind {
        Pack::Zip => write_zip(&items, password, out, &why, going),
        Pack::TarXz => write_tar(&items, out, &why, going),
        Pack::SevenZip => write_seven(&items, password, out, &why, going),
    };
    // Ours is the reason; the crates' own words are never shown.
    done.map_err(|e| why.take().unwrap_or(e))
}

fn threads() -> u32 {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, THREADS) as u32
}

/// The user's date and time, for the zip format's own field.
fn local(at: i64) -> Option<zip::DateTime> {
    // SAFETY: a zeroed tm is a valid value; localtime_r fills it.
    let mut tm: nix::libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both are valid for the call.
    if unsafe { nix::libc::localtime_r(&at, &mut tm) }.is_null() {
        return None;
    }
    zip::DateTime::from_date_and_time(
        u16::try_from(tm.tm_year + 1900).ok()?,
        tm.tm_mon as u8 + 1,
        tm.tm_mday as u8,
        tm.tm_hour as u8,
        tm.tm_min as u8,
        tm.tm_sec as u8,
    )
    .ok()
}

/// A name for the formats that only take text.
fn text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

fn target(item: &Item) -> Result<Vec<u8>, Error> {
    let target = fs::read_link(&item.path)?;
    Ok(target.as_os_str().as_bytes().to_vec())
}

fn write_zip(
    items: &[Item],
    password: Option<&Secret>,
    out: Out<'_>,
    why: &Why,
    going: &Going<'_>,
) -> Result<(), Error> {
    let bad = |_: zip::result::ZipError| Error::Other;
    let mut zip = ZipWriter::new(out);
    for item in items {
        let mut o = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(item.mode)
            // Room for the sizes of a large one (pressed data can be a little longer).
            .large_file(item.size >= 0xf000_0000);
        if let Some(at) = local(item.modified) {
            o = o.last_modified_time(at);
        }
        if let Some(p) = password {
            o = o.with_aes_encryption(zip::AesMode::Aes256, p.text());
        }
        let name = text(&item.name);
        match item.kind {
            Kind::Folder => {
                let o = SimpleFileOptions::default().unix_permissions(item.mode);
                let o = match local(item.modified) {
                    Some(at) => o.last_modified_time(at),
                    None => o,
                };
                zip.add_directory(name, o).map_err(bad)?;
            }
            Kind::Link => {
                zip.add_symlink(name, text(&target(item)?), o)
                    .map_err(bad)?;
            }
            Kind::File => {
                zip.start_file(name, o).map_err(bad)?;
                let mut from = Input::new(item, why, going);
                io::copy(&mut from, &mut zip)?;
            }
        }
    }
    let mut out = zip.finish().map_err(bad)?;
    out.flush()?;
    Ok(())
}

fn write_tar(items: &[Item], out: Out<'_>, why: &Why, going: &Going<'_>) -> Result<(), Error> {
    let mut o = lzma_rust2::XzOptions::with_preset(LEVEL);
    o.set_block_size(NonZeroU64::new(BLOCK));
    let mut press = lzma_rust2::XzWriterMt::new(out, o, threads())?;
    press.set_cancellation(going.cancel.clone())?;
    let mut tar = tar::Builder::new(press);
    for item in items {
        let mut h = tar::Header::new_gnu();
        h.set_mode(item.mode);
        h.set_mtime(u64::try_from(item.modified).unwrap_or(0));
        h.set_uid(0);
        h.set_gid(0);
        h.set_size(item.size);
        let name = Path::new(OsStr::from_bytes(&item.name));
        match item.kind {
            Kind::Folder => {
                h.set_entry_type(tar::EntryType::Directory);
                let name = [&item.name[..], b"/"].concat();
                tar.append_data(&mut h, OsStr::from_bytes(&name), io::empty())?;
            }
            Kind::Link => {
                h.set_entry_type(tar::EntryType::Symlink);
                let target = target(item)?;
                tar.append_link(&mut h, name, OsStr::from_bytes(&target))?;
            }
            Kind::File => {
                h.set_entry_type(tar::EntryType::Regular);
                tar.append_data(&mut h, name, Input::new(item, why, going))?;
            }
        }
    }
    let mut out = tar.into_inner()?.finish()?;
    out.flush()?;
    Ok(())
}

fn write_seven(
    items: &[Item],
    password: Option<&Secret>,
    out: Out<'_>,
    why: &Why,
    going: &Going<'_>,
) -> Result<(), Error> {
    use seven::encoder_options::{AesEncoderOptions, Lzma2Options};
    let bad = |_: seven::Error| Error::Other;
    let mut press = Lzma2Options::from_level_mt(LEVEL, threads(), BLOCK);
    press.set_cancellation(going.cancel.clone());
    let mut methods = Vec::new();
    if let Some(p) = password {
        methods.push(AesEncoderOptions::new(p.text().into()).into());
    }
    methods.push(press.into());
    let mut seven = seven::ArchiveWriter::new(out).map_err(bad)?;
    seven.set_content_methods(methods);

    let mut rest = items;
    while let Some(first) = rest.first() {
        if first.kind == Kind::File && first.size > 0 {
            let (mut n, mut bytes) = (0, 0);
            while let Some(i) = rest.get(n)
                && i.kind == Kind::File
                && i.size > 0
                && (n == 0 || (bytes + i.size <= TOGETHER && n < TOGETHER_FILES))
            {
                bytes += i.size;
                n += 1;
            }
            let (these, after) = rest.split_at(n);
            let entries = these.iter().map(entry).collect();
            let from = these
                .iter()
                .map(|i| Input::new(i, why, going).into())
                .collect();
            seven
                .push_archive_entries::<Input<'_>>(entries, from)
                .map_err(bad)?;
            rest = after;
            continue;
        }
        let from = match first.kind {
            Kind::Link => Some(io::Cursor::new(target(first)?)),
            _ => None,
        };
        seven.push_archive_entry(entry(first), from).map_err(bad)?;
        rest = &rest[1..];
    }
    let mut out = seven.finish()?;
    out.flush()?;
    Ok(())
}

fn entry(item: &Item) -> seven::ArchiveEntry {
    let name = text(&item.name);
    let mut e = match item.kind {
        Kind::Folder => seven::ArchiveEntry::new_directory(&name),
        _ => seven::ArchiveEntry::new_file(&name),
    };
    let (kind, dos) = match item.kind {
        Kind::File => (0o100000, 0x20),
        Kind::Folder => (0o040000, 0x10),
        Kind::Link => (0o120000, 0x20),
    };
    e.has_windows_attributes = true;
    // As 7-Zip writes a unix mode.
    e.windows_attributes = dos | 0x8000 | ((kind | item.mode) << 16);
    if let Some(at) = item
        .modified
        .checked_add(11_644_473_600)
        .and_then(|s| u64::try_from(s).ok())
        .and_then(|s| s.checked_mul(10_000_000))
    {
        e.has_last_modified_date = true;
        e.last_modified_date = seven::NtTime::new(at);
    }
    e
}
