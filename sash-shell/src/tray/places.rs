// SPDX-License-Identifier: Apache-2.0

//! Where each tray icon lives (owner, 2026-12-22; mockup 60): in the dock's tray or in
//! the popup, and in what order. The user decides; an app that quits returns to the
//! same place. A new app goes into the dock while fewer than [`FIRST`] are there, else
//! into the popup; the dock holds [`DOCK`] at most.
//!
//! Kept as keyed hashes of what names the item (its id and program), never the names,
//! in a 0600 file like the desktop's positions (`desktop_items::positions`).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use super::{Item, Status};
use crate::desktop_items::positions::{hex, new_key, siphash24, unhex};

/// The file's name in the shell's state directory.
pub const FILE: &str = "tray";
/// The most icons that live in the dock.
pub const DOCK: usize = 5;
/// A new app goes into the dock while fewer than this many are there.
pub const FIRST: usize = 3;
/// Hidden icons asking for attention that step into the tray at once, at most.
const ASKING: usize = 5;
/// Places remembered in each list, at most.
const KEPT: usize = 144;
const MAX_FILE: u64 = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Dock,
    Popup,
}

/// The items' keys as they show now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arranged {
    /// Hidden ones asking for attention: in the tray beside the arrow until they stop.
    pub asking: Vec<u64>,
    pub dock: Vec<u64>,
    pub popup: Vec<u64>,
}

pub struct Places {
    key: [u8; 16],
    dock: Vec<u64>,
    popup: Vec<u64>,
    path: Option<PathBuf>,
    changed: bool,
}

