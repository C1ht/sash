// SPDX-License-Identifier: Apache-2.0

//! Archives made to break the rules: zip and tar files written by hand (any name, any
//! mode, any lie), the others by the crates, and random ones. Used by archive.rs's tests
//! and by tests/archive_memory.rs.

#![allow(dead_code)]

use std::io::Write;

use proptest::prelude::*;

/// One entry of a made-up archive.
#[derive(Clone, Debug)]
pub enum E {
    File(Vec<u8>, u32, Vec<u8>),
    Dir(Vec<u8>, u32),
    Link(Vec<u8>, Vec<u8>),
    /// tar only.
    Hard(Vec<u8>, Vec<u8>),
    /// A mode's kind (a pipe, a device).
    Odd(Vec<u8>, u32),
}

pub fn file(name: &str, data: &str) -> E {
    E::File(name.into(), 0o644, data.into())
}

pub fn link(name: &str, target: &str) -> E {
    E::Link(name.into(), target.into())
}

/// A zip file written by hand: any name, any mode, any lie.
pub struct Zip {
    pub body: Vec<u8>,
    pub list: Vec<u8>,
    pub count: u64,
}

impl Zip {
    pub fn new() -> Self {
        Self {
            body: Vec::new(),
            list: Vec::new(),
            count: 0,
        }
    }

