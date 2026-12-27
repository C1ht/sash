// SPDX-License-Identifier: Apache-2.0

//! Searching in the window (docs/design.md, "FILES"): what is typed looks through this
//! folder and the ones inside it (crate::search), and the results take the folder's
//! place as a list until the search is closed. Recent and the Trash only filter what
//! they show. What is typed is the user's own text: never logged, never kept.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use sash_text::ClientText;
use sash_ui::Text;

use super::{FilesApp, Place, Target, actions::Message};
use crate::{
    io::{Item, Reply},
    search::Search,
};

impl FilesApp {
    /// Whether results show in the folder's place.
    pub fn searching(&self) -> bool {
        self.search_open && !self.search.trim().is_empty()
    }

    /// The folder a search looks through (None: what shows is only filtered).
    pub(super) fn search_folder(&self) -> Option<PathBuf> {
        match (&self.search_root, &self.place) {
            (Some(root), _) => Some(root.clone()),
            (None, Place::Folder(dir)) if !self.in_trash() => Some(dir.clone()),
            _ => None,
        }
    }

    /// What is typed changed.
    pub(super) fn search_typed(&mut self) {
        if !self.searching() {
            self.search_over();
            return;
        }
        // What was folded away is looked through, and shows.
        self.folded.clear();
        if self.folder_items.is_none() {
            self.folder_items = Some(std::mem::take(&mut self.all));
        }
        if self.search_root.is_none() {
            // What this folder has shows at once; the ones inside it follow.
            self.all = self.matches_here();
            self.reshow();
        }
        self.top = 0;
        self.go = sash_ui::scroll::Go::Jump;
        self.search_again();
        self.rebuild();
    }

    fn matches_here(&self) -> Vec<Item> {
        let query = self.search.trim().to_lowercase();
        self.folder_items
            .iter()
            .flatten()
            .filter(|i| {
                i.entry
                    .name
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
            })
            .cloned()
            .collect()
    }

    /// Starts the search over; its first results replace what shows.
    pub(super) fn search_again(&mut self) {
        self.search_generation += 1;
        self.search_capped = false;
        let Some(root) = self.search_folder() else {
            self.search_running = false;
            let items = self.matches_here();
            self.take_items(items);
            return;
        };
        self.search_running = true;
        let search = Search {
            generation: self.search_generation,
            root,
            query: self.search.clone(),
            hidden: self.remembered.hidden,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        if let Some(io) = &self.io {
            io.search(search);
        } else if let Some(mime) = &self.mime
            && self.inline
        {
            // No disk threads (tests): at once.
            let mut replies: Vec<Reply> = Vec::new();
            search.run(mime, |r| replies.push(r));
            for r in replies {
                self.listed(r);
            }
        }
    }

    /// Some results came.
    pub(super) fn found(
        &mut self,
        generation: u64,
        items: Vec<Item>,
        first: bool,
        done: bool,
        capped: bool,
    ) {
        if generation != self.search_generation || !self.searching() {
            return;
        }
        self.search_running = !done;
        self.search_capped = capped;
        if first {
            self.take_items(items);
        } else {
            self.all.extend(items);
            self.resort();
        }
    }

    /// "Look in all of Home".
    pub(super) fn search_home(&mut self) {
        self.search_root = self.home.clone();
        self.focus_after = Some(Target::SearchField);
        self.search_again();
        self.rebuild();
    }

    /// Forgets the search (another place, the field closed). The folder's items come
    /// back with `search_over`, or are read again.
    pub(super) fn end_search(&mut self) {
        self.search.clear();
        self.folder_items = None;
        self.search_root = None;
        self.search_running = false;
        self.search_capped = false;
        self.search_generation += 1;
        if let Some(io) = &self.io {
            io.stop_search();
        }
    }

    /// The folder in the results' place again.
    fn search_over(&mut self) {
        let items = self.folder_items.take();
        let typed = std::mem::take(&mut self.search);
        self.end_search();
        // Spaces alone stay in the field.
        self.search = typed;
        self.folded.clear();
        if let Some(items) = items {
            self.all = items;
            self.reshow();
        }
        self.top = 0;
        self.go = sash_ui::scroll::Go::Jump;
        self.rebuild();
    }

    pub fn toggle_search(&mut self) {
        if self.path_open {
            self.path_open = false;
            self.path_typed.clear();
            self.path_all = false;
        }
        self.search_open = !self.search_open;
        if self.search_open {
            if matches!(self.message, Message::Done { .. } | Message::Error { .. }) {
                self.message = Message::Idle;
            }
            self.focus_after = Some(Target::SearchField);
            self.rebuild();
        } else {
            self.search.clear();
            self.focus_after = Some(Target::Search);
            self.search_over();
        }
    }

    /// Where a search that found nothing looked, and whether all of Home is left.
    pub(super) fn search_words(&self) -> (Text, bool) {
        let Some(root) = self.search_folder() else {
            let text = if self.place == Place::Recent {
                "Looked in Recent."
            } else {
                "Looked in the Trash."
            };
            return (text.into(), self.home.is_some());
        };
        let all_home = self.home.as_deref().is_some_and(|h| h.starts_with(&root));
        let text = match self.folder_words(&root) {
            Text::Own(name) => Text::from(format!("Looked in {name} and its folders.")),
            Text::Client(name) => name
                .prefixed("Looked in")
                .suffixed(" and its folders.")
                .into(),
        };
        (text, self.home.is_some() && !all_home)
    }

    /// "Nothing called ...".
    pub(super) fn nothing_called(&self) -> Text {
        ClientText::from(format!("Nothing called \u{201c}{}\u{201d}", self.search.trim()).as_str())
            .into()
    }

    /// Types into the search (tests).
    pub fn search_for(&mut self, text: &str) {
        if !self.search_open {
            self.toggle_search();
        }
        self.search = text.to_owned();
        self.search_typed();
    }

    /// Whether a search is still looking (tests).
    pub fn search_running(&self) -> bool {
        self.search_running
    }

    /// Whether `dir` is where a search looks (tests).
    pub fn searches_in(&self, dir: &Path) -> bool {
        self.search_folder().as_deref() == Some(dir)
    }
}
