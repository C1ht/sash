// SPDX-License-Identifier: Apache-2.0

//! The dock's menus (design 76; docs/design.md, "DOCK"): where they open, what is lit
//! while one is.

use super::*;
use crate::{
    dock::Side,
    menu::dock::{AppMenu, Cast, DockControls, Folder, Output, Submenu},
    system::audio::Endpoint,
};

/// The Files menu's folders came from their worker.
pub(super) const DOCK_WAKE: u64 = 53;
/// A menu that waits for what it lists opens without it after this long (PROPOSAL).
pub(super) const DOCK_MENU_TIMER: u64 = 0x444d_454e;
const DOCK_MENU_WAIT: Duration = Duration::from_millis(233);
/// A dock used by keyboard that has not got it back this long after its menu closed: a
/// window has it (PROPOSAL).
pub(super) const DOCK_KEYS_TIMER: u64 = 0x444b_4559;
pub(super) const DOCK_KEYS_WAIT: Duration = Duration::from_millis(233);

/// The user's folders, as Files' menu shows them: those there are, and how many things
/// are in the Trash.
#[derive(Clone, Default)]
pub struct Places {
    pub folders: Vec<(Folder, PathBuf)>,
    pub trashed: usize,
}

/// Reads them, on a worker thread (main.rs; tests give their own).
pub type ReadPlaces = std::sync::Arc<dyn Fn() -> Places + Send + Sync>;

/// A menu asked for, waiting for what it lists.
pub(super) struct Waiting {
    dock: usize,
    spot: Spot,
    rect: Rect,
    until: Duration,
}

impl Waiting {
    /// The same for the spot `to` says it is now (None: it is gone).
    pub(super) fn moved(self, to: impl Fn(Spot) -> Option<Spot>) -> Option<Self> {
        let spot = to(self.spot)?;
        Some(Self { spot, ..self })
    }

    #[cfg(test)]
    pub(super) fn for_tests(spot: Spot) -> Self {
        Self {
            dock: 0,
            spot,
            rect: Rect::default(),
            until: Duration::MAX,
        }
    }

    #[cfg(test)]
    pub(super) fn spot(&self) -> &Spot {
        &self.spot
    }
}

/// A dock's menu: the dock it is on, and what it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DockMenu {
    pub(super) dock: usize,
    /// None: the dock's own menu (a right click between things).
    pub(super) spot: Option<Spot>,
}

/// Where a menu `long` along the dock starts from: centred on `centre` (from the dock's
/// start), kept `EDGE` from both ends of the monitor's edge. The dock is centred on it.
fn anchor_centre(centre: i32, long: i32, dock: i32, output: i32) -> i32 {
    let start = (output - dock) / 2;
    let edge = popover::EDGE;
    let at = (start + centre - long / 2).clamp(edge, (output - edge - long).max(edge));
    at + long / 2 - start
}

impl Shell {
    /// The rectangle and side a dock's popup of `size` opens from: 8 past the dock's own
    /// edge, centred on `rect`, 13 from the monitor's edges.
    pub(super) fn dock_anchor(&self, k: usize, rect: Rect, size: (u32, u32)) -> (Rect, PopupSide) {
        let slot = &self.docks[k];
        let (ow, oh) = self.dock_output_size(k);
        let (dw, dh) = (slot.size.0 as i32, slot.size.1 as i32);
        let (w, h) = (size.0 as i32, size.1 as i32);
        match slot.dock.side {
            dock::Side::Bottom => {
                let centre = anchor_centre(rect.x + rect.w / 2, w, dw, ow as i32);
                (Rect::new(centre - 1, 0, 2, dh), PopupSide::Above)
            }
            side => {
                let centre = anchor_centre(rect.y + rect.h / 2, h, dh, oh as i32);
                let side = match side {
                    dock::Side::Left => PopupSide::Right,
                    _ => PopupSide::Left,
                };
                (Rect::new(0, centre - 1, dw, 2), side)
            }
        }
    }

