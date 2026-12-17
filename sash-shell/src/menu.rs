// SPDX-License-Identifier: Apache-2.0

//! The context menu of a dock tile or a launcher app (owner, 2026-12-12): a popup the
//! compositor places next to the tile, with the keyboard while it is open (arrows,
//! Enter, Escape); a press outside it closes it.
//!
//! An app's menu lists its windows by title, those on screen under "Windows" and the
//! minimized ones under "Minimized" (a click brings that one forward), then New window
//! (or Open), Pin to dock or Unpin from dock, Move left and Move right for a pinned app
//! (up and down on a side dock), and Close window or Close all N windows.
//!
//! A single window's menu (its own tile, or an app tile with one window) also has
//! "Move to workspace N" rows for every other workspace in use and "Move to a new
//! workspace" for the empty one at the end (owner, 2026-12-16; step W2), at most
//! MAX_WORKSPACE_ROWS.
//!
//! Only values already in docs/design.md (owner, 2026-12-12; a menu section is still
//! to be designed): rows are sash-ui's flat buttons (34 high, 13 px text, padding 13,
//! hover 5%, pressed 8%); headers 13/600 in the secondary token; the raised surface with
//! a hairline edge; padding 8; radius by the spec's rule (the shorter side x 0.236, at
//! most 21); width between 144 and 377 (the Fibonacci scale), titles cut with an
//! ellipsis. Titles are untrusted (client text) and never logged.

use std::{cell::RefCell, rc::Rc};

use sash_ui::{
    Align, Insets, Node, NodeId, Paint, Size, TextStyle, Ui, UiEvent, controls,
    geometry::Rect,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Surface, TextLevel, Theme},
    ui::radius,
};

use crate::{
    apps::Apps,
    dock::{FOCUSED, MINIMIZED, Win},
    tray::menu::{Entry, Toggle},
};

/// Padding around the rows.
const PADDING: i32 = 8;
/// The menu's width, at least and at most.
pub const MIN_WIDTH: i32 = 144;
pub const MAX_WIDTH: i32 = 377;
/// The gap between the menu and its tile (the inner gap).
pub const GAP: i32 = 8;
/// Windows listed by title, at most (Close all still counts every one).
pub const MAX_WINDOWS: usize = 13;
/// "Move to workspace N" rows, at most (mod+Shift+1 to 9 reach as many).
pub const MAX_WORKSPACE_ROWS: usize = 9;
/// The launcher's power menu (docs/design.md, the launcher close-up 09): 208 wide,
/// rows 34 with a 17 glyph, 10 from the edge and 10 before the label; it opens 8
/// above the power button.
pub const POWER_WIDTH: i32 = 208;
const POWER_GLYPH: i32 = 17;
const POWER_ROW_GAP: i32 = 10;
pub const POWER_GAP: i32 = 8;

/// What a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Restore (if minimized), focus and raise this window.
    Activate(String),
    /// Start the app (Open: as a click in the launcher; a running app of Sash's own
    /// is brought forward).
    Launch(usize),
    /// Another window of the app (owner, 2026-12-16): Sash's own apps but Settings get
    /// another copy; others are started again.
    NewWindow(usize),
    Pin(usize),
    Unpin(usize),
    /// Move an app's dock tile one place towards the start (-1) or the end (+1).
    Move(usize, i32),
    /// Ask these windows to close.
    Close(Vec<String>),
    /// Send this window to workspace n (0 is workspace 1; the last, the empty one).
    MoveToWorkspace(String, usize),
    /// Put a shortcut to the app on the desktop.
    AddToDesktop(usize),
    /// A row of the desktop's menu.
    Desktop(crate::desktop_items::MenuAction),
    /// Activate this tray item (the chevron's list).
    Tray(u64),
    /// A tray item's menu: choose its entry with this id.
    TrayEntry(i32),
    /// A tray item's menu: show the submenu of the entry at this place in the rows.
    TraySubmenu(usize),
    /// A tray item's menu: back to the level above.
    TrayBack,
    /// The launcher's power menu.
    Power(crate::launcher::Power),
    /// Stop this screen cast (the sharing indicator's menu).
    StopSharing(u64),
    /// Stop every capture (the indicator shows with none the shell knows of).
    StopAllSharing,
}

