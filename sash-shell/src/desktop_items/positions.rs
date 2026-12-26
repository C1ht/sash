// SPDX-License-Identifier: Apache-2.0

//! Where the desktop's items were put (owner, 2026-12-15: option (b) of
//! docs/desktop-investigation.md): a keyed hash of each name, never the name, with its
//! cell, in a file of mode 0600 under ~/.local/state/sash/ (the directory 0700),
//! written through a temporary file and a rename. The key is random, made once per
//! user from /dev/urandom and kept in the same file, so the hashes say nothing about
//! the names to anyone without the file, and nothing that is not on the desktop can be
//! looked up in it either way.
//!
//! The hash is SipHash-2-4 (sash_ui::keyed, which Files' remembered views use too).

use std::{
    collections::HashMap,
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use super::grid::Cell;
pub(crate) use sash_ui::keyed::{hex, new_key, siphash24, unhex};

/// The file's name in the shell's state directory.
pub const FILE: &str = "desktop";
/// The file is never read past this size.
const MAX_FILE: u64 = 256 * 1024;
/// Positions kept at most (the cells of a 5120 x 1440 output many times over).
pub const MAX_KEPT: usize = 4181;

/// The remembered cells, by keyed hash of the name.
pub struct Positions {
    key: [u8; 16],
    cells: HashMap<u64, Cell>,
    /// Where they are kept (None: nowhere; tests and a session without a home).
    path: Option<PathBuf>,
    changed: bool,
    /// Writes the file on the shell's state-writer thread (the real shell): a synced
    /// write on a busy disk held the main loop for 3.5 s (owner's log, 2026-12-19).
    /// None: written at once (tests).
    saver: Option<crate::recents::Saver>,
}

/// Never the key or the hashes.
impl std::fmt::Debug for Positions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Positions({} kept)", self.cells.len())
    }
}

impl Positions {
    /// Nothing remembered and nothing kept (tests; the setting off).
    pub fn none() -> Self {
        Self {
            key: [0; 16],
            cells: HashMap::new(),
            path: None,
            changed: false,
            saver: None,
        }
    }