    /// A press on dock `k` while quick settings or the clock panel is open closes it, and
    /// goes on to do what it does there; a click on what opened the panel only closes it
    /// (`toggle_popover`).
    pub(super) fn dock_pressed_beside_panel(&mut self, k: usize, input: &Input, ctl: &mut Ctl) {
        let Some(kind) = self.popover.as_ref().map(|p| p.kind) else {
            return;
        };
        let own = match kind {
            popover::Kind::QuickSettings => Spot::Status,
            popover::Kind::Calendar => Spot::Clock,
        };
        let again = matches!(*input, Input::Pointer(Pointer::Press { x, y })
            if self.popover_dock == k
                && self.docks[k].dock.spot_at(x, y).is_some_and(|(s, _)| s == own));
        if !again {
            self.close_popover(ctl);
        }
    }

    /// Opens `menu` on dock `k` for `spot`, which stays lit until it is closed.
    pub(super) fn open_dock_menu(
        &mut self,
        k: usize,
        spot: Option<Spot>,
        rect: Rect,
        mut menu: Menu,
        ctl: &mut Ctl,
    ) {
        let Some(parent) = self.docks.get(k).and_then(|d| d.surface) else {
            return;
        };
        let (anchor, side) = self.dock_anchor(k, rect, menu.size());
        self.dock_in_use = k;
        self.open_menu(menu, parent, anchor, side, ctl);
        self.dock_menu_open = Some(DockMenu { dock: k, spot });
        self.dock_waiting = None;
        self.sync_lit(ctl);
        self.sync_autohide(ctl);
    }

    /// Lights what has its menu open, on the dock it is on.
    pub(super) fn sync_lit(&mut self, ctl: &mut Ctl) {
        let peeks: Vec<Option<Spot>> = (0..self.docks.len()).map(|k| self.peek_lit(k)).collect();
        for (k, slot) in self.docks.iter_mut().enumerate() {
            let lit = self
                .dock_menu_open
                .as_ref()
                .filter(|m| m.dock == k)
                .and_then(|m| m.spot.clone());
            slot.dock.set_lit(lit.or(peeks[k].clone()));
            slot.dock.set_calendar_open(
                self.popover_dock == k
                    && self
                        .popover
                        .as_ref()
                        .is_some_and(|p| p.kind == popover::Kind::Calendar),
            );
        }
        self.flush_dock(ctl);
    }
}

impl Shell {
    /// Where the Files menu's folders come from (main.rs; tests give their own; None:
    /// its menu has no places).
    pub fn with_dock_places(mut self, read: ReadPlaces) -> Self {
        self.read_places = Some(read);
        self
    }

    /// Whether a dock's menu (or one it waits for) is on dock `k`.
    pub(super) fn dock_menu_waits(&self, k: usize) -> bool {
        self.dock_menu_open.as_ref().is_some_and(|m| m.dock == k)
            || self.dock_waiting.as_ref().is_some_and(|w| w.dock == k)
    }

    /// The menu of `spot` (None: the dock itself) on the dock in use.
    pub(super) fn dock_menu(&mut self, spot: Option<Spot>, rect: Rect, ctl: &mut Ctl) {
        let k = self.dock_in_use.min(self.docks.len() - 1);
        match &spot {
            Some(Spot::Tray(key)) => {
                let by_key = self.dock_keys == Some(k);
                return self.tray_menu_asked(*key, by_key, ctl);
            }
            Some(Spot::Sharing) => return self.sharing_menu(rect, ctl),
            Some(Spot::Arrow) => return self.toggle_tray_popup(ctl),
            // What these list is read first.
            Some(at @ Spot::Status) if self.system.is_some() => {
                if let Some(system) = &self.system {
                    system.send(SystemRequest::ReadEndpoints);
                    system.send(SystemRequest::ReadAudio);
                }
                return self.wait_for_menu(k, at.clone(), rect, ctl);
            }
            Some(at @ Spot::Item(Item::App(i)))
                if self.apps.files_app == Some(*i) && self.read_places.is_some() =>
            {
                self.ask_places(ctl);
                return self.wait_for_menu(k, at.clone(), rect, ctl);
            }
            _ => {}
        }
        self.show_dock_menu(k, spot, rect, ctl);
    }

