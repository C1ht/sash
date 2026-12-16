// SPDX-License-Identifier: Apache-2.0

//! What Gallery remembers between runs (PROPOSAL, for the owner: docs/plan.md
//! "Gallery"): the favourites, as paths, in a file
//! of mode 0600 under ~/.local/state/sash/ (the directory 0700), written through a
//! temporary file and a rename, as Files' settings. Paths are the user's data: never
//! logged. Nothing else is kept (no thumbnails on disk).

use std::{
    collections::BTreeSet,
    ffi::OsString,
    io::{Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

pub const FILE: &str = "gallery";
/// The file is never read past this size.
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// At most this many favourites are kept.
pub const MAX_FAVOURITES: usize = 20_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Store {
    pub favourites: BTreeSet<PathBuf>,
}

/// A path that can be kept: absolute, with no line break in it.
fn keepable(path: &Path) -> bool {
    path.is_absolute() && !path.as_os_str().as_bytes().contains(&b'\n')
}

impl Store {
    /// Reads `path`; lines not understood are skipped.
    pub fn load(path: &Path) -> Self {
        let mut out = Self::default();
        let Some(file) = crate::picture::open_regular(path) else {
            return out;
        };
        let mut bytes = Vec::new();
        if file.take(MAX_FILE).read_to_end(&mut bytes).is_err() {
            return out;
        }
        for line in bytes.split(|b| *b == b'\n') {
            let (kind, rest) = match line.iter().position(|b| *b == b' ') {
                Some(at) => (&line[..at], &line[at + 1..]),
                None => continue,
            };
            let p = PathBuf::from(OsString::from_vec(rest.to_vec()));
            if !keepable(&p) {
                continue;
            }
            match kind {
                b"favourite" if out.favourites.len() < MAX_FAVOURITES => {
                    out.favourites.insert(p);
                }
                _ => {}
            }
        }
        out
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for f in &self.favourites {
            out.extend_from_slice(b"favourite ");
            out.extend_from_slice(f.as_os_str().as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// Marks or unmarks a favourite; false when it cannot be kept.
    pub fn set_favourite(&mut self, path: &Path, on: bool) -> bool {
        if !on {
            self.favourites.remove(path);
            return true;
        }
        if !keepable(path) || self.favourites.len() >= MAX_FAVOURITES {
            return false;
        }
        self.favourites.insert(path.to_path_buf());
        true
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
            file.write_all(&self.bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_read_back_private() {
        let dir = std::env::temp_dir().join(format!("sash-gallery-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sash").join(FILE);
        let mut store = Store::default();
        assert!(store.set_favourite(Path::new("/home/a/Pictures/b c.jpg"), true));
        assert!(!store.set_favourite(Path::new("relative.jpg"), true));
        assert!(!store.set_favourite(Path::new("/home/a/new\nline.jpg"), true));
        store.save(&file).unwrap();
        assert_eq!(Store::load(&file), store);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        store.set_favourite(Path::new("/home/a/Pictures/b c.jpg"), false);
        assert!(store.favourites.is_empty());
        // Garbage and lines not understood are skipped.
        std::fs::write(
            &file,
            b"favourite relative\nnonsense\nfavourite /ok\n\xff\xfe\n",
        )
        .unwrap();
        let read = Store::load(&file);
        assert_eq!(
            read.favourites.iter().collect::<Vec<_>>(),
            [Path::new("/ok")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