/// What the menu stands for (to find it again, and in tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    DockApp(usize),
    DockWindow(String),
    LauncherApp(usize),
    /// The tray's chevron: the items not in the capsule.
    TrayMore,
    /// A tray item's own menu (com.canonical.dbusmenu).
    TrayMenu(u64),
    /// The desktop's menu (its items, or the empty desktop).
    Desktop,
    /// The launcher's power button.
    LauncherPower,
    /// The dock's screen sharing indicator.
    Sharing,
}

pub struct Menu {
    pub ui: Ui,
    pub owner: Owner,
    rows: Vec<(NodeId, Action)>,
}

/// What the menu reported.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub actions: Vec<Action>,
    /// Escape, or a row was used: the menu closes.
    pub close: bool,
}

impl Menu {
    fn new(theme: Theme, owner: Owner, name: &'static str) -> Self {
        let root = Node::column()
            .padding(Insets::all(PADDING))
            .align(Align::Stretch)
            .named(name);
        Self {
            ui: Ui::new(root, theme, Surface::Raised),
            owner,
            rows: Vec::new(),
        }
    }

    fn row(&mut self, label: impl Into<sash_ui::Text>, action: Action) {
        let root = self.ui.root();
        let node = self.ui.add(root, Node::button(label).width(Size::Flex(1)));
        self.rows.push((node, action));
    }