    fn wait_for_menu(&mut self, dock: usize, spot: Spot, rect: Rect, ctl: &mut Ctl) {
        self.dock_waiting = Some(Waiting {
            dock,
            spot,
            rect,
            until: ctl.now() + DOCK_MENU_WAIT,
        });
        ctl.timer(DOCK_MENU_TIMER, DOCK_MENU_WAIT);
    }

    /// The pointer left dock `k` before the menu it asked for: it does not open (one
    /// asked for by key does).
    pub(super) fn dock_left(&mut self, k: usize, ctl: &mut Ctl) {
        let asked = self.dock_waiting.as_ref().is_some_and(|w| w.dock == k);
        if asked && self.dock_keys != Some(k) {
            self.dock_waiting = None;
            self.sync_autohide(ctl);
        }
    }

    /// What a menu waited for came, or took too long.
    pub(super) fn waiting_menu(&mut self, came: Option<&Spot>, ctl: &mut Ctl) {
        let now = ctl.now() + Duration::from_millis(1);
        let ready = |w: &mut Waiting| match came {
            Some(Spot::Status) => w.spot == Spot::Status,
            Some(_) => w.spot != Spot::Status,
            None => w.until <= now,
        };
        if let Some(w) = self.dock_waiting.take_if(ready) {
            self.show_dock_menu(w.dock, Some(w.spot), w.rect, ctl);
        }
    }

    fn ask_places(&mut self, ctl: &Ctl) {
        let Some(read) = self.read_places.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let started = std::thread::Builder::new()
            .name("sash-places".into())
            .spawn(move || {
                let _ = tx.send(read());
                waker.wake(DOCK_WAKE);
            });
        self.places_job = started.is_ok().then_some(rx);
    }

