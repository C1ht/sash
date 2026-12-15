// SPDX-License-Identifier: Apache-2.0

//! The sidebar's folder (X2, docs/design.md "TEXT EDITOR"): the open file's folder as a
//! tree, read one folder at a time when it is shown or opened. Hidden entries are left
//! out; at most `MAX_ENTRIES` a folder. Names are the user's: shown, never logged.

use std::path::{Path, PathBuf};

/// At most this many entries of one folder are listed (the rest are left out).
pub const MAX_ENTRIES: usize = 500;
/// Folders deeper than this under the root are not opened.
pub const MAX_DEPTH: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
}

/// The entries of `dir`: folders first, then files, each by name (case ignored); a
/// folder that cannot be read lists nothing. A link to a folder counts as a folder.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = e.path();
            let dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
            Some(Entry { path, name, dir })
        })
        .take(MAX_ENTRIES)
        .collect();
    out.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_hidden_left_out_and_capped() {
        let dir = std::env::temp_dir().join(format!("sash-editor-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("zeta")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        for name in ["b.md", "A.txt", ".hidden"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let names: Vec<_> = list(&dir).into_iter().map(|e| (e.name, e.dir)).collect();
        assert_eq!(
            names,
            [
                ("zeta".to_owned(), true),
                ("A.txt".to_owned(), false),
                ("b.md".to_owned(), false)
            ]
        );
        for k in 0..MAX_ENTRIES + 20 {
            std::fs::write(dir.join(format!("f{k}")), "").unwrap();
        }
        assert_eq!(list(&dir).len(), MAX_ENTRIES);
        assert!(list(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
