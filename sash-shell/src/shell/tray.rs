// SPDX-License-Identifier: Apache-2.0

//! The shell's tray (CLAUDE.md, "The tray"; mockup 60): what the watcher hands over is
//! kept here; the user's own arrangement (`tray::places`) says which icons are in the
//! dock and which in the popup the arrow opens. A click asks for an activation token and
//! the item gets it (ProvideXdgActivationToken) before Activate. An item's menu: a right
//! click or the Menu key, a left click on an item that is a menu or has no Activate;
//! in the dock menu's style, a submenu replacing the rows; a chosen entry gets the token
//! first, then "clicked". Icons are dragged between the two with the compositor's drag
//! (a private type, as the launcher's), so they can cross from one surface to another.

use std::{rc::Rc, time::Duration};

use sash_ui::{
    Align, Input, Node, Pointer, Rect, Size, Surface, Text, Ui,
    app::{Ctl, DragIcon, DropAction, PopupSide, SurfaceId, Transfer},
    icon::{IconSource, Symbol, SymbolIcon},
};

use super::{DRAG_START, Shell, popover};
use crate::{
    dock::{self, TraySpot, TrayTile},
    menu::{Menu, Owner},
    notifications::{NoteIcon, banner},
    tray::{
        self, Item,
        menu::Entry,
        places::{Arranged, Place, Places},
        popup::{Cell, Overlaid, Popup, PopupEvent},
        watcher::{Tray, TrayEvent},
    },
};

/// The type a dragged tray icon is offered as (a marker: no app reads it).
pub(super) const TRAY_MIME: &str = "application/x-sash-tray-icon";
/// The pointer has rested on an icon: its label.
pub(super) const TRAY_LABEL_TIMER: u64 = 0x5452_4159;
const LABEL_WAIT: Duration = Duration::from_millis(400);
/// The label's distance from the dock or the popup, and the popup's from the dock.
const LABEL_GAP: i32 = 8;
/// A wheel notch in logical pixels, as sash-ui gives it, and as items count it.
const NOTCH: f64 = sash_ui::WHEEL_NOTCH;
const NOTCH_UNITS: i32 = 120;

/// The popup, the label and the drag.
pub(super) struct TrayUi {
    places: Places,
    shown: Arranged,
    popup: Option<(SurfaceId, Popup)>,
    popup_size: (u32, u32),
    /// Its margins (top, right, bottom, left), for what is placed by it.
    popup_margins: [i32; 4],
    label: Option<(SurfaceId, Ui)>,
    /// The icon under the pointer, whether it is in the popup, and when its label shows.
    hover: Option<(u64, bool, Duration)>,
    /// Wheel motion not yet a whole notch.
    wheel: f64,
    drag: Option<TrayDrag>,
    /// The icon just dropped, whether in the popup, and where (its surface's
    /// coordinates): it glides into its place from there.
    landed: Option<(u64, bool, (f64, f64))>,
}

struct TrayDrag {
    key: u64,
    from_popup: bool,
    from: (f64, f64),
    /// The compositor's drag has started.
    live: bool,
    over: Option<Over>,
}

/// Where a drop would put the icon.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Over {
    Dock(usize),
    /// On the arrow: into the popup, last.
    Arrow,
    Popup(usize),
}

impl TrayUi {
    pub(super) fn new(state_dir: Option<&std::path::Path>) -> Self {
        let path = state_dir.map(|d| d.join(tray::places::FILE));
        Self {
            places: Places::load(path.as_deref()),
            shown: Arranged::default(),
            popup: None,
            popup_size: (0, 0),
            popup_margins: [0; 4],
            label: None,
            hover: None,
            wheel: 0.0,
            drag: None,
            landed: None,
        }
    }
}

