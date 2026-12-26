// SPDX-License-Identifier: Apache-2.0

//! The end of a zip file, read by Files before the zip crate sees any of it. The crate
//! makes room for as many entries as the file says it has; here that number is checked
//! first, against the size of the list and against our caps. What the crate then gets is
//! the file up to the end of its list, followed by an end record of our own with the
//! checked numbers, so it can find no other one.

use std::{
    cell::Cell,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    os::unix::fs::FileExt,
    rc::Rc,
};

use super::tree::MAX_ENTRIES;
use crate::ops::Error;

/// The list of a zip file (its central directory), in bytes.
pub const MAX_LIST: u64 = 32 << 20;

const END: [u8; 4] = *b"PK\x05\x06";
const END_64: [u8; 4] = *b"PK\x06\x06";
const LOCATOR_64: [u8; 4] = *b"PK\x06\x07";
const ENTRY: [u8; 4] = *b"PK\x01\x02";
const END_SIZE: usize = 22;
const LOCATOR_SIZE: usize = 20;
const END_64_SIZE: usize = 56;
/// An entry of the list is at least this long.
const ENTRY_SIZE: u64 = 46;

fn u16_at(b: &[u8], at: usize) -> u64 {
    u64::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes(
        b[at..at + 4].try_into().expect("4 bytes"),
    ))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

/// Where the list is, as the file's end says.
struct List {
    count: u64,
    size: u64,
    /// From the start of the zip file proper.
    offset: u64,
    /// Where the record that says so begins.
    end: u64,
}

/// The file as the zip crate sees it.
#[derive(Debug)]
pub struct View {
    file: File,
    /// Where the zip file proper begins (after a program that unpacks itself).
    from: u64,
    /// How much of the file shows, and what follows it.
    len: u64,
    end: Vec<u8>,
    at: u64,
    /// How much may still be read (None: as much as it likes); its clones share it.
    pub budget: Rc<Cell<Option<u64>>>,
}

fn read_at(file: &File, at: u64, len: usize) -> Result<Vec<u8>, Error> {
    let mut b = vec![0; len];
    file.read_exact_at(&mut b, at).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => Error::Damaged,
        _ => e.into(),
    })?;
    Ok(b)
}

/// The list the record at `at` (in the file) and the 64-bit one before it name.
fn list(file: &File, record: &[u8], at: u64) -> Result<List, Error> {
    let small = List {
        count: u16_at(record, 10),
        size: u32_at(record, 12),
        offset: u32_at(record, 16),
        end: at,
    };
    let split = u16_at(record, 4) != 0 && u16_at(record, 4) != 0xffff;
    if split {
        return Err(Error::Unsupported);
    }
    let big = small.count == 0xffff || small.size == 0xffff_ffff || small.offset == 0xffff_ffff;
    let Some(locator_at) = at.checked_sub(LOCATOR_SIZE as u64).filter(|_| big) else {
        return Ok(small);
    };
    let locator = read_at(file, locator_at, LOCATOR_SIZE)?;
    if locator[..4] != LOCATOR_64 {
        return Ok(small);
    }
    // Where it says the record is, or right before the locator (a prefix moved it).
    let near = locator_at.checked_sub(END_64_SIZE as u64);
    for at in [Some(u64_at(&locator, 8)), near].into_iter().flatten() {
        if at
            .checked_add(END_64_SIZE as u64)
            .is_none_or(|e| e > locator_at)
        {
            continue;
        }
        let r = read_at(file, at, END_64_SIZE)?;
        if r[..4] == END_64 {
            return Ok(List {
                count: u64_at(&r, 32),
                size: u64_at(&r, 40),
                offset: u64_at(&r, 48),
                end: at,
            });
        }
    }
    Err(Error::Damaged)
}

/// How many entries really stand in the list, each after the one before.
fn count(file: &File, start: u64, size: u64, most: u64) -> Result<u64, Error> {
    let mut from = BufReader::with_capacity(1 << 16, file);
    from.seek(SeekFrom::Start(start))?;
    let (mut left, mut n) = (size, 0);
    let mut head = [0; ENTRY_SIZE as usize];
    while n <= most && left >= ENTRY_SIZE {
        from.read_exact(&mut head)?;
        if head[..4] != ENTRY {
            break;
        }
        let rest = u16_at(&head, 28) + u16_at(&head, 30) + u16_at(&head, 32);
        left = left.checked_sub(ENTRY_SIZE + rest).ok_or(Error::Damaged)?;
        from.seek_relative(rest as i64)?;
        n += 1;
    }
    Ok(n)
}

