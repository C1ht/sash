// SPDX-License-Identifier: Apache-2.0

//! Reading archives: zip, 7z, tar, tar.xz, tar.gz and gz through their crates, into a `Tree`.
//! Everything in an archive is untrusted. The password is known to be right before the
//! first byte is written where the format can say so (the zip files, the 7z files that
//! hide their names); otherwise what was written goes away with the rest.
//!
//! Memory: a decoder may use `MEMORY`; the lists of names have caps of their own
//! (zip_view.rs, `MAX_ENTRIES`, `HEADER`). What an archive says in its errors is never
//! shown or logged: only an `Error` kind leaves this file.

use std::{
    cell::Cell,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    os::unix::ffi::OsStrExt,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

use flate2::bufread::GzDecoder;
use sevenz_rust2 as seven;
use zip::{CompressionMethod, ZipArchive, read::ZipReadOptions, result::ZipError};

use super::{
    tree::{About, Fail, MAX_TARGET, Tree},
    zip_view::View,
};
use crate::{ops::Error, pack::Secret};

/// What a decoder may use, in KiB: the largest dictionary of the usual tools' strongest
/// settings (64 MiB) four times over.
pub const MEMORY: u32 = 256 * 1024;
/// What the dictionaries of a 7z block may take together, in bytes: 7-Zip's filter for
/// programs has one large and two small ones.
const TOGETHER: u64 = (MEMORY as u64 + 64 * 1024) * 1024;
/// What a tar file may say about one entry (long names and the like).
const HEADER: u64 = 1 << 20;
/// What may follow a tar file's end inside its xz or gzip.
const TRAILING: u64 = 64 << 20;

/// The file under a reader: knows how far it was read, whether its end was met, and
/// stops when the work is cancelled.
pub struct Source<'a> {
    file: File,
    cancel: &'a AtomicBool,
    seen: Rc<Seen>,
}

#[derive(Default)]
pub struct Seen {
    /// The furthest place read.
    pub far: Cell<u64>,
    /// Something was asked for past the end.
    pub ended: Cell<bool>,
    /// Something that is no gzip follows the gzip.
    pub junk: Cell<bool>,
}

impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = self.file.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.seen.ended.set(true);
        }
        self.seen.far.set(self.seen.far.get() + n as u64);
        Ok(n)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "cancelled")
}

/// What an I/O error of the archive's reader means.
fn read_error(e: &io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::ConnectionAborted => Error::Cancelled,
        io::ErrorKind::UnexpectedEof => Error::EndsEarly,
        io::ErrorKind::QuotaExceeded | io::ErrorKind::OutOfMemory => Error::TooMuch,
        _ => Error::Damaged,
    }
}

/// An archive that was opened: its list (where it has one) read and its password right
/// as far as can be told.
pub enum Opened<'a> {
    Zip {
        zip: Box<ZipArchive<BufReader<View>>>,
        password: Option<Secret>,
        /// The password was right (of the encryption that can tell).
        proven: bool,
        total: u64,
    },
    Seven {
        seven: Box<seven::ArchiveReader<BufReader<Source<'a>>>>,
        locked: bool,
        total: u64,
        seen: Rc<Seen>,
        len: u64,
    },
    Tar {
        from: Box<dyn Read + 'a>,
        seen: Rc<Seen>,
        len: u64,
    },
    /// One file in a gzip.
    One {
        from: Box<dyn Read + 'a>,
        name: OsString,
        modified: Option<i64>,
        seen: Rc<Seen>,
        len: u64,
    },
}

/// What the archive's own name says: only a gzip needs it, which does not say what is in
/// it. (The name it may carry is not looked at.)
pub struct Named<'a> {
    pub tar_gz: bool,
    /// Less its ending, a name that can be used.
    pub stem: &'a OsStr,
}

