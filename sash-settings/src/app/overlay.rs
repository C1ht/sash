// SPDX-License-Identifier: Apache-2.0

//! The layer over the window (docs/design.md, "SETTINGS, mockups 40 to 47"): the open
//! dropdown's menu, or the current page's dialog. It is built after the page is laid
//! out (a menu needs its dropdown's place); while something shows there the window's
//! content is inert, so the keyboard and the pointer stay in the layer. A press
//! outside a menu closes it; Escape closes the menu (or the page's dialog) first.

use sash_ui::{
    Key,
    controls::{self, Menu, MenuItem},
    tree::Kind,
};

#[allow(unused_imports)]
use super::*;

/// The menu of the open dropdown, as the page described it while it was built.
pub(super) struct PendingMenu {
    /// The dropdown (the menu sits under it).
    pub anchor: NodeId,
    pub name: &'static str,
    pub items: Vec<MenuItem>,
    /// What each item does (in the items' order).
    pub targets: Vec<Target>,
    /// A long list: a search box on top.
    pub search: bool,
    pub width: i32,
}

/// The open menu: what the page described, the search text and the first row shown.
#[derive(Default)]
pub(super) struct MenuState {
    pub pending: Option<PendingMenu>,
    pub query: String,
    pub first: usize,
    /// For the dropdown this was built for (a new dropdown starts at the top).
    pub key: Option<&'static str>,
    /// The rows shown (node, item index) and the search box, once built.
    pub rows: Vec<(NodeId, usize)>,
    pub search: Option<NodeId>,
    /// The choices that match the search (item indices, the leaving ones excluded).
    pub choices: Vec<usize>,
}

/// Where the keyboard was in the layer before it was built again.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LayerFocus {
    Nothing,
    /// A field of a dialog, by its name.
    Field(Text),
    Search,
    Item(usize),
    Target(Target),
}

/// A long menu (a search box; it scrolls, showing MENU_ROWS) from this many choices.
pub(super) const LONG_MENU: usize = 9;

impl SettingsApp {
    /// Where the keyboard is in the layer now (kept over a build).
    pub(super) fn layer_focus(&self) -> LayerFocus {
        let Some(focused) = self.ui.focused() else {
            return LayerFocus::Nothing;
        };
        if Some(focused) == self.menu.search {
            return LayerFocus::Search;
        }
        if let Some((_, i)) = self.menu.rows.iter().find(|(n, _)| *n == focused) {
            return LayerFocus::Item(*i);
        }
        if !self.ui.is_within(focused, self.layer) {
            return LayerFocus::Nothing;
        }
        if let Some(t) = self.target(focused) {
            return LayerFocus::Target(t);
        }
        let node = self.ui.tree().get(focused);
        if let Some(n) = node
            && matches!(n.kind, Kind::TextField(_))
            && let Some(name) = n.name()
        {
            return LayerFocus::Field(name.clone());
        }
        LayerFocus::Nothing
    }

    /// Builds the layer: the open menu, else the page's dialog.
    pub(super) fn build_overlay(&mut self, before: LayerFocus) {
        self.menu.rows.clear();
        self.menu.search = None;
        self.menu.choices.clear();
        let shown = if let Some(menu) = self.menu.pending.take() {
            self.build_menu(menu, before);
            true
        } else {
            let layer = self.layer;
            let dialog = page_info(self.page).dialog;
            let shown = dialog(self, layer) || self.test_dialog_shown(layer);
            if shown {
                let live = match &before {
                    LayerFocus::Target(t) => self
                        .targets
                        .iter()
                        .find(|(n, x)| x == t && self.ui.is_within(*n, layer))
                        .map(|(n, _)| *n),
                    LayerFocus::Field(name) => self.layer_field(name),
                    _ => None,
                };
                if let Some(node) = live {
                    self.ui.refocus(Some(node));
                } else if !self
                    .ui
                    .focused()
                    .is_some_and(|f| self.ui.is_within(f, layer))
                {
                    // The first control of the dialog.
                    let first = self
                        .targets
                        .iter()
                        .find(|(n, _)| self.ui.is_within(*n, layer))
                        .map(|(n, _)| *n);
                    self.ui.refocus(first);
                }
            }
            shown
        };
        self.ui.set_inert(self.main, shown);
        // The sidebar's toggle (and the sidebar over the page) wait too.
        self.ui.set_inert(self.side.over_host(), shown);
        self.overlay_shown = shown;
    }

