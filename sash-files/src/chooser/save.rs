// SPDX-License-Identifier: Apache-2.0

//! Save and SaveFiles (owner, 2026-12-18; docs/file-chooser-investigation.md, step C3):
//! the checks on a name typed in the dialog's name field (and on the names an app
//! gives SaveFiles), the part of a name the field selects at the start (the name
//! without its extension), and the unique names SaveFiles gives without asking when a
//! name is already taken in the folder or earlier in the same call.
//!
//! Names are the user's data or client text: nothing here logs, prints or keeps them
//! (the problems carry no content).

use std::collections::HashSet;

use super::wire::MAX_NAME;

/// How many numbered names SaveFiles tries for one name ("name (2).ext" up to this):
/// more than the names of one call (wire::MAX_FILES), so a call's own clashes never
/// run out.
pub const MAX_TRIES: u32 = 9999;

/// Why a name cannot be used (no content in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Dots,
    Slash,
    Nul,
    TooLong,
}

impl NameProblem {
    /// The reason the dialog shows (docs/design.md, "FILE DIALOG", C3; PROPOSAL).
    pub fn text(self) -> &'static str {
        match self {
            NameProblem::Empty => "Type a name",
            NameProblem::Dots => "\".\" and \"..\" cannot be names",
            NameProblem::Slash => "A name cannot contain \"/\"",
            NameProblem::Nul => "A name cannot contain a null character",
            NameProblem::TooLong => "The name is too long (at most 255 bytes)",
        }
    }
}

/// Whether `name` (bytes, as the file system takes them) can name a file in a folder:
/// not empty, not "." or "..", no "/" and no NUL, at most MAX_NAME bytes.
pub fn check_name(name: &[u8]) -> Result<(), NameProblem> {
    if name.is_empty() {
        Err(NameProblem::Empty)
    } else if name == b"." || name == b".." {
        Err(NameProblem::Dots)
    } else if name.contains(&b'/') {
        Err(NameProblem::Slash)
    } else if name.contains(&0) {
        Err(NameProblem::Nul)
    } else if name.len() > MAX_NAME {
        Err(NameProblem::TooLong)
    } else {
        Ok(())
    }
}

/// Where a name's extension starts (its last dot), if it has one: a dot at the start
/// (".bashrc") or at the end ("notes.") is not one.
fn extension_at(name: &[u8]) -> Option<usize> {
    name.iter()
        .rposition(|&c| c == b'.')
        .filter(|&i| i > 0 && i + 1 < name.len())
}

/// The bytes the name field selects at the start: the name without its extension
/// ("Report" of "Report.odt"; all of ".bashrc" and of "README").
pub fn stem_len(name: &str) -> usize {
    extension_at(name.as_bytes()).unwrap_or(name.len())
}

/// The `n`th name for `name`: the name itself for 1, then "stem (n).ext" (or
/// "name (n)" with no extension), within MAX_NAME bytes by shortening the stem (never
/// cutting a UTF-8 character of a UTF-8 name).
pub fn numbered(name: &[u8], n: u32) -> Vec<u8> {
    if n <= 1 {
        return name.to_vec();
    }
    let (stem, ext) = match extension_at(name) {
        Some(i) => name.split_at(i),
        None => (name, &name[name.len()..]),
    };
    let suffix = format!(" ({n})");
    let room = MAX_NAME.saturating_sub(suffix.len() + ext.len());
    let mut stem = &stem[..stem.len().min(room)];
    if std::str::from_utf8(name).is_ok() {
        while std::str::from_utf8(stem).is_err() {
            stem = &stem[..stem.len() - 1];
        }
    }
    let mut out = stem.to_vec();
    out.extend_from_slice(suffix.as_bytes());
    out.extend_from_slice(ext);
    out
}