/// Opens an archive, by what it is and not by its name.
pub fn open<'a>(
    mut file: File,
    named: Named<'_>,
    password: Option<&Secret>,
    cancel: &'a AtomicBool,
) -> Result<Opened<'a>, Error> {
    let len = file.metadata()?.len();
    let mut head = Vec::new();
    (&mut file).take(512).read_to_end(&mut head)?;
    file.seek(SeekFrom::Start(0))?;
    let seen = Rc::new(Seen::default());
    let source = |file| Source {
        file,
        cancel,
        seen: seen.clone(),
    };
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return open_seven(source(file), password, len, &seen);
    }
    if head.starts_with(b"\xfd7zXZ\0") {
        let from = lzma_rust2::XzReader::new_mem_limit(
            BufReader::with_capacity(1 << 16, source(file)),
            true,
            MEMORY,
        );
        return Ok(Opened::Tar {
            from: Box::new(from),
            seen,
            len,
        });
    }
    if head.starts_with(GZIP) {
        return open_gzip(source(file), &named, len, &seen);
    }
    if new_tar(&head) || (!head.starts_with(b"PK") && old_tar(&head)) {
        return Ok(Opened::Tar {
            from: Box::new(BufReader::with_capacity(1 << 16, source(file))),
            seen,
            len,
        });
    }
    if len == 0 {
        return Err(Error::EndsEarly);
    }
    open_zip(file, password)
}

fn new_tar(head: &[u8]) -> bool {
    head.get(257..262) == Some(b"ustar")
}

/// Whether this is a tar header from before "ustar" (or the end of an empty tar file):
/// its sum is right.
fn old_tar(head: &[u8]) -> bool {
    if head.len() < 512 {
        return false;
    }
    if head.iter().all(|&b| b == 0) {
        return true;
    }
    let mut header = tar::Header::new_old();
    header.as_mut_bytes().copy_from_slice(head);
    let sum: u32 = head
        .iter()
        .enumerate()
        .map(|(i, &b)| u32::from(if (148..156).contains(&i) { b' ' } else { b }))
        .sum();
    header.cksum().is_ok_and(|c| c == sum)
}

// ---- gzip --------------------------------------------------------------------------

const GZIP: &[u8] = b"\x1f\x8b";

/// What comes out of a gzip file: of its parts one after the other (a gzip may be several
/// put together), each with its sum looked at. Zeros behind it are padding. Anything else
/// there ends it, and `Seen::junk` says so.
struct Gunzip<'a> {
    /// None: at the end.
    part: Option<GzDecoder<BufReader<Source<'a>>>>,
    seen: Rc<Seen>,
}

impl Read for Gunzip<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while let Some(part) = &mut self.part {
            let n = part.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            // Its sum was right.
            self.next()?;
        }
        Ok(0)
    }
}

impl Gunzip<'_> {
    fn next(&mut self) -> io::Result<()> {
        let Some(part) = self.part.take() else {
            return Ok(());
        };
        let mut from = part.into_inner();
        loop {
            let more = from.fill_buf()?;
            let Some(at) = more.iter().position(|&b| b != 0) else {
                if more.is_empty() {
                    return Ok(());
                }
                let n = more.len();
                from.consume(n);
                continue;
            };
            if more[at] == GZIP[0] {
                from.consume(at);
                self.part = Some(GzDecoder::new(from));
            } else {
                self.seen.junk.set(true);
            }
            return Ok(());
        }
    }
}

/// A tar file in a gzip, or one file: what comes out first tells, and where it does not
/// (nothing but zeros, a tar file that is none) the name.
fn open_gzip<'a>(
    source: Source<'a>,
    named: &Named<'_>,
    len: u64,
    seen: &Rc<Seen>,
) -> Result<Opened<'a>, Error> {
    let part = GzDecoder::new(BufReader::with_capacity(1 << 16, source));
    let modified = part
        .header()
        .map(|h| i64::from(h.mtime()))
        .filter(|&t| t > 0);
    let mut from = Gunzip {
        part: Some(part),
        seen: seen.clone(),
    };
    let mut head = Vec::new();
    (&mut from)
        .take(512)
        .read_to_end(&mut head)
        .map_err(|e| read_error(&e))?;
    let tar = named.tar_gz || new_tar(&head) || (head.iter().any(|&b| b != 0) && old_tar(&head));
    if tar && head.is_empty() {
        return Err(Error::EndsEarly);
    }
    let from = Box::new(io::Cursor::new(head).chain(from));
    let (seen, len) = (seen.clone(), len);
    Ok(if tar {
        Opened::Tar { from, seen, len }
    } else {
        Opened::One {
            from,
            name: named.stem.to_owned(),
            modified,
            seen,
            len,
        }
    })
}

