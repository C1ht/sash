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
const MAX_WALLPAPERS: usize = 48;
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

/// PNG and SVG files under /usr/share/backgrounds, /usr/share/wallpapers and
/// ~/Pictures (at most MAX_WALLPAPERS, MAX_DEPTH deep, by path).
pub fn wallpapers() -> Vec<Wallpaper> {
    let mut roots = vec![
        PathBuf::from("/usr/share/backgrounds"),
        PathBuf::from("/usr/share/wallpapers"),
    ];
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        roots.push(home.join("Pictures"));
    }
    let mut found = Vec::new();
    for root in roots {
        walk(&root, 0, &mut found);
    }
    found.sort();
    found.dedup();
    found
        .into_iter()
        .take(MAX_WALLPAPERS)
        .filter_map(|p| {
            let path = p.to_str()?.to_owned();
            // The settings protocol takes paths without control characters.
            if path.chars().any(char::is_control) {
                return None;
            }
            let name = ClientText::new(p.file_name()?.to_string_lossy().as_bytes());
            Some(Wallpaper { path, name })
        })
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
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, depth + 1, out);
        } else if kind.is_file() {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".png") || lower.ends_with(".svg") {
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
