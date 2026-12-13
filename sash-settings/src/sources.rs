// SPDX-License-Identifier: Apache-2.0

//! What the pickers offer: keyboard layouts from xkb's list, wallpapers found on disk.
//! File names are shown as client text (they can hold anything) and never printed.

use std::path::{Path, PathBuf};

use sash_text::ClientText;

/// xkb's layout list (Debian: xkb-data).
const XKB_LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";
/// The list is never read past this size.
const MAX_LIST: u64 = 1024 * 1024;
/// Wallpapers looked for at most, and how deep.
const MAX_WALLPAPERS: usize = 96;
const MAX_DEPTH: usize = 3;

/// A keyboard layout: its xkb name and description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub code: String,
    pub description: String,
}

/// The "! layout" section of an evdev.lst file.
pub fn parse_layouts(text: &str) -> Vec<Layout> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(section) = line.strip_prefix("! ") {
            inside = section.trim() == "layout";
            continue;
        }
        if !inside {
            continue;
        }
        let line = line.trim();
        let Some((code, description)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let valid = !code.is_empty()
            && code.len() <= 16
            && code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if valid {
            out.push(Layout {
                code: code.to_owned(),
                description: description.trim().to_owned(),
            });
        }
    }
    out
}

pub fn layouts() -> Vec<Layout> {
    match std::fs::metadata(XKB_LIST) {
        Ok(m) if m.len() <= MAX_LIST => std::fs::read_to_string(XKB_LIST)
            .map(|t| parse_layouts(&t))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A wallpaper file: its path and the name shown.
pub struct Wallpaper {
    pub path: String,
    pub name: ClientText,
}

/// The pictures a wallpaper can be (JPEG, PNG and SVG): first the user's own, in
/// ~/Pictures and ~/Downloads, newest first; then the system's, in
/// /usr/share/backgrounds and /usr/share/wallpapers, by path. At most MAX_WALLPAPERS,
/// MAX_DEPTH deep; links are not followed.
pub fn wallpapers() -> Vec<Wallpaper> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let own: Vec<PathBuf> = home
        .map(|h| vec![h.join("Pictures"), h.join("Downloads")])
        .unwrap_or_default();
    let system = [
        PathBuf::from("/usr/share/backgrounds"),
        PathBuf::from("/usr/share/wallpapers"),
    ];
    wallpapers_in(&own, &system)
}

/// `wallpapers` over the given folders (tests).
pub fn wallpapers_in(own: &[PathBuf], system: &[PathBuf]) -> Vec<Wallpaper> {
    let mut mine = Vec::new();
    for root in own {
        walk(root, 0, &mut mine);
    }
    let modified = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH)
    };
    let mut mine: Vec<(std::time::SystemTime, PathBuf)> =
        mine.into_iter().map(|p| (modified(&p), p)).collect();
    mine.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut theirs = Vec::new();
    for root in system {
        walk(root, 0, &mut theirs);
    }
    theirs.sort();
    let mut found: Vec<PathBuf> = mine.into_iter().map(|(_, p)| p).collect();
    found.extend(theirs);
    let mut seen = std::collections::HashSet::new();
    found.retain(|p| seen.insert(p.clone()));
    found
        .into_iter()
        .filter_map(|p| {
            let path = p.to_str()?.to_owned();
            // The settings protocol takes paths without control characters.
            if path.chars().any(char::is_control) {
                return None;
            }
            let name = ClientText::new(p.file_name()?.to_string_lossy().as_bytes());
            Some(Wallpaper { path, name })
        })
        .take(MAX_WALLPAPERS)
        .collect()
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_WALLPAPERS * 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // file_type does not follow links: a link is neither a dir nor a file here.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, depth + 1, out);
        } else if kind.is_file() {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if sash_ui::wallpaper::is_picture(&lower) {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_section() {
        let text = "! model\n  pc105 Generic\n! layout\n  us   English (US)\n  dk  Danish\n  BAD Nope\n! variant\n  intl us: International\n";
        let l = parse_layouts(text);
        assert_eq!(
            l,
            vec![
                Layout {
                    code: "us".into(),
                    description: "English (US)".into()
                },
                Layout {
                    code: "dk".into(),
                    description: "Danish".into()
                },
            ]
        );
    }
}

#[cfg(test)]
mod wallpaper_tests {
    use super::*;

    #[test]
    fn own_pictures_first_newest_first_then_the_systems() {
        let root = std::env::temp_dir().join(format!("sash-wallpapers-{}", std::process::id()));
        let (pics, sys) = (root.join("Pictures"), root.join("system"));
        std::fs::create_dir_all(pics.join("trip")).unwrap();
        std::fs::create_dir_all(&sys).unwrap();
        // Modification times set outright (a coarse-timestamp filesystem cannot swap
        // the order).
        let write = |p: PathBuf, secs: u64| {
            std::fs::write(&p, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        write(sys.join("b.png"), 3_000);
        write(sys.join("a.svg"), 1_000);
        write(sys.join("notes.txt"), 1_000);
        write(pics.join("old.JPG"), 1_000_000);
        write(pics.join("trip").join("new.jpeg"), 2_000_000);
        let found: Vec<String> =
            wallpapers_in(std::slice::from_ref(&pics), std::slice::from_ref(&sys))
                .into_iter()
                .map(|w| w.path)
                .collect();
        let want: Vec<String> = [
            pics.join("trip/new.jpeg"),
            pics.join("old.JPG"),
            sys.join("a.svg"),
            sys.join("b.png"),
        ]
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
        assert_eq!(found, want);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
