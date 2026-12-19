// SPDX-License-Identifier: Apache-2.0

//! The shell's tray (CLAUDE.md, "The tray"): what the watcher hands over is kept here,
//! the dock's capsule shows up to three items and the chevron opens the rest; a click
//! asks for an activation token and the item gets it (ProvideXdgActivationToken)
//! before Activate. An item's menu (T2): a right click or the Menu key, a left click
//! on an item that is a menu or has no Activate; shown in the dock's menu style, a
//! submenu replacing the rows; a chosen entry gets the token first, then "clicked".

use std::{rc::Rc, time::Duration};

use sash_ui::{
    Rect, Text,
    app::{Ctl, PopupSide},
    icon::{IconSource, Symbol, SymbolIcon},
};

use super::Shell;
use crate::{
    dock::{self, TrayTile},
    menu::{Menu, Owner},
    notifications::{NoteIcon, banner},
    tray::{
        self, Item,
        menu::Entry,
        watcher::{Tray, TrayEvent},
    },
};

/// A tray item's menu: shown (or asked for), with the submenu path the rows show.
pub(super) struct TrayMenu {
    key: u64,
    anchor: Rect,
    entries: Vec<Entry>,
    /// Places of the submenu entries opened, from the top level.
    path: Vec<usize>,
    /// Asked for, not yet come.
    waiting: bool,
}

/// What a token was asked for.
#[derive(Clone, Copy)]
pub(super) enum TrayPending {
    Activate(u64),
    Entry(u64, i32),
}

/// The watcher's wake (something changed).
pub(super) const TRAY_WAKE: u64 = 6;
/// A click whose activation token has not come by then activates without one.
const TOKEN_WAIT: Duration = Duration::from_secs(1);

fn same_icon(a: &NoteIcon, b: &NoteIcon) -> bool {
    match (a, b) {
        (NoteIcon::None, NoteIcon::None) => true,
        (NoteIcon::Name(a), NoteIcon::Name(b)) => a == b,
        (
            NoteIcon::Image {
                width: aw,
                height: ah,
                rgba: a,
            },
            NoteIcon::Image {
                width: bw,
                height: bh,
                rgba: b,
            },
        ) => (aw, ah) == (bw, bh) && a == b,
        _ => false,
    }
}

/// Whether anything the dock shows differs (apps send the same values again often).
fn same(a: &Item, b: &Item) -> bool {
    a.id == b.id
        && a.title == b.title
        && a.status == b.status
        && a.item_is_menu == b.item_is_menu
        && a.has_menu == b.has_menu
        && same_icon(&a.icon, &b.icon)
        && same_icon(&a.attention_icon, &b.attention_icon)
}

/// An item's accessible name: its title, else its id, else "Tray item".
pub(super) fn name(item: &Item) -> Text {
    if !item.title.is_empty() {
        Text::Client(item.title.clone())
    } else if !item.id.is_empty() {
        Text::Client(item.id.clone())
    } else {
        "Tray item".into()
    }
}

/// A tray control's rectangle widened across the dock to the tiles' extent, so its
/// menu opens where the tiles' menus do (not over the dock).
pub(super) fn as_tile(side: dock::Side, icon: i32, r: Rect) -> Rect {
    if side.vertical() {
        Rect::new(dock::PADDING, r.y, icon, r.h)
    } else {
        Rect::new(r.x, dock::PADDING, r.w, icon)
    }
}

impl Shell {
    /// The tray's watcher (main.rs: the session bus; tests: a private bus).
    pub fn with_tray(mut self, tray: Option<Tray>) -> Self {
        self.tray = tray;
        self
    }

    /// The open menu's surface (tests).
    pub fn menu_surface(&self) -> Option<sash_ui::app::SurfaceId> {
        self.menu_surface
    }

    /// The tray items as the shell keeps them (tests).
    pub fn tray_items(&self) -> &[Item] {
        &self.tray_items
    }

    pub(super) fn start_tray(&mut self, ctl: &mut Ctl) {
        if let Some(t) = &self.tray {
            let waker = ctl.waker();
            t.set_wake(move || waker.wake(TRAY_WAKE));
        }
        self.tray_arrived(ctl);
    }