/// A tray item's menu: shown (or asked for), with the submenu path the rows show.
pub(super) struct TrayMenu {
    key: u64,
    anchor: Rect,
    /// Over the popup (else over the dock).
    in_popup: bool,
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
    Secondary(u64),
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
        && a.identity == b.identity
        && a.status_line == b.status_line
        && a.status == b.status
        && a.item_is_menu == b.item_is_menu
        && a.has_menu == b.has_menu
        && same_icon(&a.icon, &b.icon)
        && same_icon(&a.attention_icon, &b.attention_icon)
        && same_icon(&a.overlay, &b.overlay)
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
            ctl.accept_drops(super::desktop::DROPS);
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
                TrayEvent::NoActivate(key) => self.open_tray_menu(key, ctl),
                TrayEvent::NoContextMenu(key) => self.own_tray_menu(key, ctl),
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
            self.show_tray(ctl);
        }
    }

    fn tray_icon(&self, item: &Item) -> Rc<dyn IconSource> {
        let base = banner::note_icon(&self.loader, item.shown_icon())
            .unwrap_or_else(|| SymbolIcon::new(self.loader.clone(), Symbol::App));
        match banner::note_icon(&self.loader, &item.overlay) {
            Some(over) => Rc::new(Overlaid { base, over }),
            None => base,
        }
    }

    fn tray_item(&self, key: u64) -> Option<&Item> {
        self.tray_items.iter().find(|i| i.key == key)
    }

    /// The places the icons have now, on the dock and in the popup; a dragged icon is
    /// out of its place, and a gap or a marked cell is where a drop would put it.
    pub(super) fn show_tray(&mut self, ctl: &mut Ctl) {
        let shown = self.tray_ui.places.arrange(&self.tray_items);
        if let Some((path, text)) = self.tray_ui.places.take_save() {
            self.saver.save(path, text);
        }
        self.tray_ui.shown = shown.clone();
        // A dragged icon that went away has nowhere to go.
        let gone = |k: u64| !self.tray_items.iter().any(|i| i.key == k);
        if let Some(d) = &mut self.tray_ui.drag
            && gone(d.key)
        {
            d.over = None;
        }
        let mut tiles: Vec<u64> = shown.asking.iter().chain(&shown.dock).copied().collect();
        let (mut gap, more) = (None, !shown.popup.is_empty());
        if let Some(d) = self.tray_ui.drag.as_ref().filter(|d| d.live) {
            let place = tiles.iter().position(|k| *k == d.key);
            tiles.retain(|k| *k != d.key);
            gap = match d.over {
                Some(Over::Dock(at)) => Some(at),
                // Its own place stays open meanwhile: the dock keeps its width, so the
                // arrow and the popup stay under the pointer.
                _ => place,
            };
        }
        let tiles = tiles
            .iter()
            .filter_map(|k| self.tray_item(*k))
            .map(|item| TrayTile {
                key: item.key,
                icon: self.tray_icon(item),
                name: name(item),
            })
            .collect();
        let before = self.docks[0].dock.tray_drawn();
        self.docks[0].dock.set_tray(tiles, more, gap);
        self.refresh_dock(ctl);
        if self.animations() {
            let landed = self.landed(false);
            let dock = &mut self.docks[0].dock;
            dock.glide_tray(&before, landed, ctl.now());
            self.flush_dock(ctl);
        }
        self.sync_tray_popup(ctl);
        if !self.tray_dragging() {
            self.tray_ui.landed = None;
        }
    }

    /// The icon just dropped in the popup (else on the dock), once the drag is over.
    fn landed(&self, in_popup: bool) -> Option<(u64, (f64, f64))> {
        self.tray_ui
            .landed
            .filter(|(_, popup, _)| *popup == in_popup && !self.tray_dragging())
            .map(|(key, _, at)| (key, at))
    }

    /// Brings the open popup up to date; it closes when nothing is hidden (never during
    /// a drag: the drag ends with the surface it started on).
    fn sync_tray_popup(&mut self, ctl: &mut Ctl) {
        if self.tray_ui.popup.is_none() {
            return;
        }
        let drag = self.tray_ui.drag.as_ref().filter(|d| d.live);
        if drag.is_none() && self.tray_ui.shown.popup.is_empty() {
            self.close_tray_popup(ctl);
            return;
        }
        let mut keys = self.tray_ui.shown.popup.clone();
        let mut marked = None;
        if let Some(d) = drag {
            let own = keys.iter().position(|k| *k == d.key);
            keys.retain(|k| *k != d.key);
            marked = match d.over {
                Some(Over::Popup(at)) => Some(at),
                Some(Over::Arrow) if own.is_none() => Some(keys.len()),
                _ => own,
            };
        }
        let cells = keys
            .iter()
            .filter_map(|k| self.tray_item(*k))
            .map(|item| Cell {
                key: item.key,
                icon: self.tray_icon(item),
                name: name(item),
            })
            .collect();
        let (theme, glass) = (self.theme, self.glass());
        let (animate, landed) = (self.animations(), self.landed(true));
        let Some((surface, popup)) = &mut self.tray_ui.popup else {
            return;
        };
        let surface = *surface;
        let before = popup.drawn();
        popup.ui.set_theme(theme);
        popup.ui.set_glass(glass);
        popup.set(cells, marked);
        let size = popup.size();
        popup.ui.resize(size.0 as i32, size.1 as i32);
        if animate {
            popup.glide(&before, landed, ctl.now());
        }
        popup.ui.take_damage();
        ctl.damage_all(surface);
        if size != self.tray_ui.popup_size {
            self.tray_ui.popup_size = size;
            ctl.resize(surface, size, 0);
        }
        self.place_tray_popup(ctl);
        self.blur(Some(surface), size, tray::popup::RADIUS as u32, ctl);
    }

    /// The popup's place: 8 from the dock, centred on the arrow (or where the tray
    /// starts, while a drag has taken the arrow away).
    fn tray_popup_spec(&self) -> sash_ui::PanelSpec {
        let slot = &self.docks[0];
        let (icons, arrow) = slot.dock.tray_rects();
        let control = arrow.or(icons.first().map(|(_, r)| *r)).unwrap_or_default();
        let mut spec = popover::spec(
            slot.dock.side,
            self.wallpaper_size,
            slot.size,
            control,
            self.tray_ui.popup_size,
            self.dock_unreserved(),
        );
        spec.namespace = "tray".into();
        spec.output = slot.output;
        spec
    }

    /// The dock moved under it (it is centred: its width changes with its tiles).
    pub(super) fn place_tray_popup(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.tray_ui.popup.as_ref().map(|(s, _)| *s) else {
            return;
        };
        let margins = self.tray_popup_spec().margins.unwrap_or_default();
        if margins != self.tray_ui.popup_margins {
            self.tray_ui.popup_margins = margins;
            ctl.set_margins(surface, margins);
        }
    }

    /// The arrow: opens the popup, or closes it.
    pub(super) fn toggle_tray_popup(&mut self, ctl: &mut Ctl) {
        if self.tray_ui.popup.is_some() {
            self.close_tray_popup(ctl);
            return;
        }
        self.close_popover(ctl);
        if self.launcher_open {
            self.close_launcher(ctl);
        }
        self.hide_tray_label(ctl);
        let n = self.tray_ui.shown.popup.len();
        if n == 0 {
            return;
        }
        let popup = Popup::new(self.theme, self.glass());
        let columns = tray::popup::columns(n);
        let side = |c: usize| (c as i32 * (tray::popup::CELL + 8) + 18) as u32;
        self.tray_ui.popup_size = (side(columns), side(n.div_ceil(columns)));
        let spec = self.tray_popup_spec();
        self.tray_ui.popup_margins = spec.margins.unwrap_or_default();
        let surface = ctl.create_layer(spec);
        ctl.dismiss_grab(surface);
        self.tray_ui.popup = Some((surface, popup));
        self.docks[0].dock.set_tray_open(true);
        self.flush_dock(ctl);
        self.sync_tray_popup(ctl);
        self.sync_autohide(ctl);
    }

    pub(super) fn close_tray_popup(&mut self, ctl: &mut Ctl) {
        let Some((surface, _)) = self.tray_ui.popup.take() else {
            return;
        };
        // Its menu goes first (a popup never outlives its parent).
        if self.tray_menu.as_ref().is_some_and(|m| m.in_popup) {
            self.tray_menu = None;
            if matches!(
                self.menu.as_ref().map(|m| &m.owner),
                Some(Owner::TrayMenu(_))
            ) {
                self.close_menu(ctl);
            }
        }
        self.hide_tray_label(ctl);
        self.blurred.remove(&surface);
        ctl.destroy(surface);
        self.docks[0].dock.set_tray_open(false);
        self.flush_dock(ctl);
        self.sync_autohide(ctl);
    }

    /// The compositor closed one of the tray's surfaces (a press outside the popup).
    pub(super) fn tray_surface_closed(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        if self.tray_popup_surface() == Some(surface) {
            self.close_tray_popup(ctl);
        }
        if self.tray_ui.label.as_ref().is_some_and(|l| l.0 == surface) {
            self.tray_ui.label = None;
        }
    }

    /// The open popup's surface.
    pub fn tray_popup_surface(&self) -> Option<SurfaceId> {
        self.tray_ui.popup.as_ref().map(|(s, _)| *s)
    }

    /// The open popup (tests).
    pub fn tray_popup(&self) -> Option<&Popup> {
        self.tray_ui.popup.as_ref().map(|(_, p)| p)
    }

    /// The open popup's margins from the screen edges (tests).
    pub fn tray_popup_margins(&self) -> [i32; 4] {
        self.tray_ui.popup_margins
    }

    /// The label's surface while it shows (tests).
    pub fn tray_label_surface(&self) -> Option<SurfaceId> {
        self.tray_ui.label.as_ref().map(|(s, _)| *s)
    }

    /// The widgets of one of the tray's own surfaces.
    pub(super) fn tray_ui_of(&mut self, surface: SurfaceId) -> Option<&mut Ui> {
        if let Some((s, popup)) = &mut self.tray_ui.popup
            && *s == surface
        {
            return Some(&mut popup.ui);
        }
        let (s, ui) = self.tray_ui.label.as_mut()?;
        (*s == surface).then_some(ui)
    }

    pub(super) fn tray_animating(&self, surface: SurfaceId) -> bool {
        self.tray_ui
            .popup
            .as_ref()
            .is_some_and(|(s, p)| *s == surface && p.ui.animating())
    }

    /// The look changed (theme, glass, icons, text size).
    pub(super) fn restyle_tray(&mut self, ctl: &mut Ctl) {
        self.hide_tray_label(ctl);
        self.sync_tray_popup(ctl);
    }

    pub(super) fn tray_popup_open(&self) -> bool {
        self.tray_ui.popup.is_some()
    }

    /// A press on the dock while the popup is open: it stays only for the tray's own
    /// icons and arrow (they may be dragged into it).
    pub(super) fn dock_pressed_beside_tray(&mut self, x: f64, y: f64, ctl: &mut Ctl) {
        if self.tray_popup_open()
            && (self.dock_in_use != 0 || self.docks[0].dock.tray_spot(x, y).is_none())
        {
            self.close_tray_popup(ctl);
        }
    }

    /// Input on the popup.
    pub(super) fn tray_popup_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let by_key = matches!(input, Input::Key(_));
        let Some(input) = self.tray_input(input, true, ctl) else {
            return;
        };
        let Some((surface, popup)) = &mut self.tray_ui.popup else {
            return;
        };
        popup.input(input, now);
        let damage = popup.ui.take_damage();
        for rect in damage.rects() {
            ctl.damage(*surface, *rect);
        }
        for event in popup.take_events() {
            match event {
                PopupEvent::Activate(key) => self.tray_click(key, ctl),
                PopupEvent::Menu(key) => self.tray_menu_asked(key, by_key, ctl),
                PopupEvent::Close => self.close_tray_popup(ctl),
            }
        }
    }

    /// Input on the dock or the popup, before the widgets see it: the label, the middle
    /// button and the wheel for the app, and the start of a drag. Returns what the
    /// widgets get.
    pub(super) fn tray_input(
        &mut self,
        input: Input,
        in_popup: bool,
        ctl: &mut Ctl,
    ) -> Option<Input> {
        let Input::Pointer(pointer) = input else {
            if matches!(input, Input::Key(_)) {
                self.hide_tray_label(ctl);
            }
            return Some(input);
        };
        let at = |shell: &Self, x: f64, y: f64| match &shell.tray_ui.popup {
            Some((_, p)) if in_popup => p.at(x, y),
            _ if in_popup => None,
            _ => shell.docks[0].dock.tray_at(x, y),
        };
        match pointer {
            Pointer::Motion { x, y } => {
                let under = at(self, x, y);
                if self.tray_ui.hover.map(|(k, p, _)| (k, p)) != under.map(|k| (k, in_popup)) {
                    self.hide_tray_label(ctl);
                    if let Some(key) = under {
                        self.tray_ui.hover = Some((key, in_popup, ctl.now() + LABEL_WAIT));
                        ctl.timer(TRAY_LABEL_TIMER, LABEL_WAIT);
                    }
                }
                if let Some(d) = &self.tray_ui.drag
                    && !d.live
                    && d.from_popup == in_popup
                    && (x - d.from.0).hypot(y - d.from.1) >= DRAG_START
                {
                    self.start_tray_drag(ctl);
                    // The press ends for the widgets: no hover, no activation.
                    return Some(Input::Pointer(Pointer::Leave));
                }
            }
            Pointer::Press { x, y } => {
                self.hide_tray_label(ctl);
                self.tray_ui.drag = at(self, x, y).map(|key| TrayDrag {
                    key,
                    from_popup: in_popup,
                    from: (x, y),
                    live: false,
                    over: None,
                });
            }
            // A release that reaches the shell during a drag: it was refused.
            Pointer::Release { .. } => self.tray_drag_ended(ctl),
            Pointer::Leave => {
                self.hide_tray_label(ctl);
                self.tray_ui.drag.take_if(|d| !d.live);
            }
            Pointer::Menu { .. } => self.hide_tray_label(ctl),
            Pointer::Middle { x, y } => {
                if let Some(key) = at(self, x, y) {
                    self.hide_tray_label(ctl);
                    self.tray_pending(TrayPending::Secondary(key), ctl);
                    return None;
                }
            }
            Pointer::Scroll { dy } => {
                if let Some((key, _, _)) = self.tray_ui.hover.filter(|h| h.1 == in_popup) {
                    // Whole notches only: a touchpad would flood the app.
                    self.tray_ui.wheel += dy / NOTCH;
                    let notches = self.tray_ui.wheel.trunc();
                    if notches != 0.0 {
                        self.tray_ui.wheel -= notches;
                        if let Some(t) = &self.tray {
                            t.scroll(key, -(notches.clamp(-8.0, 8.0) as i32) * NOTCH_UNITS);
                        }
                    }
                    return None;
                }
            }
            Pointer::ScrollSideways { .. } => {}
        }
        Some(Input::Pointer(pointer))
    }

    pub(super) fn hide_tray_label(&mut self, ctl: &mut Ctl) {
        self.tray_ui.hover = None;
        self.tray_ui.wheel = 0.0;
        if let Some((surface, _)) = self.tray_ui.label.take() {
            ctl.destroy(surface);
        }
    }

    /// The pointer rested on an icon: its name and what its app says it is doing.
    pub(super) fn tray_label_timer(&mut self, ctl: &mut Ctl) {
        let Some((key, in_popup, at)) = self.tray_ui.hover else {
            return;
        };
        if ctl.now() + Duration::from_millis(1) < at
            || self.tray_ui.label.is_some()
            || self.menu.is_some()
        {
            return;
        }
        let Some(item) = self.tray_item(key) else {
            return;
        };
        let (ui, size) = tray::popup::label(self.theme, name(item), &item.status_line);
        let Some(mut spec) = self.tray_label_spec(key, in_popup, size) else {
            return;
        };
        spec.namespace = "tray-label".into();
        spec.keyboard = sash_ui::Keyboard::None;
        spec.output = self.docks[0].output;
        let surface = ctl.create_layer(spec);
        // Nothing to press: what is under it gets the pointer.
        ctl.set_input_region(surface, Some(Vec::new()));
        self.tray_ui.label = Some((surface, ui));
    }

    /// 8 from the dock, or 8 above the popup; centred on the icon.
    fn tray_label_spec(
        &self,
        key: u64,
        in_popup: bool,
        size: (u32, u32),
    ) -> Option<sash_ui::PanelSpec> {
        let slot = &self.docks[0];
        if !in_popup {
            let (icons, _) = slot.dock.tray_rects();
            let icon = icons.iter().find(|(k, _)| *k == key)?.1;
            let unreserved = self.dock_unreserved();
            let (dock, output) = (slot.size, self.wallpaper_size);
            return Some(popover::spec(
                slot.dock.side,
                output,
                dock,
                icon,
                size,
                unreserved,
            ));
        }
        let cell = self.tray_popup()?.rect(key)?;
        let mut spec = self.tray_popup_spec();
        let [top, right, bottom, left] = self.tray_ui.popup_margins;
        let (popup_w, popup_h) = self.tray_ui.popup_size;
        let (w, h) = (size.0 as i32, size.1 as i32);
        let centre = cell.x + cell.w / 2;
        let kept = |v: i32| v.max(popover::EDGE);
        spec.size = size;
        spec.margins = Some(match slot.dock.side {
            dock::Side::Bottom => {
                let widest = self.wallpaper_size.0 as i32 - popover::EDGE - w;
                let left = kept((left + centre - w / 2).min(widest));
                [0, 0, bottom + popup_h as i32 + LABEL_GAP, left]
            }
            dock::Side::Left => [kept(top - LABEL_GAP - h), 0, 0, kept(left + centre - w / 2)],
            dock::Side::Right => {
                let right = right + popup_w as i32 - centre - w / 2;
                [kept(top - LABEL_GAP - h), kept(right), 0, 0]
            }
        });
        Some(spec)
    }

    /// The held icon leaves its place: the compositor's drag carries it, at its size.
    fn start_tray_drag(&mut self, ctl: &mut Ctl) {
        self.hide_tray_label(ctl);
        let Some(d) = &self.tray_ui.drag else {
            return;
        };
        let surface = if d.from_popup {
            self.tray_popup_surface()
        } else {
            self.docks[0].surface
        };
        let (Some(surface), Some(item)) = (surface, self.tray_item(d.key)) else {
            self.tray_ui.drag = None;
            return;
        };
        const ICON: i32 = 21;
        let root = Node::stack().align(Align::Center).named("Drag picture");
        let mut ui = Ui::new(root, self.theme, Surface::Chrome);
        let root = ui.root();
        ui.add(
            root,
            Node::icon(self.tray_icon(item))
                .icon_size(ICON)
                .width(Size::Fixed(ICON)),
        );
        let scale = ctl.scale(surface);
        let icon = DragIcon::from_ui(&mut ui, (ICON, ICON), scale, (ICON / 2, ICON / 2));
        let transfer = Transfer {
            data: vec![(TRAY_MIME.to_owned(), b"tray".to_vec())],
        };
        ctl.start_drag(surface, transfer, false, true, icon);
        if let Some(d) = &mut self.tray_ui.drag {
            d.live = true;
        }
        self.show_tray(ctl);
    }

    /// Whether a tray icon is being dragged (its events are the tray's).
    pub(super) fn tray_dragging(&self) -> bool {
        self.tray_ui.drag.as_ref().is_some_and(|d| d.live)
    }

    pub(super) fn tray_drag_over(&mut self, surface: SurfaceId, x: f64, y: f64, ctl: &mut Ctl) {
        let over = if self.docks[0].surface == Some(surface) {
            match self.docks[0].dock.tray_spot(x, y) {
                Some(TraySpot::Arrow) => Some(Over::Arrow),
                Some(TraySpot::Slot(at)) => Some(Over::Dock(at)),
                None => None,
            }
        } else if self.tray_popup_surface() == Some(surface) {
            let key = self.tray_ui.drag.as_ref().map(|d| d.key);
            let others = self.tray_ui.shown.popup.iter();
            let count = others.filter(|k| Some(**k) != key).count() + 1;
            self.tray_popup().map(|p| Over::Popup(p.slot(x, y, count)))
        } else {
            None
        };
        ctl.drop_action(over.map(|_| DropAction::Move));
        self.tray_drag_at(over, ctl);
    }

    fn tray_drag_at(&mut self, over: Option<Over>, ctl: &mut Ctl) {
        if let Some(d) = &mut self.tray_ui.drag
            && d.over != over
        {
            d.over = over;
            self.show_tray(ctl);
        }
    }

    pub(super) fn tray_drag_left(&mut self, ctl: &mut Ctl) {
        self.tray_drag_at(None, ctl);
    }

    /// Dropped: the icon lives there from now on.
    pub(super) fn tray_dropped(&mut self, surface: SurfaceId, at: (f64, f64), ctl: &mut Ctl) {
        self.tray_drag_over(surface, at.0, at.1, ctl);
        let Some(d) = &self.tray_ui.drag else {
            return;
        };
        let (place, index) = match d.over {
            Some(Over::Dock(at)) => {
                // Those asking for attention stand before the dock's own.
                let asking = self.tray_ui.shown.asking.iter();
                let before = asking.filter(|k| **k != d.key).count();
                (Place::Dock, at.saturating_sub(before))
            }
            Some(Over::Arrow) => (Place::Popup, usize::MAX),
            Some(Over::Popup(at)) => (Place::Popup, at),
            None => return,
        };
        if d.over != Some(Over::Arrow) {
            let in_popup = place == Place::Popup;
            self.tray_ui.landed = Some((d.key, in_popup, at));
        }
        self.tray_ui
            .places
            .put(&self.tray_items, d.key, place, index);
    }

    /// The drag is over (dropped, cancelled or refused), or the press was only a click.
    pub(super) fn tray_drag_ended(&mut self, ctl: &mut Ctl) {
        if self.tray_ui.drag.take().is_some_and(|d| d.live) {
            self.show_tray(ctl);
        }
    }

    /// Show in the dock, or Hide in the popup.
    pub(super) fn tray_put(&mut self, key: u64, place: Place, ctl: &mut Ctl) {
        self.tray_ui
            .places
            .put(&self.tray_items, key, place, usize::MAX);
        self.show_tray(ctl);
    }

    /// A tray item was clicked: its menu if it is a menu; else a token first, and the
    /// item is activated when it comes (or without one after TOKEN_WAIT); the popup
    /// closes.
    pub(super) fn tray_click(&mut self, key: u64, ctl: &mut Ctl) {
        if self.tray_item(key).is_some_and(|i| i.item_is_menu) {
            self.open_tray_menu(key, ctl);
            return;
        }
        self.tray_pending(TrayPending::Activate(key), ctl);
        self.close_tray_popup(ctl);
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
                TrayPending::Secondary(key) => t.secondary(key, token),
                TrayPending::Entry(key, id) => t.menu_click(key, id, token),
            }
        }
        true
    }

    /// Where an item's menu opens, and whether that is on the popup: over its icon in the
    /// popup (above the whole popup), else in the dock, else over the arrow.
    fn tray_anchor(&self, key: u64) -> Option<(Rect, bool)> {
        if let Some(cell) = self.tray_popup().and_then(|p| p.rect(key)) {
            let h = self.tray_ui.popup_size.1 as i32;
            return Some((Rect::new(cell.x, 0, cell.w, h), true));
        }
        let (items, arrow) = self.dock().tray_rects();
        let icon = items.iter().find(|(k, _)| *k == key).map(|(_, r)| *r);
        let rect = as_tile(self.dock().side, self.dock().icon(), icon.or(arrow)?);
        Some((rect, false))
    }

    /// Whether `key`'s menu is the open menu.
    fn tray_menu_open(&self, key: u64) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|m| m.owner == Owner::TrayMenu(key))
    }

    /// A right click, or the Menu key: the item's menu; an item without one shows a
    /// menu of its own (with the keyboard Sash's row only, so it can be moved).
    pub(super) fn tray_menu_asked(&mut self, key: u64, by_key: bool, ctl: &mut Ctl) {
        if self.tray_item(key).is_none_or(|i| i.has_menu) {
            self.open_tray_menu(key, ctl);
        } else if by_key {
            self.own_tray_menu(key, ctl);
        } else if let Some(t) = &self.tray {
            t.context_menu(key);
        }
    }

    /// Asks for `key`'s menu (it opens when it comes).
    fn open_tray_menu(&mut self, key: u64, ctl: &mut Ctl) {
        if !self.tray_item(key).is_some_and(|i| i.has_menu) {
            return;
        }
        if self.wait_for_tray_menu(key, ctl)
            && let Some(t) = &self.tray
        {
            t.menu(key);
        }
    }

    /// A menu with Sash's row alone.
    fn own_tray_menu(&mut self, key: u64, ctl: &mut Ctl) {
        if self.tray_item(key).is_some() && self.wait_for_tray_menu(key, ctl) {
            self.tray_menu_came(key, Vec::new(), ctl);
        }
    }

    fn wait_for_tray_menu(&mut self, key: u64, ctl: &mut Ctl) -> bool {
        self.hide_tray_label(ctl);
        let Some((anchor, in_popup)) = self.tray_anchor(key) else {
            return false;
        };
        self.tray_menu = Some(TrayMenu {
            key,
            anchor,
            in_popup,
            entries: Vec::new(),
            path: Vec::new(),
            waiting: true,
        });
        true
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
        self.show_tray_menu(ctl);
    }

    /// Opens the rows of the menu's current level (again).
    fn show_tray_menu(&mut self, ctl: &mut Ctl) {
        let Some(m) = &self.tray_menu else {
            return;
        };
        let parent = if m.in_popup {
            self.tray_popup_surface()
        } else {
            self.docks[0].surface
        };
        let Some(parent) = parent else {
            return;
        };
        let mut level = &m.entries;
        for &place in &m.path {
            if let Some(e) = level.get(place) {
                level = &e.children;
            }
        }
        let nested = !m.path.is_empty();
        let in_dock = self.tray_ui.shown.dock.contains(&m.key);
        let menu = Menu::for_tray_menu(self.theme, &self.loader, m.key, level, nested, in_dock);
        let anchor = m.anchor;
        let side = match self.dock().side {
            _ if m.in_popup => PopupSide::Above,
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
            Action::TrayEntry(id) => {
                self.tray_pending(TrayPending::Entry(key, id), ctl);
                self.close_tray_popup(ctl);
            }
            Action::TrayPlace(place) => self.tray_put(key, place, ctl),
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
}
