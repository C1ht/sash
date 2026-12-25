// SPDX-License-Identifier: Apache-2.0

//! What the dock does besides its clicks and menus (design 76; docs/design.md, "DOCK"):
//! an app's windows, or a thing's name, while the pointer rests on it; the wheel on an
//! app and on network and sound; a file dropped on an app; the keyboard on the dock
//! (mod+T); and the messages and calls waiting on an app's icon.

use sash_ui::{
    Text, Ui,
    app::{DropAction, Received},
    desktop::Takes,
};

use super::{desktop::Route, *};
use crate::menu::dock::Look;

pub(super) const PEEK_TIMER: u64 = 0x5045_454b;
pub(super) const DROP_TIMER: u64 = 0x4452_4f50;
/// The pointer rests on something this long before its windows or its name show.
const PEEK_WAIT: Duration = Duration::from_millis(400);
/// They stay this long after the pointer left (PROPOSAL; the motion's 233), so it can
/// reach them across the gap.
const PEEK_LEAVE: Duration = Duration::from_millis(233);
/// A file held over an app this long brings its window up.
const DROP_HOLD: Duration = Duration::from_millis(500);
/// A file dropped on an app that opens one file at a time: at most this many (PROPOSAL).
const DROP_STARTS: usize = 8;
/// Files passed on from one drop at most (PROPOSAL).
const DROP_FILES: usize = 256;

/// What the pointer rests on, and what shows for it.
#[derive(Default)]
pub(super) struct Peek {
    /// The dock and the spot under the pointer, and when what it has is shown (None:
    /// something was done there; nothing shows before the pointer moves on).
    over: Option<(usize, Spot, Option<Duration>)>,
    shown: Option<Shown>,
    on_panel: bool,
    leave_at: Option<Duration>,
    /// The wheel's notches not used yet, and the window it last went to.
    wheel: f64,
    turned_to: Option<String>,
}

struct Shown {
    surface: SurfaceId,
    dock: usize,
    spot: Spot,
    what: What,
}

enum What {
    Windows(Box<Menu>),
    Name(Box<Ui>),
}

/// A drag of files over an app's icon.
pub(super) struct DropOver {
    dock: usize,
    app: usize,
    /// When its window comes up (None: it did).
    raise_at: Option<Duration>,
}

