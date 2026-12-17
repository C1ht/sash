// SPDX-License-Identifier: Apache-2.0

//! Recently launched apps (owner, M17): desktop file ids and when they were launched,
//! the last RECENTS, in `$XDG_STATE_HOME/sash/recents` (default
//! `~/.local/state/sash/recents`), mode 0600, written through a temporary file and a
//! rename; a clear action. Never in the debug recorder or a log. A file that does not
//! parse is treated as empty.

use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// How many launches are kept.
pub const RECENTS: usize = 20;
/// The file is never read past this size.
const MAX_FILE: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    /// Seconds since the epoch.
    pub at: i64,
    pub id: String,
}

/// The file's location: `$XDG_STATE_HOME/sash/recents`, else under `$HOME`.
pub fn path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("recents"))
}

/// The shell's state directory: `$XDG_STATE_HOME/sash`, else `~/.local/state/sash`.
pub fn state_dir() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(state.join("sash"))
}

/// A desktop file id as the Desktop Entry spec allows (no path, no control characters).
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id.ends_with(".desktop")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Parses the file: one "seconds<TAB>id" per line, newest first; bad lines are
/// skipped.
pub fn parse(text: &str) -> Vec<Recent> {
    text.lines()
        .filter_map(|line| {
            let (at, id) = line.split_once('\t')?;
            let at: i64 = at.parse().ok()?;
            valid_id(id).then(|| Recent {
                at,
                id: id.to_owned(),
            })
        })
        .take(RECENTS)
        .collect()
}

pub fn load(path: &Path) -> Vec<Recent> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Vec::new();
    };
    if meta.len() > MAX_FILE {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Puts `id` first (once), keeps RECENTS.
pub fn note(list: &mut Vec<Recent>, id: &str, at: i64) {
    if !valid_id(id) {
        return;
    }
    list.retain(|r| r.id != id);
    list.insert(
        0,
        Recent {
            at,
            id: id.to_owned(),
        },
    );
    list.truncate(RECENTS);
}

/// Writes the list: the directory 0700, the file 0600, through a temporary file.
pub fn save(path: &Path, list: &[Recent]) -> std::io::Result<()> {
    write_private(path, &text(list))
}

/// Writes the shell's state files on a thread of its own, one after another, so a slow
/// disk (each write is synced) never holds the shell's main loop: a launch saves the
/// recents (stability fixes, owner, 2026-12-17). Writes to one file keep their order;
/// a write that fails is reported on stderr (never the list itself).
#[derive(Default)]
pub struct Saver {
    to_writer: Option<std::sync::mpsc::Sender<(PathBuf, String)>>,
}

impl Saver {
    /// Queues `text` for `path` (written as `write_private` does).
    pub fn save(&mut self, path: PathBuf, text: String) {
        if self.to_writer.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<(PathBuf, String)>();
            let spawned = std::thread::Builder::new()
                .name("state-writer".into())
                .spawn(move || {
                    for (path, text) in rx {
                        if let Err(err) = write_private(&path, &text) {
                            eprintln!("sash-shell: a state file was not saved: {err}");
                        }
                    }
                });
            if spawned.is_ok() {
                self.to_writer = Some(tx);
            }
        }
        let unsent = match &self.to_writer {
            Some(tx) => tx.send((path, text)).err().map(|e| e.0),
            None => Some((path, text)),
        };
        // No writer thread: written here, as before.
        if let Some((path, text)) = unsent
            && let Err(err) = write_private(&path, &text)
        {
            eprintln!("sash-shell: a state file was not saved: {err}");
        }
    }
}

/// The text `save` writes.
pub fn text(list: &[Recent]) -> String {
    list.iter()
        .map(|r| format!("{}\t{}\n", r.at, r.id))
        .collect()
}

/// Writes `text` to `path`: the directory 0700, the file 0600, through a temporary
/// file and a rename (the shell's state files).
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let name = path
        .file_name()
        .ok_or(std::io::ErrorKind::InvalidInput)?
        .to_string_lossy();
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(format!(".{name}.tmp"));
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_parse_and_limits() {
        let mut list = Vec::new();
        for i in 0..30 {
            note(&mut list, &format!("app{i}.desktop"), i);
        }
        note(&mut list, "app5.desktop", 100);
        assert_eq!(list.len(), RECENTS);
        assert_eq!(list[0].id, "app5.desktop");
        assert_eq!(list.iter().filter(|r| r.id == "app5.desktop").count(), 1);
        note(&mut list, "../../etc/passwd", 1);
        note(&mut list, "evil\n.desktop", 1);
        assert!(list.iter().all(|r| valid_id(&r.id)));
        let text: String = list
            .iter()
            .map(|r| format!("{}\t{}\n", r.at, r.id))
            .collect();
        assert_eq!(parse(&text), list);
        assert!(parse("garbage\n12\tnot an id\n").is_empty());
    }

    #[test]
    fn saved_with_mode_0600() {
        let dir = std::env::temp_dir().join(format!("sash-recents-{}", std::process::id()));
        let path = dir.join("sash/recents");
        let mut list = Vec::new();
        note(&mut list, "foot.desktop", 5);
        save(&path, &list).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load(&path), list);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