fn unpack_one(
    mut from: Box<dyn Read + '_>,
    name: &OsStr,
    modified: Option<i64>,
    seen: &Seen,
    tree: &mut Tree<'_>,
    progress: Progress<'_>,
) -> Result<(), Error> {
    let about = About {
        mode: None,
        modified,
    };
    tree.file(name.as_bytes(), about, &mut from, progress)
        .map_err(|e| match e {
            Fail::Op(e) => e,
            Fail::Read(e) => read_error(&e),
        })?;
    // A tar file says where it ends; here a part may be what was damaged.
    if seen.junk.get() {
        return Err(Error::Damaged);
    }
    Ok(())
}

// ---- zip ---------------------------------------------------------------------------

fn zip_error(e: &ZipError) -> Error {
    match e {
        // It has its end: nothing is missing there.
        ZipError::Io(e) => zip_read_error(e),
        ZipError::InvalidPassword => Error::WrongPassword,
        ZipError::UnsupportedArchive(what) if *what == ZipError::PASSWORD_REQUIRED => Error::Locked,
        ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
            Error::Unsupported
        }
        _ => Error::Damaged,
    }
}

fn zip_read_error(e: &io::Error) -> Error {
    match read_error(e) {
        Error::EndsEarly => Error::Damaged,
        e => e,
    }
}

fn open_zip<'a>(file: File, password: Option<&Secret>) -> Result<Opened<'a>, Error> {
    let view = View::new(file)?;
    let budget = view.budget.clone();
    let mut zip = ZipArchive::new(BufReader::new(view)).map_err(|e| zip_error(&e))?;
    budget.set(None);
    let mut total = 0u64;
    let mut locked = None;
    for i in 0..zip.len() {
        // The names were read; what follows is only the files' own headers.
        let one = zip.by_index_raw(i).map_err(|e| zip_error(&e))?;
        total = total.saturating_add(one.size());
        if !matches!(
            one.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated | CompressionMethod::Deflate64
        ) {
            return Err(Error::Unsupported);
        }
        if locked.is_none() && one.encrypted() && !one.is_dir() {
            locked = Some(i);
        }
    }
    // Two files out of the same bytes: only made on purpose (a small file that would
    // fill a disk).
    if zip.has_overlapping_entries().map_err(|e| zip_error(&e))? {
        return Err(Error::Damaged);
    }
    let mut proven = false;
    if let Some(i) = locked {
        let password = password.ok_or(Error::Locked)?;
        proven = !weak(
            &zip.by_index_with_options(i, options(Some(password)))
                .map_err(|e| zip_error(&e))?,
        );
    }
    Ok(Opened::Zip {
        zip: Box::new(zip),
        password: password.cloned(),
        proven,
        total,
    })
}

fn options(password: Option<&Secret>) -> ZipReadOptions<'_> {
    ZipReadOptions::new().password(password.map(|p| p.text().as_bytes()))
}

/// Seconds since 1970 of a date in this computer's time zone.
fn local(d: zip::DateTime) -> Option<i64> {
    // SAFETY: a zeroed tm is a valid value; mktime reads and normalises it.
    let mut tm: nix::libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = i32::from(d.year()) - 1900;
    tm.tm_mon = i32::from(d.month()) - 1;
    tm.tm_mday = i32::from(d.day());
    tm.tm_hour = i32::from(d.hour());
    tm.tm_min = i32::from(d.minute());
    tm.tm_sec = i32::from(d.second());
    tm.tm_isdst = -1;
    // SAFETY: `tm` is a valid, exclusive reference.
    let t = unsafe { nix::libc::mktime(&mut tm) };
    (t != -1).then_some(t)
}