    pub(super) fn places_arrived(&mut self, ctl: &mut Ctl) {
        if let Some(places) = self.places_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.places = places;
            self.places_job = None;
            self.waiting_menu(Some(&Spot::Item(Item::Launcher)), ctl);
        }
    }

    pub(super) fn endpoints_arrived(&mut self, outputs: Vec<Endpoint>, input: bool, ctl: &mut Ctl) {
        self.sound_outputs = outputs;
        self.sound_input = input;
        self.waiting_menu(Some(&Spot::Status), ctl);
    }

    fn show_dock_menu(&mut self, k: usize, spot: Option<Spot>, rect: Rect, ctl: &mut Ctl) {
        if self.lock_phase() != LockPhase::Unlocked || k >= self.docks.len() {
            return;
        }
        let menu = match &spot {
            None => self.own_menu(k),
            Some(Spot::Item(Item::Launcher)) => self.apps_button_menu(),
            Some(Spot::Item(item)) => match self.app_menu(k, item) {
                Some(menu) => menu,
                None => return,
            },
            Some(Spot::Workspace(w)) => self.workspace_menu(k, *w),
            Some(Spot::Status) => {
                let outputs: Vec<Output> = self
                    .sound_outputs
                    .iter()
                    .map(|e| Output {
                        id: e.id,
                        name: e.name.clone(),
                        chosen: e.default,
                    })
                    .collect();
                let muted = self.audio.1.filter(|_| self.sound_input).map(|l| l.muted);
                Menu::for_status(&self.look(), &outputs, muted)
            }
            Some(Spot::Clock) => Menu::for_clock(
                &self.look(),
                self.do_not_disturb,
                self.apps.calendar.is_some(),
            ),
            Some(Spot::Arrow | Spot::Tray(_) | Spot::Sharing) => return,
        };
        self.open_dock_menu(k, spot, rect, menu, ctl);
    }

    fn app_menu(&mut self, k: usize, item: &Item) -> Option<Menu> {
        let app = match item {
            Item::App(i) => Some(*i),
            _ => None,
        };
        // What it plays, if it is the player shown.
        let playing = self
            .lock
            .playing
            .as_ref()
            .and_then(|p| p.desktop.as_deref())
            .and_then(|id| self.apps.for_app_id(id))
            .filter(|i| Some(*i) == app)
            .and_then(|_| self.quick_media());
        let windows: Vec<&Win> = match item {
            Item::Window(id) => self
                .windows
                .values()
                .filter(|w| w.identifier == *id)
                .collect(),
            Item::App(i) => self.windows_of(*i),
            Item::Launcher => return None,
        };
        if app.is_none() && windows.is_empty() {
            return None;
        }
        let files = app.is_some() && app == self.apps.files_app;
        let folders = if files {
            self.places.folders.iter().map(|(f, _)| *f).collect()
        } else {
            Vec::new()
        };
        Some(Menu::for_app(
            &self.look(),
            AppMenu {
                app,
                move_to: self.move_to(k, item, &windows),
                windows,
                desktop: self.desktop.is_some(),
                folders,
                trashed: files.then_some(self.places.trashed),
                playing,
            },
        ))
    }

    /// Where an app's windows, and its place on the dock, can go.
    pub(super) fn move_to(&self, k: usize, item: &Item, windows: &[&Win]) -> Submenu {
        let ids: Vec<String> = windows.iter().map(|w| w.identifier.clone()).collect();
        let mut workspaces = Vec::new();
        let mut displays = Vec::new();
        if let Some(first) = ids.first() {
            // Left out only when every window is there already.
            let on = |id: &String| self.workspace_choice(k, id).and_then(|w| w.current);
            let current = on(first).filter(|w| ids.iter().all(|id| on(id) == Some(*w)));
            let count = self.workspaces_of(k).map_or(0, |(count, _)| count);
            let listed = |w: &usize| {
                Some(*w) != current && (*w < menu::MAX_WORKSPACE_ROWS || w + 1 == count)
            };
            for w in (0..count).filter(listed) {
                let name = if w + 1 == count {
                    "New workspace".to_owned()
                } else {
                    format!("Workspace {}", w + 1)
                };
                workspaces.push((None, name, Action::MoveToWorkspace(ids.clone(), w)));
            }
            let mut seen = Vec::new();
            for (number, output) in ids.iter().flat_map(|id| self.other_displays(id)) {
                if !seen.contains(&number) {
                    seen.push(number);
                    displays.push((
                        None,
                        format!("Display {number}"),
                        Action::MoveToDisplay(ids.clone(), output),
                    ));
                }
            }
            displays.sort_by(|a, b| a.1.len().cmp(&b.1.len()).then(a.1.cmp(&b.1)));
        }
        let mut dock = Vec::new();
        let slot = &self.docks[k].dock;
        if let (Item::App(i), Some((at, of))) = (item, slot.place(item)) {
            let (before, after) = if slot.side.vertical() {
                ("Up in the dock", "Down in the dock")
            } else {
                ("Left in the dock", "Right in the dock")
            };
            if at > 0 {
                dock.push((None, before.to_owned(), Action::Move(*i, -1)));
            }
            if at + 1 < of {
                dock.push((None, after.to_owned(), Action::Move(*i, 1)));
            }
        }
        vec![workspaces, displays, dock]
    }

    /// The terminal: one kept in the dock, else one used lately, else Sash's own, else the
    /// first installed.
    fn terminal(&self) -> Option<usize> {
        let is = |i: &usize| {
            self.apps.entries.get(*i).is_some_and(|e| {
                !e.no_display && e.categories.iter().any(|c| c == "TerminalEmulator")
            })
        };
        let pinned = self.apps.pinned.iter().copied().find(is);
        pinned
            .or_else(|| {
                let recent = self.recents.iter().filter_map(|r| self.apps.by_id(&r.id));
                recent.into_iter().find(is)
            })
            .or(self.apps.terminal)
            .or_else(|| (0..self.apps.entries.len()).find(is))
    }

    fn apps_button_menu(&self) -> Menu {
        use sash_ui::icon::Symbol;
        let tools: Vec<_> = [
            (Symbol::Folder, "Files", self.apps.files),
            (Symbol::Code, "Terminal", self.terminal()),
            (Symbol::Drive, "System monitor", self.apps.system_monitor),
            (Symbol::Settings, "Settings", self.apps.settings),
        ]
        .into_iter()
        .filter_map(|(symbol, name, app)| Some((symbol, name, app?)))
        .collect();
        Menu::for_apps_button(&self.look(), &tools)
    }

    fn setting_on(&self, key: &str, default: bool) -> bool {
        self.settings.get(key).map_or(default, |v| v == "on")
    }

    fn own_menu(&self, k: usize) -> Menu {
        Menu::for_dock(
            &self.look(),
            &DockControls {
                side: self.docks[k].dock.side,
                blocked: self.shared_sides(k),
                icon: self.docks[k].dock.icon_wanted(),
                autohide: self.setting_on("dock.autohide", false),
                workspaces: self.setting_on("dock.workspaces", true),
            },
        )
    }

    /// Dock `k`'s display's connector, with several displays.
    fn one_of_several(&self, k: usize) -> Option<&str> {
        if self.outputs.len() < 2 {
            return None;
        }
        let output = self.docks[k].output.or_else(|| self.main_output())?;
        let info = self.outputs.iter().find(|o| o.id == output)?;
        (!info.connector.is_empty()).then_some(info.connector.as_str())
    }

    /// The sides of dock `k`'s display another display touches (sash-wm refuses them).
    fn shared_sides(&self, k: usize) -> Vec<Side> {
        let pair = |v: Option<&String>, by: char| {
            let (a, b) = v?.split_once(by)?;
            Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?))
        };
        let area = |c: &str| {
            let (x, y) = pair(self.settings.get(&format!("monitor.{c}.position")), ',')?;
            let (w, h) = pair(self.settings.get(&format!("monitor.{c}.logical")), 'x')?;
            Some((x, y, x + w, y + h))
        };
        let Some(own) = self.one_of_several(k) else {
            return Vec::new();
        };
        let Some(me) = area(own) else {
            return Vec::new();
        };
        let others = self.outputs.iter().filter(|o| o.connector != own);
        let mut out = Vec::new();
        for o in others.filter_map(|o| area(&o.connector)) {
            let beside = o.1 < me.3 && me.1 < o.3;
            let over = o.0 < me.2 && me.0 < o.2;
            for (side, touches) in [
                (Side::Left, beside && o.2 == me.0),
                (Side::Right, beside && o.0 == me.2),
                (Side::Bottom, over && o.1 == me.3),
            ] {
                if touches && !out.contains(&side) {
                    out.push(side);
                }
            }
        }
        out
    }

    /// The windows on workspace `w` of dock `k`'s monitor, newest first.
    fn windows_on(&self, k: usize, w: usize) -> Vec<&Win> {
        let mut out: Vec<&Win> = self
            .windows
            .values()
            .filter(|win| {
                self.workspace_choice(k, &win.identifier)
                    .is_some_and(|c| c.current == Some(w))
            })
            .collect();
        out.sort_by_key(|w| std::cmp::Reverse(w.focused_at));
        out
    }

    fn workspace_menu(&self, k: usize, w: usize) -> Menu {
        let windows = self.windows_on(k, w);
        let shown = self.workspaces_of(k).map_or(0, |(_, active)| active);
        let ids = windows.iter().map(|w| w.identifier.clone()).collect();
        let bring = (w != shown).then_some(Action::MoveToWorkspace(ids, shown));
        Menu::for_workspace(&self.look(), w + 1, &windows, bring)
    }

    /// Sends `ids` to workspace `target` of dock `k`'s monitor, one after the other. A
    /// hidden workspace the last window left closes, and those after it count one less.
    pub(super) fn send_windows(&mut self, k: usize, ids: &[String], target: usize, ctl: &mut Ctl) {
        let Some((count, shown)) = self.workspaces_of(k) else {
            return;
        };
        // What is left on each workspace, by its number before anything moved.
        let mut left: Vec<Vec<String>> = (0..count)
            .map(|w| {
                let on = self.windows_on(k, w);
                on.iter().map(|w| w.identifier.clone()).collect()
            })
            .collect();
        let mut closed = 0;
        for id in ids {
            let to = target - closed;
            match self.docks.get(k).and_then(|d| d.output) {
                Some(output) if k > 0 => ctl.move_to_output_workspace(output, id, to),
                _ => ctl.move_to_workspace(id, to),
            }
            for (w, on) in left.iter_mut().enumerate() {
                let had = on.len();
                on.retain(|i| i != id);
                if had == 1 && on.is_empty() && w != shown && w < target {
                    closed += 1;
                }
            }
        }
    }

    /// A row of one of the dock's menus that only the dock has.
    pub(super) fn dock_menu_action(&mut self, action: Action, ctl: &mut Ctl) {
        let k = self.menu_dock.min(self.docks.len() - 1);
        let on = |on: bool| if on { "on" } else { "off" };
        match action {
            Action::Folder(folder) => {
                let path = self.places.folders.iter().find(|(f, _)| *f == folder);
                if let Some(path) = path.and_then(|(_, p)| p.to_str()) {
                    ctl.open_in_files(path);
                }
            }
            Action::Media(call) => {
                if let Some(media) = &self.lock.media {
                    media.call(call);
                }
            }
            Action::ShowDesktop => ctl.show_desktop(),
            Action::PowerNow(power) => self.power_row(power, ctl),
            Action::DockSide(side) => {
                let key = self
                    .one_of_several(k)
                    .map_or("dock_position".to_owned(), |c| {
                        format!("monitor.{c}.dock_position")
                    });
                ctl.set_setting(&key, side.name());
            }
            Action::DockIconSize(size) => self.icon_size_wanted = Some(size),
            Action::DockAutohide(hide) => ctl.set_setting("dock.autohide", on(hide)),
            Action::DockWorkspaces(show) => ctl.set_setting("dock.workspaces", on(show)),
            Action::SettingsPage(page) => self.open_settings_at(page, ctl),
            Action::Output(id) => {
                if let Some(system) = &self.system {
                    system.send(SystemRequest::SetDefault(id));
                }
            }
            Action::MuteMicrophone(muted) => {
                if let Some(system) = &self.system {
                    system.send(SystemRequest::SetMute(Device::Input, muted));
                }
            }
            Action::DoNotDisturb(quiet) => {
                self.popover_requests(vec![popover::Request::DoNotDisturb(quiet)], ctl);
            }
            Action::OpenCalendar => {
                if let Some(index) = self.apps.calendar {
                    self.start_app(index, ctl);
                }
            }
            _ => {}
        }
    }

    /// The size chosen on the slider goes out when the slider is let go: the dock grows
    /// under the menu, and the slider with it.
    pub(super) fn send_icon_size(&mut self, ctl: &mut Ctl) {
        if let Some(size) = self.icon_size_wanted.take() {
            ctl.set_setting("dock.icon_size", &size.to_string());
        }
    }

    /// The date and time as text, on the clipboard: while the menu has the keyboard (the
    /// compositor takes it from no one else).
    pub(super) fn copy_clock(&mut self, ctl: &mut Ctl) {
        let Some(now) = clock::now() else {
            return;
        };
        let text = format!("{}, {}", now.long_date(), now.time()).into_bytes();
        ctl.set_clipboard(sash_ui::app::Transfer {
            data: vec![
                ("text/plain;charset=utf-8".to_owned(), text.clone()),
                ("text/plain".to_owned(), text),
            ],
        });
    }

    /// The casts in the sharing button's menu.
    pub(super) fn cast_rows(
        &self,
        casts: Vec<(u64, Option<usize>, sash_text::ClientText)>,
    ) -> Menu {
        let rows = casts
            .into_iter()
            .map(|(id, app, name)| Cast {
                id,
                name,
                icon: app.map(|i| sash_ui::icon::app_icon(&self.loader, &self.apps, i)),
            })
            .collect();
        Menu::for_sharing(&self.look(), rows)
    }

    // Submenus.

    /// Opens the submenu of `row` beside it, or closes it when it is the one open.
    pub(super) fn toggle_submenu(&mut self, row: sash_ui::NodeId, ctl: &mut Ctl) {
        let again = self.submenu.as_ref().is_some_and(|s| s.row == row);
        self.close_submenu(ctl);
        let (Some(menu), Some(parent)) = (&mut self.menu, self.menu_surface) else {
            return;
        };
        if again {
            return;
        }
        let Some((mut sub, anchor)) = menu.submenu(row) else {
            return;
        };
        menu.set_open_row(Some(row));
        sub.set_glass(self.glass() && ctl.has_blur());
        let size = sub.size();
        let surface = ctl.create_popup(PopupSpec {
            parent,
            anchor,
            side: PopupSide::Right,
            gap: -menu::SUBMENU_OVERLAP,
            size,
        });
        self.blur(Some(surface), size, look::MENU_RADIUS as u32, ctl);
        self.submenu = Some(OpenSubmenu {
            row,
            surface,
            menu: sub,
        });
        self.damage_menu(ctl);
    }

    pub(super) fn close_submenu(&mut self, ctl: &mut Ctl) {
        if let Some(open) = self.submenu.take() {
            self.blurred.remove(&open.surface);
            ctl.destroy(open.surface);
            if let Some(menu) = &mut self.menu {
                menu.set_open_row(None);
            }
            self.damage_menu(ctl);
        }
    }

    pub(super) fn submenu_surface(&self) -> Option<SurfaceId> {
        self.submenu.as_ref().map(|s| s.surface)
    }

    /// The open submenu (tests).
    pub fn submenu_for_tests(&mut self) -> Option<(SurfaceId, &mut Menu)> {
        self.submenu.as_mut().map(|s| (s.surface, &mut s.menu))
    }

    fn damage_menu(&mut self, ctl: &mut Ctl) {
        if let (Some(menu), Some(surface)) = (&mut self.menu, self.menu_surface) {
            for rect in menu.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }

    pub(super) fn submenu_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        // Left goes back to the menu it came from, like Escape.
        let back = matches!(input, Input::Key(Key::Left | Key::Escape));
        if back {
            self.close_submenu(ctl);
            return;
        }
        let Some(open) = &mut self.submenu else {
            return;
        };
        let damage = View::input(&mut open.menu.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(open.surface, *rect);
        }
        let owner = open.menu.owner.clone();
        let outcome = open.menu.take();
        for rect in open.menu.ui.take_damage().rects() {
            ctl.damage(open.surface, *rect);
        }
        if outcome.close {
            self.close_menu(ctl);
        }
        self.menu_actions(outcome.actions, owner, now, ctl);
    }

    /// The player changed: its app's menu shows it.
    pub(super) fn menu_media(&mut self, ctl: &mut Ctl) {
        let media = self.quick_media();
        if let Some(menu) = &mut self.menu {
            menu.set_playing(media.as_ref());
        }
        self.damage_menu(ctl);
    }
}

/// The submenu open beside the menu, and its row there.
pub(super) struct OpenSubmenu {
    row: sash_ui::NodeId,
    surface: SurfaceId,
    menu: Menu,
}

impl OpenSubmenu {
    pub(super) fn ui(&mut self) -> &mut sash_ui::Ui {
        &mut self.menu.ui
    }

    pub(super) fn animating(&self) -> bool {
        self.menu.ui.animating()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_is_centred_on_what_was_clicked_and_kept_from_the_edge() {
        // A dock 1000 long on a 2000 edge: from 500.
        assert_eq!(anchor_centre(300, 233, 1000, 2000), 300);
        // A dock nearly as long as the edge: a menu at its start is 13 from the edge.
        let at = |centre| 20 + anchor_centre(centre, 233, 1960, 2000) - 233 / 2;
        assert_eq!(at(40), 13);
        assert_eq!(at(1930), 2000 - 13 - 233);
        // Longer than the edge: from its start.
        assert_eq!(anchor_centre(50, 900, 600, 800), 13 + 450 - 100);
    }
}
