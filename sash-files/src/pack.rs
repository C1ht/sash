// SPDX-License-Identifier: Apache-2.0

//! What Files says about archives before any of them is opened: the kinds it makes and
//! opens, and a password in memory. No archive code is here (archive.rs has it, for
//! Files' own window only), so the shell and Settings, which use this library too, do
//! not carry it.

use std::{ffi::OsStr, fmt, os::unix::ffi::OsStrExt, sync::Arc};

/// An archive Files makes (docs/design.md, "FILES": "Compress").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Pack {
    #[default]
    Zip,
    TarXz,
    SevenZip,
}

impl Pack {
    pub const ALL: [Pack; 3] = [Pack::Zip, Pack::TarXz, Pack::SevenZip];

    /// What its name ends in.
    pub fn suffix(self) -> &'static str {
        match self {
            Pack::Zip => ".zip",
            Pack::TarXz => ".tar.xz",
            Pack::SevenZip => ".7z",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Pack::Zip => "Opens everywhere",
            Pack::TarXz => "Smaller, for Linux",
            Pack::SevenZip => "Smaller, lockable",
        }
    }

    pub fn lockable(self) -> bool {
        self != Pack::TarXz
    }
}

/// The endings of the archives Files opens, the longest first.
const OPENS: [&str; 8] = [
    ".tar.gz", ".tar.xz", ".tgz", ".txz", ".tar", ".zip", ".7z", ".gz",
];
/// Those with a tar file inside gzip; ".gz" alone is one file of any kind.
const TAR_GZ: [&str; 2] = [".tar.gz", ".tgz"];

fn ends(name: &[u8], end: &str) -> bool {
    name.len()
        .checked_sub(end.len())
        .is_some_and(|at| name[at..].eq_ignore_ascii_case(end.as_bytes()))
}

/// Whether the name says that a tar file is inside the gzip.
pub fn says_tar_gz(name: &OsStr) -> bool {
    TAR_GZ.iter().any(|end| ends(name.as_bytes(), end))
}

/// The name of an archive less its ending (None: not one Files opens). A name that is
/// only an ending is not one.
pub fn stem(name: &OsStr) -> Option<&OsStr> {
    let bytes = name.as_bytes();
    let end = OPENS.iter().find(|end| ends(bytes, end))?;
    let stem = &bytes[..bytes.len() - end.len()];
    (!stem.is_empty()).then(|| OsStr::from_bytes(stem))
}

/// A password: in memory only, shared by its clones and overwritten when the last of
/// them goes. It has no Debug text and compares by what it is, never printed.
#[derive(Clone)]
pub struct Secret(Arc<Bytes>);

struct Bytes(Vec<u8>);

impl Drop for Bytes {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Overwrites the whole buffer, what is behind its length too.
fn wipe(bytes: &mut Vec<u8>) {
    let all = bytes.capacity();
    // Within the capacity: never moved.
    bytes.resize(all, 0);
    for b in bytes.iter_mut() {
        // SAFETY: `b` is a valid, exclusive reference; volatile so that the write to
        // memory about to be freed is not left out.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    bytes.clear();
}

impl Secret {
    /// Takes the text over (its buffer is the one overwritten later).
    pub fn new(text: String) -> Self {
        Self(Arc::new(Bytes(text.into_bytes())))
    }

    pub fn is_empty(&self) -> bool {
        self.0.0.is_empty()
    }

    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.0.0).unwrap_or_default()
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.0 == other.0.0
    }
}

impl Eq for Secret {}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_are_known_by_their_ending() {
        let stem = |n: &str| stem(OsStr::new(n)).map(|s| s.to_str().unwrap().to_owned());
        assert_eq!(stem("Scans 2025.zip").as_deref(), Some("Scans 2025"));
        assert_eq!(stem("a.TAR.XZ").as_deref(), Some("a"));
        assert_eq!(stem("a.b.7z").as_deref(), Some("a.b"));
        assert_eq!(stem("x.tar").as_deref(), Some("x"));
        assert_eq!(stem("a.Tar.gz").as_deref(), Some("a"));
        assert_eq!(stem("a.tgz").as_deref(), Some("a"));
        assert_eq!(stem("notes.txt.gz").as_deref(), Some("notes.txt"));
        let tar = |n: &str| says_tar_gz(OsStr::new(n));
        assert!(tar("a.tar.gz") && tar("a.TGZ") && !tar("a.gz") && !tar("a.tar"));
        for no in [
            ".zip",
            "zip",
            ".tar.gz",
            ".gz",
            "gz",
            "a.zip.txt",
            "a.tar.bz2",
            "a.odt",
            "",
        ] {
            assert_eq!(stem(no), None, "{no}");
        }
    }

    #[test]
    fn a_password_is_overwritten_and_never_shown() {
        let mut text = String::with_capacity(64);
        text.push_str("correct horse");
        let mut bytes = text.into_bytes();
        bytes.truncate(3);
        wipe(&mut bytes);
        assert!(bytes.is_empty());
        // The whole buffer, what was cut off too.
        // SAFETY: within the capacity, all of it written by `wipe`.
        let all = unsafe { std::slice::from_raw_parts(bytes.as_ptr(), bytes.capacity()) };
        assert!(all.iter().all(|&b| b == 0));
        let secret = Secret::new("correct horse".into());
        assert_eq!(format!("{secret:?}"), "Secret");
        assert_eq!(secret.clone().text(), "correct horse");
        assert!(secret == Secret::new("correct horse".into()));
        assert!(secret != Secret::new("other".into()));
    }
}