/// What unix says a file is, besides a file or a folder.
const KIND: u32 = 0o170000;
const LINK: u32 = 0o120000;
const FILE: u32 = 0o100000;
const FOLDER: u32 = 0o040000;

/// Reads a link's target (a longer one than any disk takes is cut, and refused later).
fn target(from: &mut dyn Read) -> io::Result<Vec<u8>> {
    let mut target = Vec::new();
    from.take(MAX_TARGET as u64 + 1).read_to_end(&mut target)?;
    Ok(target)
}

type Progress<'p> = &'p mut dyn FnMut(u64) -> Result<(), Error>;

fn unpack_zip(
    zip: &mut ZipArchive<BufReader<View>>,
    password: Option<&Secret>,
    mut proven: bool,
    tree: &mut Tree<'_>,
    progress: Progress<'_>,
) -> Result<(), Error> {
    for i in 0..zip.len() {
        progress(0)?;
        let mut one = match zip.by_index_with_options(i, options(password)) {
            Ok(one) => one,
            // One file with another password than the first.
            Err(ZipError::InvalidPassword) if proven => return Err(Error::Damaged),
            Err(e) => return Err(zip_error(&e)),
        };
        let weak = weak(&one);
        let mut name = match std::str::from_utf8(one.name_raw()) {
            Ok(_) => one.name_raw().to_vec(),
            Err(_) => one
                .name()
                .map_err(|e| zip_error(&e))?
                .into_owned()
                .into_bytes(),
        };
        if one.system() == zip::System::Dos && !name.contains(&b'/') {
            // Windows' own tools have written these.
            name.iter_mut()
                .filter(|b| **b == b'\\')
                .for_each(|b| *b = b'/');
        }
        let folder = one.is_dir() || name.ends_with(b"/");
        let mode = one.unix_mode();
        let kind = mode.map_or(0, |m| m & KIND);
        let about = About {
            // An archive from another system says nothing about rights.
            mode: mode.filter(|m| m & 0o777 != 0),
            modified: one
                .extra_data_fields()
                .find_map(|f| match f {
                    zip::ExtraField::ExtendedTimestamp(t) => t.mod_time().map(i64::from),
                    _ => None,
                })
                .or_else(|| one.last_modified().and_then(local)),
        };
        let fault = |e: &io::Error| match zip_read_error(e) {
            Error::Cancelled => Error::Cancelled,
            _ if weak && !proven => Error::WrongPassword,
            other => other,
        };
        if folder {
            tree.folder(&name, about)?;
        } else if kind == LINK {
            let target = target(&mut one).map_err(|e| fault(&e))?;
            tree.link(&name, &target)?;
        } else if matches!(kind, 0 | FILE) {
            tree.file(&name, about, &mut one, progress)
                .map_err(|e| match e {
                    Fail::Op(e) => e,
                    Fail::Read(e) => fault(&e),
                })?;
            // A file of the old encryption came out whole: the password was right.
            proven |= weak;
        } else {
            tree.leave_out()?;
        }
    }
    Ok(())
}

/// The old zip encryption: it cannot say that a password is wrong but by what comes out.
fn weak<R: Read>(one: &zip::read::ZipFile<'_, R>) -> bool {
    one.encrypted()
        && !one
            .extra_data_fields()
            .any(|f| matches!(f, zip::ExtraField::AeXEncryption(_)))
}

// ---- 7z ----------------------------------------------------------------------------

fn seven_error(e: &seven::Error) -> Error {
    use seven::Error as E;
    match e {
        E::Io(e, _) | E::FileOpen(e, _) => read_error(e),
        E::PasswordRequired => Error::Locked,
        E::MaybeBadPassword(e) => match read_error(e) {
            Error::Cancelled => Error::Cancelled,
            _ => Error::WrongPassword,
        },
        E::MaxMemLimited { .. }
        | E::EntryLimitExceeded { .. }
        | E::TotalSizeLimitExceeded { .. } => Error::TooMuch,
        E::UnsupportedCompressionMethod(_)
        | E::Unsupported(_)
        | E::UnsupportedVersion { .. }
        | E::ExternalUnsupported => Error::Unsupported,
        _ => Error::Damaged,
    }
}