    fn build_menu(&mut self, menu: PendingMenu, before: LayerFocus) {
        let Some(anchor) = self.ui.tree().get(menu.anchor).map(|n| n.rect()) else {
            return;
        };
        let query = self.menu.query.clone();
        let nodes = controls::add_menu(
            &mut self.ui,
            self.layer,
            anchor,
            Menu {
                name: menu.name.into(),
                items: &menu.items,
                search: menu.search.then_some(query.as_str()),
                search_name: format!("Search {}", menu.name.to_lowercase()).into(),
                first: self.menu.first,
                // A short list shows every row; a long one scrolls.
                rows: if menu.search {
                    controls::MENU_ROWS
                } else {
                    menu.items.len()
                },
                width: menu.width,
            },
            &self.loader,
        );
        self.menu.first = nodes.first;
        self.menu.choices = nodes
            .shown
            .iter()
            .copied()
            .filter(|&i| !menu.items[i].leaves)
            .collect();
        for (node, i) in &nodes.rows {
            if let Some(t) = menu.targets.get(*i) {
                self.targets.push((*node, t.clone()));
            }
        }
        self.menu.rows = nodes.rows.clone();
        self.menu.search = nodes.search;
        let row_of = |i: usize| nodes.rows.iter().find(|(_, x)| *x == i).map(|(n, _)| *n);
        let focus = match before {
            LayerFocus::Search => nodes.search,
            LayerFocus::Item(i) => row_of(i).or_else(|| nodes.rows.first().map(|(n, _)| *n)),
            _ => {
                // Just opened: the chosen row (shown), else the search box, else the first.
                let chosen = menu.items.iter().position(|x| x.chosen);
                match chosen.and_then(row_of) {
                    Some(n) => Some(n),
                    None => nodes.search.or_else(|| nodes.rows.first().map(|(n, _)| *n)),
                }
            }
        };
        self.ui.refocus(focus);
        self.menu.pending = Some(menu);
    }