impl View {
    /// `EndsEarly` when the file has no end record at all.
    pub fn new(file: File) -> Result<Self, Error> {
        let len = file.metadata()?.len();
        let tail_len = len.min((END_SIZE + 0xffff) as u64);
        let tail_at = len - tail_len;
        let tail = read_at(&file, tail_at, tail_len as usize)?;
        // The last one whose comment fits, as every other reader takes it.
        let found = (0..tail.len().saturating_sub(END_SIZE - 1))
            .rev()
            .find(|&i| {
                tail[i..i + 4] == END && i + END_SIZE + u16_at(&tail, i + 20) as usize <= tail.len()
            });
        let Some(i) = found else {
            return Err(Error::EndsEarly);
        };
        let mut list = list(&file, &tail[i..i + END_SIZE], tail_at + i as u64)?;
        if list.size > MAX_LIST || list.count > MAX_ENTRIES as u64 {
            return Err(Error::TooMuch);
        }
        if list.count.saturating_mul(ENTRY_SIZE) > list.size {
            return Err(Error::Damaged);
        }
        // The list ends where the record begins; what it says less than that is what
        // stands before the zip file.
        let start = list.end.checked_sub(list.size).ok_or(Error::Damaged)?;
        let from = start.checked_sub(list.offset).ok_or(Error::Damaged)?;
        if list.count > 0 && read_at(&file, start, 4)? != ENTRY {
            return Err(Error::Damaged);
        }
        // Nothing in it is passed over in silence. Old tools count only to 65 535 and
        // start again; those are right but for that.
        let really = count(&file, start, list.size, MAX_ENTRIES as u64)?;
        if really > MAX_ENTRIES as u64 {
            return Err(Error::TooMuch);
        }
        if really != list.count && really & 0xffff != list.count {
            return Err(Error::Damaged);
        }
        list.count = really;
        Ok(Self {
            file,
            from,
            len: list.end - from,
            end: record(list.count, list.size, list.offset),
            at: 0,
            budget: Rc::new(Cell::new(Some(MAX_LIST + (2 << 20)))),
        })
    }

    fn all(&self) -> u64 {
        self.len + self.end.len() as u64
    }
}

/// Our own end record: 64-bit when a number needs it.
fn record(count: u64, size: u64, offset: u64) -> Vec<u8> {
    let mut out = Vec::new();
    let big = count >= 0xffff || offset >= 0xffff_ffff;
    if big {
        out.extend(END_64);
        out.extend((END_64_SIZE as u64 - 12).to_le_bytes());
        out.extend(45u16.to_le_bytes());
        out.extend(45u16.to_le_bytes());
        out.extend([0; 8]);
        for n in [count, count, size, offset] {
            out.extend(n.to_le_bytes());
        }
        out.extend(LOCATOR_64);
        out.extend([0; 4]);
        out.extend((offset + size).to_le_bytes());
        out.extend(1u32.to_le_bytes());
    }
    let (count, size, offset) = if big {
        (0xffff, 0xffff_ffff, 0xffff_ffff)
    } else {
        (count as u16, size as u32, offset as u32)
    };
    out.extend(END);
    out.extend([0; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(offset.to_le_bytes());
    out.extend([0; 2]);
    out
}

impl Read for View {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut n = if self.at < self.len {
            let most = (self.len - self.at).min(buf.len() as u64) as usize;
            self.file.read_at(&mut buf[..most], self.from + self.at)?
        } else {
            let into = (self.at - self.len).min(self.end.len() as u64);
            let end = &self.end[into as usize..];
            let n = end.len().min(buf.len());
            buf[..n].copy_from_slice(&end[..n]);
            n
        };
        if let Some(left) = self.budget.get() {
            if left == 0 && !buf.is_empty() {
                return Err(io::ErrorKind::QuotaExceeded.into());
            }
            n = n.min(usize::try_from(left).unwrap_or(usize::MAX));
            self.budget.set(Some(left - n as u64));
        }
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for View {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.all().checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        // Past the end nothing is read.
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}