/// What the dictionaries of one block take together, in bytes. The crate holds each one to
/// `MEMORY` and would let four of them be that large at once. A dictionary is never larger
/// than what comes out of it.
fn seven_memory(block: &seven::Block) -> u64 {
    let of = |(i, coder): (usize, &seven::Coder)| {
        let p = coder.properties();
        let says = match (coder.encoder_method_id(), p) {
            (seven::EncoderMethod::ID_LZMA, [_, a, b, c, d, ..]) => {
                u64::from(u32::from_le_bytes([*a, *b, *c, *d]))
            }
            (seven::EncoderMethod::ID_LZMA2, [bits, ..]) => {
                u64::from(2 | (bits & 1)) << (u32::from(*bits) / 2 + 11).min(40)
            }
            _ => 0,
        };
        says.min(block.get_unpack_size_at_index(i))
    };
    let each = block.coders.iter().enumerate().map(of);
    each.fold(0, u64::saturating_add)
}

/// A 7z file says at its start how long it is.
fn seven_ends_early(source: &mut Source<'_>, len: u64) -> Result<bool, Error> {
    let mut head = [0; 32];
    if len < 32 {
        return Ok(true);
    }
    source.read_exact(&mut head).map_err(|e| read_error(&e))?;
    source.seek(SeekFrom::Start(0))?;
    let number = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().expect("8 bytes"));
    Ok(32u64.saturating_add(number(12)).saturating_add(number(20)) > len)
}

fn open_seven<'a>(
    mut source: Source<'a>,
    password: Option<&Secret>,
    len: u64,
    seen: &Rc<Seen>,
) -> Result<Opened<'a>, Error> {
    if seven_ends_early(&mut source, len)? {
        return Err(Error::EndsEarly);
    }
    let given = password.map_or_else(seven::Password::empty, |p| p.text().into());
    let seven = seven::ArchiveReader::new_with_memory_limit(
        BufReader::with_capacity(1 << 16, source),
        given,
        MEMORY as usize,
    )
    .map_err(|e| match (seven_error(&e), password) {
        // The names are locked: what came out with this password is no list.
        (Error::Damaged | Error::EndsEarly | Error::Unsupported | Error::TooMuch, Some(_)) => {
            Error::WrongPassword
        }
        (e, _) => e,
    })?;
    let list = seven.archive();
    if list.blocks.iter().any(|b| seven_memory(b) > TOGETHER) {
        return Err(Error::TooMuch);
    }
    let total = list
        .files
        .iter()
        .fold(0u64, |n, f| n.saturating_add(f.size));
    let locked = (0..list.files.len()).any(|i| list.is_file_encrypted(i));
    if locked && password.is_none() {
        return Err(Error::Locked);
    }
    Ok(Opened::Seven {
        seven: Box::new(seven),
        locked,
        total,
        seen: seen.clone(),
        len,
    })
}

/// Windows' marks: a folder, a link of its own kind, and 7-Zip's for unix' modes.
const DOS_FOLDER: u32 = 0x10;
const DOS_LINK: u32 = 0x400;
const UNIX_MODE: u32 = 0x8000;

fn unpack_seven(
    seven: &mut seven::ArchiveReader<BufReader<Source<'_>>>,
    locked: bool,
    tree: &mut Tree<'_>,
    progress: Progress<'_>,
) -> Result<(), Error> {
    let mut stopped = None;
    // A locked file came out whole and its sum was right.
    let proven = Cell::new(false);
    let waiting = Cell::new(false);
    let done = seven.for_each_entries(|entry, from| {
        // The reader is only asked for the next one when the one before was right.
        proven.set(proven.get() || waiting.replace(false));
        match one_of_seven(entry, from, tree, progress) {
            Ok(()) => {
                waiting.set(entry.has_stream && entry.size > 0);
                Ok(true)
            }
            Err(Fail::Read(e)) => Err(e.into()),
            Err(Fail::Op(e)) => {
                stopped = Some(e);
                Err(seven::Error::Other("stopped".into()))
            }
        }
    });
    match (stopped, done) {
        (Some(e), _) => Err(e),
        (None, Ok(())) => Ok(()),
        (None, Err(e)) => Err(match seven_error(&e) {
            Error::Damaged | Error::EndsEarly | Error::WrongPassword if locked => {
                if proven.get() {
                    Error::Damaged
                } else {
                    Error::WrongPassword
                }
            }
            other => other,
        }),
    }
}

