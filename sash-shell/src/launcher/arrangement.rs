// SPDX-License-Identifier: Apache-2.0

//! What is pinned in the launcher, in order, with its folders (design 78). It is the
//! launcher's own list: "Unpin from here" and "Keep in dock" are two things. Kept in
//! `$XDG_STATE_HOME/sash/launcher` (0600, through the shell's state writer). With no file
//! yet the launcher shows the dock's pins, as it did before it had a list; the first
//! change writes it. A folder's name is what the user typed: never logged.

use crate::recents::valid_id;

/// The file's name in the shell's state directory.
pub const FILE: &str = "launcher";
/// Apps kept in all, folders' included, and a name's characters (PROPOSAL).
pub const MAX_APPS: usize = 233;
pub const MAX_NAME: usize = 34;
/// The file is never read past this size.
pub const MAX_FILE: u64 = 64 * 1024;
/// A new folder's name.
pub const NEW_FOLDER: &str = "Folder";

#[derive(Clone, PartialEq, Eq)]
pub enum Item {
    App(String),
    Folder { name: String, apps: Vec<String> },
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Item::App(_) => f.write_str("App"),
            Item::Folder { apps, .. } => write!(f, "Folder({} apps)", apps.len()),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub items: Vec<Item>,
    /// Lines of a kind not known here (a newer Sash's), written back at the end.
    pub others: Vec<String>,
}

impl std::fmt::Debug for Arrangement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Arrangement").field(&self.items).finish()
    }
}

/// A folder's name as kept: one line, no control characters, never empty.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        NEW_FOLDER.to_owned()
    } else {
        name.to_owned()
    }
}

impl Arrangement {
    /// The dock's pins, one after another (no list of its own yet).
    pub fn of_pins(ids: &[String]) -> Self {
        let mut a = Self::default();
        for id in ids {
            a.add(id);
        }
        a
    }

    /// One line an entry: "app<TAB>id", "folder<TAB>name", and "in<TAB>id" for an app of
    /// the folder above. A line of another kind is kept as it is; an app counts once.
    pub fn parse(text: &str) -> Self {
        let mut a = Self::default();
        for line in text.lines() {
            let (kind, value) = line.split_once('\t').unwrap_or((line, ""));
            match kind {
                "app" if valid_id(value) => a.add(value),
                "folder" => a.items.push(Item::Folder {
                    name: clean_name(value),
                    apps: Vec::new(),
                }),
                "in" if valid_id(value) && !a.contains(value) && a.count() < MAX_APPS => {
                    if let Some(Item::Folder { apps, .. }) = a.items.last_mut() {
                        apps.push(value.to_owned());
                    }
                }
                "app" | "in" | "" => {}
                _ => a.others.push(line.to_owned()),
            }
        }
        a.tidy();
        a
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            match item {
                Item::App(id) => out.push_str(&format!("app\t{id}\n")),
                Item::Folder { name, apps } => {
                    out.push_str(&format!("folder\t{}\n", clean_name(name)));
                    for id in apps {
                        out.push_str(&format!("in\t{id}\n"));
                    }
                }
            }
        }
        for line in &self.others {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    fn count(&self) -> usize {
        self.items
            .iter()
            .map(|i| match i {
                Item::App(_) => 1,
                Item::Folder { apps, .. } => apps.len(),
            })
            .sum()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.items.iter().any(|i| match i {
            Item::App(a) => a == id,
            Item::Folder { apps, .. } => apps.iter().any(|a| a == id),
        })
    }

    /// Pins an app at the end.
    pub fn add(&mut self, id: &str) {
        if valid_id(id) && !self.contains(id) && self.count() < MAX_APPS {
            self.items.push(Item::App(id.to_owned()));
        }
    }

    /// Takes an app off, wherever it is.
    pub fn remove(&mut self, id: &str) {
        self.take(id);
        self.tidy();
    }

    fn take(&mut self, id: &str) {
        self.items.retain(|i| !matches!(i, Item::App(a) if a == id));
        for item in &mut self.items {
            if let Item::Folder { apps, .. } = item {
                apps.retain(|a| a != id);
            }
        }
    }

    /// An empty folder goes; one with a single app becomes that app.
    fn tidy(&mut self) {
        self.items = std::mem::take(&mut self.items)
            .into_iter()
            .filter_map(|item| match item {
                Item::Folder { mut apps, .. } if apps.len() < 2 => apps.pop().map(Item::App),
                item => Some(item),
            })
            .collect();
    }

    /// Moves the item at `from` to place `to` of the list without it.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to.min(self.items.len()), item);
        true
    }