    /// A dropdown row: its title (and detail) and a dropdown showing `current`; open,
    /// its menu of `options` (what each does, its label, chosen) shows in the layer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dropdown_row(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        options: Vec<(Target, Text, bool)>,
    ) {
        let items = options
            .iter()
            .map(|(_, label, on)| MenuItem::new(label.clone()).chosen(*on))
            .collect();
        let targets = options.into_iter().map(|(t, _, _)| t).collect();
        self.dropdown_menu(group, key, title, detail, current, items, targets);
    }

    /// A dropdown row with any menu items (icons, second lines, a row that leaves).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dropdown_menu(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: Option<&'static str>,
        current: Text,
        items: Vec<MenuItem>,
        targets: Vec<Target>,
    ) {
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(row, title, detail);
        self.dropdown_in(
            row,
            key,
            title,
            title.into(),
            current,
            None,
            items,
            targets,
            None,
        );
    }

    /// A dropdown added to a row the page made (`key` names it for opening and the
    /// keyboard's return; `menu` names its menu; `name` is the dropdown's own name, the
    /// row's title, which may be client text; `icon` before the value; `widths`: the
    /// dropdown's and its menu's, else by the list's length; a long list, 9 or more, has
    /// its search box whatever the widths).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dropdown_in(
        &mut self,
        row: NodeId,
        key: &'static str,
        menu: &'static str,
        name: Text,
        current: Text,
        icon: Option<Rc<dyn sash_ui::IconSource>>,
        items: Vec<MenuItem>,
        targets: Vec<Target>,
        widths: Option<(i32, i32)>,
    ) -> NodeId {
        let open = self.open == Some(key);
        let long = items.iter().filter(|x| !x.leaves).count() >= LONG_MENU;
        let (width, menu_width) = widths.unwrap_or(if long {
            (MENU_LONG, MENU_LONG)
        } else {
            (DROPDOWN, DROPDOWN)
        });
        let id = controls::add_dropdown(
            &mut self.ui,
            row,
            controls::Dropdown {
                name,
                value: current,
                icon,
                width,
                open,
                bare: true,
            },
            &self.loader,
        );
        self.targets.push((id, Target::Open(key)));
        if !open && self.menu.key == Some(key) {
            self.menu.key = None;
        }
        if open {
            if self.menu.key != Some(key) {
                self.menu.key = Some(key);
                self.menu.query.clear();
                // The chosen one shown.
                let chosen = items.iter().position(|x| x.chosen).unwrap_or(0);
                self.menu.first = controls::revealing(0, chosen, controls::MENU_ROWS);
            }
            self.menu.pending = Some(PendingMenu {
                anchor: id,
                name: menu,
                items,
                targets,
                search: long,
                width: menu_width,
            });
        }
        id
    }

    /// A segmented control row: its title and detail, then one segment per option.
    pub(super) fn segmented_row(&mut self, group: NodeId, c: &'static Choice) {
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(row, c.title, Some(c.detail));
        let value = self.value(c.key).to_owned();
        let labels: Vec<Text> = c.options.iter().map(|(_, l)| Text::from(*l)).collect();
        let chosen = c.options.iter().position(|(v, _)| *v == value);
        let segments = controls::add_segmented(&mut self.ui, row, c.title, &labels, chosen);
        for (id, (v, _)) in segments.into_iter().zip(c.options) {
            self.targets.push((id, Target::Set(c.key, (*v).to_owned())));
        }
    }

    /// Keys the open long menu takes before the widgets: an arrow at the edge of the
    /// shown rows scrolls the list by one. True: taken.
    pub fn menu_key(&mut self, key: Key) -> bool {
        let Some(menu) = &self.menu.pending else {
            return false;
        };
        if menu.items.len() < LONG_MENU {
            return false;
        }
        let Some(focused) = self.ui.focused() else {
            return false;
        };
        let Some(&(_, item)) = self.menu.rows.iter().find(|(n, _)| *n == focused) else {
            return false;
        };
        let Some(at) = self.menu.choices.iter().position(|&i| i == item) else {
            return false;
        };
        let rows = controls::MENU_ROWS;
        let count = self.menu.choices.len();
        let to = match key {
            Key::Down if at + 1 < count && at + 1 >= self.menu.first + rows => at + 1,
            Key::Up if at > 0 && at == self.menu.first => at - 1,
            _ => return false,
        };
        self.menu.first = controls::revealing(self.menu.first, to, rows);
        let item = self.menu.choices[to];
        self.rebuild_layer(LayerFocus::Item(item));
        true
    }

    /// The wheel over an open long menu scrolls it.
    pub(super) fn menu_scroll(&mut self, by: i32) -> bool {
        if self.menu.pending.is_none() || self.menu.choices.len() <= controls::MENU_ROWS {
            return false;
        }
        self.ui.roll_rows(controls::MENU_CHOICES, by as isize);
        self.menu_settle();
        true
    }

    /// The first row shown follows what scrolled; the rows that came to show are built.
    pub(super) fn menu_settle(&mut self) {
        let Some(first) = self.ui.row_at_top(controls::MENU_CHOICES) else {
            return;
        };
        let moved = first != self.menu.first;
        self.menu.first = first;
        if moved || self.ui.rows_stale(controls::MENU_CHOICES) {
            let before = self.layer_focus();
            self.rebuild_layer(before);
            self.ui.point_again();
        }
    }

    /// The menu's search text changed: the list again, from the top.
    pub(super) fn menu_searched(&mut self, node: NodeId) -> bool {
        if Some(node) != self.menu.search {
            return false;
        }
        let query = self.ui.field_text(node).unwrap_or_default().to_owned();
        // A menu built again puts its search text back in the new box, which says
        // "changed": the same text changes nothing (else that build would come again
        // and the row chosen next would be gone before its press is read).
        if query == self.menu.query {
            return true;
        }
        self.menu.query = query;
        self.menu.first = 0;
        self.rebuild_layer(LayerFocus::Search);
        true
    }

    /// Builds only the layer again (the page is unchanged).
    fn rebuild_layer(&mut self, focus: LayerFocus) {
        let menu_rows: Vec<NodeId> = self.menu.rows.iter().map(|(n, _)| *n).collect();
        self.targets.retain(|(n, _)| !menu_rows.contains(n));
        self.ui.begin_batch();
        self.clear(self.layer);
        self.build_overlay(focus);
        self.ui.end_batch();
    }

    /// The text fields in the layer: their names and what is typed.
    pub(super) fn layer_fields(&self) -> Vec<(Text, String)> {
        let tree = self.ui.tree();
        tree.order()
            .into_iter()
            .filter(|&n| self.ui.is_within(n, self.layer))
            .filter_map(|n| {
                let node = tree.get(n)?;
                if !matches!(node.kind, Kind::TextField(_)) {
                    return None;
                }
                Some((node.name()?.clone(), self.ui.field_text(n)?.to_owned()))
            })
            .collect()
    }

    /// Puts back what was typed in the layer's fields (matched by name).
    pub(super) fn restore_layer_fields(&mut self, typed: &[(Text, String)]) {
        for (name, text) in typed {
            if let Some(field) = self.layer_field(name)
                && self.ui.field_text(field).is_some_and(|t| t.is_empty())
            {
                self.ui.set_field_text(field, text);
            }
        }
    }

    /// The layer's text field of this name.
    fn layer_field(&self, name: &Text) -> Option<NodeId> {
        let tree = self.ui.tree();
        tree.order().into_iter().find(|&n| {
            self.ui.is_within(n, self.layer)
                && tree
                    .get(n)
                    .is_some_and(|x| matches!(x.kind, Kind::TextField(_)) && x.name() == Some(name))
        })
    }

    #[cfg(not(test))]
    fn test_dialog_shown(&mut self, _: NodeId) -> bool {
        false
    }

    /// Whether `node` is a row of the open menu.
    pub(super) fn in_menu(&self, node: NodeId) -> bool {
        self.menu.rows.iter().any(|(n, _)| *n == node)
    }

    /// A press outside the open menu closes it (focus back on its dropdown).
    pub(super) fn pressed_away(&mut self) -> bool {
        if !self.ui.take_press_away() || self.menu.pending.is_none() {
            return false;
        }
        if let Some(key) = self.open.take() {
            self.focus_after = Some(FocusAfter::Opener(key));
        }
        true
    }
}

