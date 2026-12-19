// SPDX-License-Identifier: Apache-2.0

//! What Files remembers between runs (owner, 2026-12-13): the view (grid or list),
//! Compact, the details pane, the sort and a sidebar hidden by hand. A small file of
//! mode 0600 under ~/.local/state/sash/ (the directory 0700), written through a
//! temporary file and a rename. Never a folder's contents or a name.

use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::listing::SortBy;

pub const FILE: &str = "files";
/// The file is never read past this size.
const MAX_FILE: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub grid: bool,
    pub details: bool,
    pub sort: SortBy,
    pub ascending: bool,
    /// The sidebar, unless the user hid it by hand (docs/plan.md, "Collapsible
    /// sidebars"): hidden only by the toggle, never by a narrow window.
    pub sidebar: bool,
}

/// The mockup's first window: the grid, the details pane, by name.
impl Default for Remembered {
    fn default() -> Self {
        Self {
            grid: true,
            details: true,
            sort: SortBy::Name,
            ascending: true,
            sidebar: true,
        }
    }
}

/// $XDG_STATE_HOME/sash, else ~/.local/state/sash.
pub fn state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(base.join("sash"))
}

impl Remembered {
    /// Reads `path`; anything missing or not understood keeps its default.
    pub fn load(path: &Path) -> Self {
        let mut out = Self::default();
        let Ok(meta) = std::fs::metadata(path) else {
            return out;
        };
        if !meta.is_file() || meta.len() > MAX_FILE {
            return out;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return out;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let on = match value {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            };
            match (key, on) {
                ("view", _) if value == "grid" || value == "list" => out.grid = value == "grid",
                ("details", Some(on)) => out.details = on,
                ("ascending", Some(on)) => out.ascending = on,
                ("sidebar", Some(on)) => out.sidebar = on,
                ("sort", _) => out.sort = SortBy::from_key(value).unwrap_or(out.sort),
                _ => {}
            }
        }
        out
    }

    pub fn text(&self) -> String {
        let on = |b: bool| if b { "on" } else { "off" };
        format!(
            "view={}\ndetails={}\nsort={}\nascending={}\nsidebar={}\n",
            if self.grid { "grid" } else { "list" },
            on(self.details),
            self.sort.key(),
            on(self.ascending),
            on(self.sidebar)
        )
    }

    /// Writes `path` (the directory 0700, the file 0600).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        // Per process: two copies of the app saving at once never share a temporary
        // file (owner, 2026-12-16: more than one window); the last rename wins.
        let tmp = dir.join(format!(".{FILE}.{}", std::process::id()));
        {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(self.text().as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_mode_0600_and_bad_input() {
        let dir = std::env::temp_dir().join(format!("sash-files-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sash").join(FILE);
        assert_eq!(Remembered::load(&path), Remembered::default());
        let r = Remembered {
            grid: false,
            details: false,
            sort: SortBy::Size,
            ascending: false,
            sidebar: false,
        };
        r.save(&path).unwrap();
        assert_eq!(Remembered::load(&path), r);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dmode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dmode, 0o700);
        std::fs::write(
            &path,
            "view=sideways\nsort=colour\ncompact=maybe\n\0\0garbage",
        )
        .unwrap();
        assert_eq!(Remembered::load(&path), Remembered::default());
        std::fs::write(&path, vec![b'x'; 10_000]).unwrap();
        assert_eq!(Remembered::load(&path), Remembered::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
