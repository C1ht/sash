// SPDX-License-Identifier: Apache-2.0

//! Tabs (step F3; docs/design.md, "FILES"): a row of 47 under Sash's bar, above the
//! toolbar. Each tab keeps its place, its Back and Forward history, where the view was
//! scrolled and what was selected; the window's fields hold the active tab, and a
//! switch keeps them in the tab it leaves and reads the other tab's folder again (a
//! listing is quick; the thumbnails stay in the cache).
//!
//! Keys: Ctrl+T a new tab (the same place), Ctrl+W closes the tab (not the last),
//! Ctrl+Tab and Ctrl+Shift+Tab, Ctrl+PageDown and Ctrl+PageUp the next and the
//! previous. A folder opens in a new tab from its menu. Tabs are not remembered.

use std::path::PathBuf;

use sash_ui::{
    Symbol, Text,
    theme::{Overlay, TextLevel},
    tree::{Align, Node, NodeId, Paint, Size, TextStyle},
};

use super::{BUTTON, FilesApp, GAP, Place, RADIUS, SIDEBAR, Target, insets};

/// The tab row's height, a tab's (docs/design.md, "FILES").
pub(super) const TAB_ROW: i32 = 47;
const TAB: i32 = 34;
/// The active tab's close button, and its glyph.
const TAB_CLOSE: i32 = 19;
const TAB_CLOSE_GLYPH: i32 = 13;
/// PROPOSALS (docs/design.md, "FILES"): a tab is at most the sidebar's width, the row
/// shares what there is when it is narrower; at most 13 tabs.
const TAB_MAX: i32 = SIDEBAR;
pub const MAX_TABS: usize = 13;

/// A tab the window is not showing (the active one's slot is stale until it is left).
#[derive(Clone, Debug)]
pub(super) struct Tab {
    pub place: Place,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub top: usize,
    pub selected: Vec<PathBuf>,
}

impl Tab {
    pub fn at(place: Place) -> Self {
        Self {
            place,
            back: Vec::new(),
            forward: Vec::new(),
            top: 0,
            selected: Vec::new(),
        }
    }
}

impl FilesApp {
    /// How many tabs are open, and which is shown (tests).
    pub fn tabs(&self) -> (usize, usize) {
        (self.tabs.len(), self.active_tab)
    }

    /// Keeps the shown tab's state in its slot.
    fn save_tab(&mut self) {
        let mut selected: Vec<PathBuf> = self
            .cursor
            .iter()
            .chain(self.selected.iter().filter(|&&i| Some(i) != self.cursor))
            .filter_map(|&i| self.item(i).map(|it| it.path.clone()))
            .collect();
        selected.dedup();
        self.tabs[self.active_tab] = Tab {
            place: self.place.clone(),
            back: self.back.clone(),
            forward: self.forward.clone(),
            top: self.top,
            selected,
        };
    }

    /// Shows the tab in the active slot.
    fn show_tab(&mut self) {
        if self.renaming.is_some() {
            self.cancel_rename();
        }
        let tab = self.tabs[self.active_tab].clone();
        self.place = tab.place;
        self.back = tab.back;
        self.forward = tab.forward;
        // Both wait for the listing (which may come at once, inline).
        self.pending_select = tab.selected;
        self.pending_top = Some(tab.top);
        self.entered();
        self.rebuild();
    }

    /// A new tab after the shown one, at `place` (else where the shown one is).
    pub fn new_tab(&mut self, place: Option<Place>) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        self.save_tab();
        let place = place.unwrap_or_else(|| self.place.clone());
        self.active_tab += 1;
        self.tabs.insert(self.active_tab, Tab::at(place));
        self.show_tab();
    }

    pub fn switch_tab(&mut self, index: usize) {
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        self.save_tab();
        self.active_tab = index;
        self.show_tab();
    }

    /// The next (or previous) tab, round.
    pub fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        let to = if forward {
            (self.active_tab + 1) % n
        } else {
            (self.active_tab + n - 1) % n
        };
        self.switch_tab(to);
    }

    /// Closes a tab; the last one stays.
    pub fn close_tab(&mut self, index: usize) {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return;
        }
        if index != self.active_tab {
            self.save_tab();
            self.tabs.remove(index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
            self.rebuild();
            return;
        }
        self.tabs.remove(index);
        self.active_tab = index.min(self.tabs.len() - 1);
        self.show_tab();
    }

    /// A tab's label: Recent, Home, Trash, System, else the folder's name.
    fn tab_label(&self, place: &Place) -> Text {
        match place {
            Place::Recent => Text::from("Recent"),
            Place::Folder(dir) => {
                if self.home.as_deref() == Some(dir.as_path()) {
                    Text::from("Home")
                } else if self.trash.as_ref().is_some_and(|t| t.join("files") == *dir) {
                    Text::from("Trash")
                } else {
                    match dir.file_name() {
                        Some(name) => Text::Client(sash_text::ClientText::new(
                            std::os::unix::ffi::OsStrExt::as_bytes(name),
                        )),
                        None => Text::from("System"),
                    }
                }
            }
        }
    }

    pub(super) fn build_tabs(&mut self, root: NodeId) {
        let row = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TAB_ROW))
                .padding(insets(0, 13, 0, 13))
                .spacing(GAP)
                .align(Align::Center)
                .group()
                .named("Tabs"),
        );
        let n = self.tabs.len() as i32;
        let room = self.size.0 - 26 - BUTTON - GAP * n;
        let width = (room / n.max(1)).clamp(BUTTON, TAB_MAX);
        for i in 0..self.tabs.len() {
            let active = i == self.active_tab;
            let place = if active {
                self.place.clone()
            } else {
                self.tabs[i].place.clone()
            };
            let label = self.tab_label(&place);
            let name = match &label {
                Text::Client(c) => Text::Client(c.prefixed("Tab")),
                Text::Own(s) => Text::from(format!("Tab {s}")),
            };
            let mut tab = Node::row()
                .width(Size::Fixed(width))
                .height(Size::Fixed(TAB))
                .padding(insets(0, if active { 8 } else { 13 }, 0, 13))
                .spacing(GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name)
                .checked(active);
            if active {
                tab = tab.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(row, tab);
            self.targets.push((id, Target::Tab(i)));
            self.ui.add(
                id,
                Node::label(label.clone())
                    .text_style(TextStyle::LABEL)
                    .level(if active {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Flex(1)),
            );
            if active && self.tabs.len() > 1 {
                let close_name = match &label {
                    Text::Client(c) => Text::Client(c.prefixed("Close tab")),
                    Text::Own(s) => Text::from(format!("Close tab {s}")),
                };
                let close = self.ui.add(
                    id,
                    Node::stack()
                        .width(Size::Fixed(TAB_CLOSE))
                        .height(Size::Fixed(TAB_CLOSE))
                        .align(Align::Center)
                        .radius(TAB_CLOSE as f32 / 2.0)
                        .fill(Paint::Overlay(Overlay::Pressed))
                        .pressable(close_name),
                );
                self.ui.add(
                    close,
                    Node::icon(self.symbol(Symbol::Close))
                        .icon_size(TAB_CLOSE_GLYPH)
                        .level(TextLevel::Secondary),
                );
                self.targets.push((close, Target::CloseTab(i)));
            }
        }
        let new = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(BUTTON))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("New tab")
                .disabled(self.tabs.len() >= MAX_TABS),
        );
        self.ui.add(
            new,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(super::GLYPH)
                .level(TextLevel::Primary),
        );
        self.targets.push((new, Target::NewTab));
    }
}