/// SaveFiles' names in order: each as asked when it is free, else the first free
/// numbered name. A name is taken when `taken` says so (something in the folder has
/// it) or an earlier name of the same call got it. None when one name finds no free
/// name within MAX_TRIES.
pub fn unique_names(names: &[Vec<u8>], taken: impl Fn(&[u8]) -> bool) -> Option<Vec<Vec<u8>>> {
    let mut given: HashSet<Vec<u8>> = HashSet::new();
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let free = (1..=MAX_TRIES)
            .map(|n| numbered(name, n))
            .find(|candidate| !given.contains(candidate) && !taken(candidate))?;
        given.insert(free.clone());
        out.push(free);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn names_are_checked_with_a_reason() {
        assert_eq!(check_name(b""), Err(NameProblem::Empty));
        assert_eq!(check_name(b"."), Err(NameProblem::Dots));
        assert_eq!(check_name(b".."), Err(NameProblem::Dots));
        assert_eq!(check_name(b"a/b"), Err(NameProblem::Slash));
        assert_eq!(check_name(b"/"), Err(NameProblem::Slash));
        assert_eq!(check_name(b"a\0b"), Err(NameProblem::Nul));
        assert_eq!(check_name(&[b'a'; MAX_NAME + 1]), Err(NameProblem::TooLong));
        assert_eq!(check_name(&[b'a'; MAX_NAME]), Ok(()));
        for ok in [
            &b"..."[..],
            b".hidden",
            b"a b",
            b"\xff\xfe",
            "Æble.txt".as_bytes(),
        ] {
            assert_eq!(check_name(ok), Ok(()));
        }
    }

    #[test]
    fn the_stem_leaves_the_extension_out() {
        assert_eq!(stem_len("Report.odt"), 6);
        assert_eq!(stem_len("archive.tar.gz"), "archive.tar".len());
        assert_eq!(stem_len(".bashrc"), 7);
        assert_eq!(stem_len("README"), 6);
        assert_eq!(stem_len("notes."), 6);
        assert_eq!(stem_len("Æble.txt"), "Æble".len());
        assert_eq!(stem_len(""), 0);
    }

    #[test]
    fn numbered_names() {
        assert_eq!(numbered(b"a.txt", 1), b"a.txt");
        assert_eq!(numbered(b"a.txt", 2), b"a (2).txt");
        assert_eq!(numbered(b"README", 3), b"README (3)");
        assert_eq!(numbered(b".bashrc", 2), b".bashrc (2)");
        assert_eq!(numbered(b"x.tar.gz", 2), b"x.tar (2).gz");
        let long = format!("{}.txt", "æ".repeat(200));
        let n = numbered(long.as_bytes(), 9999);
        assert!(n.len() <= MAX_NAME);
        let n = String::from_utf8(n).expect("still UTF-8");
        assert!(n.ends_with(" (9999).txt"));
    }

    #[test]
    fn clashes_in_the_folder_and_in_the_call_get_numbers() {
        let names: Vec<Vec<u8>> = ["a.txt", "b.txt", "a.txt", "a (2).txt", "c"]
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect();
        let on_disk = [&b"b.txt"[..], b"c", b"c (2)"];
        let got = unique_names(&names, |n| on_disk.contains(&n)).unwrap();
        let got: Vec<&str> = got
            .iter()
            .map(|n| std::str::from_utf8(n).unwrap())
            .collect();
        assert_eq!(
            got,
            ["a.txt", "b (2).txt", "a (2).txt", "a (2) (2).txt", "c (3)"]
        );
        // Nothing free: None.
        assert!(unique_names(&names[..1], |_| true).is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Whatever the names and the folder hold: one name per name in order, each
        /// valid, all different, none taken in the folder, and a name kept as asked
        /// whenever it was free and not given before.
        #[test]
        fn unique_names_are_unique_and_free(
            names in proptest::collection::vec("[ab]{1,2}(\\.[xy])?( \\(2\\))?", 1..24),
            disk in proptest::collection::vec("[ab]{1,2}(\\.[xy])?( \\([23]\\))?", 0..24),
        ) {
            let names: Vec<Vec<u8>> = names.into_iter().map(String::into_bytes).collect();
            let disk: HashSet<Vec<u8>> = disk.into_iter().map(String::into_bytes).collect();
            let got = unique_names(&names, |n| disk.contains(n)).unwrap();
            prop_assert_eq!(got.len(), names.len());
            let mut seen = HashSet::new();
            for (i, (asked, given)) in names.iter().zip(&got).enumerate() {
                prop_assert!(check_name(given).is_ok());
                prop_assert!(!disk.contains(given));
                prop_assert!(seen.insert(given.clone()), "given twice");
                if !disk.contains(asked) && !got[..i].contains(asked) {
                    prop_assert_eq!(given, asked, "a free name is kept");
                }
            }
        }
    }
}
