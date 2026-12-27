// SPDX-License-Identifier: Apache-2.0

//! A folder's entries: read on the worker thread, never followed into (a symlink loop
//! is one entry that names itself), capped at MAX_ENTRIES (docs/design.md, "FILES").
//! Names are untrusted: kept as the bytes the file system gave, shown through
//! sash-text's client text, never logged.

use std::{
    cmp::Ordering,
    ffi::OsString,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

/// A folder shows at most this many entries.
pub const MAX_ENTRIES: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    File,
    /// A device, socket or pipe, or a link that leads nowhere (or in a loop).
    Other,
}

#[derive(Clone)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    pub size: u64,
    /// Seconds since the epoch.
    pub modified: i64,
    pub mode: u32,
    pub uid: u32,
    /// The entry is a symbolic link (its kind and size are its target's when the
    /// target can be reached).
    pub link: bool,
}

/// Never shows the name.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entry")
            .field("kind", &self.kind)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// More than MAX_ENTRIES were there.
    pub truncated: bool,
    /// The folder could not be read at all.
    pub failed: bool,
}

/// Whether a name is hidden (starts with "."; not shown in F1).
pub fn hidden(name: &OsString) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

/// Reads `dir`: every entry that is not hidden, up to `cap`.
pub fn read(dir: &Path, cap: usize) -> Listing {
    read_with(dir, cap, false)
}

/// Reads `dir` up to `cap`, hidden entries too when `hidden` (the file dialog's
/// toggle).
pub fn read_with(dir: &Path, cap: usize, show_hidden: bool) -> Listing {
    let Ok(iter) = std::fs::read_dir(dir) else {
        return Listing {
            failed: true,
            ..Listing::default()
        };
    };
    let mut out = Listing::default();
    for item in iter {
        let Ok(item) = item else {
            continue;
        };
        let name = item.file_name();
        if !show_hidden && hidden(&name) {
            continue;
        }
        if out.entries.len() >= cap {
            out.truncated = true;
            break;
        }
        out.entries.push(entry(&item.path(), name));
    }
    out
}

/// One entry: its target's facts when it is a link that can be followed, else the
/// link's own (an endless loop or a missing target is `Other`).
pub fn entry(path: &Path, name: OsString) -> Entry {
    let own = std::fs::symlink_metadata(path).ok();
    let link = own.as_ref().is_some_and(|m| m.file_type().is_symlink());
    let meta = if link {
        std::fs::metadata(path).ok()
    } else {
        own.clone()
    };
    match meta {
        Some(m) => Entry {
            name,
            kind: if m.is_dir() {
                Kind::Folder
            } else if m.is_file() {
                Kind::File
            } else {
                Kind::Other
            },
            size: m.len(),
            modified: m.mtime(),
            mode: m.permissions().mode(),
            uid: m.uid(),
            link,
        },
        None => Entry {
            name,
            kind: Kind::Other,
            size: 0,
            modified: own.as_ref().map_or(0, |m| m.mtime()),
            mode: own.as_ref().map_or(0, |m| m.permissions().mode()),
            uid: own.as_ref().map_or(0, |m| m.uid()),
            link,
        },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Name,
    Modified,
    Size,
    Kind,
}

impl SortBy {
    pub fn folders_first(self) -> bool {
        self != SortBy::Modified
    }

    /// The way it starts: names and kinds from the first, the newest and the largest first.
    pub fn starts_ascending(self) -> bool {
        matches!(self, SortBy::Name | SortBy::Kind)
    }

    pub fn key(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Modified => "modified",
            SortBy::Size => "size",
            SortBy::Kind => "kind",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "name" => Some(SortBy::Name),
            "modified" => Some(SortBy::Modified),
            "size" => Some(SortBy::Size),
            "kind" => Some(SortBy::Kind),
            _ => None,
        }
    }
}

/// Sorts as `compare` does.
pub fn sort(entries: &mut [Entry], by: SortBy, ascending: bool) {
    entries.sort_by(|a, b| compare(a, b, by, ascending));
}

/// By `by`, ties by name. Folders come first (in both directions), but by date they stand
/// among the files by their own (owner, 2026-12-26).
pub fn compare(a: &Entry, b: &Entry, by: SortBy, ascending: bool) -> Ordering {
    if by.folders_first() {
        let folders = (b.kind == Kind::Folder).cmp(&(a.kind == Kind::Folder));
        if folders != Ordering::Equal {
            return folders;
        }
    }
    let order = match by {
        // A kind is more than an entry knows (groups.rs).
        SortBy::Name | SortBy::Kind => Ordering::Equal,
        SortBy::Modified => a.modified.cmp(&b.modified),
        SortBy::Size => a.size.cmp(&b.size),
    }
    .then_with(|| natural(a.name.as_bytes(), b.name.as_bytes()));
    if ascending { order } else { order.reverse() }
}

