// SPDX-License-Identifier: Apache-2.0

//! The sidebar's places: the XDG user folders (user-dirs.dirs, with the spec's
//! defaults), Recent, the System drive (statvfs on "/"), and the Trash's files
//! folder (the freedesktop Trash spec's home trash).

use std::{
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// The download folder's key in user-dirs.dirs.
pub const DOWNLOADS: &str = "XDG_DOWNLOAD_DIR";

/// The user folders the sidebar's Favourites show, in order, after Home.
pub const FAVOURITES: [(&str, &str); 3] = [
    ("XDG_DOCUMENTS_DIR", "Documents"),
    (DOWNLOADS, "Downloads"),
    ("XDG_PICTURES_DIR", "Pictures"),
];

/// user-dirs.dirs is never read past this size.
const MAX_FILE: u64 = 64 * 1024;

/// The folder `key` names in a user-dirs.dirs `text` (`XDG_DOCUMENTS_DIR="$HOME/Docs"`),
/// else `home/default`. Only "$HOME/..." and absolute paths are honoured, as the spec
/// allows; a value equal to the home folder means the folder is not wanted (None).
pub fn user_dir(text: Option<&str>, home: &Path, key: &str, default: &str) -> Option<PathBuf> {
    let value = text.and_then(|t| {
        t.lines().find_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
            let rest = rest.trim().strip_prefix('"')?.strip_suffix('"')?;
            Some(rest.to_owned())
        })
    });
    let path = match value {
        Some(v) => {
            if let Some(rel) = v.strip_prefix("$HOME") {
                let rel = rel.trim_start_matches('/');
                if rel.is_empty() {
                    return None;
                }
                home.join(rel)
            } else if v.starts_with('/') {
                PathBuf::from(v)
            } else {
                home.join(default)
            }
        }
        None => home.join(default),
    };
    (path != home).then_some(path)
}

/// The home folder ($HOME when absolute).
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// The user-dirs.dirs text ($XDG_CONFIG_HOME, else ~/.config).
pub fn user_dirs_text(home: &Path) -> Option<String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    let path = config.join("user-dirs.dirs");
    let meta = std::fs::metadata(&path).ok()?;
    if meta.len() > MAX_FILE {
        return None;
    }
    sash_ui::plain::read_text(&path, MAX_FILE).ok()
}

/// The user's data folder: `$XDG_DATA_HOME` when it is absolute, else
/// `home/.local/share` (the real session only: tests pass their own).
pub fn data_home(home: &Path) -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
}

/// The home Trash under a data folder (the freedesktop Trash spec: `files/` and
/// `info/` inside it). Reads nothing from the environment.
pub fn trash(data_home: &Path) -> PathBuf {
    data_home.join("Trash")
}

/// A drive's size and free space in bytes (for the user: statvfs's f_bavail).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub total: u64,
    pub free: u64,
}

impl Usage {
    /// The used part, 0 to 1.
    pub fn used(self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (1.0 - self.free as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }
}

pub fn usage(path: &Path) -> Option<Usage> {
    let s = nix::sys::statvfs::statvfs(path).ok()?;
    let block = s.fragment_size();
    Some(Usage {
        total: (s.blocks() as u64).saturating_mul(block),
        free: (s.blocks_available() as u64).saturating_mul(block),
    })
}

/// `path` for the details pane's Location: "~" for the home folder and what is in it.
pub fn display(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        if rest.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~/{}", String::from_utf8_lossy(rest.as_os_str().as_bytes()));
    }
    String::from_utf8_lossy(path.as_os_str().as_bytes()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_dirs_per_the_spec() {
        let home = Path::new("/home/alex");
        let text = "# comment\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumenter\"\n\
                    XDG_DOWNLOAD_DIR=\"/data/dl\"\nXDG_PICTURES_DIR=\"$HOME/\"\n\
                    XDG_MUSIC_DIR=\"relative\"\n";
        let d = |key, default| user_dir(Some(text), home, key, default);
        assert_eq!(
            d("XDG_DOCUMENTS_DIR", "Documents"),
            Some(PathBuf::from("/home/alex/Dokumenter"))
        );
        assert_eq!(
            d("XDG_DOWNLOAD_DIR", "Downloads"),
            Some(PathBuf::from("/data/dl"))
        );
        assert_eq!(d("XDG_PICTURES_DIR", "Pictures"), None, "disabled");
        assert_eq!(
            d("XDG_MUSIC_DIR", "Music"),
            Some(PathBuf::from("/home/alex/Music"))
        );
        assert_eq!(
            user_dir(None, home, "XDG_DOCUMENTS_DIR", "Documents"),
            Some(PathBuf::from("/home/alex/Documents"))
        );
    }

    #[test]
    fn locations_and_usage() {
        let home = Path::new("/home/alex");
        assert_eq!(display(Path::new("/home/alex"), Some(home)), "~");
        assert_eq!(
            display(Path::new("/home/alex/Documents/Scans"), Some(home)),
            "~/Documents/Scans"
        );
        assert_eq!(
            display(Path::new("/home/alexander"), Some(home)),
            "/home/alexander"
        );
        assert_eq!(display(Path::new("/etc"), None), "/etc");
        let u = usage(Path::new("/")).expect("statvfs on /");
        assert!(u.total >= u.free);
        assert!((0.0..=1.0).contains(&u.used()));
        assert_eq!(Usage { total: 0, free: 0 }.used(), 0.0);
    }
}
