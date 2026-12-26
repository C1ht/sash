// SPDX-License-Identifier: Apache-2.0

//! Software's things in the window's bar (docs/design.md, "WINDOW BAR" and "SOFTWARE"):
//! back, forward and the search, and the menu behind the three dots.

use sash_ui::{
    Rect, Symbol,
    sidebar::SidebarMode,
    tree::{Node, NodeId},
    window_bar::{self, Bar, Built, Button, Entry, Field, Row, Thing},
};

use super::{Menu, Over, SoftwareApp, Target};

const SEARCH: &str = "Search apps and games";
/// The search field, and in a narrow window.
const SEARCH_WIDTH: i32 = 420;
const SEARCH_NARROW: i32 = 340;
/// The list under the search field starts this far under it.
const LIST_GAP: i32 = 3;

impl SoftwareApp {
    /// The bar, first in the window.
    pub(super) fn build_bar(&mut self, parent: NodeId) {
        let mut left = Vec::new();
        if !self.sidebar.docked() {
            left.push(window_bar::sidebar_button(&self.sidebar, Target::Sidebar));
        }
        let back = Button::glyph(Symbol::Back, "Back", Target::Back).keys("Alt+Left");
        let forward = Button::glyph(Symbol::Forward, "Forward", Target::Forward).keys("Alt+Right");
        left.push(back.disabled(self.back.is_empty()));
        left.push(forward.disabled(self.forward.is_empty()));
        let width = if self.narrow() {
            SEARCH_NARROW
        } else {
            SEARCH_WIDTH
        };
        let (typed, open) = (Target::Search, Target::OpenSearch);
        let field = Field::search(SEARCH, &self.search, width, typed, open);
        let mut bar = Bar {
            from: 0,
            left: left.iter().cloned().map(Thing::Button).collect(),
            middle: Some(Thing::Field(field)),
            right: Vec::new(),
            menu: Target::Menu(Menu::Bar),
            has_menu: true,
            menu_open: self.over == Some(Over::Menu(Menu::Bar)),
        };
        let icons = self.loader.clone();
        let mut built = window_bar::add(&mut self.ui, parent, &icons, &bar, self.bar);
        self.search_docked = !built.fields.is_empty();
        if self.search_docked {
            self.searching = false;
        } else if self.searching {
            // While it is used the search has the bar; the rest waits in the menu.
            bar.left.clear();
            let close = Button::glyph(Symbol::Search, "Close search", Target::OpenSearch);
            bar.right = vec![Thing::Button(close.on(true).keys("Esc"))];
            self.ui.remove(built.row);
            built = window_bar::add(&mut self.ui, parent, &icons, &bar, self.bar);
            built.moved = left
                .into_iter()
                .map(|b| Row {
                    glyph: b.glyph,
                    keys: b.keys,
                    checked: b.on,
                    ..Row::new(b.name, b.action).disabled(b.disabled)
                })
                .collect();
        }
        self.targets.append(&mut built.controls.clone());
        self.search_field = self.node_of(&Target::Search);
        self.moved = std::mem::take(&mut built.moved);
        self.built_bar = Some(built);
    }

    /// After the layout: what in the bar is Software's. All of it under an open menu, the
    /// screenshots or the sidebar over the page: a press there closes them.
    pub(super) fn settle_bar(&mut self) {
        let covered = matches!(self.over, Some(Over::Menu(_) | Over::Shots(_)))
            || self.sidebar.mode() == SidebarMode::Over;
        self.bar_items = self
            .built_bar
            .take()
            .map_or_else(Vec::new, |built: Built<Target>| {
                built.items(&self.ui, self.bar, covered)
            });
    }

    /// Where the list under the search field goes: its left edge, top and width.
    pub(super) fn list_place(&self) -> Option<Rect> {
        let field = self.search_field.and_then(|n| self.ui.tree().get(n))?;
        let r = field.rect();
        // The room the menus keep from the window's edges.
        let width = r.w.max(233).min(self.size.0 - 2 * 8).max(1);
        let x = r.x.min(self.size.0 - 8 - width).max(0);
        Some(Rect::new(x, r.bottom() + LIST_GAP, width, 0))
    }

    /// The magnifier in a narrow bar (and Ctrl+F there): the search opens, or is over.
    pub(super) fn open_search(&mut self) {
        self.searching = !self.searching;
        if !self.searching {
            // What was typed and not looked for is forgotten.
            self.search = match self.page {
                super::Page::Search => self.query.clone(),
                _ => String::new(),
            };
        }
        self.typing = false;
        self.focus_after = Some(if self.searching {
            Target::Search
        } else {
            Target::OpenSearch
        });
        self.rebuild();
    }

    /// The menu behind the three dots: what did not fit, then what the bar does not show.
    pub(super) fn build_bar_menu(&mut self, layer: NodeId) {
        let check = Row::new("Check for updates", Target::CheckAgain);
        let mut own = vec![Entry::Row(check.glyph(Symbol::Updates).keys("Ctrl+R"))];
        own.extend(window_bar::sidebar_entries(&self.sidebar, Target::Sidebar));
        let entries = window_bar::entries(&self.moved, own);
        let anchor = self
            .node_of(&Target::Menu(Menu::Bar))
            .and_then(|n| self.ui.tree().get(n))
            .map(Node::rect)
            .unwrap_or_default();
        let icons = self.loader.clone();
        let (_, rows) =
            window_bar::add_menu(&mut self.ui, layer, anchor, false, "Menu", &entries, &icons);
        for (node, target) in rows {
            if self.ui.tree().is_focusable(node) {
                // Just opened: the keyboard starts on the first row.
                if self.rows.is_empty() && self.focus_after == Some(Target::Menu(Menu::Bar)) {
                    self.focus_after = Some(target.clone());
                }
                self.rows.push(node);
            }
            self.targets.push((node, target));
        }
    }
}
