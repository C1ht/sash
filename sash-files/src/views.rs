// SPDX-License-Identifier: Apache-2.0

//! How each folder is shown (docs/design.md, "FILES": every folder remembers its view
//! and its sorting): a keyed hash of its path (sash_ui::keyed), never the path, in a
//! file of mode 0600 under ~/.local/state/sash/. A folder nobody changed is not in it.

use std::{
    io::Write,
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use sash_ui::keyed;

use crate::listing::SortBy;

pub const FILE: &str = "files-views";
/// Folders kept (PROPOSAL); the one changed longest ago goes first.
pub const MAX_KEPT: usize = 987;
/// The file is never read past this size.
const MAX_FILE: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderView {
    pub grid: bool,
    pub sort: SortBy,
    pub ascending: bool,
    /// Shown in groups.
    pub groups: bool,
}

/// The folders' own views, the newest change last.
#[derive(Default)]
pub struct Views {
    key: Option<[u8; 16]>,
    kept: Vec<(u64, FolderView)>,
    path: Option<PathBuf>,
}

/// Never the key or the hashes.
impl std::fmt::Debug for Views {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Views({} kept)", self.kept.len())
    }
}

impl Views {
    /// Kept in memory only (tests).
    pub fn none() -> Self {
        Self {
            key: Some([7; 16]),
            ..Self::default()
        }
    }

    /// Reads `path`; missing or damaged, it starts afresh with a new key.
    pub fn load(path: &Path) -> Self {
        let mut out = Self::read(path).unwrap_or_else(|| Self {
            key: keyed::new_key(),
            ..Self::default()
        });
        out.path = Some(path.to_path_buf());
        out
    }

    fn read(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE {
            return None;
        }
        Self::parse(&sash_ui::plain::read_text(path, MAX_FILE).ok()?)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let key = keyed::unhex(lines.next()?.strip_prefix("key=")?)?;
        let mut kept = Vec::new();
        // A line of a newer version costs only itself.
        kept.extend(lines.take(MAX_KEPT).filter_map(Self::line));
        Some(Self {
            key: Some(key.try_into().ok()?),
            kept,
            path: None,
        })
    }

    fn line(line: &str) -> Option<(u64, FolderView)> {
        let (hash, view) = line.split_once('=')?;
        let mut parts = view.split(',');
        let view = FolderView {
            grid: parts.next()? == "grid",
            sort: SortBy::from_key(parts.next()?)?,
            ascending: parts.next()? == "up",
            // Only said when they are off: older files have no groups in them.
            groups: parts.next() != Some("flat"),
        };
        Some((u64::from_str_radix(hash, 16).ok()?, view))
    }

    fn text(&self, key: &[u8; 16]) -> String {
        let mut out = format!("key={}\n", keyed::hex(key));
        for (hash, v) in &self.kept {
            out.push_str(&format!(
                "{hash:016x}={},{},{}{}\n",
                if v.grid { "grid" } else { "list" },
                v.sort.key(),
                if v.ascending { "up" } else { "down" },
                if v.groups { "" } else { ",flat" }
            ));
        }
        out
    }

    /// `folder`'s own view (Recent: an empty path).
    pub fn get(&self, folder: &Path) -> Option<FolderView> {
        let hash = keyed::siphash24(self.key.as_ref()?, folder.as_os_str().as_bytes());
        self.kept.iter().find(|(h, _)| *h == hash).map(|(_, v)| *v)
    }

    /// Remembers `folder`'s view (nothing without a random key).
    pub fn set(&mut self, folder: &Path, view: FolderView) -> std::io::Result<()> {
        let path = self.path.clone();
        // Another window may have remembered others meanwhile (or made the key).
        if let Some(now) = path.as_deref().and_then(Self::read) {
            (self.key, self.kept) = (now.key, now.kept);
        }
        let Some(key) = self.key else {
            return Ok(());
        };
        let hash = keyed::siphash24(&key, folder.as_os_str().as_bytes());
        self.kept.retain(|(h, _)| *h != hash);
        self.kept.push((hash, view));
        let over = self.kept.len().saturating_sub(MAX_KEPT);
        self.kept.drain(..over);
        path.map_or(Ok(()), |p| write_private(&p, &self.text(&key)))
    }
}

/// Written whole beside it and renamed over it (the folder 0700, the file 0600). Not
/// synced: it runs on the window's thread, and a file cut short starts afresh.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(format!(".{FILE}.{}", std::process::id()));
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?
        .write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_keep_their_view_as_hashes_only() {
        let dir = std::env::temp_dir().join(format!("sash-files-views-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("sash").join(FILE);
        let list = FolderView {
            grid: false,
            sort: SortBy::Size,
            ascending: false,
            groups: false,
        };
        let marker = Path::new("/home/someone/MARKER");
        let mut views = Views::load(&path);
        assert_eq!(views.get(marker), None);
        views.set(marker, list).unwrap();
        // Another window's change is kept.
        let mut other = Views::load(&path);
        other
            .set(Path::new("/other"), FolderView { grid: true, ..list })
            .unwrap();
        views.set(Path::new("/third"), list).unwrap();
        let again = Views::load(&path);
        assert_eq!(again.get(marker), Some(list));
        assert!(again.get(Path::new("/other")).unwrap().grid);
        assert_eq!(again.get(Path::new("/nowhere")), None);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("MARKER") && !text.contains("home"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(format!("{again:?}"), "Views(3 kept)");
        // An older file has no groups in it; a line not understood costs only itself.
        let key = "00112233445566778899aabbccddeeff";
        let old =
            format!("key={key}\n01=list,size,down\n02=list,colour,up\n03=grid,kind,up,flat\n");
        let old = Views::parse(&old).unwrap().kept;
        assert_eq!(old.len(), 2);
        assert!(old[0].1.groups && old[0].1.sort == SortBy::Size);
        assert!(!old[1].1.groups && old[1].1.sort == SortBy::Kind);
        // The cap: the oldest goes.
        for i in 0..MAX_KEPT {
            views.path = None;
            views.set(Path::new(&format!("/{i}")), list).unwrap();
        }
        assert_eq!(views.kept.len(), MAX_KEPT);
        assert_eq!(views.get(marker), None);
        // Damaged: afresh.
        std::fs::write(&path, b"key=zz\n\0").unwrap();
        assert_eq!(Views::load(&path).kept.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