impl Places {
    /// Reads `path`; None, or no random key: kept for the session only.
    pub fn load(path: Option<&Path>) -> Self {
        let text = path.and_then(|p| {
            std::fs::metadata(p)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_FILE)?;
            sash_ui::plain::read_text(p, MAX_FILE).ok()
        });
        if let Some(places) = text.as_deref().and_then(Self::parse) {
            return Self {
                path: path.map(Path::to_path_buf),
                ..places
            };
        }
        let key = path.and_then(|_| new_key());
        Self {
            path: key.and(path).map(Path::to_path_buf),
            key: key.unwrap_or_default(),
            dock: Vec::new(),
            popup: Vec::new(),
            changed: false,
        }
    }

    /// "key HEX", then "dock HASH" and "popup HASH" lines in order; bad lines and
    /// repeated hashes are skipped.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let key = lines
            .next()?
            .strip_prefix("key ")
            .and_then(unhex)
            .and_then(|k| <[u8; 16]>::try_from(k).ok())?;
        let (mut dock, mut popup) = (Vec::new(), Vec::new());
        for line in lines.take(2 * KEPT) {
            let Some((place, hash)) = line.split_once(' ') else {
                continue;
            };
            let Ok(hash) = u64::from_str_radix(hash, 16) else {
                continue;
            };
            if dock.contains(&hash) || popup.contains(&hash) {
                continue;
            }
            match place {
                "dock" => dock.push(hash),
                "popup" => popup.push(hash),
                _ => {}
            }
        }
        Some(Self {
            key,
            dock,
            popup,
            path: None,
            changed: false,
        })
    }

    fn text(&self) -> String {
        let mut out = format!("key {}\n", hex(&self.key));
        for (place, list) in [("dock", &self.dock), ("popup", &self.popup)] {
            for hash in list {
                out.push_str(&format!("{place} {hash:016x}\n"));
            }
        }
        out
    }

    /// What to write, once per change (None: nothing changed, or nothing is kept).
    pub fn take_save(&mut self) -> Option<(PathBuf, String)> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        self.path.clone().map(|p| (p, self.text()))
    }

    /// Each item's hash; items of one app that name themselves alike are told apart by
    /// their order.
    fn hashes(&self, items: &[Item]) -> Vec<(u64, u64)> {
        let mut seen: HashMap<&[u8], u32> = HashMap::new();
        items
            .iter()
            .map(|i| {
                let n = seen.entry(&i.identity).or_default();
                let mut data = i.identity.to_vec();
                data.extend_from_slice(&n.to_le_bytes());
                *n += 1;
                (siphash24(&self.key, &data), i.key)
            })
            .collect()
    }

    /// Where `items` show now; new ones are given a place.
    pub fn arrange(&mut self, items: &[Item]) -> Arranged {
        let hashes = self.hashes(items);
        for (hash, _) in &hashes {
            if self.dock.contains(hash) || self.popup.contains(hash) {
                continue;
            }
            let there = self.present(Place::Dock, &hashes).len();
            let list = if there < FIRST {
                &mut self.dock
            } else {
                &mut self.popup
            };
            list.push(*hash);
            if list.len() > KEPT {
                // The oldest that is not running gives up its place.
                if let Some(i) = list
                    .iter()
                    .position(|h| !hashes.iter().any(|(x, _)| x == h))
                {
                    list.remove(i);
                }
            }
            self.changed = true;
        }
        let keys = |list: Vec<u64>| -> Vec<u64> {
            list.iter()
                .filter_map(|h| hashes.iter().find(|(x, _)| x == h).map(|(_, k)| *k))
                .collect()
        };
        let mut dock = keys(self.present(Place::Dock, &hashes));
        // Apps that returned can make more than the dock holds: the last ones wait in
        // the popup, their place kept.
        let mut popup = dock.split_off(dock.len().min(DOCK));
        popup.extend(keys(self.present(Place::Popup, &hashes)));
        let asks = |k: &u64| {
            items
                .iter()
                .any(|i| i.key == *k && i.status == Status::NeedsAttention)
        };
        let asking: Vec<u64> = popup.iter().copied().filter(asks).take(ASKING).collect();
        popup.retain(|k| !asking.contains(k));
        Arranged {
            asking,
            dock,
            popup,
        }
    }

    /// The hashes of `place` whose items are here, in order.
    fn present(&self, place: Place, hashes: &[(u64, u64)]) -> Vec<u64> {
        let list = match place {
            Place::Dock => &self.dock,
            Place::Popup => &self.popup,
        };
        list.iter()
            .copied()
            .filter(|h| hashes.iter().any(|(x, _)| x == h))
            .collect()
    }

    /// The user puts `key` in `to`, before the item shown at `index` there (itself left
    /// out; past the end: last). A sixth in the dock pushes the last one into the popup.
    pub fn put(&mut self, items: &[Item], key: u64, to: Place, index: usize) {
        let hashes = self.hashes(items);
        let Some(&(hash, _)) = hashes.iter().find(|(_, k)| *k == key) else {
            return;
        };
        // What shows in the popup for want of room lives there from now on.
        let shown = self.arrange(items);
        for (at, k) in shown.popup.iter().chain(&shown.asking).enumerate() {
            let over = hashes.iter().find(|(_, x)| x == k).map(|(h, _)| *h);
            if let Some(i) = self.dock.iter().position(|h| Some(*h) == over) {
                let h = self.dock.remove(i);
                self.popup.insert(at.min(self.popup.len()), h);
            }
        }
        self.dock.retain(|h| *h != hash);
        self.popup.retain(|h| *h != hash);
        let others = match to {
            Place::Dock => &shown.dock,
            Place::Popup => &shown.popup,
        };
        let before = others
            .iter()
            .filter(|k| **k != key)
            .nth(index)
            .and_then(|k| hashes.iter().find(|(_, x)| x == k))
            .map(|(h, _)| *h);
        let list = match to {
            Place::Dock => &mut self.dock,
            Place::Popup => &mut self.popup,
        };
        let at = before
            .and_then(|b| list.iter().position(|h| *h == b))
            .unwrap_or(list.len());
        list.insert(at, hash);
        let there = self.present(Place::Dock, &hashes);
        if there.len() > DOCK
            && let Some(&last) = there.iter().rev().find(|h| **h != hash)
        {
            self.dock.retain(|h| *h != last);
            self.popup.insert(0, last);
        }
        self.changed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::item, *};

    fn named(key: u64, name: &str) -> Item {
        Item {
            identity: name.as_bytes().into(),
            ..item(key, Status::Active)
        }
    }

    fn many(n: u64) -> Vec<Item> {
        (1..=n).map(|k| named(k, &format!("app{k}"))).collect()
    }

    #[test]
    fn new_apps_fill_the_dock_to_three_then_the_popup() {
        let mut p = Places::load(None);
        let a = p.arrange(&many(5));
        assert_eq!((a.dock, a.popup), (vec![1, 2, 3], vec![4, 5]));
        // Passive makes no difference; one that asks steps in beside the arrow.
        let mut items = many(5);
        items[0].status = Status::Passive;
        items[4].status = Status::NeedsAttention;
        let a = p.arrange(&items);
        assert_eq!(
            (a.asking, a.dock, a.popup),
            (vec![5], vec![1, 2, 3], vec![4])
        );
        assert_eq!(p.arrange(&many(5)).popup, [4, 5], "it goes back");
    }

    #[test]
    fn a_sixth_pushes_the_last_and_the_order_is_the_users() {
        let mut p = Places::load(None);
        let items = many(7);
        p.arrange(&items);
        p.put(&items, 4, Place::Dock, usize::MAX);
        p.put(&items, 5, Place::Dock, 0);
        assert_eq!(p.arrange(&items).dock, [5, 1, 2, 3, 4]);
        p.put(&items, 6, Place::Dock, usize::MAX);
        let a = p.arrange(&items);
        assert_eq!((a.dock, a.popup), (vec![5, 1, 2, 3, 6], vec![4, 7]));
        p.put(&items, 1, Place::Popup, 1);
        assert_eq!(p.arrange(&items).popup, [4, 1, 7]);
        p.put(&items, 7, Place::Popup, 0);
        assert_eq!(p.arrange(&items).popup, [7, 4, 1]);
        p.put(&items, 5, Place::Dock, 2);
        assert_eq!(p.arrange(&items).dock, [2, 3, 5, 6]);
    }

    #[test]
    fn an_app_returns_to_its_place_and_too_many_wait_in_the_popup() {
        let mut p = Places::load(None);
        let items = many(7);
        p.arrange(&items);
        p.put(&items, 4, Place::Dock, usize::MAX);
        p.put(&items, 5, Place::Dock, usize::MAX);
        // 2 quits; 6 takes the room; 2 comes back under a new key.
        let mut without = items.clone();
        without.remove(1);
        p.put(&without, 6, Place::Dock, usize::MAX);
        assert_eq!(p.arrange(&without).dock, [1, 3, 4, 5, 6]);
        let mut back = without.clone();
        back.push(named(20, "app2"));
        let a = p.arrange(&back);
        assert_eq!((a.dock, a.popup), (vec![1, 20, 3, 4, 5], vec![6, 7]));
        assert_eq!(
            p.arrange(&without).dock,
            [1, 3, 4, 5, 6],
            "6 kept its place"
        );
    }

    #[test]
    fn the_file_has_hashes_only_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("sash-tray-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE);
        let mut p = Places::load(Some(&path));
        let items = many(5);
        p.arrange(&items);
        p.put(&items, 5, Place::Dock, 0);
        let (to, text) = p.take_save().expect("changed");
        assert!(p.take_save().is_none(), "once per change");
        assert_eq!(to, path);
        assert!(!text.contains("app"), "no names: {text}");
        crate::recents::write_private(&path, &text).unwrap();
        let mut again = Places::load(Some(&path));
        assert_eq!(again.arrange(&items), p.arrange(&items));
        // Broken files start afresh and never panic.
        for bad in ["", "key zz\n", "dock 1\n", "\u{0}\u{0}"] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(Places::load(Some(&path)).arrange(&items).dock, [1, 2, 3]);
        }
        let odd = format!(
            "{}\ndock\ndock xyz\nshelf 1\ndock 1\ndock 1\n",
            text.lines().next().unwrap()
        );
        assert_eq!(Places::parse(&odd).unwrap().dock, [1]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