/// Names compared as people read them: case folded (ASCII), runs of digits by value
/// ("file 9" before "file 10"), then by bytes so the order is total.
pub fn natural(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let (da, db) = (trim_zeros(&a[si..i]), trim_zeros(&b[sj..j]));
            let by_value = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
            if by_value != Ordering::Equal {
                return by_value;
            }
            continue;
        }
        let (x, y) = (a[i].to_ascii_lowercase(), b[j].to_ascii_lowercase());
        if x != y {
            return x.cmp(&y);
        }
        i += 1;
        j += 1;
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let start = digits
        .iter()
        .position(|&d| d != b'0')
        .unwrap_or(digits.len());
    &digits[start..]
}

/// Whether `name` contains `query` (case folded; the search field).
pub fn matches(name: &OsString, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    name.to_string_lossy()
        .to_lowercase()
        .contains(&query.to_lowercase())
}

/// `dir` joined with `name`.
pub fn child(dir: &Path, name: &OsString) -> PathBuf {
    dir.join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| e.name.to_string_lossy().into_owned())
            .collect()
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn natural_order() {
        let mut v = vec![
            "file 10", "File 9", "file 9", "a", "B", "file 010", "file 1",
        ];
        // Equal values (010 and 10) are ordered by their bytes: the order is total.
        v.sort_by(|a, b| natural(a.as_bytes(), b.as_bytes()));
        assert_eq!(
            v,
            [
                "a", "B", "file 1", "File 9", "file 9", "file 010", "file 10"
            ]
        );
        assert_eq!(natural(b"x", b"x"), Ordering::Equal);
    }

    #[test]
    fn reads_folders_first_hides_dot_names_and_survives_loops() {
        let dir = scratch("read");
        std::fs::create_dir(dir.join("Docs")).unwrap();
        std::fs::write(dir.join("b.txt"), b"hello").unwrap();
        std::fs::write(dir.join(".hidden"), b"").unwrap();
        // A link to itself, a dangling link and a link to a folder.
        std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).unwrap();
        std::os::unix::fs::symlink(dir.join("missing"), dir.join("gone")).unwrap();
        std::os::unix::fs::symlink(dir.join("Docs"), dir.join("docs link")).unwrap();
        let mut l = read(&dir, MAX_ENTRIES);
        assert!(!l.failed && !l.truncated);
        sort(&mut l.entries, SortBy::Name, true);
        assert_eq!(
            names(&l.entries),
            ["Docs", "docs link", "b.txt", "gone", "loop"]
        );
        let kinds: Vec<Kind> = l.entries.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Folder,
                Kind::Folder,
                Kind::File,
                Kind::Other,
                Kind::Other
            ]
        );
        assert_eq!(l.entries[2].size, 5);
        assert!(l.entries[1].link && l.entries[4].link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn caps_and_failures() {
        let dir = scratch("cap");
        for i in 0..20 {
            std::fs::write(dir.join(format!("f{i}")), b"").unwrap();
        }
        let l = read(&dir, 7);
        assert_eq!(l.entries.len(), 7);
        assert!(l.truncated);
        let l = read(&dir.join("nope"), 7);
        assert!(l.failed && l.entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hostile_names_are_kept_as_bytes() {
        use std::os::unix::ffi::OsStringExt;
        let dir = scratch("hostile");
        let bad = [
            b"\xff\xfe not utf-8".to_vec(),
            b"tab\there\nnewline".to_vec(),
            "\u{202e}gnp.exe".as_bytes().to_vec(),
            vec![b'x'; 255],
        ];
        for name in &bad {
            std::fs::write(dir.join(OsString::from_vec(name.clone())), b"").unwrap();
        }
        let l = read(&dir, MAX_ENTRIES);
        assert_eq!(l.entries.len(), bad.len());
        for name in &bad {
            assert!(
                l.entries
                    .iter()
                    .any(|e| e.name.as_bytes() == name.as_slice())
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_are_first_except_by_date() {
        let e = |name: &str, kind, size, modified| Entry {
            name: name.into(),
            kind,
            size,
            modified,
            mode: 0o644,
            uid: 0,
            link: false,
        };
        let mut v = vec![
            e("big", Kind::File, 900, 1),
            e("small", Kind::File, 10, 3),
            e("dir", Kind::Folder, 4096, 2),
        ];
        sort(&mut v, SortBy::Size, true);
        assert_eq!(names(&v), ["dir", "small", "big"]);
        sort(&mut v, SortBy::Size, false);
        assert_eq!(names(&v), ["dir", "big", "small"]);
        sort(&mut v, SortBy::Name, false);
        assert_eq!(names(&v), ["dir", "small", "big"]);
        sort(&mut v, SortBy::Modified, true);
        assert_eq!(names(&v), ["big", "dir", "small"]);
        sort(&mut v, SortBy::Modified, false);
        assert_eq!(names(&v), ["small", "dir", "big"]);
        assert!(matches(&"Budget 2026.ods".into(), "budget"));
        assert!(!matches(&"Budget".into(), "x"));
    }
}