    /// The app at `from` dropped on the item at `onto`: a new folder of the two, or into
    /// the folder there. Returns the folder's place.
    pub fn drop_on(&mut self, from: usize, onto: usize) -> Option<usize> {
        if from == onto || onto >= self.items.len() {
            return None;
        }
        let Some(Item::App(id)) = self.items.get(from).cloned() else {
            return None;
        };
        match &mut self.items[onto] {
            Item::Folder { apps, .. } => apps.push(id),
            Item::App(there) => {
                let apps = vec![there.clone(), id];
                self.items[onto] = Item::Folder {
                    name: NEW_FOLDER.to_owned(),
                    apps,
                };
            }
        }
        self.items.remove(from);
        Some(if from < onto { onto - 1 } else { onto })
    }

    /// Moves app `id` of the folder at `folder` by `by` places inside it.
    pub fn move_in_folder(&mut self, folder: usize, id: &str, by: isize) -> bool {
        let Some(Item::Folder { apps, .. }) = self.items.get_mut(folder) else {
            return false;
        };
        let Some(at) = apps.iter().position(|a| a == id) else {
            return false;
        };
        let to = at.saturating_add_signed(by).min(apps.len() - 1);
        let app = apps.remove(at);
        apps.insert(to, app);
        to != at
    }

    /// Takes app `id` out of its folder, to the place after it.
    pub fn take_out(&mut self, folder: usize, id: &str) -> bool {
        let Some(Item::Folder { apps, .. }) = self.items.get_mut(folder) else {
            return false;
        };
        let Some(at) = apps.iter().position(|a| a == id) else {
            return false;
        };
        let app = apps.remove(at);
        self.items.insert(folder + 1, Item::App(app));
        self.tidy();
        true
    }

    pub fn rename(&mut self, folder: usize, to: &str) -> bool {
        let to = clean_name(to);
        match self.items.get_mut(folder) {
            Some(Item::Folder { name, .. }) if *name != to => {
                *name = to;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!("{n}.desktop")).collect()
    }

    /// The design's list as words: "a [b c] d".
    fn drawn(a: &Arrangement) -> String {
        let short = |id: &String| id.trim_end_matches(".desktop").to_owned();
        a.items
            .iter()
            .map(|i| match i {
                Item::App(id) => short(id),
                Item::Folder { apps, .. } => {
                    format!("[{}]", apps.iter().map(short).collect::<Vec<_>>().join(" "))
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn folders_are_made_filled_and_emptied() {
        let mut a = Arrangement::of_pins(&ids(&["a", "b", "c", "d"]));
        assert_eq!(a.drop_on(0, 2), Some(1));
        assert_eq!(drawn(&a), "b [c a] d");
        assert_eq!(a.drop_on(2, 1), Some(1));
        assert_eq!(drawn(&a), "b [c a d]");
        assert_eq!(a.drop_on(1, 0), None, "a folder goes in no folder");
        assert!(a.move_in_folder(1, "d.desktop", -1));
        assert_eq!(drawn(&a), "b [c d a]");
        assert!(a.take_out(1, "d.desktop"));
        assert_eq!(drawn(&a), "b [c a] d");
        a.remove("a.desktop");
        assert_eq!(drawn(&a), "b c d", "one app is no folder");
        assert!(a.move_item(0, 2));
        assert_eq!(drawn(&a), "c d b");
    }

    #[test]
    fn the_file_keeps_order_folders_and_names() {
        let mut a = Arrangement::of_pins(&ids(&["a", "b", "c"]));
        a.drop_on(0, 1);
        assert!(a.rename(0, "  Work\tthings\n"));
        assert_eq!(
            a.text(),
            "folder\tWorkthings\nin\tb.desktop\nin\ta.desktop\napp\tc.desktop\n"
        );
        assert_eq!(Arrangement::parse(&a.text()), a);
        assert!(!a.rename(9, "x") && !a.rename(1, "x"));
    }

    #[test]
    fn a_damaged_file_is_read_as_far_as_it_goes() {
        let a = Arrangement::parse(
            "in\tz.desktop\napp\t../x\napp\ta.desktop\napp\ta.desktop\nfolder\t\n\
             in\tb.desktop\nin\ta.desktop\nnonsense\nfolder\tEmpty\n",
        );
        assert_eq!(drawn(&a), "a b");
        // What a newer Sash wrote is still there after a change.
        let mut a = Arrangement::parse("app\ta.desktop\nwidget\tclock\t2\nnonsense\n");
        a.add("b.desktop");
        assert_eq!(
            a.text(),
            "app\ta.desktop\napp\tb.desktop\nwidget\tclock\t2\nnonsense\n"
        );
        let many: String = (0..999).map(|i| format!("app\ta{i}.desktop\n")).collect();
        assert_eq!(Arrangement::parse(&many).items.len(), MAX_APPS);
        assert_eq!(clean_name(&"x".repeat(99)).len(), MAX_NAME);
    }
}