/// A dropdown's width (mockups 40 to 47: 180) and a long list's (233, as its menu).
pub(super) const DROPDOWN: i32 = 180;
pub(super) const MENU_LONG: i32 = 233;

#[cfg(test)]
impl SettingsApp {
    /// The frame's test dialog: a password with its eye, a checkbox and two buttons
    /// (Cancel goes back from a sub-page, a harmless target; the action toggles a
    /// switch), the way a page's `dialog` hook draws one.
    fn test_dialog_shown(&mut self, layer: NodeId) -> bool {
        if !self.test_dialog {
            return false;
        }
        let d = controls::add_dialog(
            &mut self.ui,
            layer,
            "Join network",
            Some("Type the password.".into()),
        );
        let (_, eye) =
            controls::add_password(&mut self.ui, d.body, "Password", false, &self.loader);
        self.targets.push((eye, Target::Sub(Some(9))));
        let on = self.on("effects.dim");
        let check = controls::add_checkbox(&mut self.ui, d.body, "Dim", on, &self.loader);
        self.targets.push((check, Target::Toggle("effects.dim")));
        let (cancel, join) = controls::add_dialog_buttons(
            &mut self.ui,
            &d,
            "Cancel",
            "Join",
            controls::Tone::Accent,
        );
        self.targets.push((cancel, Target::Sub(None)));
        self.targets
            .push((join, Target::Toggle("effects.animations")));
        true
    }

