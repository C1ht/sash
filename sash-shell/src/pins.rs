// SPDX-License-Identifier: Apache-2.0

//! The apps pinned to the dock, in dock order (owner, 2026-12-12): desktop file ids,
//! one per line, in `$XDG_STATE_HOME/sash/pinned` (default
//! `~/.local/state/sash/pinned`), mode 0600, written through a temporary file and a
//! rename, like Recent. Not a setting (the closed settings list is unchanged). No file
//! yet: the fixed default list (apps.rs). A file that does not parse, or a line that
//! is not a desktop file id, is skipped; an empty file means nothing is pinned.

use std::path::Path;

use crate::recents::{valid_id, write_private};

/// Pins kept, at most.
pub const MAX_PINS: usize = 34;
/// The file is never read past this size.
const MAX_FILE: u64 = 16 * 1024;

/// The file's name in the shell's state directory.
pub const FILE: &str = "pinned";

/// Parses the file: valid ids, once each, in order.
pub fn parse(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let id = line.trim();
        if valid_id(id) && !out.iter().any(|o| o == id) && out.len() < MAX_PINS {
            out.push(id.to_owned());
        }
    }
    out
}

/// The saved pins, or None when there is no file (the default list applies).
pub fn load(path: &Path) -> Option<Vec<String>> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE {
        return Some(Vec::new());
    }
    Some(
        sash_ui::plain::read_text(path, MAX_FILE)
            .map(|t| parse(&t))
            .unwrap_or_default(),
    )
}

pub fn save(path: &Path, ids: &[String]) -> std::io::Result<()> {
    write_private(path, &text(ids))
}

/// The text `save` writes.
pub fn text(ids: &[String]) -> String {
    ids.iter()
        .filter(|id| valid_id(id))
        .take(MAX_PINS)
        .map(|id| format!("{id}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn parse_keeps_valid_ids_once_in_order() {
        let text = "foot.desktop\n../../etc/passwd\nfirefox.desktop\nfoot.desktop\n\
                    not an id\n  org.gnome.Nautilus.desktop  \n";
        assert_eq!(
            parse(text),
            [
                "foot.desktop",
                "firefox.desktop",
                "org.gnome.Nautilus.desktop"
            ]
        );
        let many: String = (0..100).map(|i| format!("a{i}.desktop\n")).collect();
        assert_eq!(parse(&many).len(), MAX_PINS);
    }

    #[test]
    fn saved_with_mode_0600_and_missing_means_default() {
        let dir = std::env::temp_dir().join(format!("sash-pins-{}", std::process::id()));
        let path = dir.join("sash").join(FILE);
        assert_eq!(load(&path), None, "no file: the default list");
        let ids = vec!["foot.desktop".to_owned(), "firefox.desktop".to_owned()];
        save(&path, &ids).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(load(&path), Some(ids));
        save(&path, &[]).unwrap();
        assert_eq!(load(&path), Some(Vec::new()), "empty: nothing pinned");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