    fn header(&mut self, text: &'static str) {
        let root = self.ui.root();
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(sash_ui::tree::BUTTON_HEIGHT))
                .padding(Insets {
                    top: 0,
                    right: sash_ui::tree::BUTTON_PADDING,
                    bottom: 0,
                    left: sash_ui::tree::BUTTON_PADDING,
                })
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Secondary),
        );
    }

    fn separator(&mut self) {
        let root = self.ui.root();
        let around = self.ui.add(
            root,
            Node::column().padding(Insets {
                top: PADDING / 2,
                right: 0,
                bottom: PADDING / 2,
                left: 0,
            }),
        );
        self.ui.add(
            around,
            Node::separator(1)
                .width(Size::Flex(1))
                .height(Size::Fixed(1)),
        );
    }

    fn title(win: &Win) -> sash_ui::Text {
        if win.title.is_empty() {
            "Untitled window".into()
        } else {
            sash_ui::Text::Client(win.title.clone())
        }
    }

    /// The window rows: on screen under "Windows", minimized under "Minimized", the
    /// most recently focused first.
    fn windows(&mut self, sorted: &[&Win]) {
        let sorted = sorted.to_vec();
        let (shown, minimized): (Vec<&Win>, Vec<&Win>) =
            sorted.into_iter().partition(|w| w.state & MINIMIZED == 0);
        let mut listed = 0;
        for (header, group) in [("Windows", shown), ("Minimized", minimized)] {
            if group.is_empty() || listed >= MAX_WINDOWS {
                continue;
            }
            self.header(header);
            for w in group {
                if listed >= MAX_WINDOWS {
                    break;
                }
                self.row(Self::title(w), Action::Activate(w.identifier.clone()));
                listed += 1;
            }
        }
    }

    fn close_row(&mut self, windows: &[&Win]) {
        match windows.len() {
            0 => {}
            1 => self.row(
                "Close window",
                Action::Close(vec![windows[0].identifier.clone()]),
            ),
            n => self.row(
                format!("Close all {n} windows"),
                Action::Close(windows.iter().map(|w| w.identifier.clone()).collect()),
            ),
        }
    }

    /// "Move to workspace N" for `win`, on every workspace of `count` but its own (the
    /// last, empty one: "Move to a new workspace"), after a separator. Nothing with one
    /// workspace or before sash-wm told them.
    fn workspace_rows(&mut self, win: &Win, count: Option<usize>) {
        let Some(count) = count.filter(|c| *c > 1) else {
            return;
        };
        self.separator();
        for index in (0..count)
            .filter(|i| *i != win.workspace)
            .take(MAX_WORKSPACE_ROWS)
        {
            let label = if index + 1 == count {
                "Move to a new workspace".to_owned()
            } else {
                format!("Move to workspace {}", index + 1)
            };
            self.row(
                label,
                Action::MoveToWorkspace(win.identifier.clone(), index),
            );
        }
    }

    /// Pin or Unpin, then Add to desktop while the desktop shows items (`desktop`).
    fn pin_rows(&mut self, apps: &Apps, index: usize, desktop: bool) {
        if apps.pinned.contains(&index) {
            self.row("Unpin from dock", Action::Unpin(index));
        } else {
            self.row("Pin to dock", Action::Pin(index));
        }
        if desktop {
            self.row("Add to desktop", Action::AddToDesktop(index));
        }
    }

    /// Move rows for a dock tile at place `at` of `count` app tiles (pinned or not).
    fn move_rows(&mut self, index: usize, (at, count): (usize, usize), vertical: bool) {
        let (back, forward) = if vertical {
            ("Move up", "Move down")
        } else {
            ("Move left", "Move right")
        };
        if at > 0 {
            self.row(back, Action::Move(index, -1));
        }
        if at + 1 < count {
            self.row(forward, Action::Move(index, 1));
        }
    }

    /// The menu of an app's dock tile; `windows` are the app's windows; `place` is
    /// the tile's place among the dock's app tiles and their number.
    pub fn for_app(
        theme: Theme,
        apps: &Apps,
        index: usize,
        windows: &[&Win],
        place: Option<(usize, usize)>,
        vertical: bool,
        desktop: bool,
    ) -> Self {
        Self::for_app_in(theme, apps, index, windows, place, vertical, desktop, None)
    }

    /// `for_app` with `workspaces` (how many, once sash-wm told them): an app with one
    /// window gets the "Move to workspace N" rows.
    #[allow(clippy::too_many_arguments)]
    pub fn for_app_in(
        theme: Theme,
        apps: &Apps,
        index: usize,
        windows: &[&Win],
        place: Option<(usize, usize)>,
        vertical: bool,
        desktop: bool,
        workspaces: Option<usize>,
    ) -> Self {
        // The focused window, then the most recently focused (rows and Close all).
        let mut sorted: Vec<&Win> = windows.to_vec();
        sorted.sort_by_key(|w| std::cmp::Reverse((w.state & FOCUSED != 0, w.focused_at)));
        let windows = &sorted[..];
        let mut menu = Self::new(theme, Owner::DockApp(index), "App menu");
        menu.windows(windows);
        if !windows.is_empty() {
            menu.separator();
        }
        // Settings has one window: no New window once it is open (owner, 2026-12-16;
        // every other app has one).
        if windows.is_empty() {
            menu.row("Open", Action::Launch(index));
        } else if apps.settings != Some(index) {
            menu.row("New window", Action::NewWindow(index));
        }
        menu.pin_rows(apps, index, desktop);
        if let Some(place) = place {
            menu.move_rows(index, place, vertical);
        }
        if let [win] = windows {
            menu.workspace_rows(win, workspaces);
        }
        if !windows.is_empty() {
            menu.separator();
            menu.close_row(windows);
        }
        menu
    }

    /// The menu of a window's own tile (a minimized window, or one of no known app).
    pub fn for_window(theme: Theme, apps: &Apps, win: &Win, desktop: bool) -> Self {
        Self::for_window_in(theme, apps, win, desktop, None)
    }

    /// `for_window` with `workspaces` (how many, once sash-wm told them): the "Move to
    /// workspace N" rows.
    pub fn for_window_in(
        theme: Theme,
        apps: &Apps,
        win: &Win,
        desktop: bool,
        workspaces: Option<usize>,
    ) -> Self {
        let mut menu = Self::new(
            theme,
            Owner::DockWindow(win.identifier.clone()),
            "Window menu",
        );
        menu.windows(&[win]);
        if let Some(index) = apps.for_app_id(&win.app_id) {
            menu.separator();
            if apps.settings != Some(index) {
                menu.row("New window", Action::NewWindow(index));
            }
            menu.pin_rows(apps, index, desktop);
        }
        menu.workspace_rows(win, workspaces);
        menu.separator();
        menu.close_row(&[win]);
        menu
    }

    /// The menu of an app in the launcher: Open, then New window while the app has a
    /// window (owner, 2026-12-16: the keyboard's way to a second window; not Settings,
    /// which has one), then the pin rows.
    pub fn for_launcher_app(
        theme: Theme,
        apps: &Apps,
        index: usize,
        desktop: bool,
        has_window: bool,
    ) -> Self {
        let mut menu = Self::new(theme, Owner::LauncherApp(index), "App menu");
        menu.row("Open", Action::Launch(index));
        if has_window && apps.settings != Some(index) {
            menu.row("New window", Action::NewWindow(index));
        }
        menu.pin_rows(apps, index, desktop);
        menu
    }

    /// The desktop's menu (docs/design.md, "DESKTOP"): its rows, "Open with" apps by
    /// name under a header, disabled rows shown disabled.
    pub fn for_desktop(
        theme: Theme,
        apps: &Apps,
        rows: Vec<(String, crate::desktop_items::MenuAction, bool)>,
    ) -> Self {
        use crate::desktop_items::MenuAction as D;
        let items = rows.first().is_some_and(|r| r.1 == D::Open);
        let name = if items { "Item menu" } else { "Desktop menu" };
        let mut menu = Self::new(theme, Owner::Desktop, name);
        let mut header = false;
        for (label, action, enabled) in rows {
            let text: sash_ui::Text = match &action {
                D::OpenWith(id) => {
                    let Some(i) = apps.by_id(id) else {
                        continue;
                    };
                    if !header {
                        menu.separator();
                        menu.header("Open with");
                        header = true;
                    }
                    sash_ui::Text::Client(apps.entries[i].name.clone())
                }
                _ => {
                    if header || (action == D::Arrange) || (action == D::Wallpaper) {
                        menu.separator();
                        header = false;
                    }
                    label.into()
                }
            };
            let root = menu.ui.root();
            let node = menu.ui.add(
                root,
                Node::button(text).width(Size::Flex(1)).disabled(!enabled),
            );
            menu.rows.push((node, Action::Desktop(action)));
        }
        menu
    }

    /// The screen sharing indicator's list (owner, 2026-12-17): "Sharing with" and a
    /// "Stop sharing with «app»" row per cast (the app id as the portal gave it: client
    /// text; "an app" when empty). With no cast the shell knows of (sash-wm still
    /// counts sessions), one "Stop sharing" row stops every capture.
    pub fn for_sharing(theme: Theme, casts: &[(u64, sash_text::ClientText)]) -> Self {
        let mut menu = Self::new(theme, Owner::Sharing, "Screen sharing");
        menu.header("Sharing your screen");
        if casts.is_empty() {
            menu.row("Stop sharing", Action::StopAllSharing);
        }
        for (id, app) in casts {
            let label = if app.is_empty() {
                sash_ui::Text::Own("Stop sharing with an app".into())
            } else {
                sash_ui::Text::Client(app.prefixed("Stop sharing with"))
            };
            menu.row(label, Action::StopSharing(*id));
        }
        menu
    }

    /// The chevron's list: the tray items not in the capsule, by name (CLAUDE.md, "The
    /// tray"); a row activates its item.
    pub fn for_tray(theme: Theme, items: &[(u64, sash_ui::Text)]) -> Self {
        let mut menu = Self::new(theme, Owner::TrayMore, "Tray items");
        for (key, name) in items {
            menu.row(name.clone(), Action::Tray(*key));
        }
        menu
    }

    /// A tray item's menu at one level (CLAUDE.md, "The tray"): the app's labels
    /// (client text, access keys gone), separators, disabled entries shown disabled,
    /// a check glyph on chosen check and radio entries, a chevron on entries with a
    /// submenu. A submenu replaces the rows, with a Back row first (`nested`).
    pub fn for_tray_menu(
        theme: Theme,
        loader: &std::rc::Rc<std::cell::RefCell<sash_ui::IconLoader>>,
        key: u64,
        entries: &[Entry],
        nested: bool,
    ) -> Self {
        let mut menu = Self::new(theme, Owner::TrayMenu(key), "App menu");
        let glyph = |symbol| sash_ui::icon::SymbolIcon::new(loader.clone(), symbol);
        if nested {
            let root = menu.ui.root();
            let node = menu.ui.add(
                root,
                Node::button("Back")
                    .with_icon(glyph(sash_ui::Symbol::ChevronLeft))
                    .width(Size::Flex(1)),
            );
            menu.rows.push((node, Action::TrayBack));
            menu.separator();
        }
        // No separator first, last or twice in a row.
        let mut pending_separator = false;
        let mut any = false;
        for (place, e) in entries.iter().enumerate() {
            if e.separator {
                pending_separator = any;
                continue;
            }
            if pending_separator {
                menu.separator();
                pending_separator = false;
            }
            any = true;
            let label: sash_ui::Text = if e.label.is_empty() {
                "Menu item".into()
            } else {
                sash_ui::Text::Client(e.label.clone())
            };
            let mut node = Node::button(label)
                .width(Size::Flex(1))
                .disabled(!e.enabled);
            let chosen = matches!(e.toggle, Toggle::Check(true) | Toggle::Radio(true));
            if e.submenu {
                node = node.with_icon(glyph(sash_ui::Symbol::ChevronRight));
            } else if chosen {
                node = node.with_icon(glyph(sash_ui::Symbol::Check));
            }
            let action = if e.submenu {
                Action::TraySubmenu(place)
            } else {
                Action::TrayEntry(e.id)
            };
            let root = menu.ui.root();
            let id = menu.ui.add(root, node);
            menu.rows.push((id, action));
        }
        menu
    }

    /// The launcher's power menu (owner, 2026-12-16; the launcher close-up 09): Lock
    /// and Log out, a line, then Sleep, Restart and Shut down, on the popover token
    /// with a hairline inside its edge.
    pub fn for_power(theme: Theme, loader: &Rc<RefCell<IconLoader>>) -> Self {
        use crate::launcher::Power;
        let (padding, line) = (controls::MENU_PADDING, controls::MENU_DIVIDER);
        let root = Node::column()
            .width(Size::Fixed(POWER_WIDTH))
            .padding(Insets::all(padding))
            .align(Align::Stretch)
            .fill(Paint::Popover)
            .radius(controls::MENU_RADIUS)
            .ring(Paint::Hairline, 1.0)
            .group()
            .named("Power");
        let mut ui = Ui::new(root, theme, Surface::Raised);
        // Outside the rounded panel the surface is clear.
        ui.set_transparent();
        let mut menu = Self {
            ui,
            owner: Owner::LauncherPower,
            rows: Vec::new(),
        };
        let rows = [
            (Symbol::Lock, "Lock", Power::Lock),
            (Symbol::LogOut, "Log out", Power::LogOut),
            (Symbol::Suspend, "Sleep", Power::Suspend),
            (Symbol::Restart, "Restart", Power::Restart),
            (Symbol::Power, "Shut down", Power::PowerOff),
        ];
        for (i, (symbol, label, power)) in rows.into_iter().enumerate() {
            let root = menu.ui.root();
            if i == 2 {
                let around = menu.ui.add(
                    root,
                    Node::column().padding(Insets {
                        top: line.0,
                        right: line.1,
                        bottom: line.0,
                        left: line.1,
                    }),
                );
                menu.ui.add(
                    around,
                    Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(1))
                        .fill(Paint::Hairline)
                        .radius(0.0),
                );
            }
            let row = menu.ui.add(
                root,
                Node::row()
                    .height(Size::Fixed(controls::CONTROL_HEIGHT))
                    .padding(Insets {
                        top: 0,
                        right: POWER_ROW_GAP,
                        bottom: 0,
                        left: POWER_ROW_GAP,
                    })
                    .spacing(POWER_ROW_GAP)
                    .align(Align::Center)
                    .radius(controls::CONTROL_RADIUS)
                    .pressable(label),
            );
            menu.ui.add(
                row,
                Node::icon(SymbolIcon::new(loader.clone(), symbol)).icon_size(POWER_GLYPH),
            );
            menu.ui
                .add(row, Node::label(label).text_style(TextStyle::LABEL));
            menu.rows.push((row, Action::Power(power)));
        }
        // Up and Down move through the rows from the start (no ring until a key).
        let first = menu.rows.first().map(|(n, _)| *n);
        menu.ui.refocus(first);
        menu
    }

    /// The size the menu asks for (logical): its rows, between the width limits.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        if self.owner == Owner::LauncherPower {
            // Its own width and panel (drawn by its root).
            return (w.max(1) as u32, h.max(1) as u32);
        }
        let w = w.clamp(MIN_WIDTH, MAX_WIDTH);
        // The panel's corners follow the spec's rule for this size.
        self.ui.set_panel(radius(Rect::sized(w, h), 1.0));
        (w as u32, h.max(1) as u32)
    }

    /// The rows in order, with what they do (tests).
    pub fn actions(&self) -> Vec<Action> {
        self.rows.iter().map(|(_, a)| a.clone()).collect()
    }

    /// The node of the row doing `action` (tests).
    pub fn node_of(&self, action: &Action) -> Option<NodeId> {
        self.rows.iter().find(|(_, a)| a == action).map(|(n, _)| *n)
    }

    /// What the rows were asked to do since the last call.
    pub fn take(&mut self) -> Outcome {
        let mut out = Outcome::default();
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    if let Some((_, action)) = self.rows.iter().find(|(n, _)| *n == node) {
                        out.actions.push(action.clone());
                        out.close = true;
                    }
                }
                UiEvent::Escape => out.close = true,
                UiEvent::Menu(_)
                | UiEvent::Scroll(_)
                | UiEvent::TextChanged(_)
                | UiEvent::Changed(_) => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use sash_text::ClientText;
    use sash_ui::{Canvas, Pointer, View};

    use super::*;
    use crate::desktop;

    fn apps() -> Apps {
        let entry = |id: &str, name: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
            desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        Apps::from_entries(vec![
            entry("foot.desktop", "Terminal"),
            entry("firefox.desktop", "Browser"),
            entry("org.example.Other.desktop", "Other"),
        ])
    }

    fn win(identifier: &str, title: &str, state: u32, focused_at: u64) -> Win {
        Win {
            identifier: identifier.into(),
            title: ClientText::from(title),
            app_id: "foot".into(),
            state,
            focused_at,
            workspace: 0,
        }
    }

    /// Draws the menu at its size; returns the pixels and the size.
    pub(super) fn render(menu: &mut Menu) -> (Vec<u8>, u32, u32) {
        let (w, h) = menu.size();
        View::configure(&mut menu.ui, (w, h));
        let mut pixels = vec![0; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::sized(w as i32, h as i32)).expect("canvas");
        canvas.clear();
        menu.ui.draw(&mut canvas);
        (pixels, w, h)
    }

    /// Sash's own apps but Settings offer New window while open (owner, 2026-12-16):
    /// on their app tile and on a window's own tile; Settings never does.
    #[test]
    fn new_window_for_sashs_own_apps_but_not_settings() {
        let mut apps = apps();
        apps.add_settings();
        apps.add_files();
        apps.add_text_editor();
        apps.add_gallery();
        apps.add_software();
        apps.add_system_monitor();
        apps.add_calculator();
        let open = win("w", "Window", 0, 1);
        let own = [
            apps.files_app,
            apps.text_editor,
            apps.gallery,
            apps.software,
            apps.system_monitor,
            apps.calculator,
        ];
        for index in own {
            let index = index.expect("added");
            let menu = Menu::for_app(Theme::dark(), &apps, index, &[&open], None, false, false);
            assert!(
                menu.actions().contains(&Action::NewWindow(index)),
                "{:?}",
                apps.entries[index].id
            );
            assert!(names_of(&menu).contains(&"New window".to_owned()));
            let menu = Menu::for_app(Theme::dark(), &apps, index, &[], None, false, false);
            assert!(menu.actions().contains(&Action::Launch(index)), "Open");
        }
        let settings = apps.settings.expect("added");
        let menu = Menu::for_app(Theme::dark(), &apps, settings, &[&open], None, false, false);
        assert!(
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::NewWindow(_) | Action::Launch(_))),
            "Settings has one window"
        );
        assert!(!names_of(&menu).contains(&"New window".to_owned()));
        // A window's own tile: the same rule.
        let mut files_win = win("f", "Home", 0, 1);
        files_win.app_id = "sash-files".into();
        let menu = Menu::for_window(Theme::dark(), &apps, &files_win, false);
        assert!(
            menu.actions()
                .contains(&Action::NewWindow(apps.files_app.unwrap()))
        );
        let mut settings_win = win("s", "Settings", 0, 1);
        settings_win.app_id = "sash-settings".into();
        let menu = Menu::for_window(Theme::dark(), &apps, &settings_win, false);
        assert!(
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::NewWindow(_))),
        );
    }

    #[test]
    fn an_apps_menu_lists_its_windows_then_its_actions() {
        let apps = apps();
        let (foot, browser) = (apps.pinned[0], apps.pinned[1]);
        let a = win("a", "Logs", 0, 1);
        let b = win("b", "Build", FOCUSED, 3);
        let c = win("c", "", MINIMIZED, 2);
        let menu = Menu::for_app(
            Theme::dark(),
            &apps,
            foot,
            &[&a, &b, &c],
            Some((0, 2)),
            false,
            true,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::Activate("b".into()),
                Action::Activate("a".into()),
                Action::Activate("c".into()),
                Action::NewWindow(foot),
                Action::Unpin(foot),
                Action::AddToDesktop(foot),
                Action::Move(foot, 1),
                Action::Close(vec!["b".into(), "c".into(), "a".into()]),
            ]
        );
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        // The headers name the groups (read out in tree order).
        let names: Vec<String> = menu
            .ui
            .semantics()
            .iter()
            .filter_map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
                _ => None,
            })
            .collect();
        for wanted in [
            "Windows",
            "Minimized",
            "Untitled window",
            "Close all 3 windows",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        // The last pinned app moves left only; a side dock says up and down.
        let menu = Menu::for_app(
            Theme::dark(),
            &apps,
            browser,
            &[],
            Some((1, 2)),
            true,
            false,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::Launch(browser),
                Action::Unpin(browser),
                Action::Move(browser, -1)
            ]
        );
        assert!(names_of(&menu).contains(&"Move up".to_owned()));
        assert!(
            names_of(&menu).contains(&"Open".to_owned()),
            "not running: Open"
        );
        // Not pinned but running, in the middle of three app tiles: it moves both ways.
        let other = 2;
        let o = win("o", "Other", 0, 1);
        let menu = Menu::for_app(
            Theme::dark(),
            &apps,
            other,
            &[&o],
            Some((1, 3)),
            false,
            false,
        );
        assert_eq!(
            menu.actions(),
            vec![
                Action::Activate("o".into()),
                Action::NewWindow(other),
                Action::Pin(other),
                Action::Move(other, -1),
                Action::Move(other, 1),
                Action::Close(vec!["o".into()]),
            ]
        );
        // The launcher's menu is Open and Pin; New window too while the app has a
        // window (owner, 2026-12-16).
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, other, false, false);
        assert_eq!(
            menu.actions(),
            vec![Action::Launch(other), Action::Pin(other)]
        );
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, other, false, true);
        assert_eq!(
            menu.actions(),
            vec![
                Action::Launch(other),
                Action::NewWindow(other),
                Action::Pin(other)
            ]
        );
        assert!(names_of(&menu).contains(&"New window".to_owned()));
    }

    /// The launcher's New window is never offered for Settings (one window), also when
    /// it has one; Sash's own apps get it like any other.
    #[test]
    fn the_launcher_offers_new_window_but_not_for_settings() {
        let mut apps = apps();
        apps.add_settings();
        apps.add_files();
        let settings = apps.settings.expect("added");
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, settings, false, true);
        assert!(!menu.actions().contains(&Action::NewWindow(settings)));
        let files = apps.files_app.expect("added");
        let menu = Menu::for_launcher_app(Theme::dark(), &apps, files, false, true);
        assert!(menu.actions().contains(&Action::NewWindow(files)));
    }

    /// A single window's menu moves it to every other workspace (owner, 2026-12-16):
    /// numbered rows, the empty one at the end as "a new workspace"; an app with more
    /// than one window, one workspace, or no workspaces told yet: no rows.
    #[test]
    fn a_single_window_moves_to_the_other_workspaces() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut w = win("w", "Window", 0, 1);
        w.workspace = 1;
        let menu = Menu::for_app_in(
            Theme::dark(),
            &apps,
            foot,
            &[&w],
            None,
            false,
            false,
            Some(4),
        );
        let moves: Vec<Action> = menu
            .actions()
            .into_iter()
            .filter(|a| matches!(a, Action::MoveToWorkspace(..)))
            .collect();
        assert_eq!(
            moves,
            vec![
                Action::MoveToWorkspace("w".into(), 0),
                Action::MoveToWorkspace("w".into(), 2),
                Action::MoveToWorkspace("w".into(), 3),
            ]
        );
        let names = names_of(&menu);
        for wanted in [
            "Move to workspace 1",
            "Move to workspace 3",
            "Move to a new workspace",
        ] {
            assert!(names.iter().any(|n| n == wanted), "{wanted} in {names:?}");
        }
        assert_eq!(menu.ui.issues(), vec![], "every row has a name");
        let menu = Menu::for_window_in(Theme::dark(), &apps, &w, false, Some(2));
        assert!(
            menu.actions()
                .contains(&Action::MoveToWorkspace("w".into(), 0))
        );
        // Two windows, one workspace, or none told: no rows.
        let v = win("v", "Other window", 0, 2);
        let none = |menu: &Menu| {
            !menu
                .actions()
                .iter()
                .any(|a| matches!(a, Action::MoveToWorkspace(..)))
        };
        assert!(none(&Menu::for_app_in(
            Theme::dark(),
            &apps,
            foot,
            &[&w, &v],
            None,
            false,
            false,
            Some(4)
        )));
        assert!(none(&Menu::for_window_in(
            Theme::dark(),
            &apps,
            &w,
            false,
            Some(1)
        )));
        assert!(none(&Menu::for_window(Theme::dark(), &apps, &w, false)));
        // At most nine rows.
        let menu = Menu::for_window_in(Theme::dark(), &apps, &w, false, Some(30));
        let rows = menu
            .actions()
            .iter()
            .filter(|a| matches!(a, Action::MoveToWorkspace(..)))
            .count();
        assert_eq!(rows, MAX_WORKSPACE_ROWS);
    }

    fn names_of(menu: &Menu) -> Vec<String> {
        menu.ui
            .semantics()
            .iter()
            .filter_map(|s| match s.name {
                Some(sash_ui::Text::Own(n)) => Some(n.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_width_stays_within_its_limits_and_the_corners_are_rounded() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut short = Menu::for_launcher_app(Theme::dark(), &apps, foot, false, false);
        assert_eq!(
            short.size().0 as i32,
            MIN_WIDTH.max(short.ui.natural_size().0)
        );
        let long = win("a", &"A very long window title ".repeat(20), 0, 1);
        let mut menu = Menu::for_app(Theme::dark(), &apps, foot, &[&long], None, false, false);
        let (w, h) = menu.size();
        assert_eq!(
            w as i32, MAX_WIDTH,
            "a long title is cut, the menu is not wider"
        );
        assert!(h > 0);
        let (pixels, w, h) = render(&mut menu);
        let alpha = |x: u32, y: u32| pixels[((y * w + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "rounded: the corner is outside");
        assert_eq!(alpha(w - 1, h - 1), 0);
        assert_eq!(alpha(w / 2, h / 2), 255, "the raised surface inside");
    }

    #[test]
    fn a_click_on_a_row_reports_it_and_closes_escape_closes() {
        let apps = apps();
        let foot = apps.pinned[0];
        let mut menu = Menu::for_launcher_app(Theme::dark(), &apps, foot, false, false);
        render(&mut menu);
        let node = menu.node_of(&Action::Unpin(foot)).expect("the row");
        let r = menu.ui.tree().get(node).unwrap().rect();
        let (x, y) = (f64::from(r.x + 5), f64::from(r.y + 5));
        let now = std::time::Duration::ZERO;
        View::input(
            &mut menu.ui,
            sash_ui::Input::Pointer(Pointer::Press { x, y }),
            now,
        );
        View::input(
            &mut menu.ui,
            sash_ui::Input::Pointer(Pointer::Release { x, y }),
            now,
        );
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![Action::Unpin(foot)],
                close: true
            }
        );
        View::input(&mut menu.ui, sash_ui::Input::Key(sash_ui::Key::Escape), now);
        assert_eq!(
            menu.take(),
            Outcome {
                actions: vec![],
                close: true
            }
        );
    }
}