    pub(super) fn close_test_dialog(&mut self) -> bool {
        std::mem::take(&mut self.test_dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dialog in the layer: the window under it is inert (Tab stays in the card),
    /// what is typed survives a build (a poll), the keyboard stays in its field, and
    /// Escape closes it.
    #[test]
    fn a_dialog_keeps_what_is_typed() {
        let mut app = SettingsApp::default();
        View::configure(&mut app.ui, WINDOW);
        app.test_dialog = true;
        app.rebuild();
        assert!(app.overlay_shown);
        let field = app.layer_field(&"Password".into()).expect("the field");
        // The bar is not under it.
        let children = app.ui.tree().get(app.layer).expect("layer").children();
        let host = app.ui.tree().get(children[0]).expect("host").children();
        let scrim = app.ui.tree().get(host[0]).expect("scrim").rect();
        assert_eq!((scrim.y, scrim.bottom()), (BAR, WINDOW.1 as i32));
        app.ui.set_focus(Some(field));
        app.ui.set_field_text(field, "secret");
        app.rebuild();
        let field = app
            .layer_field(&"Password".into())
            .expect("the field again");
        assert_eq!(app.ui.field_text(field), Some("secret"));
        assert_eq!(app.ui.focused(), Some(field), "the keyboard stays in it");
        for _ in 0..8 {
            app.ui.key(Key::Tab, std::time::Duration::ZERO);
            let f = app.ui.focused().expect("focus");
            assert!(app.ui.is_within(f, app.layer), "Tab stays in the dialog");
        }
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        app.ui.key(Key::Escape, std::time::Duration::ZERO);
        assert!(!app.react().quit);
        assert!(!app.overlay_shown, "closed");
    }

    /// A sub-page: opening it puts the keyboard on Back; Escape goes back to the row
    /// that opened it.
    #[test]
    fn a_sub_page_and_back() {
        let mut app = SettingsApp::default();
        app.page = Page::Displays;
        View::configure(&mut app.ui, WINDOW);
        app.rebuild();
        let change = app
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Sub(Some(super::super::displays::NIGHT_LIGHT_VIEW)))
            .map(|(n, _)| *n)
            .expect("the row's button");
        app.ui.set_focus(Some(change));
        app.ui.key(Key::Enter, std::time::Duration::ZERO);
        let _ = app.react();
        let back = app
            .targets
            .iter()
            .find(|(_, t)| *t == Target::Sub(None))
            .map(|(n, _)| *n);
        assert!(back.is_some());
        assert_eq!(app.ui.focused(), back, "on Back");
        app.ui.key(Key::Escape, std::time::Duration::ZERO);
        assert!(!app.react().quit);
        assert_eq!(app.sub, None);
        let again = app
            .targets
            .iter()
            .find(|(_, t)| matches!(t, Target::Sub(Some(_))))
            .map(|(n, _)| *n);
        assert_eq!(app.ui.focused(), again, "back on the row");
    }

    /// A long list (made-up icon themes): six rows and a search box; the arrows at the
    /// edge scroll it one row at a time, the wheel too; typing in the box filters it.
    #[test]
    fn a_long_menu_scrolls_and_searches() {
        let mut app = SettingsApp::default();
        app.icon_themes = (0..15).map(|i| format!("Made Up {i:02}")).collect();
        app.page = Page::Appearance;
        View::configure(&mut app.ui, WINDOW);
        app.open = Some("icon_theme");
        app.rebuild();
        assert_eq!(app.menu.rows.len(), controls::MENU_ROWS);
        assert!(app.menu.search.is_some(), "a search box");
        assert_eq!(app.ui.focused(), app.menu.rows.first().map(|(n, _)| *n));
        // Down to the last shown row, then once more: it scrolls by one.
        for _ in 0..controls::MENU_ROWS - 1 {
            assert!(!app.menu_key(Key::Down));
            app.ui.key(Key::Down, std::time::Duration::ZERO);
        }
        assert!(app.menu_key(Key::Down));
        assert_eq!(app.menu.first, 1);
        let focused = app.ui.focused().unwrap();
        assert_eq!(app.menu.rows.last().map(|(n, _)| *n), Some(focused));
        assert!(app.menu_scroll(1));
        assert_eq!(app.menu.first, 2);
        // A search: from the top, only what matches.
        let search = app.menu.search.unwrap();
        app.ui.set_field_text(search, "made up 1");
        assert!(app.menu_searched(app.menu.search.unwrap()));
        assert_eq!(app.menu.first, 0);
        assert_eq!(app.menu.choices.len(), 5, "Made Up 10 to 14");
        assert!(app.ui.issues().is_empty(), "{:?}", app.ui.issues());
        // A row found by the search is chosen by its press (the box the menu was built
        // with again says "changed"; that changes nothing).
        let _ = app.react();
        let (row, item) = app.menu.rows[2];
        app.ui.set_focus(Some(row));
        app.ui.key(Key::Enter, std::time::Duration::ZERO);
        let out = app.react();
        assert_eq!(out.settings.len(), 1, "chosen");
        assert_eq!(out.settings[0].0, "icon_theme");
        assert!(app.menu.choices.is_empty() || item >= 10);
    }
}
