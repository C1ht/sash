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

use super::{SettingsApp, Switch, Target, hairline, shortcuts::SHORTCUTS};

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

/// Shortcuts shown a page (what fits the window's least height with Back and the page
/// buttons).
const SHORTCUTS_PAGE: usize = 12;
use crate::sources::{self, memory_size, size};

/// Where a cleared list waits for Undo.
fn aside(list: &Path) -> PathBuf {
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

    fn fact(&mut self, group: NodeId, first: &mut bool, title: &'static str, value: String) {
        if !*first {
            self.ui.add(group, hairline());
        }
        *first = false;
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, title, None);
        self.ui
            .add(row, Node::label(value).level(TextLevel::Secondary));
    }

    fn note_row(&mut self, group: NodeId, text: &'static str) {
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label(text)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    pub(super) fn storage_page(&mut self, column: NodeId) {
        self.section(column, "Drives", None);
        let group = self.group(column);
        let volumes = self.volumes.clone().unwrap_or_default();
        if volumes.is_empty() {
            self.note_row(group, "The drives could not be read.");
        }
        for (i, v) in volumes.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, v.title, None);
            let used = v.total.saturating_sub(v.free);
            self.ui.add(
                row,
                Node::label(format!(
                    "{} free of {} ({} used)",
                    size(v.free),
                    size(v.total),
                    size(used)
                ))
                .level(TextLevel::Secondary),
            );
        }
        self.ui.add(column, super::space(10));
        self.ui.add(
            column,
            Node::label("Other drives and removable disks are in Files.")
                .level(TextLevel::Secondary),
        );
    }

    /// `named`: the name shows in its own section (datetime.rs) and is left out here.
    pub(super) fn about_details(&mut self, column: NodeId, named: bool) {
        let Some(a) = self.about.clone() else { return };
        self.section(column, "This computer", None);
        let group = self.group(column);
        let mut first = true;
        if let Some(v) = a.name.filter(|_| !named) {
            self.fact(group, &mut first, "Name", v);
        }
        if let Some(v) = a.system {
            self.fact(group, &mut first, "System", v);
        }
        if let Some(v) = a.processor {
            self.fact(group, &mut first, "Processor", v);
        }
        if let Some(v) = a.memory {
            self.fact(group, &mut first, "Memory", memory_size(v));
        }
        if !a.graphics.is_empty() {
            self.fact(group, &mut first, "Graphics", a.graphics.join(", "));
        }
        if let Some(v) = a.kernel {
            self.fact(group, &mut first, "Kernel", v);
        }
        if first {
            self.note_row(group, "Nothing could be read.");
        }
    }

    pub(super) fn privacy_page(&mut self, column: NodeId) {
        self.section(column, "Software", None);
        let group = self.group(column);
        self.switch(group, &SOFTWARE_ONLINE);

        self.section(column, "Calculator", None);
        let group = self.group(column);
        self.switch(group, &CALCULATOR_ONLINE);

        self.section(column, "Recent files", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        if self.recent_cleared {
            self.text_pair(
                row,
                "Recent files",
                Some("Cleared. Undo brings the list back while this page is open."),
            );
            let undo = self.ui.add(
                row,
                Node::button("Undo").named("Undo clearing recent files"),
            );
            self.targets.push((undo, Target::UndoClearRecent));
        } else {
            self.text_pair(
                row,
                "Recent files",
                Some("Files opened recently, shown in the launcher and in Files."),
            );
            let clear = self.ui.add(
                row,
                Node::button("Clear")
                    .disabled(self.recent_list.is_none())
                    .named("Clear recent files"),
            );
            self.targets.push((clear, Target::ClearRecent));
        }
        if let Some(text) = self.recent_note {
            self.ui.add(column, super::space(10));
            self.ui
                .add(column, Node::label(text).level(TextLevel::Secondary));
        }
    }

    /// Clear (true) or Undo (false); the page is made again.
    pub(super) fn clear_recent(&mut self, clear: bool) {
        let Some(list) = self.recent_list.clone() else {
            return;
        };
        self.recent_note = None;
        if clear {
            self.forget_cleared();
            match std::fs::rename(&list, aside(&list)) {
                Ok(()) => self.recent_cleared = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.recent_note = Some("There are no recent files.");
                }
                Err(_) => self.recent_note = Some("The list could not be cleared."),
            }
            return;
        }
        if !self.recent_cleared {
            return;
        }
        if list.exists() {
            // A program opened a file since: its new list stays, the old one goes.
            self.forget_cleared();
            self.recent_note = Some("A file was opened since, so the old list cannot come back.");
            return;
        }
        if std::fs::rename(aside(&list), &list).is_err() {
            self.recent_note = Some("The list could not be brought back.");
        }
        self.recent_cleared = false;
    }

    pub(super) fn updates_page(&mut self, column: NodeId) {
        self.section(column, "Updates", None);
        let group = self.group(column);
        self.note_row(
            group,
            "Sash and the rest of the system are updated by the system's package manager, such as apt.",
        );
    }

    /// The Keyboard page's way into the shortcut list.
    pub(super) fn shortcuts_row(&mut self, column: NodeId) {
        self.section(column, "Shortcuts", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Keyboard shortcuts",
            Some("Every shortcut Sash has, and what it does"),
        );
        let show = self
            .ui
            .add(row, Node::button("Show").named("Show keyboard shortcuts"));
        self.targets.push((show, Target::Shortcuts(Some(0))));
    }

    /// The shortcut list (read-only), in place of the Keyboard page, SHORTCUTS_PAGE
    /// rows a page (the page does not scroll).
    pub(super) fn build_shortcuts(&mut self, column: NodeId, page: usize) {
        let pages = SHORTCUTS.len().div_ceil(SHORTCUTS_PAGE).max(1);
        let page = page.min(pages - 1);
        let top = self.ui.add(
            column,
            Node::row()
                .spacing(13)
                .align(sash_ui::Align::Center)
                .width(Size::Flex(1)),
        );
        let back = self.ui.add(
            top,
            Node::button("Back").with_icon(sash_ui::icon::SymbolIcon::new(
                self.loader.clone(),
                sash_ui::icon::Symbol::ChevronLeft,
            )),
        );
        self.targets.push((back, Target::Shortcuts(None)));
        self.ui.add(
            top,
            Node::label("Keyboard shortcuts").text_style(sash_ui::TextStyle::TITLE),
        );
        self.ui.add(column, super::space(2));
        self.ui.add(
            column,
            Node::label("When Sash runs inside another desktop, Alt takes the place of Super.")
                .level(TextLevel::Secondary),
        );
        self.ui.add(column, super::space(21));
        let group = self.group(column);
        let shown = SHORTCUTS
            .iter()
            .skip(page * SHORTCUTS_PAGE)
            .take(SHORTCUTS_PAGE);
        for (i, (chord, what)) in shown.enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label(*what)
                    .text_style(sash_ui::TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            self.ui
                .add(row, Node::label(*chord).level(TextLevel::Secondary));
        }
        if pages > 1 {
            self.ui.add(column, super::space(21));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(sash_ui::Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self
                .ui
                .add(nav, Node::button("Previous").disabled(page == 0));
            self.targets
                .push((previous, Target::Shortcuts(Some(page.saturating_sub(1)))));
            let next = self
                .ui
                .add(nav, Node::button("Next").disabled(page + 1 == pages));
            self.targets
                .push((next, Target::Shortcuts(Some((page + 1).min(pages - 1)))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        self.forget_cleared();
    }
}
