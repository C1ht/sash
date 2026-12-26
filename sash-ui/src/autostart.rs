// SPDX-License-Identifier: Apache-2.0

//! Startup apps: the XDG Autostart spec (owner, 2026-12-13, "A comprehensive
//! Settings"). Entries are `.desktop` files in `$XDG_CONFIG_HOME/autostart` (the
//! user's) and `<each of $XDG_CONFIG_DIRS>/autostart` (the system's, default
//! /etc/xdg/autostart). A user file overrides a system file of the same name, and
//! `Hidden=true` turns an entry off. sash-shell starts the enabled entries shown in
//! "Sash" at login; Settings lists them, turns them on and off, adds and removes them.
//!
//! Names and commands come from files anyone may have written: names are client
//! text, nothing is logged.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use crate::{
    desktop::{DesktopEntry, MAX_FILE_BYTES, ParseError, parse},
    user_files::{config_home, write_atomically},
};

/// The desktop name entries are matched against (OnlyShowIn, NotShowIn).
pub const DESKTOP: &str = "Sash";
/// Files read from each folder at most.
pub const MAX_PER_FOLDER: usize = 64;

/// One startup app as the session sees it.
#[derive(Debug)]
pub struct Startup {
    /// The file name, e.g. `backup.desktop`.
    pub id: String,
    /// The user's entry when it is readable, else the system's (for its name).
    pub entry: DesktopEntry,
    pub enabled: bool,
    /// The user has a file of that name (their own entry or an override).
    pub user_file: bool,
    /// The system's file of that name, if there is one.
    pub system_file: Option<PathBuf>,
}

/// The user's folder and the system's, most important first.
pub fn folders() -> (Option<PathBuf>, Vec<PathBuf>) {
    let user = config_home().map(|c| c.join("autostart"));
    let dirs = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let system = dirs
        .split(':')
        .filter(|d| d.starts_with('/'))
        .map(|d| Path::new(d).join("autostart"))
        .collect();
    (user, system)
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    // (A pipe there would hold the shell at login.)
    crate::plain::read(path, MAX_FILE_BYTES as u64).ok()
}

/// The `.desktop` files of one folder (not its subfolders), by name.
fn folder(
    dir: &Path,
    locale: &str,
) -> BTreeMap<String, (PathBuf, Result<DesktopEntry, ParseError>)> {
    let mut out = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if out.len() >= MAX_PER_FOLDER {
            break;
        }
        let Some(id) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if !id.ends_with(".desktop") || !path.is_file() {
            continue;
        }
        let Some(bytes) = read_capped(&path) else {
            continue;
        };
        let parsed = match parse(&bytes, &id, locale, Some(&path)) {
            // A file that only says Hidden=true (other desktops write such overrides)
            // turns the entry off like a full one.
            Err(_) if says_hidden(&bytes) => Err(ParseError::Hidden),
            other => other,
        };
        out.insert(id, (path, parsed));
    }
    out
}

/// Whether a desktop file's main group has `Hidden=true`, read line by line.
fn says_hidden(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "Hidden"
        {
            return v.trim() == "true";
        }
    }
    false
}

/// Every startup app shown in Sash, by file name: the user's folder over the
/// system's, earlier system folders over later ones.
pub fn list(user: Option<&Path>, system: &[PathBuf], locale: &str) -> Vec<Startup> {
    let mut systems: BTreeMap<String, (PathBuf, Result<DesktopEntry, ParseError>)> =
        BTreeMap::new();
    for dir in system {
        for (id, found) in folder(dir, locale) {
            systems.entry(id).or_insert(found);
        }
    }
    let mut users = user.map(|u| folder(u, locale)).unwrap_or_default();
    let ids: Vec<String> = users.keys().chain(systems.keys()).cloned().collect();
    let mut out: Vec<Startup> = Vec::new();
    for id in ids {
        if out.iter().any(|s| s.id == id) {
            continue;
        }
        let system = systems.remove(&id);
        let system_file = system.as_ref().map(|(p, _)| p.clone());
        let system_entry = system.and_then(|(_, r)| r.ok());
        let (entry, enabled, user_file) = match users.remove(&id) {
            Some((_, Ok(e))) => {
                let on = !e.hidden;
                (Some(e), on, true)
            }
            // A user file that only turns the entry off: the system's name is shown.
            Some((_, Err(ParseError::Hidden))) => (system_entry, false, true),
            // An unreadable user file overrides the system's: nothing starts.
            Some((_, Err(_))) => (None, false, true),
            None => {
                let on = system_entry.as_ref().is_some_and(|e| !e.hidden);
                (system_entry, on, false)
            }
        };
        let Some(entry) = entry else { continue };
        if !entry.shown_in(&[DESKTOP]) {
            continue;
        }
        out.push(Startup {
            id,
            entry,
            enabled,
            user_file,
            system_file,
        });
    }
    out
}

