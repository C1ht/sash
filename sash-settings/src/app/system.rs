// SPDX-License-Identifier: Apache-2.0

//! The pages that show this computer (docs/settings-investigation.md, S1): Storage
//! (each drive's free space), About (name, system, processor, memory, graphics,
//! kernel), Privacy (Software's online information, `software.online`; the
//! Calculator's currency rates, `calculator.online`; clearing the
//! recent-files list, with Undo), Updates (where they
//! come from) and the Keyboard page's shortcut list (generated from sash-wm's keybind
//! table, `shortcuts.rs`).
//!
//! Clearing recent files moves the list aside (`<list>.sash-cleared`, the same
//! folder) so Undo can put it back; the moved list is deleted when the page is left,
//! when Settings closes, and at the next start (a crash leaves nothing behind for
//! long). The list holds file names: never read here, never logged.

use std::path::{Path, PathBuf};

use sash_ui::{Node, NodeId, Size, TextLevel};

use super::{SettingsApp, Switch, hairline};

/// Software's ratings, reviews and screenshots (owner, 2026-12-14): off, Software
/// fetches and shows nothing, and what it kept is deleted.
pub(super) const SOFTWARE_ONLINE: Switch = Switch {
    key: "software.online",
    title: "Ratings, reviews and screenshots",
    detail: "Software fetches them from odrs.gnome.org and dl.flathub.org. Off: nothing is fetched and what was kept is deleted.",
};

/// The Calculator's currency rates (owner, 2026-12-15): off, the Calculator fetches
/// nothing, offers no currency conversion, and the rates it kept are deleted.
pub(super) const CALCULATOR_ONLINE: Switch = Switch {
    key: "calculator.online",
    title: "Currency rates",
    detail: "Fetched from ecb.europa.eu once a day. Off: no currencies, nothing is fetched and the kept rates are deleted.",
};

/// Media covers from the internet (owner, 2026-12-16): off, the lock screen and quick
/// settings show only covers on this computer, and those fetched are forgotten.
pub(super) const MEDIA_ONLINE: Switch = Switch {
    key: "media.online",
    title: "Album covers",
    detail: "From the address the media app gives. Off: only covers on this computer; nothing is fetched.",
};

#[allow(unused_imports)]
use crate::sources::{self, memory_size, size};

/// Where a cleared list waits for Undo.
pub(super) fn aside(list: &Path) -> PathBuf {
    let mut name = list.as_os_str().to_owned();
    name.push(".sash-cleared");
    PathBuf::from(name)
}

impl SettingsApp {
    /// The recent-files list (main.rs: sash-ui's recent_files::path); a list cleared
    /// by an earlier run that ended before it was deleted is deleted now.
    pub fn with_software_cache(mut self, dir: Option<PathBuf>) -> Self {
        self.software_cache = dir;
        self
    }

    /// Where the Calculator keeps its rates (main.rs: sash-ui's session_calculator_cache).
    pub fn with_calculator_cache(mut self, dir: Option<PathBuf>) -> Self {
        self.calculator_cache = dir;
        self
    }

    /// The Calculator's rates are deleted (`calculator.online` turned off).
    pub(super) fn forget_calculator_cache(&mut self) {
        if let Some(dir) = &self.calculator_cache {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Software's ratings and screenshots are deleted (`software.online` turned off).
    pub(super) fn forget_software_cache(&mut self) {
        if let Some(dir) = &self.software_cache {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    pub fn with_recent_files(mut self, list: Option<PathBuf>) -> Self {
        if let Some(l) = &list {
            let _ = std::fs::remove_file(aside(l));
        }
        self.recent_list = list;
        self
    }

    pub fn with_emoji(mut self, list: Option<PathBuf>) -> Self {
        self.emoji_list = list;
        self
    }

    /// The cleared list is gone for good (no more Undo).
    pub(super) fn forget_cleared(&mut self) {
        if self.recent_cleared {
            if let Some(l) = &self.recent_list {
                let _ = std::fs::remove_file(aside(l));
            }
            self.recent_cleared = false;
        }
    }

    /// The facts the Storage and About pages show, read when one opens (main.rs turns
    /// this on; tests set the values instead).
    pub fn read_system_on_open(mut self) -> Self {
        self.reads_system = true;
        self
    }

    pub(super) fn opened(&mut self, page: super::Page) {
        if page != super::Page::Privacy {
            self.forget_cleared();
            self.recent_note = None;
        }
        if page == super::Page::Apps {
            self.read_apps();
        } else {
            self.leave_apps();
        }
        if !self.reads_system {
            return;
        }
        match page {
            super::Page::Storage => self.volumes = Some(sources::volumes()),
            super::Page::About => self.about = Some(sources::about(Path::new("/"))),
            _ => {}
        }
    }

    pub(super) fn fact(
        &mut self,
        group: NodeId,
        first: &mut bool,
        title: &'static str,
        value: String,
    ) {
        if !*first {
            self.ui.add(group, hairline());
        }
        *first = false;
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, title, None);
        self.ui
            .add(row, Node::label(value).level(TextLevel::Secondary));
    }

    pub(super) fn note_row(&mut self, group: NodeId, text: &'static str) {
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label(text)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        self.forget_cleared();
    }
}