    pub(super) fn tray_arrived(&mut self, ctl: &mut Ctl) {
        let Some(events) = self.tray.as_ref().map(Tray::take) else {
            return;
        };
        let mut changed = false;
        for event in events {
            match event {
                TrayEvent::Changed(item) => {
                    match self.tray_items.iter_mut().find(|i| i.key == item.key) {
                        Some(old) if same(old, &item) => {}
                        Some(old) => {
                            *old = item;
                            changed = true;
                        }
                        None => {
                            self.tray_items.push(item);
                            changed = true;
                        }
                    }
                }
                TrayEvent::Removed(key) => {
                    let before = self.tray_items.len();
                    self.tray_items.retain(|i| i.key != key);
                    changed |= self.tray_items.len() != before;
                    if self.tray_menu.as_ref().is_some_and(|m| m.key == key) {
                        self.tray_menu = None;
                        if self.tray_menu_open(key) {
                            self.close_menu(ctl);
                        }
                    }
                }
                TrayEvent::NoActivate(key) => self.open_tray_menu(key, None),
                TrayEvent::MenuChanged(key) => {
                    // Read again only while it is on screen.
                    if self.tray_menu_open(key)
                        && let Some(t) = &self.tray
                    {
                        t.menu(key);
                    }
                }
                TrayEvent::Menu(key, entries) => self.tray_menu_came(key, entries, ctl),
            }
        }
        if changed {
            self.show_tray();
            self.refresh_dock(ctl);
        }
    }

    fn tray_icon(&self, icon: &NoteIcon) -> Rc<dyn IconSource> {
        banner::note_icon(&self.loader, icon)
            .unwrap_or_else(|| SymbolIcon::new(self.loader.clone(), Symbol::App))
    }

    /// Hands the dock the capsule's items and whether the chevron shows.
    fn show_tray(&mut self) {
        let (shown, hidden) = tray::split(&self.tray_items);
        let tiles = shown
            .iter()
            .map(|item| TrayTile {
                key: item.key,
                icon: self.tray_icon(item.shown_icon()),
                name: name(item),
            })
            .collect();
        self.docks[0].dock.set_tray(tiles, !hidden.is_empty());
    }

    /// A tray item was clicked (or chosen in the chevron's list): its menu if it is
    /// a menu; else a token first, and the item is activated when it comes (or
    /// without one after TOKEN_WAIT).
    pub(super) fn tray_click(&mut self, key: u64, ctl: &mut Ctl) {
        if self
            .tray_items
            .iter()
            .any(|i| i.key == key && i.item_is_menu)
        {
            self.open_tray_menu(key, None);
            return;
        }
        self.tray_pending(TrayPending::Activate(key), ctl);
    }

    fn tray_pending(&mut self, what: TrayPending, ctl: &mut Ctl) {
        self.next_tag += 1;
        self.tray_clicks.insert(self.next_tag, what);
        ctl.token(self.next_tag, self.menu_surface.or(self.docks[0].surface));
        ctl.timer(self.next_tag, TOKEN_WAIT);
    }

    /// An activation token (or its wait ended: `None`): true if it was a tray click's.
    pub(super) fn tray_token(&mut self, tag: u64, token: Option<String>) -> bool {
        let Some(what) = self.tray_clicks.remove(&tag) else {
            return false;
        };
        let token = token.filter(|t| !t.is_empty());
        if let Some(t) = &self.tray {
            match what {
                TrayPending::Activate(key) => t.activate(key, token),
                TrayPending::Entry(key, id) => t.menu_click(key, id, token),
            }
        }
        true
    }