fn one_of_seven(
    entry: &seven::ArchiveEntry,
    from: &mut dyn Read,
    tree: &mut Tree<'_>,
    progress: Progress<'_>,
) -> Result<(), Fail> {
    progress(0)?;
    let name = entry.name.as_bytes();
    let marks = if entry.has_windows_attributes {
        entry.windows_attributes
    } else {
        0
    };
    let mode = (marks & UNIX_MODE != 0).then_some(marks >> 16);
    let kind = mode.map_or(0, |m| m & KIND);
    let about = About {
        mode: mode.filter(|m| m & 0o777 != 0),
        modified: entry.has_last_modified_date.then(|| {
            // 100 ns since 1601.
            let t: u64 = entry.last_modified_date.into();
            (t / 10_000_000) as i64 - 11_644_473_600
        }),
    };
    if entry.is_anti_item || (marks & DOS_LINK != 0 && kind != LINK) {
        tree.leave_out()?;
    } else if entry.is_directory || kind == FOLDER || (kind == 0 && marks & DOS_FOLDER != 0) {
        tree.folder(name, about)?;
    } else if kind == LINK {
        let target = target(from).map_err(Fail::Read)?;
        tree.link(name, &target)?;
    } else if matches!(kind, 0 | FILE) {
        tree.file(name, about, from, progress)?;
    } else {
        tree.leave_out()?;
    }
    Ok(())
}

// ---- tar ---------------------------------------------------------------------------

/// A reader that gives at most so much before it is told to go on: what the tar crate
/// reads by itself between two entries (their names) stays small.
struct Fence<'a> {
    from: Box<dyn Read + 'a>,
    left: Rc<Cell<Option<u64>>>,
}

impl Read for Fence<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(left) = self.left.get() else {
            return self.from.read(buf);
        };
        if left == 0 && !buf.is_empty() {
            return Err(io::ErrorKind::QuotaExceeded.into());
        }
        let most = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        let n = self.from.read(&mut buf[..most])?;
        self.left.set(Some(left - n as u64));
        Ok(n)
    }
}

fn unpack_tar(
    from: Box<dyn Read + '_>,
    seen: &Seen,
    tree: &mut Tree<'_>,
    progress: Progress<'_>,
) -> Result<(), Error> {
    use tar::EntryType as T;
    // A damaged xz file that simply stops says so in its own words.
    let fault = |e: &io::Error| match read_error(e) {
        Error::Damaged if seen.ended.get() => Error::EndsEarly,
        other => other,
    };
    let left = Rc::new(Cell::new(Some(HEADER)));
    let mut tar = tar::Archive::new(Fence {
        from,
        left: left.clone(),
    });
    let mut entries = tar.entries().map_err(|e| fault(&e))?;
    loop {
        progress(0)?;
        left.set(Some(HEADER));
        let mut entry = match entries.next() {
            None => break,
            Some(e) => e.map_err(|e| fault(&e))?,
        };
        left.set(None);
        let name = entry.path_bytes().into_owned();
        let kind = entry.header().entry_type();
        let about = About {
            mode: entry.header().mode().ok(),
            modified: entry
                .header()
                .mtime()
                .ok()
                .and_then(|t| i64::try_from(t).ok()),
        };
        let other = entry.link_name_bytes().map(|n| n.into_owned());
        let result = match kind {
            // A name that ends in a slash is a folder of the oldest kind.
            T::Regular if name.ends_with(b"/") => tree.folder(&name, about).map_err(Fail::Op),
            T::Regular | T::Continuous | T::GNUSparse => {
                tree.file(&name, about, &mut entry, progress)
            }
            T::Directory => tree.folder(&name, about).map_err(Fail::Op),
            T::Symlink => tree
                .link(&name, &other.unwrap_or_default())
                .map_err(Fail::Op),
            T::Link => tree.same_as(&name, &other.unwrap_or_default(), progress),
            T::XGlobalHeader => Ok(()),
            _ => tree.leave_out().map_err(Fail::Op),
        };
        result.map_err(|e| match e {
            Fail::Op(e) => e,
            Fail::Read(e) => fault(&e),
        })?;
        // What was not read of it (a device's, a global header's) is skipped here, not
        // on the names' account.
        io::copy(&mut Watched(&mut entry, progress), &mut io::sink()).map_err(|e| fault(&e))?;
    }
    // What is no gzip came before the tar file's end: part of it is missing.
    if seen.junk.get() {
        return Err(Error::Damaged);
    }
    // To the end, where the xz or gzip file's own sum is.
    left.set(Some(TRAILING));
    match io::copy(
        &mut Watched(&mut tar.into_inner(), progress),
        &mut io::sink(),
    ) {
        Ok(_) => Ok(()),
        // More than that after the end is nobody's data.
        Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => Ok(()),
        Err(e) => Err(fault(&e)),
    }
}

