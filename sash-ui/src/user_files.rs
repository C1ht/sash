// SPDX-License-Identifier: Apache-2.0

//! Files of the user's that other desktops and apps share, written by Settings
//! (owner, 2026-12-13, "A comprehensive Settings"): the default apps in
//! `~/.config/mimeapps.list` (the freedesktop MIME Apps spec).
//!
//! A file is rewritten atomically (a temporary file in the same folder, synced, then
//! renamed over it), keeping its permissions; a symbolic link (a dotfile manager's) is
//! followed so the link stays. Every line Settings does not own is kept as it was.

use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// A file larger than this is never rewritten (it is not a list a person keeps).
pub const MAX_LIST_BYTES: u64 = 1024 * 1024;

const DEFAULTS: &str = "[Default Applications]";

/// Writes `bytes` to `path` atomically. A new file gets mode 0644.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) if e.kind() == io::ErrorKind::NotFound => path.to_owned(),
        Err(e) => return Err(e),
    };
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(dir)?;
    let mode = fs::metadata(&target).map_or(0o644, |m| m.permissions().mode() & 0o7777);
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut temp_name = std::ffi::OsString::from(".");
    temp_name.push(name);
    temp_name.push(format!(".sash-{}", std::process::id()));
    let temp: PathBuf = dir.join(temp_name);
    let written = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, &target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Reads a list to change: missing is empty; too large or not text is an error.
pub fn read_list(path: &Path) -> io::Result<String> {
    match fs::metadata(path) {
        Ok(m) if m.len() > MAX_LIST_BYTES => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
        Ok(_) => crate::plain::read_text(path, MAX_LIST_BYTES),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// `text` (a mimeapps.list) with each of `mimes` given `id` under
/// [Default Applications]: an existing line is replaced where it is, a missing one is
/// added at the end of the group, a missing group at the end of the file. Every other
/// line (comments, other groups, other types) is kept byte for byte.
pub fn with_default(text: &str, mimes: &[&str], id: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header = lines.iter().position(|l| l.trim() == DEFAULTS);
    let header = match header {
        Some(h) => h,
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(DEFAULTS.to_owned());
            lines.len() - 1
        }
    };
    // The group ends at the next group header (or the end).
    let end = lines[header + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |p| header + 1 + p);
    // New lines go after the group's last non-blank line.
    let mut insert = end;
    while insert > header + 1 && lines[insert - 1].trim().is_empty() {
        insert -= 1;
    }
    for mime in mimes {
        let line = format!("{mime}={id};");
        let found = lines[header + 1..end].iter().position(|l| {
            l.split_once('=')
                .is_some_and(|(k, _)| k.trim() == *mime && !l.trim_start().starts_with('#'))
        });
        match found {
            Some(p) => lines[header + 1 + p] = line,
            None => {
                lines.insert(insert, line);
                insert += 1;
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// The user's own mimeapps.list: `$XDG_CONFIG_HOME/mimeapps.list`, else
/// `~/.config/mimeapps.list`.
pub fn user_mimeapps() -> Option<PathBuf> {
    config_home().map(|c| c.join("mimeapps.list"))
}

/// `$XDG_CONFIG_HOME` (absolute), else `~/.config`.
pub fn config_home() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))
}

/// Gives `mimes` to `id` in the list at `path` (created when missing).
pub fn set_default(path: &Path, mimes: &[&str], id: &str) -> io::Result<()> {
    let valid_id =
        id.ends_with(".desktop") && !id.contains(['/', '\n', '=', ';', '[']) && id.len() <= 255;
    if !valid_id {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let text = read_list(path)?;
    write_atomically(path, with_default(&text, mimes, id).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sash-user-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_line_it_does_not_own_is_kept() {
        let text = "# kept\n[Added Associations]\ntext/plain=editor.desktop;\n\n\
                    [Default Applications]\ntext/plain=old.desktop;\n# a note=kept\n\
                    image/png=viewer.desktop;\n\n[Removed Associations]\nimage/png=x.desktop;\n";
        let out = with_default(text, &["text/plain", "text/markdown"], "new.desktop");
        assert_eq!(
            out,
            "# kept\n[Added Associations]\ntext/plain=editor.desktop;\n\n\
             [Default Applications]\ntext/plain=new.desktop;\n# a note=kept\n\
             image/png=viewer.desktop;\ntext/markdown=new.desktop;\n\n\
             [Removed Associations]\nimage/png=x.desktop;\n"
        );
        // No group: added at the end; an empty file: just the group.
        assert_eq!(
            with_default(
                "[Added Associations]\na/b=c.desktop;",
                &["x/y"],
                "z.desktop"
            ),
            "[Added Associations]\na/b=c.desktop;\n\n[Default Applications]\nx/y=z.desktop;\n"
        );
        assert_eq!(
            with_default("", &["x/y"], "z.desktop"),
            "[Default Applications]\nx/y=z.desktop;\n"
        );
    }

    #[test]
    fn written_atomically_keeping_the_mode_and_the_link() {
        let dir = temp("write");
        let real = dir.join("dotfiles/mimeapps.list");
        fs::create_dir_all(real.parent().unwrap()).unwrap();
        fs::write(&real, "[Default Applications]\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.join("mimeapps.list");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        set_default(&link, &["text/plain"], "editor.desktop").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(&real).unwrap(),
            "[Default Applications]\ntext/plain=editor.desktop;\n"
        );
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A new file: 0644, the folder made; no temporary file left.
        let fresh = dir.join("new/mimeapps.list");
        set_default(&fresh, &["a/b"], "c.desktop").unwrap();
        assert_eq!(
            fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_eq!(fs::read_dir(dir.join("new")).unwrap().count(), 1);
        // Ids that could break the file are refused.
        for bad in ["a/b.desktop", "x.desktop;y", "nope", "a\n[b].desktop"] {
            assert!(set_default(&fresh, &["a/b"], bad).is_err(), "{bad:?}");
        }
        // A huge file is left alone.
        let huge = dir.join("huge.list");
        fs::write(&huge, vec![b'#'; MAX_LIST_BYTES as usize + 1]).unwrap();
        assert!(set_default(&huge, &["a/b"], "c.desktop").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