    /// Where an item's menu opens: over its icon, else over the chevron (an item
    /// under it), else the right zone's start.
    fn tray_anchor(&self, key: u64) -> Option<Rect> {
        let (items, chevron) = self.dock().tray_rects();
        items
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, r)| *r)
            .or(chevron)
    }

    /// Whether `key`'s menu is the open menu.
    fn tray_menu_open(&self, key: u64) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|m| m.owner == Owner::TrayMenu(key))
    }

    /// Asks for `key`'s menu (it opens when it comes), over `anchor` or its icon.
    pub(super) fn open_tray_menu(&mut self, key: u64, anchor: Option<Rect>) {
        let has = self.tray_items.iter().any(|i| i.key == key && i.has_menu);
        let (Some(t), true) = (&self.tray, has) else {
            return;
        };
        let Some(anchor) = anchor.or_else(|| self.tray_anchor(key)) else {
            return;
        };
        let anchor = as_tile(self.dock().side, self.dock().icon(), anchor);
        t.menu(key);
        self.tray_menu = Some(TrayMenu {
            key,
            anchor,
            entries: Vec::new(),
            path: Vec::new(),
            waiting: true,
        });
    }

    /// A menu came: shown if it was asked for, or it is open (then its rows are
    /// replaced, the submenu kept where it still is).
    fn tray_menu_came(&mut self, key: u64, entries: Vec<Entry>, ctl: &mut Ctl) {
        let open = self.tray_menu_open(key);
        let Some(m) = self.tray_menu.as_mut().filter(|m| m.key == key) else {
            return;
        };
        if !m.waiting && !open {
            return;
        }
        m.waiting = false;
        m.entries = entries;
        let mut level = &m.entries;
        let mut kept = 0;
        for &place in &m.path {
            match level.get(place).filter(|e| e.submenu) {
                Some(e) => {
                    level = &e.children;
                    kept += 1;
                }
                None => break,
            }
        }
        m.path.truncate(kept);
        if m.entries.is_empty() {
            if open {
                self.close_menu(ctl);
            }
            return;
        }
        self.show_tray_menu(ctl);
    }

    /// Opens the rows of the menu's current level (again).
    fn show_tray_menu(&mut self, ctl: &mut Ctl) {
        let (Some(parent), Some(m)) = (self.docks[0].surface, &self.tray_menu) else {
            return;
        };
        let mut level = &m.entries;
        for &place in &m.path {
            if let Some(e) = level.get(place) {
                level = &e.children;
            }
        }
        let menu = Menu::for_tray_menu(self.theme, &self.loader, m.key, level, !m.path.is_empty());
        let anchor = m.anchor;
        let side = match self.dock().side {
            dock::Side::Bottom => PopupSide::Above,
            dock::Side::Left => PopupSide::Right,
            dock::Side::Right => PopupSide::Left,
        };
        self.open_menu(menu, parent, anchor, side, ctl);
    }

    /// A tray menu's row: an entry (the token first), a submenu, or Back.
    pub(super) fn tray_menu_row(&mut self, key: u64, action: crate::menu::Action, ctl: &mut Ctl) {
        use crate::menu::Action;
        match action {
            Action::TrayEntry(id) => self.tray_pending(TrayPending::Entry(key, id), ctl),
            Action::TraySubmenu(place) => {
                if let Some(m) = self.tray_menu.as_mut().filter(|m| m.key == key) {
                    m.path.push(place);
                    self.show_tray_menu(ctl);
                }
            }
            Action::TrayBack => {
                if let Some(m) = self.tray_menu.as_mut().filter(|m| m.key == key) {
                    m.path.pop();
                    self.show_tray_menu(ctl);
                }
            }
            _ => {}
        }
    }

    /// The chevron: the items not in the capsule, as a menu over it.
    pub(super) fn tray_more(&mut self, anchor: Rect, ctl: &mut Ctl) {
        let Some(parent) = self.docks[0].surface else {
            return;
        };
        let (_, hidden) = tray::split(&self.tray_items);
        let rows: Vec<(u64, Text)> = hidden.iter().map(|i| (i.key, name(i))).collect();
        let menu = Menu::for_tray(self.theme, &rows);
        let anchor = as_tile(self.dock().side, self.dock().icon(), anchor);
        let side = match self.dock().side {
            dock::Side::Bottom => PopupSide::Above,
            dock::Side::Left => PopupSide::Right,
            dock::Side::Right => PopupSide::Left,
        };
        self.open_menu(menu, parent, anchor, side, ctl);
    }
}