/// The entries to start at login: enabled, and their TryExec found.
pub fn to_start<'a>(list: &'a [Startup], path_var: Option<&str>) -> Vec<&'a DesktopEntry> {
    list.iter()
        .filter(|s| s.enabled && s.entry.try_exec_ok(path_var))
        .map(|s| &s.entry)
        .collect()
}

/// `text` (a desktop file) with `key=value` in its [Desktop Entry] group: an existing
/// line replaced, else added under the group's header. Everything else is kept.
pub fn with_key(text: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let line = format!("{key}={value}");
    match lines.iter().position(|l| l.trim() == "[Desktop Entry]") {
        Some(header) => {
            let end = lines[header + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |p| header + 1 + p);
            let found = lines[header + 1..end]
                .iter()
                .position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == key));
            match found {
                Some(p) => lines[header + 1 + p] = line,
                None => lines.insert(header + 1, line),
            }
        }
        None => {
            lines.insert(0, line);
            lines.insert(0, "[Desktop Entry]".to_owned());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn user_path(user: &Path, id: &str) -> io::Result<PathBuf> {
    let valid = id.ends_with(".desktop") && !id.contains('/') && !id.starts_with('.');
    if valid {
        Ok(user.join(id))
    } else {
        Err(io::Error::from(io::ErrorKind::InvalidInput))
    }
}

/// Turns a startup app on or off: the user's file gets `Hidden=`, made from the
/// system's file when the user has none.
pub fn set_enabled(user: &Path, startup: &Startup, on: bool) -> io::Result<()> {
    let path = user_path(user, &startup.id)?;
    let base = if startup.user_file {
        read_capped(&path)
    } else {
        startup.system_file.as_deref().and_then(read_capped)
    }
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let text = String::from_utf8(base).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    let value = if on { "false" } else { "true" };
    write_atomically(&path, with_key(&text, "Hidden", value).as_bytes())
}

/// Whether `app` can be added to the startup apps `list`: an app the launcher shows, read
/// from a file (the entries Sash has built in have none to copy), not in the list yet.
/// Settings and the System monitor offer the same apps by it.
pub fn can_add(app: &DesktopEntry, list: &[Startup]) -> bool {
    !app.no_display && app.source().is_some() && list.iter().all(|s| s.id != app.id)
}

/// Adds an installed app as a startup app: a copy of its desktop file, turned on.
pub fn add(user: &Path, app: &DesktopEntry) -> io::Result<()> {
    let path = user_path(user, &app.id)?;
    let source = app
        .source()
        .and_then(read_capped)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let text =
        String::from_utf8(source).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    write_atomically(&path, with_key(&text, "Hidden", "false").as_bytes())
}

/// Removes the user's own startup app (no system file of that name), giving back its
/// bytes for Undo.
pub fn remove(user: &Path, startup: &Startup) -> io::Result<Vec<u8>> {
    if startup.system_file.is_some() || !startup.user_file {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let path = user_path(user, &startup.id)?;
    let bytes = read_capped(&path).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    fs::remove_file(&path)?;
    Ok(bytes)
}

/// Undo of `remove`.
pub fn restore(user: &Path, id: &str, bytes: &[u8]) -> io::Result<()> {
    write_atomically(&user_path(user, id)?, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "[Desktop Entry]\nType=Application\nExec=/usr/bin/true\n";

    fn temp() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sash-autostart-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("user")).unwrap();
        fs::create_dir_all(dir.join("etc")).unwrap();
        fs::create_dir_all(dir.join("etc2")).unwrap();
        dir
    }

    fn put(dir: &Path, name: &str, extra: &str) {
        fs::write(dir.join(name), format!("{ENTRY}{extra}")).unwrap();
    }

    fn listed(dir: &Path) -> Vec<(String, bool, bool)> {
        list(
            Some(&dir.join("user")),
            &[dir.join("etc"), dir.join("etc2")],
            "C",
        )
        .into_iter()
        .map(|s| (s.id, s.enabled, s.user_file))
        .collect()
    }

    #[test]
    fn the_user_folder_wins_and_hidden_turns_off() {
        let dir = temp();
        let (user, etc, etc2) = (dir.join("user"), dir.join("etc"), dir.join("etc2"));
        put(&etc, "backup.desktop", "Name=Backup\n");
        put(&etc2, "backup.desktop", "Name=Other\nHidden=true\n");
        put(&etc, "gnome-only.desktop", "Name=G\nOnlyShowIn=GNOME;\n");
        put(&etc, "not-here.desktop", "Name=N\nNotShowIn=Sash;\n");
        put(&etc, "sync.desktop", "Name=Sync\n");
        fs::write(user.join("sync.desktop"), "[Desktop Entry]\nHidden=true\n").unwrap();
        put(&user, "mine.desktop", "Name=Mine\n");
        fs::write(user.join("broken.desktop"), "garbage").unwrap();
        fs::write(etc.join("notes.txt"), "not an entry").unwrap();
        assert_eq!(
            listed(&dir),
            [
                ("mine.desktop".into(), true, true),
                ("sync.desktop".into(), false, true),
                ("backup.desktop".into(), true, false),
            ]
        );
        let all = list(Some(&user), &[etc.clone(), etc2.clone()], "C");
        assert_eq!(to_start(&all, None).len(), 2);
        // The system's name for an entry the user turned off.
        let sync = all.iter().find(|s| s.id == "sync.desktop").unwrap();
        assert!(sync.system_file.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn on_off_add_remove_and_undo() {
        let dir = temp();
        let (user, etc) = (dir.join("user"), dir.join("etc"));
        put(&etc, "backup.desktop", "Name=Backup\n# kept\n");
        let all = list(Some(&user), std::slice::from_ref(&etc), "C");
        set_enabled(&user, &all[0], false).unwrap();
        let text = fs::read_to_string(user.join("backup.desktop")).unwrap();
        assert!(
            text.contains("Hidden=true\n") && text.contains("# kept"),
            "{text}"
        );
        assert_eq!(listed(&dir), [("backup.desktop".into(), false, true)]);
        let all = list(Some(&user), std::slice::from_ref(&etc), "C");
        set_enabled(&user, &all[0], true).unwrap();
        assert_eq!(listed(&dir), [("backup.desktop".into(), true, true)]);
        // A system entry cannot be removed (only turned off).
        let all = list(Some(&user), std::slice::from_ref(&etc), "C");
        assert!(remove(&user, &all[0]).is_err());

        // Added from an installed app's file, then removed and brought back.
        let apps = dir.join("apps");
        fs::create_dir_all(&apps).unwrap();
        put(&apps, "editor.desktop", "Name=Editor\nHidden=true\n");
        let bytes = fs::read(apps.join("editor.desktop")).unwrap();
        let app = parse(
            &bytes,
            "editor.desktop",
            "C",
            Some(&apps.join("editor.desktop")),
        )
        .unwrap();
        let all = list(Some(&user), std::slice::from_ref(&etc), "C");
        assert!(can_add(&app, &all));
        // One Sash has built in has no file to copy; one the launcher hides is not offered.
        let built_in = parse(&bytes, "editor.desktop", "C", None).unwrap();
        assert!(!can_add(&built_in, &all) && add(&user, &built_in).is_err());
        let hidden = b"[Desktop Entry]\nType=Application\nName=H\nExec=h\nNoDisplay=true\n";
        let hidden = parse(hidden, "h.desktop", "C", Some(&apps.join("h.desktop"))).unwrap();
        assert!(!can_add(&hidden, &all));
        add(&user, &app).unwrap();
        let all = list(Some(&user), std::slice::from_ref(&etc), "C");
        assert!(!can_add(&app, &all), "in the list");
        let editor = all.iter().find(|s| s.id == "editor.desktop").unwrap();
        assert!(editor.enabled, "added turned on");
        let kept = remove(&user, editor).unwrap();
        assert!(!user.join("editor.desktop").exists());
        restore(&user, "editor.desktop", &kept).unwrap();
        assert_eq!(fs::read(user.join("editor.desktop")).unwrap(), kept);
        // Names that could escape the folder are refused.
        assert!(restore(&user, "../x.desktop", b"").is_err());
        assert!(restore(&user, ".hidden.desktop", b"").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_key_is_set_in_its_group_only() {
        assert_eq!(
            with_key(
                "[Desktop Entry]\nName=A\n\n[Desktop Action x]\nHidden=true\n",
                "Hidden",
                "false"
            ),
            "[Desktop Entry]\nHidden=false\nName=A\n\n[Desktop Action x]\nHidden=true\n"
        );
        assert_eq!(
            with_key(
                "[Desktop Entry]\nHidden = true\nName[da]=B\n",
                "Hidden",
                "false"
            ),
            "[Desktop Entry]\nHidden=false\nName[da]=B\n"
        );
    }
}