    /// Reads `path`; a missing or broken file starts afresh with a new key (written
    /// with the first change). Without a random key nothing is kept.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::metadata(path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= MAX_FILE)
            .and_then(|_| sash_ui::plain::read_text(path, MAX_FILE).ok());
        if let Some(parsed) = text.as_deref().and_then(Self::parse) {
            return Self {
                path: Some(path.to_path_buf()),
                ..parsed
            };
        }
        match new_key() {
            Some(key) => Self {
                key,
                cells: HashMap::new(),
                path: Some(path.to_path_buf()),
                changed: true,
                saver: None,
            },
            None => Self::none(),
        }
    }

    /// The file's text: "key HEX", then "HASH COL ROW" per line. None without a valid
    /// key; bad lines are skipped.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let key = lines
            .next()?
            .strip_prefix("key ")
            .and_then(unhex)
            .and_then(|k| <[u8; 16]>::try_from(k).ok())?;
        let mut cells = HashMap::new();
        for line in lines.take(MAX_KEPT) {
            let mut parts = line.split(' ');
            let (Some(hash), Some(col), Some(row), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(hash), Ok(col), Ok(row)) = (
                u64::from_str_radix(hash, 16),
                col.parse::<u16>(),
                row.parse::<u16>(),
            ) else {
                continue;
            };
            cells.insert(hash, Cell::new(col, row));
        }
        Some(Self {
            key,
            cells,
            path: None,
            changed: false,
            saver: None,
        })
    }

    fn text(&self) -> String {
        let mut entries: Vec<(&u64, &Cell)> = self.cells.iter().collect();
        entries.sort();
        let mut out = format!("key {}\n", hex(&self.key));
        for (hash, cell) in entries {
            out.push_str(&format!("{hash:016x} {} {}\n", cell.col, cell.row));
        }
        out
    }

    fn hash(&self, name: &OsStr) -> u64 {
        siphash24(&self.key, name.as_bytes())
    }

    /// Where the item of this name was put.
    pub fn get(&self, name: &OsStr) -> Option<Cell> {
        self.cells.get(&self.hash(name)).copied()
    }

    /// Remembers where the item of this name is.
    pub fn set(&mut self, name: &OsStr, cell: Cell) {
        let hash = self.hash(name);
        if self.cells.insert(hash, cell) != Some(cell) {
            self.changed = true;
        }
    }

    /// Keeps only the items of these names (the folder's items now).
    pub fn keep_only<'a>(&mut self, names: impl Iterator<Item = &'a OsStr>) {
        let keep: std::collections::HashSet<u64> = names.map(|n| self.hash(n)).collect();
        let before = self.cells.len();
        self.cells.retain(|h, _| keep.contains(h));
        if self.cells.len() != before {
            self.changed = true;
        }
    }

    /// From now on the file is written on a thread of its own (the real shell).
    pub fn write_in_background(&mut self) {
        self.saver
            .get_or_insert_with(crate::recents::Saver::default);
    }

    /// Writes the file if something changed (once per change; a failure is one line on
    /// stderr, never a name or a path).
    pub fn save(&mut self) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        let Some(path) = &self.path else {
            return;
        };
        if self.saver.is_some() {
            let (path, text) = (path.clone(), self.text());
            if let Some(saver) = &mut self.saver {
                saver.save(path, text);
            }
            return;
        }
        if let Err(err) = crate::recents::write_private(path, &self.text()) {
            eprintln!("sash-shell: the desktop's positions were not saved: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sash-shell-positions-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn positions_are_kept_as_keyed_hashes_never_names() {
        let dir = scratch("hashes");
        let path = dir.join(FILE);
        let marker = OsStr::new("Marker-Zebra-Holiday-Plan.txt");
        let mut p = Positions::load(&path);
        p.set(marker, Cell::new(3, 1));
        p.set(OsStr::new("Other"), Cell::new(0, 0));
        p.save();
        let bytes = std::fs::read(&path).expect("written");
        let text = String::from_utf8(bytes.clone()).expect("text");
        assert!(!text.contains("Marker"), "no name in the file");
        assert!(!text.contains("Zebra"), "no part of a name in the file");
        assert!(
            !bytes.windows(5).any(|w| w == b"Other"),
            "no other name either"
        );
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dmode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700);
        // Read back: the same cells for the same names, nothing for others.
        let q = Positions::load(&path);
        assert_eq!(q.get(marker), Some(Cell::new(3, 1)));
        assert_eq!(q.get(OsStr::new("Other")), Some(Cell::new(0, 0)));
        assert_eq!(q.get(OsStr::new("Unknown")), None);
        // Debug shows neither the key nor the hashes.
        assert_eq!(format!("{q:?}"), "Positions(2 kept)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_user_has_their_own_key() {
        let (a, b) = (scratch("key-a"), scratch("key-b"));
        let mut p = Positions::load(&a.join(FILE));
        let mut q = Positions::load(&b.join(FILE));
        p.set(OsStr::new("same"), Cell::new(1, 1));
        q.set(OsStr::new("same"), Cell::new(1, 1));
        p.save();
        q.save();
        let ta = std::fs::read_to_string(a.join(FILE)).unwrap();
        let tb = std::fs::read_to_string(b.join(FILE)).unwrap();
        assert_ne!(ta, tb, "different keys, different hashes");
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn a_broken_file_starts_afresh_and_bad_lines_are_skipped() {
        assert!(Positions::parse("nonsense").is_none());
        assert!(Positions::parse("key 0011").is_none());
        let key = "00".repeat(16);
        let p = Positions::parse(&format!(
            "key {key}\nzz 1 2\n00000000000000ff 1\n0000000000000001 2 3\n"
        ))
        .expect("parsed");
        assert_eq!(p.cells.len(), 1);
        assert_eq!(p.cells.get(&1), Some(&Cell::new(2, 3)));
    }

    #[test]
    fn items_gone_are_forgotten() {
        let mut p = Positions::none();
        p.set(OsStr::new("a"), Cell::new(0, 0));
        p.set(OsStr::new("b"), Cell::new(0, 1));
        p.keep_only([OsStr::new("b")].into_iter());
        assert_eq!(p.get(OsStr::new("a")), None);
        assert_eq!(p.get(OsStr::new("b")), Some(Cell::new(0, 1)));
    }
}