/// A reader that stops when the work is cancelled.
struct Watched<'a, 'p, R>(
    &'a mut R,
    &'a mut (dyn FnMut(u64) -> Result<(), Error> + 'p),
);

impl<R: Read> Read for Watched<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (self.1)(0).map_err(|_| cancelled())?;
        self.0.read(buf)
    }
}

impl Opened<'_> {
    /// What it says it holds, in bytes (None: it does not say).
    pub fn total(&self) -> Option<u64> {
        match self {
            Opened::Zip { total, .. } | Opened::Seven { total, .. } => Some(*total),
            Opened::Tar { .. } | Opened::One { .. } => None,
        }
    }

    /// Its own length, for one that does not say what it holds, and how far it is read.
    pub fn read(&self) -> Option<(u64, Rc<Seen>)> {
        match self {
            Opened::Tar { seen, len, .. } | Opened::One { seen, len, .. } => {
                Some((*len, seen.clone()))
            }
            _ => None,
        }
    }

    pub fn unpack(self, tree: &mut Tree<'_>, progress: Progress<'_>) -> Result<(), Error> {
        match self {
            Opened::Zip {
                mut zip,
                password,
                proven,
                ..
            } => unpack_zip(&mut zip, password.as_ref(), proven, tree, progress),
            Opened::Seven {
                mut seven,
                locked,
                seen,
                len,
                ..
            } => unpack_seven(&mut seven, locked, tree, progress).map_err(|e| match e {
                // It is as long as it says, so nothing is missing at its end.
                Error::EndsEarly if seen.far.get() >= len || !seen.ended.get() => Error::Damaged,
                e => e,
            }),
            Opened::Tar { from, seen, .. } => unpack_tar(from, &seen, tree, progress),
            Opened::One {
                from,
                name,
                modified,
                seen,
                ..
            } => unpack_one(from, &name, modified, &seen, tree, progress),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_of_a_block_are_counted_together() {
        let made = |times: usize| {
            let mut w = seven::ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
            w.set_content_methods(vec![seven::EncoderMethod::LZMA2.into(); times]);
            let entry = seven::ArchiveEntry::new_file("a");
            w.push_archive_entry(entry, Some(&[7u8; 5000][..])).unwrap();
            let bytes = w.finish().unwrap();
            let none = seven::Password::empty();
            let read = seven::ArchiveReader::new(bytes, none).unwrap();
            seven_memory(&read.archive().blocks[0])
        };
        // Its dictionary says megabytes, and 5000 bytes come out.
        assert_eq!(made(1), 5000);
        // Packed twice, the second one's are the few bytes the first one made.
        assert!(made(2) > 5000 && made(2) < 10_000);
    }
}