impl Shell {
    pub(super) fn look(&self) -> Look<'_> {
        Look {
            theme: self.theme,
            loader: &self.loader,
            apps: &self.apps,
        }
    }

    /// The app list was read again (`old`: the one before): what the pointer rests on, the
    /// app files are dragged over and the menu waited for follow their app, or go.
    pub(super) fn dock_apps_moved(&mut self, old: &apps::Apps, ctl: &mut Ctl) {
        let new = &self.apps;
        let spot = |spot: Spot| match spot {
            Spot::Item(Item::App(i)) => new.moved(old, i).map(|i| Spot::Item(Item::App(i))),
            other => Some(other),
        };
        let over = self.peek.over.take();
        self.peek.over = over.and_then(|(k, at, when)| Some((k, spot(at)?, when)));
        self.dock_waiting = self.dock_waiting.take().and_then(|w| w.moved(spot));
        let dropping = self.dock_drop.as_ref().map(|d| new.moved(old, d.app));
        match dropping {
            Some(Some(app)) => {
                if let Some(d) = &mut self.dock_drop {
                    d.app = app;
                }
            }
            Some(None) => self.dock_drag_left(ctl),
            None => {}
        }
    }

    /// The pointer on app `app`'s icon, files over it, and its menu waited for (tests).
    #[cfg(test)]
    pub(super) fn dock_things_for_tests(&mut self, app: usize) {
        let spot = Spot::Item(Item::App(app));
        self.peek.over = Some((0, spot.clone(), None));
        self.dock_drop = Some(DropOver {
            dock: 0,
            app,
            raise_at: None,
        });
        self.dock_wait_for_tests(spot);
    }

    /// The menu of `spot` waited for (tests).
    #[cfg(test)]
    pub(super) fn dock_wait_for_tests(&mut self, spot: Spot) {
        self.dock_waiting = Some(dock_menus::Waiting::for_tests(spot));
    }

    /// Those three as they are now (tests).
    #[cfg(test)]
    pub(super) fn dock_things(&self) -> (Option<Spot>, Option<usize>, Option<Spot>) {
        (
            self.peek.over.as_ref().map(|o| o.1.clone()),
            self.dock_drop.as_ref().map(|d| d.app),
            self.dock_waiting.as_ref().map(|w| w.spot().clone()),
        )
    }

    /// Every window of app `index`.
    pub(super) fn windows_of(&self, index: usize) -> Vec<&Win> {
        self.windows
            .values()
            .filter(|w| self.apps.for_app_id(&w.app_id) == Some(index))
            .collect()
    }

    /// The panel of app `index`'s windows.
    pub(super) fn windows_menu(&self, k: usize, index: usize) -> Menu {
        Menu::for_windows(
            &self.look(),
            index,
            &self.windows_of(index),
            self.docks[k].dock.side.vertical(),
        )
    }

    /// What the dock lights for what is shown here.
    pub(super) fn peek_lit(&self, k: usize) -> Option<Spot> {
        if let Some(d) = self.dock_drop.as_ref().filter(|d| d.dock == k) {
            return Some(Spot::Item(Item::App(d.app)));
        }
        self.peek
            .shown
            .as_ref()
            .filter(|s| s.dock == k && matches!(s.what, What::Windows(_)))
            .map(|s| s.spot.clone())
    }

    /// Whether something here keeps dock `k` shown.
    pub(super) fn peek_holds(&self, k: usize) -> bool {
        self.dock_keys == Some(k)
            || self.dock_drop.as_ref().is_some_and(|d| d.dock == k)
            || self.peek.shown.as_ref().is_some_and(|s| s.dock == k)
    }

    /// The surface of the windows (or the name) shown for what the pointer rests on.
    pub fn peek_surface(&self) -> Option<SurfaceId> {
        self.peek.shown.as_ref().map(|s| s.surface)
    }

    /// The windows shown for what the pointer rests on (tests).
    pub fn peek_windows(&self) -> Option<Vec<String>> {
        match &self.peek.shown.as_ref()?.what {
            What::Windows(menu) => Some(menu.window_ids()),
            What::Name(_) => None,
        }
    }

    pub(super) fn peek_menu(&mut self, surface: SurfaceId) -> Option<&mut Menu> {
        match &mut self
            .peek
            .shown
            .as_mut()
            .filter(|s| s.surface == surface)?
            .what
        {
            What::Windows(menu) => Some(menu),
            What::Name(_) => None,
        }
    }

    pub(super) fn peek_ui(&mut self, surface: SurfaceId) -> Option<&mut Ui> {
        let shown = self.peek.shown.as_mut().filter(|s| s.surface == surface)?;
        Some(match &mut shown.what {
            What::Windows(menu) => &mut menu.ui,
            What::Name(ui) => ui,
        })
    }

    pub(super) fn peek_animating(&self, surface: SurfaceId) -> bool {
        self.peek
            .shown
            .as_ref()
            .filter(|s| s.surface == surface)
            .is_some_and(|s| match &s.what {
                What::Windows(menu) => menu.ui.animating(),
                What::Name(ui) => ui.animating(),
            })
    }

    /// Pointer input on dock `k`, seen before its widgets get it. False: it was used
    /// here (the wheel).
    pub(super) fn peek_input(&mut self, k: usize, pointer: &Pointer, ctl: &mut Ctl) -> bool {
        match *pointer {
            Pointer::Motion { x, y } => {
                let spot = self.docks[k]
                    .dock
                    .spot_at(x, y)
                    .map(|(s, _)| s)
                    // A tray icon has its own name and what its app says.
                    .filter(|s| !matches!(s, Spot::Tray(_)));
                self.point_at(k, spot, ctl);
            }
            Pointer::Press { .. } | Pointer::Menu { .. } | Pointer::Middle { .. } => {
                self.hide_peek(ctl);
            }
            Pointer::Release { .. } => {}
            Pointer::Leave => {
                self.dock_left(k, ctl);
                self.point_at(k, None, ctl);
            }
            Pointer::Scroll { dy } => return !self.wheel(dy, ctl),
            Pointer::ScrollSideways { .. } => {}
        }
        true
    }

    fn point_at(&mut self, k: usize, spot: Option<Spot>, ctl: &mut Ctl) {
        let same = match (&self.peek.over, &spot) {
            (Some((dock, over, _)), Some(spot)) => *dock == k && over == spot,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        (self.peek.wheel, self.peek.turned_to) = (0.0, None);
        let Some(spot) = spot else {
            self.peek.over = None;
            self.leave_peek(ctl);
            return;
        };
        let shown = self.peek.shown.as_ref();
        if shown.is_some_and(|s| s.dock == k && s.spot == spot) {
            // Back on what is shown.
            self.peek.over = Some((k, spot, None));
            self.peek.leave_at = None;
        } else if shown.is_some() {
            // From one to the next at once.
            self.peek.over = Some((k, spot.clone(), None));
            self.show_peek(k, spot, ctl);
        } else {
            self.peek.over = Some((k, spot, Some(ctl.now() + PEEK_WAIT)));
            ctl.timer(PEEK_TIMER, PEEK_WAIT);
        }
    }

    /// What is shown goes soon, unless the pointer comes to it.
    fn leave_peek(&mut self, ctl: &mut Ctl) {
        if self.peek.shown.is_some() && !self.peek.on_panel {
            self.peek.leave_at = Some(ctl.now() + PEEK_LEAVE);
            ctl.timer(PEEK_TIMER, PEEK_LEAVE);
        }
    }

    pub(super) fn peek_timer(&mut self, ctl: &mut Ctl) {
        let now = ctl.now() + Duration::from_millis(1);
        if self.peek.leave_at.is_some_and(|at| at <= now) {
            self.hide_peek(ctl);
        }
        let Some((k, spot, Some(at))) = &self.peek.over else {
            return;
        };
        let (k, spot) = (*k, spot.clone());
        let busy = self.menu.is_some()
            || self.popover.is_some()
            || self.launcher_open
            || self.drag.as_ref().is_some_and(|d| d.moving)
            || self.dock_drop.is_some();
        if now < *at || busy {
            return;
        }
        if let Some((_, _, at)) = &mut self.peek.over {
            *at = None;
        }
        self.show_peek(k, spot, ctl);
    }

    /// The windows of the app at `spot` on dock `k`, or the name of what is there.
    fn show_peek(&mut self, k: usize, spot: Spot, ctl: &mut Ctl) {
        self.drop_peek(ctl);
        let Some(slot) = self.docks.get(k) else {
            return;
        };
        let Some(rect) = slot.dock.spot_rect(&spot) else {
            return;
        };
        let (mut what, size) = match &spot {
            Spot::Item(Item::App(i)) if !self.windows_of(*i).is_empty() => {
                let mut menu = self.windows_menu(k, *i);
                let size = menu.size();
                (What::Windows(Box::new(menu)), size)
            }
            _ => {
                let name = slot.dock.spot_name(&spot).unwrap_or(Text::from(""));
                let (ui, size) = crate::tray::popup::label(self.theme, name, &Default::default());
                (What::Name(Box::new(ui)), size)
            }
        };
        let mut spec = popover::spec(
            slot.dock.side,
            self.dock_output_size(k),
            slot.size,
            rect,
            size,
            self.dock_unreserved(k),
        );
        spec.keyboard = Keyboard::None;
        spec.output = slot.output;
        let windows = matches!(what, What::Windows(_));
        spec.namespace = if windows {
            "dock-windows"
        } else {
            "dock-label"
        }
        .into();
        let surface = ctl.create_layer(spec);
        if let What::Windows(menu) = &mut what {
            menu.set_glass(self.glass() && ctl.has_blur());
            self.blur(
                Some(surface),
                size,
                crate::menu::dock::CARDS_RADIUS as u32,
                ctl,
            );
        } else {
            // Nothing to press: what is under it gets the pointer.
            ctl.set_input_region(surface, Some(Vec::new()));
        }
        self.peek.shown = Some(Shown {
            surface,
            dock: k,
            spot,
            what,
        });
        self.sync_lit(ctl);
    }

    /// Takes away what is shown, and shows nothing for what the pointer is on before it
    /// moved on.
    pub(super) fn hide_peek(&mut self, ctl: &mut Ctl) {
        if let Some((_, _, at)) = &mut self.peek.over {
            *at = None;
        }
        if self.peek.shown.is_some() {
            self.drop_peek(ctl);
            self.sync_lit(ctl);
            self.sync_autohide(ctl);
        }
    }

    fn drop_peek(&mut self, ctl: &mut Ctl) {
        (self.peek.on_panel, self.peek.leave_at) = (false, None);
        if let Some(shown) = self.peek.shown.take() {
            if matches!(shown.what, What::Windows(_)) {
                ctl.clear_menu_previews();
            }
            self.blurred.remove(&shown.surface);
            ctl.destroy(shown.surface);
        }
    }

    /// The compositor closed it.
    pub(super) fn peek_closed(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        if self.peek_surface() == Some(surface) {
            self.peek.shown = None;
            self.sync_lit(ctl);
        }
    }

    /// A window opened or closed while an app's windows show: they follow.
    pub(super) fn sync_peek(&mut self, ctl: &mut Ctl) {
        let Some(Shown {
            dock,
            spot: Spot::Item(Item::App(i)),
            what: What::Windows(menu),
            ..
        }) = &self.peek.shown
        else {
            return;
        };
        let (k, i) = (*dock, *i);
        let mut now: Vec<&str> = self
            .windows_of(i)
            .iter()
            .map(|w| w.identifier.as_str())
            .collect();
        let gone = menu
            .window_ids()
            .iter()
            .any(|id| !now.contains(&id.as_str()));
        now.truncate(menu.window_ids().len() + 1);
        if now.is_empty() {
            self.hide_peek(ctl);
        } else if gone {
            let on_panel = self.peek.on_panel;
            self.show_peek(k, Spot::Item(Item::App(i)), ctl);
            // The pointer was on it: it stays until the pointer is known to be off.
            if on_panel {
                self.leave_peek(ctl);
            }
        }
    }

    pub(super) fn peek_panel_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some(surface) = self.peek_surface() else {
            return;
        };
        if let Input::Pointer(p) = &input {
            self.peek.on_panel = !matches!(p, Pointer::Leave);
            if self.peek.on_panel {
                self.peek.leave_at = None;
            } else if self.peek.over.is_none() {
                self.leave_peek(ctl);
            }
        }
        let Some(menu) = self.peek_menu(surface) else {
            return;
        };
        let mut damage = View::input(&mut menu.ui, input, now).rects().to_vec();
        menu.sync_chips(now);
        damage.extend_from_slice(menu.ui.take_damage().rects());
        let owner = menu.owner.clone();
        let outcome = menu.take();
        for rect in damage {
            ctl.damage(surface, rect);
        }
        // Closing one window leaves the others in sight.
        let closing = matches!(outcome.actions[..], [Action::Close(_)]);
        if outcome.close && !closing {
            self.hide_peek(ctl);
        }
        self.menu_actions(outcome.actions, owner, now, ctl);
    }

    /// The wheel over the dock: the next or the previous of an app's windows, or the
    /// volume. False when it is over neither.
    fn wheel(&mut self, dy: f64, ctl: &mut Ctl) -> bool {
        let Some((_, spot, _)) = self.peek.over.clone() else {
            return false;
        };
        let app = match spot {
            Spot::Item(Item::App(i)) => Some(i),
            Spot::Status => None,
            _ => return false,
        };
        self.peek.wheel += dy / sash_ui::WHEEL_NOTCH;
        let notches = self.peek.wheel.trunc();
        if notches == 0.0 {
            return true;
        }
        self.peek.wheel -= notches;
        let Some(i) = app else {
            use sash_ui::app::MediaKey;
            for _ in 0..notches.abs().min(8.0) as usize {
                self.media_key(
                    if notches < 0.0 {
                        MediaKey::VolumeUp
                    } else {
                        MediaKey::VolumeDown
                    },
                    ctl,
                );
            }
            return true;
        };
        // In the order they opened, so the wheel goes round.
        let mut mine: Vec<(&u64, &Win)> = self
            .windows
            .iter()
            .filter(|(_, w)| self.apps.for_app_id(&w.app_id) == Some(i))
            .collect();
        mine.sort_by_key(|(key, _)| **key);
        if mine.is_empty() {
            return true;
        }
        let from = mine.iter().position(|(_, w)| match &self.peek.turned_to {
            Some(id) => w.identifier == *id,
            None => w.state & FOCUSED != 0,
        });
        let n = mine.len() as i64;
        let to = match from {
            Some(at) => (at as i64 + notches as i64).rem_euclid(n),
            // Not in front yet: its most recent window first.
            None => (0..n)
                .max_by_key(|k| mine[*k as usize].1.focused_at)
                .unwrap_or(0),
        };
        let id = mine[to as usize].1.identifier.clone();
        if from != Some(to as usize) {
            ctl.activate(&id);
        }
        self.peek.turned_to = Some(id);
        true
    }

    // Files dropped on an app.

    /// What app `index` does with a file: None when it takes none.
    fn takes_files(&self, index: usize, ctl: &Ctl) -> Option<Route> {
        let through = desktop::Through {
            text_editor: ctl.has_text_editor(),
            gallery: ctl.has_gallery(),
            files: ctl.has_files(),
        };
        match desktop::route(&self.apps, index, through) {
            Route::BuiltIn => None,
            Route::Launch => (self.apps.entries.get(index)?.exec.takes() != Takes::Nothing)
                .then_some(Route::Launch),
            route => Some(route),
        }
    }

    /// Files are dragged over dock `k`: an app that opens files takes them, and its
    /// window comes up when they are held there.
    pub(super) fn dock_drag_over(&mut self, k: usize, x: f64, y: f64, ctl: &mut Ctl) {
        let app = match self.docks[k].dock.item_at(x, y) {
            Some(Item::App(i)) => Some(*i),
            _ => None,
        };
        let same = self.dock_drop.as_ref().map(|d| (d.dock, d.app)) == app.map(|i| (k, i));
        if !same {
            self.hide_peek(ctl);
            self.dock_drop = app.map(|app| DropOver {
                dock: k,
                app,
                raise_at: Some(ctl.now() + DROP_HOLD),
            });
            if app.is_some() {
                ctl.timer(DROP_TIMER, DROP_HOLD);
            }
            self.sync_lit(ctl);
            self.sync_autohide(ctl);
        }
        let takes = app.is_some_and(|i| self.takes_files(i, ctl).is_some());
        ctl.drop_action(takes.then_some(DropAction::Copy));
    }

    /// Held long enough: the app's window comes up, to be dropped on.
    pub(super) fn dock_drop_timer(&mut self, ctl: &mut Ctl) {
        let now = ctl.now() + Duration::from_millis(1);
        let Some(d) = &mut self.dock_drop else {
            return;
        };
        if d.raise_at.is_none_or(|at| now < at) {
            return;
        }
        d.raise_at = None;
        let app = d.app;
        let newest = self
            .windows_of(app)
            .into_iter()
            .max_by_key(|w| w.focused_at);
        if let Some(id) = newest.map(|w| w.identifier.clone()) {
            ctl.activate(&id);
        }
    }

    /// The drag left the dock, or ended.
    pub(super) fn dock_drag_left(&mut self, ctl: &mut Ctl) {
        if self.dock_drop.take().is_some() {
            self.sync_lit(ctl);
            self.sync_autohide(ctl);
        }
    }

    /// The files go to that app only. Their paths are client text.
    pub(super) fn dock_dropped(&mut self, data: Option<Received>, ctl: &mut Ctl) {
        let app = self.dock_drop.as_ref().map(|d| d.app);
        self.dock_drag_left(ctl);
        let (Some(app), Some(data)) = (app, data) else {
            return;
        };
        if data.mime != sash_files::uri::URI_LIST {
            return;
        }
        let paths: Vec<String> = sash_files::uri::parse_uri_list(&data.bytes)
            .into_iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .take(DROP_FILES)
            .collect();
        let few = || paths.iter().take(DROP_STARTS);
        match self.takes_files(app, ctl) {
            None | Some(Route::BuiltIn) => {}
            Some(Route::TextEditor) => few().for_each(|p| ctl.open_in_text_editor(p)),
            Some(Route::Gallery) => few().for_each(|p| ctl.open_in_gallery(p)),
            Some(Route::Files) => {
                if let Some(p) = paths.first() {
                    ctl.open_in_files(p);
                }
            }
            Some(Route::Launch) if paths.is_empty() => {}
            Some(Route::Launch) => {
                let Some(id) = self.apps.entries.get(app).map(|e| e.id.clone()) else {
                    return;
                };
                self.next_tag += 1;
                self.drops.insert(self.next_tag, (id, paths));
                let k = self.dock_in_use.min(self.docks.len() - 1);
                ctl.token(self.next_tag, self.docks[k].surface);
            }
        }
    }

    /// The token for a drop came (or did not: None): the app starts with the files.
    pub(super) fn drop_token(&mut self, tag: u64, token: Option<&str>) -> bool {
        let Some((id, paths)) = self.drops.remove(&tag) else {
            return false;
        };
        let Some(entry) = self.apps.by_id(&id).and_then(|i| self.apps.entries.get(i)) else {
            return true;
        };
        let files: Vec<&str> = paths.iter().map(String::as_str).collect();
        if entry.exec.takes() == Takes::Many {
            apps::launch_with(entry, &files, token);
        } else {
            for file in files.iter().take(DROP_STARTS) {
                apps::launch_with(entry, &[file], token);
            }
        }
        true
    }

    // The keyboard.

    /// mod+T: the dock on display `number` gets the keyboard, or gives it back.
    pub(super) fn focus_dock(&mut self, number: u32, ctl: &mut Ctl) {
        let output = self
            .outputs
            .iter()
            .find(|o| o.number == number)
            .map(|o| o.id);
        let k = self.dock_for_output(output);
        if self.dock_keys == Some(k) {
            // Its menu closes first; the dock keeps the keyboard.
            if self.menu.is_some() {
                self.close_menu(ctl);
            } else {
                self.end_dock_keys(ctl);
            }
            return;
        }
        self.end_dock_keys(ctl);
        let Some(surface) = self.docks[k].surface else {
            return;
        };
        if self.launcher_open {
            self.close_launcher(ctl);
        }
        self.close_popover(ctl);
        self.close_menu(ctl);
        self.dock_keys = Some(k);
        self.dock_in_use = k;
        ctl.set_keyboard(surface, Keyboard::OnDemand);
        self.docks[k].dock.focus_first();
        self.flush_dock(ctl);
        self.sync_autohide(ctl);
    }

    /// The dock with the keyboard (tests).
    pub fn dock_with_keys(&self) -> Option<usize> {
        self.dock_keys
    }

    /// The keyboard goes back to the window that had it.
    pub(super) fn end_dock_keys(&mut self, ctl: &mut Ctl) {
        let Some(k) = self.dock_keys.take() else {
            return;
        };
        if let Some(slot) = self.docks.get_mut(k) {
            slot.dock.ui.focus_quietly(None);
            if let Some(surface) = slot.surface {
                ctl.set_keyboard(surface, Keyboard::None);
            }
        }
        self.flush_dock(ctl);
        self.sync_autohide(ctl);
    }

    /// The dock got or lost the keyboard: one of its menus has it meanwhile.
    pub(super) fn dock_keyboard(&mut self, k: usize, focused: bool, ctl: &mut Ctl) {
        if focused {
            self.dock_focused = Some(k);
        } else if self.dock_focused == Some(k) {
            self.dock_focused = None;
        }
        if !focused && self.dock_keys == Some(k) && !self.dock_menu_waits(k) {
            self.end_dock_keys(ctl);
        }
    }

    /// A while after the dock's menu closed: the keyboard went to a window, not back.
    pub(super) fn dock_keys_checked(&mut self, ctl: &mut Ctl) {
        if let Some(k) = self.dock_keys
            && self.dock_focused != Some(k)
            && !self.dock_menu_waits(k)
        {
            self.end_dock_keys(ctl);
        }
    }

    /// A key on the dock: the arrows go along it, Escape gives the keyboard back.
    /// Returns what the widgets get.
    pub(super) fn dock_key(&mut self, k: usize, key: Key, ctl: &mut Ctl) -> Option<Key> {
        let dock = &mut self.docks[k].dock;
        match key {
            Key::Left | Key::Up | Key::BackTab => dock.focus_step(-1),
            Key::Right | Key::Down | Key::Tab => dock.focus_step(1),
            Key::Home => dock.focus_end(false),
            Key::End => dock.focus_end(true),
            Key::Escape => {
                self.end_dock_keys(ctl);
                return None;
            }
            key => return Some(key),
        }
        self.flush_dock(ctl);
        None
    }

    // Messages and calls waiting.

    /// Counts for the icons: notifications still in the list that say they are a message
    /// or a call, by the app they name.
    pub(super) fn count_waiting(&mut self) {
        let mut counts: HashMap<usize, u32> = HashMap::new();
        for note in self.center.list() {
            let waits = note
                .category
                .as_deref()
                .is_some_and(|c| matches!(c.split('.').next(), Some("im" | "email" | "call")));
            if waits && let Some(app) = note.entry.as_deref().and_then(|e| self.apps.for_app_id(e))
            {
                *counts.entry(app).or_default() += 1;
            }
        }
        for slot in &mut self.docks {
            slot.dock.set_counts(counts.clone());
        }
    }
}
