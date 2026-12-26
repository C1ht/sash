// SPDX-License-Identifier: Apache-2.0

//! Searching a folder and the ones inside it by name (docs/design.md, "FILES"): on a
//! thread of its own, in batches, stopped as soon as something else is typed. It never
//! follows links, never goes into another drive, and stops at its caps. What is
//! searched for and what is found are client text: never logged, never kept.

use std::{
    collections::VecDeque,
    ffi::OsString,
    os::unix::fs::MetadataExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    io::{Item, Reply, item},
    listing,
    mime::Mime,
};

/// A search stops at this many found (PROPOSAL)...
pub const MAX_FOUND: usize = 10_000;
/// ...or after looking at this many names (PROPOSAL).
pub const MAX_LOOKED: usize = 200_000;
/// What was found is sent this often while it runs.
const BATCH_EVERY: Duration = Duration::from_millis(100);

/// One search: `query` in the names in `root` and the folders inside it.
#[derive(Clone)]
pub struct Search {
    pub generation: u64,
    pub root: PathBuf,
    pub query: String,
    /// Hidden files and folders too.
    pub hidden: bool,
    pub cancel: Arc<AtomicBool>,
}

/// Never what is searched for or where.
impl std::fmt::Debug for Search {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Search({})", self.generation)
    }
}

impl Search {
    /// Runs it, handing over batches; the last one says it is done (none after a
    /// cancel).
    pub fn run(&self, mime: &Mime, send: impl FnMut(Reply)) {
        self.run_capped(mime, (MAX_FOUND, MAX_LOOKED), send);
    }

    pub fn run_capped(
        &self,
        mime: &Mime,
        (max_found, max_looked): (usize, usize),
        mut send: impl FnMut(Reply),
    ) {
        let query = self.query.trim().to_lowercase();
        let device = std::fs::metadata(&self.root).map(|m| m.dev()).ok();
        let mut folders = VecDeque::from([self.root.clone()]);
        let mut batch: Vec<Item> = Vec::new();
        let (mut found, mut looked) = (0, 0);
        let mut first = true;
        let mut capped = false;
        let mut last = Instant::now();
        // Breadth first: what is nearest comes first.
        'walk: while let Some(dir) = folders.pop_front() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if self.cancel.load(Ordering::Relaxed) {
                    return;
                }
                let name: OsString = entry.file_name();
                if !self.hidden && listing::hidden(&name) {
                    continue;
                }
                looked += 1;
                if looked > max_looked {
                    capped = true;
                    break 'walk;
                }
                let path = entry.path();
                // The entry's own type: a link to a folder is not a folder here.
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && entry.metadata().map(|m| m.dev()).ok() == device
                {
                    folders.push_back(path.clone());
                }
                if !name.to_string_lossy().to_lowercase().contains(&query) {
                    continue;
                }
                if found >= max_found {
                    capped = true;
                    break 'walk;
                }
                found += 1;
                let mut uncounted = usize::MAX - 1;
                batch.push(item(
                    mime,
                    listing::entry(&path, name),
                    path,
                    &mut uncounted,
                ));
                if last.elapsed() >= BATCH_EVERY {
                    last = Instant::now();
                    send(Reply::Found {
                        generation: self.generation,
                        items: std::mem::take(&mut batch),
                        first: std::mem::take(&mut first),
                        done: false,
                        capped: false,
                    });
                }
            }
        }
        send(Reply::Found {
            generation: self.generation,
            items: batch,
            first,
            done: true,
            capped,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sash-files-search-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(search: &Search, caps: (usize, usize)) -> (Vec<String>, bool) {
        let mut out = Vec::new();
        let mut end = false;
        search.run_capped(&Mime::default(), caps, |r| {
            if let Reply::Found { items, capped, .. } = r {
                out.extend(
                    items
                        .iter()
                        .map(|i| i.entry.name.to_string_lossy().into_owned()),
                );
                end = capped;
            }
        });
        out.sort();
        (out, end)
    }

    #[test]
    fn it_looks_inside_folders_but_not_through_links_or_in_hidden_ones() {
        let dir = scratch("walk");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::create_dir_all(dir.join(".secret")).unwrap();
        for f in [
            "Lease.txt",
            "a/old LEASE.txt",
            "a/b/lease",
            "a/other",
            ".secret/lease",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        std::os::unix::fs::symlink(&dir, dir.join("a/loop")).unwrap();
        let mut search = Search {
            generation: 1,
            root: dir.clone(),
            query: " lease ".into(),
            hidden: false,
            cancel: Arc::default(),
        };
        let all = (100, 100);
        assert_eq!(
            names(&search, all),
            (
                vec!["Lease.txt".into(), "lease".into(), "old LEASE.txt".into()],
                false
            )
        );
        search.hidden = true;
        assert_eq!(names(&search, all).0.len(), 4);
        // The caps: found, then looked at.
        assert!(names(&search, (2, 100)).1);
        assert_eq!(names(&search, (2, 100)).0.len(), 2);
        assert!(names(&search, (100, 3)).1);
        // Stopped: not a word more.
        search.cancel.store(true, Ordering::Relaxed);
        let mut any = false;
        search.run(&Mime::default(), |_| any = true);
        assert!(!any);
        assert_eq!(format!("{search:?}"), "Search(1)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
