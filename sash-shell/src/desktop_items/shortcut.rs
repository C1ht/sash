// SPDX-License-Identifier: Apache-2.0

//! An app on the desktop (owner, 2026-12-15, docs/desktop-investigation.md, "Apps on
//! the desktop"): a small file that only names an installed app by its desktop file id
//! (`X-Sash-App=`). Opening it starts the installed app's own entry through the normal
//! launch path; nothing else in the file (an Exec line, a name, an icon) is ever read
//! or run. A `.desktop` file that names no installed app is a plain file.
//!
//! The file is the user's data, read with a size cap; a name or id from it is never
//! logged.

use std::{
    ffi::OsStr,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use crate::apps::Apps;

/// The key that names the app.
pub const KEY: &str = "X-Sash-App";
/// A shortcut is never read past this size (it is a few lines).
pub const MAX_FILE: u64 = 4096;

/// The shortcut's text for the installed app `id`: the id only (what the desktop
/// shows, its name and icon, comes from the installed entry).
pub fn text(id: &str) -> String {
    format!("[Desktop Entry]\nType=Link\n{KEY}={id}\n")
}

/// The app id a shortcut's `text` names, if it is one: the `[Desktop Entry]` group's
/// `X-Sash-App`, a valid desktop file id.
pub fn named_id(text: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == KEY
        {
            let id = value.trim();
            return crate::recents::valid_id(id).then(|| id.to_owned());
        }
    }
    None
}

/// The installed app the file at `path` (named `name`) stands for: only a regular file
/// named "*.desktop", at most MAX_FILE bytes, whose X-Sash-App is an installed app's
/// id. None for anything else (a plain file).
pub fn resolve(apps: &Apps, name: &OsStr, path: &Path) -> Option<String> {
    if !name.as_encoded_bytes().ends_with(b".desktop") {
        return None;
    }
    // Never opened unless it is a regular file of a shortcut's size (a pipe would
    // block the shell).
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    let id = named_id(std::str::from_utf8(&bytes).ok()?)?;
    apps.by_id(&id).map(|_| id)
}

/// Writes a shortcut to the installed app `index` into `dir`, named by its id (the
/// next free name if that is taken, never over anything). Returns its path.
pub fn add(dir: &Path, apps: &Apps, index: usize) -> std::io::Result<PathBuf> {
    let entry = apps
        .entries
        .get(index)
        .ok_or(std::io::ErrorKind::NotFound)?;
    if !crate::recents::valid_id(&entry.id) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let path = sash_files::ops::free_path(dir, OsStr::new(&entry.id), false)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::AlreadyExists))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)?;
    file.write_all(text(&entry.id).as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> Apps {
        let entry = |id: &str, name: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
            crate::desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        Apps::from_entries(vec![
            entry("foot.desktop", "Terminal"),
            entry("org.example.Other.desktop", "Other"),
        ])
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sash-shell-shortcut-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_shortcut_names_an_installed_app_and_nothing_else_counts() {
        let apps = apps();
        assert_eq!(
            named_id(&text("foot.desktop")).as_deref(),
            Some("foot.desktop")
        );
        // Another group's key, a bad id, a path: no app.
        assert_eq!(named_id("[Other]\nX-Sash-App=foot.desktop\n"), None);
        assert_eq!(named_id("[Desktop Entry]\nX-Sash-App=../evil\n"), None);
        assert_eq!(
            named_id("[Desktop Entry]\nX-Sash-App=/usr/bin/x.desktop\n"),
            None
        );
        let dir = scratch("resolve");
        // Its Exec line is never what runs: the installed entry is.
        let real = dir.join("foot.desktop");
        std::fs::write(
            &real,
            "[Desktop Entry]\nType=Application\nExec=/bin/false --evil\nX-Sash-App=foot.desktop\n",
        )
        .unwrap();
        assert_eq!(
            resolve(&apps, OsStr::new("foot.desktop"), &real).as_deref(),
            Some("foot.desktop")
        );
        // A launcher of its own (an Exec, no installed app named): a plain file.
        let fake = dir.join("evil.desktop");
        std::fs::write(
            &fake,
            "[Desktop Entry]\nType=Application\nName=Evil\nExec=/bin/false\n",
        )
        .unwrap();
        assert_eq!(resolve(&apps, OsStr::new("evil.desktop"), &fake), None);
        // Naming an app that is not installed: a plain file.
        let gone = dir.join("gone.desktop");
        std::fs::write(&gone, text("org.example.Gone.desktop")).unwrap();
        assert_eq!(resolve(&apps, OsStr::new("gone.desktop"), &gone), None);
        // Not named *.desktop, or too large: a plain file.
        let other = dir.join("notes.txt");
        std::fs::write(&other, text("foot.desktop")).unwrap();
        assert_eq!(resolve(&apps, OsStr::new("notes.txt"), &other), None);
        let big = dir.join("big.desktop");
        let mut t = text("foot.desktop");
        t.push_str(&"#".repeat(MAX_FILE as usize));
        std::fs::write(&big, t).unwrap();
        assert_eq!(resolve(&apps, OsStr::new("big.desktop"), &big), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_writes_a_shortcut_and_never_overwrites() {
        let apps = apps();
        let dir = scratch("add");
        let first = add(&dir, &apps, 1).expect("added");
        assert_eq!(first, dir.join("org.example.Other.desktop"));
        let second = add(&dir, &apps, 1).expect("added again");
        assert_eq!(second, dir.join("org.example.Other 2.desktop"));
        for path in [&first, &second] {
            let name = path.file_name().unwrap();
            assert_eq!(
                resolve(&apps, name, path).as_deref(),
                Some("org.example.Other.desktop")
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