    /// A stored file that says it holds `size`.
    pub fn add(&mut self, name: &[u8], mode: u32, data: &[u8], size: u32) {
        let crc = {
            let mut c = 0xffff_ffffu32;
            for &b in data {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        c >> 1 ^ 0xedb8_8320
                    } else {
                        c >> 1
                    };
                }
            }
            !c
        };
        let at = self.body.len() as u32;
        let mut same = Vec::new();
        same.extend(20u16.to_le_bytes());
        same.extend(0x0800u16.to_le_bytes());
        same.extend(0u16.to_le_bytes());
        same.extend([0, 0, 0x21, 0x50]);
        same.extend(crc.to_le_bytes());
        same.extend((data.len() as u32).to_le_bytes());
        same.extend(size.to_le_bytes());
        same.extend((name.len() as u16).to_le_bytes());
        same.extend([0, 0]);
        self.body.extend(b"PK\x03\x04");
        self.body.extend(&same);
        self.body.extend(name);
        self.body.extend(data);
        self.list.extend(b"PK\x01\x02");
        self.list.extend([20, 3]);
        self.list.extend(&same);
        self.list.extend([0; 6]);
        self.list.extend((mode << 16).to_le_bytes());
        self.list.extend(at.to_le_bytes());
        self.list.extend(name);
        self.count += 1;
    }

    pub fn end(self) -> Vec<u8> {
        let mut out = self.body;
        let at = out.len() as u32;
        out.extend(&self.list);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend((self.count as u16).to_le_bytes());
        out.extend((self.count as u16).to_le_bytes());
        out.extend((self.list.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }
}

pub fn zip_of(entries: &[E]) -> Vec<u8> {
    let mut z = Zip::new();
    for e in entries {
        match e {
            E::File(n, m, d) => z.add(n, 0o100000 | m, d, d.len() as u32),
            E::Dir(n, m) => z.add(&[&n[..], b"/"].concat(), 0o040000 | m, b"", 0),
            E::Link(n, t) => z.add(n, 0o120777, t, t.len() as u32),
            E::Odd(n, m) => z.add(n, *m, b"", 0),
            E::Hard(..) => {}
        }
    }
    z.end()
}

/// A tar header with the name as it is (a long one through GNU's own entry).
pub fn tar_of(entries: &[E]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |kind: u8, name: &[u8], link: &[u8], mode: u32, data: &[u8]| {
        for (kind, long) in [(b'L', name), (b'K', link)] {
            if long.len() > 100 {
                let mut h = tar::Header::new_gnu();
                h.as_mut_bytes()[..13].copy_from_slice(b"././@LongLink");
                h.set_size(long.len() as u64 + 1);
                h.set_mode(0);
                h.set_entry_type(tar::EntryType::new(kind));
                h.set_cksum();
                out.extend(h.as_bytes());
                out.extend(long);
                out.push(0);
                out.resize(out.len().next_multiple_of(512), 0);
            }
        }
        let mut h = tar::Header::new_gnu();
        let n = name.len().min(100);
        h.as_mut_bytes()[..n].copy_from_slice(&name[..n]);
        let n = link.len().min(100);
        h.as_mut_bytes()[157..157 + n].copy_from_slice(&link[..n]);
        h.set_mode(mode);
        h.set_mtime(1_700_000_000);
        h.set_size(data.len() as u64);
        h.set_entry_type(tar::EntryType::new(kind));
        h.set_cksum();
        out.extend(h.as_bytes());
        out.extend(data);
        out.resize(out.len().next_multiple_of(512), 0);
    };
    for e in entries {
        match e {
            E::File(n, m, d) => put(b'0', n, b"", *m, d),
            E::Dir(n, m) => put(b'5', n, b"", *m, b""),
            E::Link(n, t) => put(b'2', n, t, 0o777, b""),
            E::Hard(n, t) => put(b'1', n, t, 0o644, b""),
            E::Odd(n, m) => {
                let kind = match m & 0o170000 {
                    0o010000 => b'6',
                    0o020000 => b'3',
                    _ => b'4',
                };
                put(kind, n, b"", m & 0o777, b"");
            }
        }
    }
    out.extend([0; 1024]);
    out
}

pub fn xz_of(data: &[u8]) -> Vec<u8> {
    let o = lzma_rust2::XzOptions::with_preset(0);
    let mut w = lzma_rust2::XzWriter::new(Vec::new(), o).unwrap();
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

pub fn gz_of(data: &[u8]) -> Vec<u8> {
    let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    w.write_all(data).unwrap();
    w.finish().unwrap()
}

/// 7z names are text: the others are left out.
pub fn seven_of(entries: &[E], password: Option<&str>) -> Vec<u8> {
    use sevenz_rust2::*;
    let mut w = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
    let press = encoder_options::Lzma2Options::from_level(0);
    match password {
        Some(p) => w.set_content_methods(vec![
            encoder_options::AesEncoderOptions::new(p.into()).into(),
            press.into(),
        ]),
        None => w.set_content_methods(vec![press.into()]),
    };
    for e in entries {
        let (name, mode, data): (_, _, &[u8]) = match e {
            E::File(n, m, d) => (n, 0o100000 | m, d),
            E::Dir(n, m) => (n, 0o040000 | m, b""),
            E::Link(n, t) => (n, 0o120777, t),
            E::Odd(n, m) => (n, *m, b""),
            E::Hard(..) => continue,
        };
        let Ok(name) = std::str::from_utf8(name) else {
            continue;
        };
        let mut entry = if matches!(e, E::Dir(..)) {
            ArchiveEntry::new_directory(name)
        } else {
            ArchiveEntry::new_file(name)
        };
        entry.has_windows_attributes = true;
        entry.windows_attributes = 0x8000 | mode << 16;
        w.push_archive_entry(entry, (!data.is_empty()).then_some(data))
            .unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// The same entries in every format.
pub fn every(entries: &[E]) -> [(&'static str, Vec<u8>); 5] {
    let tar = tar_of(entries);
    [
        ("a.zip", zip_of(entries)),
        ("a.tar.xz", xz_of(&tar)),
        ("a.tar.gz", gz_of(&tar)),
        ("a.tar", tar),
        ("a.7z", seven_of(entries, None)),
    ]
}

/// "secret.txt" ("The old lock.\n" 40 times) locked with "horse" the old way, by hand
/// after the format's own description.
pub fn old_lock(password: &[u8], data: &[u8]) -> Vec<u8> {
    fn crc(c: u32, b: u8) -> u32 {
        let mut c = c ^ u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            };
        }
        c
    }
    let sum = !data.iter().fold(!0, |c, b| crc(c, *b));
    let mut k = [0x1234_5678u32, 0x2345_6789, 0x3456_7890];
    let next = |k: &mut [u32; 3], b: u8| {
        k[0] = crc(k[0], b);
        k[1] = k[1]
            .wrapping_add(k[0] & 0xff)
            .wrapping_mul(134_775_813)
            .wrapping_add(1);
        k[2] = crc(k[2], (k[1] >> 24) as u8);
    };
    password.iter().for_each(|b| next(&mut k, *b));
    let mut head = [9u8; 12];
    head[11] = (sum >> 24) as u8;
    let mut out = Vec::new();
    for b in head.iter().chain(data) {
        let t = (k[2] | 2) & 0xffff;
        out.push(b ^ (t.wrapping_mul(t ^ 1) >> 8) as u8);
        next(&mut k, *b);
    }
    let mut z = Zip::new();
    z.add(b"secret.txt", 0o100644, &out, data.len() as u32);
    let mut bytes = z.end();
    let list = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for (flags, crc_at) in [(6, 14), (list + 8, list + 16)] {
        bytes[flags] |= 1;
        bytes[crc_at..crc_at + 4].copy_from_slice(&sum.to_le_bytes());
    }
    bytes
}

pub fn name() -> impl Strategy<Value = Vec<u8>> {
    let part = prop_oneof![
        3 => "[ab]{1,2}".prop_map(String::into_bytes),
        1 => Just(b"..".to_vec()),
        1 => Just(b".".to_vec()),
        1 => Just(b"".to_vec()),
        1 => proptest::collection::vec(any::<u8>(), 0..6),
        1 => (200usize..400).prop_map(|n| vec![b'x'; n]),
    ];
    proptest::collection::vec(part, 1..5).prop_map(|p| p.join(&b'/'))
}

pub fn entry() -> impl Strategy<Value = E> {
    let data = proptest::collection::vec(any::<u8>(), 0..600);
    prop_oneof![
        4 => (name(), 0u32..0o10000, data).prop_map(|(n, m, d)| E::File(n, m, d)),
        2 => (name(), 0u32..0o10000).prop_map(|(n, m)| E::Dir(n, m)),
        3 => (name(), name()).prop_map(|(n, t)| E::Link(n, t)),
        2 => (name(), name()).prop_map(|(n, t)| E::Hard(n, t)),
        1 => (name(), any::<u16>()).prop_map(|(n, m)| E::Odd(n, u32::from(m))),
    ]
}

/// What happens to the bytes afterwards.
#[derive(Clone, Debug)]
pub enum Harm {
    Flip(prop::sample::Index, u8),
    Cut(prop::sample::Index),
    Double(prop::sample::Index, usize),
    /// Eight bytes that say a lot, where a number may stand.
    Huge(prop::sample::Index, u8),
}

pub fn harm() -> impl Strategy<Value = Harm> {
    prop_oneof![
        6 => (any::<prop::sample::Index>(), any::<u8>()).prop_map(|(i, b)| Harm::Flip(i, b)),
        1 => any::<prop::sample::Index>().prop_map(Harm::Cut),
        1 => (any::<prop::sample::Index>(), 1usize..300).prop_map(|(i, n)| Harm::Double(i, n)),
        2 => (any::<prop::sample::Index>(), any::<u8>()).prop_map(|(i, b)| Harm::Huge(i, b)),
    ]
}

pub fn harmed(mut b: Vec<u8>, harms: &[Harm]) -> Vec<u8> {
    for h in harms {
        if b.is_empty() {
            break;
        }
        match h {
            Harm::Flip(i, x) => {
                let i = i.index(b.len());
                b[i] ^= x;
            }
            Harm::Cut(i) => b.truncate(i.index(b.len())),
            Harm::Double(i, n) => {
                let i = i.index(b.len());
                let piece = b[i..b.len().min(i + n)].to_vec();
                b.splice(i..i, piece);
            }
            Harm::Huge(i, x) => {
                let i = i.index(b.len());
                let end = b.len().min(i + 8);
                b[i..end].fill(*x | 0x7f);
            }
        }
    }
    b
}
