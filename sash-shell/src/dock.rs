// SPDX-License-Identifier: Apache-2.0

//! The dock (docs/design.md, "DOCK"; owner, 2026-12-23, design 76): one bar, the icon plus
//! 26 high (81), corners 26, 13 from the screen edge, keeping 13 + 81 = 94 free (at the
//! default icon size; `dock.icon_size` scales the icons, the thickness and the zone).
//! Left to right: the apps button, the apps and windows of no known app, then, each after
//! a thin line, the workspaces' numbers, the tray, the sharing button, the status button
//! (status.rs: network, sound and power; it opens quick settings) and the clock.
//!
//! Under an app a short mark per window, three at most (`Mark`): the one in front long
//! and in the accent; one out of sight (minimized, or on a workspace not shown) dim. A
//! minimized window has no tile of its own. A rounded square lights up behind what is
//! pointed at (8%) and stays, stronger (12%), while its menu or panel is open. A count
//! sits on an app's corner while messages or calls wait (never anything else).
//!
//! The workspaces show once more than one is in use (`dock.workspaces`), the tray while
//! it has icons (`dock.tray`). Too many apps for the screen: the icons get a size
//! smaller, one step at a time, and only then are the last tiles left out.
//!
//! Pinned apps are kept in the shell's state (pins.rs). Every app tile, pinned or
//! running, can be moved (owner, 2026-12-12, "like on Windows on the taskbar"): dragged
//! along the dock it follows the pointer, drawn above the others, and takes its new
//! place among the app tiles as the pointer passes them; the others glide out of its
//! way and it glides into its place when let go (owner, 2026-12-12: "a bit more smooth
//! and animated"; 233 ms, the design's travel time and curve). The menu's Move left
//! and Move right do the same by keyboard, gliding too. Only the drawing glides: the
//! order, hit-testing and focus are final at once; Animations off makes them jump. The order of app tiles is kept while each app is there (pinned, or with
//! a window, minimized included); the pinned apps' order is saved, a running app's
//! place is forgotten when its last window closes. New apps join at the end. A
//! right-click (or the Menu key) opens a tile's menu (menu.rs).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_theme::Glass;
use sash_ui::{
    Align, Insets, Mark, MarkSide, Marks, Node, NodeId, Paint, Rect, Size, Text, TextStyle, Ui,
    UiEvent,
    anim::TRAVEL,
    controls,
    icon::{IconLoader, IconSource, Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::Decor,
};

use crate::{
    apps::Apps,
    clock::Local,
    look,
    status::{self, Status, StatusIcon},
};

/// Metrics (docs/design.md), at the default icon size; `dock.icon_size` (owner,
/// 2026-12-16) changes the icon, and with it the tile, the dock's thickness and its
/// zone (`height` and `zone`): the padding, gap and margin stay.
pub const ICON: i32 = 55;
/// Around the icons: above, below and before the first; after the clock.
pub const PADDING: i32 = 13;
const PADDING_END: i32 = 8;
pub const GAP: i32 = 8;
pub const HEIGHT: i32 = ICON + 2 * PADDING;
pub const MARGIN: i32 = 13;
/// The first-party panel rule: the visible size plus the margin.
pub const ZONE: i32 = HEIGHT + MARGIN;

/// The dock's thickness with icons of `icon` px.
pub const fn height(icon: i32) -> i32 {
    icon + 2 * PADDING
}

/// The dock's zone with icons of `icon` px: its thickness plus its margin.
pub const fn zone(icon: i32) -> i32 {
    height(icon) + MARGIN
}

/// The icon size `dock.icon_size` asks for (the value sash-wm checked: one of the
/// offered sizes); anything else, or nothing yet, is the default.
pub fn icon_size(value: &str) -> i32 {
    match value.parse::<i32>() {
        Ok(size) if ICON_SIZES.contains(&size) => size,
        _ => ICON,
    }
}

/// The icon sizes sash-wm offers (sash-wm's settings.rs, DOCK_ICON_SIZES; docs/design.md,
/// "Dock", PROPOSAL).
pub const ICON_SIZES: [i32; 5] = [34, 44, 55, 72, 89];
pub const RADIUS: f32 = look::PANEL_RADIUS;
/// The lit square: 4 bigger than an icon on each side, its corners the icon's plus 4;
/// 6 bigger than a tray icon, corners 8.
const LIT_OUT: i32 = 4;
const TRAY_LIT: (i32, f32) = (6, 8.0);
/// The lines between the groups: 1 x 34 after the apps, 1 x 21 between the others; 13
/// from an icon or a number, 8 from a button that has room of its own, 5 before the clock.
const LINE_LONG: i32 = 34;
const LINE: i32 = 21;
const LINE_GAP: i32 = 13;
const LINE_BUTTON: i32 = 8;
const LINE_CLOCK: i32 = 5;
/// The clock: 84 x 55, corners 13 (55 x 55 on a side dock, the hour over the minute).
const CLOCK: (i32, i32) = (84, 55);
const CLOCK_RADIUS: f32 = 13.0;
/// The tray: icons 21, 13 apart; the arrow a 21 square, corners 6, its glyph 15, 8
/// before the first icon; the gap a dragged icon opens is as an icon.
const TRAY_GAP: i32 = 13;
const TRAY_ICON: i32 = 21;
const TRAY_CHEVRON: i32 = 15;
const TRAY_ARROW: i32 = 21;
const TRAY_ARROW_GAP: i32 = 8;
const TRAY_ARROW_RADIUS: f32 = 6.0;
/// The workspaces' numbers: 21 square, corners 6, 5 apart.
/// The sharing button: 34 square, corners 8, the glyph 21.
const SHARING: i32 = 34;
const SHARING_RADIUS: f32 = 8.0;
const SHARING_GLYPH: i32 = 21;

/// The corners of the lit square behind an icon of `icon` px.
fn lit_radius(icon: i32) -> f32 {
    sash_ui::ui::radius(Rect::sized(icon, icon), 1.0) + LIT_OUT as f32
}

/// A tray item as the capsule shows it.
#[derive(Clone)]
pub struct TrayTile {
    pub key: u64,
    pub icon: Rc<dyn IconSource>,
    /// Its accessible name (the item's title: client text).
    pub name: Text,
}

/// What of the tray is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraySpot {
    Arrow,
    /// Before the icon at this place (past the end: last).
    Slot(usize),
}

/// A place on the dock that can be pointed at or have a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    Item(Item),
    Workspace(usize),
    Arrow,
    Tray(u64),
    Sharing,
    Status,
    Clock,
}

/// What a dock tile stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Launcher,
    /// An app (an index into `Apps::entries`).
    App(usize),
    /// A window of no known app: its identifier.
    Window(String),
}

/// What the dock's tiles asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockEvent {
    Activated(Item),
    /// The menu of a place, with its rectangle (the dock surface's coordinates).
    Menu(Spot, Rect),
    /// The status button: quick settings, over its rectangle.
    QuickSettings(Rect),
    /// The clock: the calendar, over the clock's rectangle.
    Calendar(Rect),
    /// A tray item was activated (a left click, or Enter).
    Tray(u64),
    /// The tray's arrow: the popup of hidden icons.
    TrayMore,
    /// A workspace's chip: show that workspace (0 is workspace 1).
    Workspace(usize),
    /// The screen sharing indicator: what is shared, with Stop, over its rectangle.
    Sharing(Rect),
}

/// A window as the dock knows it.
pub struct Win {
    pub identifier: String,
    pub title: ClientText,
    pub app_id: String,
    pub state: u32,
    /// When it last had focus (a counter), to activate the most recent one.
    pub focused_at: u64,
    /// The workspace it is on (sash_shell_v1 version 16; 0 before it is told).
    pub workspace: usize,
}

pub const FOCUSED: u32 = 1;
pub const MINIMIZED: u32 = 2;

/// The edge the dock sits on (the dock position setting, per monitor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Bottom,
    Left,
    Right,
}

impl Side {
    pub fn parse(value: &str) -> Option<Side> {
        match value {
            "bottom" => Some(Side::Bottom),
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            _ => None,
        }
    }

    /// Its name in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Side::Bottom => "bottom",
            Side::Left => "left",
            Side::Right => "right",
        }
    }

    pub fn vertical(self) -> bool {
        self != Side::Bottom
    }
}

/// The apps button's glyph (design 76): three outlined squares and a filled one, 40 at
/// every icon size, in the middle of the tile. Drawn in the text token; the filled one
/// at 45% of white where that is 92%.
struct AppsGlyph {
    /// The tile it is drawn for.
    size: i32,
    drawn: std::cell::RefCell<HashMap<u32, Option<Rc<sash_ui::icon::IconRaster>>>>,
}

/// The glyph's side, in logical pixels.
const APPS_GLYPH: f32 = 40.0;

impl IconSource for AppsGlyph {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<sash_ui::icon::IconRaster>> {
        use sash_ui::icon::{IconRaster, svg};
        let make = || {
            // The tile's side in the glyph's own units (24 to a side of 40).
            let side = 24.0 * self.size as f32 / APPS_GLYPH;
            let at = (24.0 - side) / 2.0;
            let shape = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" \
                 height=\"{side}\" viewBox=\"{at} {at} {side} {side}\">\
                 <g fill=\"none\" stroke=\"#fff\" stroke-width=\"1.9\" \
                 stroke-linejoin=\"round\">\
                 <rect x=\"3.8\" y=\"3.8\" width=\"7\" height=\"7\" rx=\"2.2\"/>\
                 <rect x=\"13.2\" y=\"3.8\" width=\"7\" height=\"7\" rx=\"2.2\"/>\
                 <rect x=\"3.8\" y=\"13.2\" width=\"7\" height=\"7\" rx=\"2.2\"/></g>\
                 <rect x=\"13.2\" y=\"13.2\" width=\"7\" height=\"7\" rx=\"2.2\" \
                 fill=\"#fff\" fill-opacity=\"0.49\"/></svg>"
            );
            let drawn = svg::render(shape.as_bytes(), px, svg::GUARD).ok()?;
            let alpha = drawn
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect();
            Some(Rc::new(IconRaster::Mask(alpha)))
        };
        self.drawn
            .borrow_mut()
            .entry(px)
            .or_insert_with(make)
            .clone()
    }
}

pub struct Dock {
    pub ui: Ui,
    pub side: Side,
    /// The icon size (`dock.icon_size`).
    icon: i32,
    /// The icon size shown: `icon`, or smaller while the apps would not fit.
    fitted: i32,
    /// How long the dock may be (None: not known yet, or no limit: tests).
    room: Option<i32>,
    /// Whether the tray shows (`dock.tray`); the items are kept either way.
    tray_shown: bool,
    /// Whether the workspaces' numbers show (`dock.workspaces`).
    workspaces_shown: bool,
    /// The row of the tiles.
    tiles: NodeId,
    row: NodeId,
    items: Vec<(NodeId, Item)>,
    /// The tile of the window in front.
    front: Option<Item>,
    /// What the tiles were built from: every tile wanted (some may be left out), and the
    /// room there was.
    wanted_built: Vec<Item>,
    room_built: Option<i32>,
    /// The app tiles' order (`Item::App` only).
    order: Vec<Item>,
    /// Where the app tiles were drawn before a move, until `settle` starts their glides.
    moved_from: Option<HashMap<Item, Rect>>,
    /// The tile held by the pointer, and where its start edge is to be drawn along the
    /// dock (logical).
    held: Option<(Item, i32)>,
    time: Option<NodeId>,
    date: Option<NodeId>,
    /// The right zone's controls.
    status_button: Option<NodeId>,
    status_icon: Option<NodeId>,
    clock: Option<NodeId>,
    /// What the status button shows, whether quick settings is open (its fill is 12%),
    /// and what its picture was drawn from (the state and the theme's colours).
    status: Status,
    quick_open: bool,
    calendar_open: bool,
    /// What has its menu or window previews open.
    lit: Option<Spot>,
    /// Messages and calls waiting, by app (an index into `Apps::entries`).
    counts: HashMap<usize, u32>,
    status_drawn: Option<(Status, sash_theme::Color, sash_theme::Color)>,
    /// The tray: what the shell wants shown (the capsule's items, and whether the
    /// chevron shows), and what is built (keys and names; a change rebuilds the dock,
    /// a new icon only swaps the picture).
    tray: (Vec<TrayTile>, bool),
    /// The gap a dragged icon opens, and whether the popup is open.
    tray_gap: Option<usize>,
    tray_open: bool,
    tray_group: Option<NodeId>,
    tray_built: (Vec<(u64, Text)>, bool, Option<usize>),
    tray_nodes: Vec<(NodeId, u64)>,
    chevron: Option<NodeId>,
    /// New pictures to swap in at the next `update`.
    tray_icons_new: bool,
    /// The workspaces (count, the shown one) once sash-wm told them, what is built,
    /// and each chip with its workspace.
    workspaces: Option<(usize, usize)>,
    workspaces_built: Option<(usize, usize)>,
    workspace_nodes: Vec<(NodeId, usize)>,
    /// With several monitors (multi-monitor M1.8b): the windows shown on their own
    /// monitor's shown workspace, by identifier (a dot; the rest the hollow dot). None:
    /// a window is shown when its workspace is this dock's shown one.
    shown_windows: Option<HashSet<String>>,
    /// The screen sharing indicator (sash-wm's count of capture sessions above 0), what
    /// is built, and its button.
    sharing: bool,
    sharing_built: bool,
    sharing_button: Option<NodeId>,
    loader: Rc<RefCell<IconLoader>>,
}

fn within(r: Rect, x: f64, y: f64) -> bool {
    x >= f64::from(r.x)
        && y >= f64::from(r.y)
        && x < f64::from(r.right())
        && y < f64::from(r.bottom())
}

impl Dock {
    /// The clock's place on the dock (the clock panel opens over it).
    pub fn clock_rect(&self) -> Option<Rect> {
        self.clock
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
    }

    pub fn new(theme: Theme, loader: Rc<RefCell<IconLoader>>, side: Side) -> Self {
        Self::sized(theme, loader, side, ICON)
    }

    /// A dock with icons of `icon` px (one of ICON_SIZES).
    pub fn sized(theme: Theme, loader: Rc<RefCell<IconLoader>>, side: Side, icon: i32) -> Self {
        // A row along the bottom; a column on the left or right edge. The buttons keep
        // their size with small icons, so nothing is kept clear above and below.
        let root = if side.vertical() {
            Node::column().padding(Insets {
                top: PADDING,
                bottom: PADDING_END,
                ..Insets::default()
            })
        } else {
            Node::row().padding(Insets {
                left: PADDING,
                right: PADDING_END,
                ..Insets::default()
            })
        }
        .align(Align::Center)
        .named("Dock");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        look::panel(&mut ui, Glass::Dock, false);
        let row = ui.root();
        Self {
            ui,
            side,
            icon,
            fitted: icon,
            room: None,
            tray_shown: true,
            workspaces_shown: true,
            tiles: row,
            row,
            items: Vec::new(),
            front: None,
            wanted_built: Vec::new(),
            room_built: None,
            order: Vec::new(),
            moved_from: None,
            held: None,
            time: None,
            date: None,
            status_button: None,
            status_icon: None,
            clock: None,
            status: Status::default(),
            quick_open: false,
            calendar_open: false,
            lit: None,
            counts: HashMap::new(),
            status_drawn: None,
            tray: (Vec::new(), false),
            tray_gap: None,
            tray_open: false,
            tray_group: None,
            tray_built: (Vec::new(), false, None),
            tray_nodes: Vec::new(),
            chevron: None,
            tray_icons_new: false,
            workspaces: None,
            workspaces_built: None,
            workspace_nodes: Vec::new(),
            shown_windows: None,
            sharing: false,
            sharing_built: false,
            sharing_button: None,
            loader,
        }
    }

    /// The dock made again on `side` with icons of `icon` px: the app tiles keep their
    /// order and the tray its items (a new edge or size; the next `update` builds it).
    pub fn remade(&self, side: Side, icon: i32) -> Self {
        let mut dock = Self::sized(*self.ui.theme(), self.loader.clone(), side, icon);
        dock.order = self.order.clone();
        dock.tray = self.tray.clone();
        dock.tray_shown = self.tray_shown;
        dock.workspaces = self.workspaces;
        dock.sharing = self.sharing;
        dock.status = self.status;
        dock.quick_open = self.quick_open;
        dock.calendar_open = self.calendar_open;
        dock.workspaces_shown = self.workspaces_shown;
        dock.counts = self.counts.clone();
        dock.room = self.room;
        dock.ui.set_glass(self.ui.glass());
        dock
    }

    /// The icon size shown.
    pub fn icon_shown(&self) -> i32 {
        self.fitted
    }

    /// The icon size asked for (`dock.icon_size`).
    pub fn icon_wanted(&self) -> i32 {
        self.icon
    }

    /// How long the dock may be; takes effect at `update`.
    pub fn set_room(&mut self, room: Option<i32>) {
        self.room = room;
    }

    /// The dock's thickness (81 at the default size).
    pub fn height(&self) -> i32 {
        height(self.fitted)
    }

    /// The dock's zone from its edge (94 at the default size).
    pub fn zone(&self) -> i32 {
        zone(self.fitted)
    }

    /// Whether the workspaces' numbers may show (`dock.workspaces`); takes effect at
    /// `update`.
    pub fn set_workspaces_shown(&mut self, shown: bool) {
        self.workspaces_shown = shown;
    }

    pub fn workspaces_shown(&self) -> bool {
        self.workspaces_shown
    }

    /// Messages and calls waiting, by app; takes effect at `update`.
    pub fn set_counts(&mut self, counts: HashMap<usize, u32>) {
        self.counts = counts;
    }

    /// What has its menu or its window previews open: lit at 12% until it is closed.
    pub fn set_lit(&mut self, spot: Option<Spot>) {
        if self.lit != spot {
            self.lit = spot;
            self.sync_lit();
        }
    }

    /// The calendar opened or closed: the clock's fill says so.
    pub fn set_calendar_open(&mut self, open: bool) {
        self.calendar_open = open;
        self.sync_lit();
    }

    /// The fill of the buttons on the right: 12% while what they open is open.
    fn sync_lit(&mut self) {
        let lit = self.lit.clone();
        let mut set = |node: Option<NodeId>, on: bool, radius: f32, rest: Option<Paint>| {
            if let Some(node) = node {
                self.ui.set_checked(node, on);
                self.ui.set_decor(
                    node,
                    Decor {
                        fill: on.then_some(Paint::Overlay(Overlay::Strong)).or(rest),
                        radius: Some(radius),
                        ring: None,
                    },
                );
            }
        };
        let on = |spot: Spot| lit == Some(spot);
        set(
            self.status_button,
            self.quick_open || on(Spot::Status),
            status::RADIUS,
            None,
        );
        set(
            self.clock,
            self.calendar_open || on(Spot::Clock),
            CLOCK_RADIUS,
            None,
        );
        // Red either way (the design): its menu open does not hide what it says.
        set(
            self.sharing_button,
            false,
            SHARING_RADIUS,
            Some(Paint::DangerAt(16)),
        );
        let active = self.workspaces.map_or(0, |(_, active)| active);
        for (node, w) in self.workspace_nodes.clone() {
            // The shown one has the control's own fill, which slides.
            let menu = w != active && lit == Some(Spot::Workspace(w));
            self.ui.set_checked(node, w == active);
            self.ui.set_decor(
                node,
                Decor {
                    fill: menu.then_some(Paint::Overlay(Overlay::Strong)),
                    radius: Some(controls::SEGMENT_RADIUS),
                    ring: None,
                },
            );
        }
        for (node, key) in self.tray_nodes.clone() {
            self.ui
                .set_tile(node, Marks::default(), 0, lit == Some(Spot::Tray(key)));
        }
        self.sync_tray_arrow();
    }

    /// What is at (x, y), the dock surface's coordinates.
    pub fn spot_at(&self, x: f64, y: f64) -> Option<(Spot, Rect)> {
        self.ui.hit(x, y).and_then(|n| self.spot_of(n))
    }

    /// What `node` stands for, and its rectangle.
    pub fn spot_of(&self, node: NodeId) -> Option<(Spot, Rect)> {
        let is = |n: Option<NodeId>| n == Some(node);
        let spot = if let Some(item) = self.item(node) {
            Spot::Item(item.clone())
        } else if let Some((_, w)) = self.workspace_nodes.iter().find(|(n, _)| *n == node) {
            Spot::Workspace(*w)
        } else if let Some((_, key)) = self.tray_nodes.iter().find(|(n, _)| *n == node) {
            Spot::Tray(*key)
        } else if is(self.chevron) {
            Spot::Arrow
        } else if is(self.sharing_button) {
            Spot::Sharing
        } else if is(self.status_button) {
            Spot::Status
        } else if is(self.clock) {
            Spot::Clock
        } else {
            return None;
        };
        Some((spot, self.ui.tree().get(node)?.rect()))
    }

    /// The keyboard starts at the app in front, else at the first thing on the dock.
    pub fn focus_first(&mut self) {
        let front = |i: &Item| match i {
            Item::Launcher => false,
            _ => self.front.as_ref() == Some(i),
        };
        let at = self.items.iter().find(|(_, i)| front(i)).map(|(n, _)| *n);
        let at = at.or_else(|| self.stops().first().copied());
        self.ui.set_focus(at);
    }

    /// Everything on the dock the keyboard can be on, in order.
    fn stops(&self) -> Vec<NodeId> {
        let order = self.ui.tree().order();
        order
            .into_iter()
            .filter(|n| self.spot_of(*n).is_some())
            .collect()
    }

    /// The keyboard to the next thing on the dock (`by` 1), or the one before it; it
    /// goes round at the ends.
    pub fn focus_step(&mut self, by: i64) {
        let stops = self.stops();
        if stops.is_empty() {
            return;
        }
        let at = self
            .ui
            .focused()
            .and_then(|f| stops.iter().position(|n| *n == f));
        let to = at.map_or(0, |at| (at as i64 + by).rem_euclid(stops.len() as i64));
        self.ui.set_focus(Some(stops[to as usize]));
    }

    /// The keyboard to the first thing, or the last.
    pub fn focus_end(&mut self, last: bool) {
        let stops = self.stops();
        let to = if last { stops.last() } else { stops.first() };
        self.ui.set_focus(to.copied());
    }

    /// The rectangle of `spot` while it shows.
    pub fn spot_rect(&self, spot: &Spot) -> Option<Rect> {
        self.ui
            .tree()
            .order()
            .into_iter()
            .filter_map(|n| self.spot_of(n))
            .find(|(s, _)| s == spot)
            .map(|(_, r)| r)
    }

    /// The accessible name of what `spot` is: the label pointing at it shows.
    pub fn spot_name(&self, spot: &Spot) -> Option<Text> {
        let node = self
            .ui
            .tree()
            .order()
            .into_iter()
            .find(|n| self.spot_of(*n).is_some_and(|(s, _)| s == *spot))?;
        self.ui.tree().get(node)?.name().cloned()
    }

    /// Shows or hides the tray (`dock.tray`); takes effect at `update`. The
    /// items stay, so turning it on shows them at once.
    pub fn set_tray_shown(&mut self, shown: bool) {
        self.tray_shown = shown;
    }

    pub fn tray_shown(&self) -> bool {
        self.tray_shown
    }

    /// The workspaces as sash-wm told them: how many (the empty one at the end
    /// included) and the shown one. Takes effect at `update`.
    pub fn set_workspaces(&mut self, count: usize, active: usize) {
        self.workspaces = Some((count.max(1), active.min(count.max(1) - 1)));
    }

    /// Which windows count as shown (several monitors: on their own monitor's shown
    /// workspace); None, those on this dock's shown workspace. Takes effect at `update`.
    pub fn set_shown_windows(&mut self, shown: Option<HashSet<String>>) {
        self.shown_windows = shown;
    }

    /// Whether window `w` is on a shown workspace (its dot; else the hollow dot).
    fn on_shown(&self, w: &Win) -> bool {
        match &self.shown_windows {
            Some(shown) => shown.contains(&w.identifier),
            None => w.workspace == self.active_workspace(),
        }
    }

    /// The shown workspace (0 before sash-wm told it).
    pub fn active_workspace(&self) -> usize {
        self.workspaces.map_or(0, |(_, active)| active)
    }

    /// The chips' workspaces in order and whether each is the shown one (tests).
    pub fn workspace_chips(&self) -> Vec<(usize, bool)> {
        let active = self.active_workspace();
        self.workspace_nodes
            .iter()
            .map(|(_, w)| (*w, *w == active))
            .collect()
    }

    /// The rectangle of workspace `index`'s chip (the dock surface's coordinates).
    pub fn workspace_rect(&self, index: usize) -> Option<Rect> {
        let node = self
            .workspace_nodes
            .iter()
            .find(|(_, w)| *w == index)
            .map(|(n, _)| *n)?;
        self.ui.tree().get(node).map(|n| n.rect())
    }

    /// An app's icon (the shared resolver: Sash's own apps their own, else the
    /// entry's chain; owner, 2026-12-15 and 2026-12-20).
    pub(crate) fn icon_for(&self, apps: &Apps, entry: usize) -> Rc<dyn IconSource> {
        sash_ui::icon::app_icon(&self.loader, apps, entry)
    }

    /// A window's icon: its app's, else its app id as an icon name, else generic.
    pub(crate) fn window_icon(&self, apps: &Apps, app_id: &str) -> Rc<dyn IconSource> {
        sash_ui::icon::window_icon(&self.loader, apps, app_id)
    }

    /// The tiles the dock shows now, in order; brings the app order up to date.
    pub fn wanted(&mut self, apps: &Apps, windows: &HashMap<u64, Win>) -> Vec<Item> {
        let mut keys: Vec<&u64> = windows.keys().collect();
        keys.sort();
        // Apps that are there: pinned (in pinned order), then running ones in window
        // order.
        let mut there: Vec<usize> = apps.pinned.clone();
        for key in &keys {
            if let Some(i) = apps.for_app_id(&windows[key].app_id)
                && !there.contains(&i)
            {
                there.push(i);
            }
        }
        self.order
            .retain(|item| matches!(item, Item::App(i) if there.contains(i)));
        for i in there {
            if !self.order.contains(&Item::App(i)) {
                self.order.push(Item::App(i));
            }
        }
        let mut items = vec![Item::Launcher];
        items.extend(self.order.iter().cloned());
        // Windows of no known app, minimized or not, after the apps.
        for key in &keys {
            let w = &windows[key];
            if apps.for_app_id(&w.app_id).is_none() {
                items.push(Item::Window(w.identifier.clone()));
            }
        }
        items
    }

    /// The app list was read again: app tiles keep their order under their new
    /// indexes (`map`, by desktop file id); apps that are gone drop out, and the next
    /// `update` builds the tiles without them.
    pub fn remap(&mut self, map: impl Fn(usize) -> Option<usize>) {
        let remap = |item: Item| match item {
            Item::App(i) => map(i).map(Item::App),
            other => Some(other),
        };
        self.order = std::mem::take(&mut self.order)
            .into_iter()
            .filter_map(remap)
            .collect();
        self.items = std::mem::take(&mut self.items)
            .into_iter()
            .filter_map(|(node, item)| remap(item).map(|item| (node, item)))
            .collect();
        let built = self.wanted_built.len();
        self.wanted_built = std::mem::take(&mut self.wanted_built)
            .into_iter()
            .filter_map(remap)
            .collect();
        if self.wanted_built.len() < built {
            // (Never what is wanted: the apps button always is.)
            self.wanted_built.clear();
        }
        self.lit = self.lit.take().and_then(|spot| match spot {
            Spot::Item(item) => remap(item).map(Spot::Item),
            other => Some(other),
        });
        self.moved_from = None;
        self.held = None;
    }

    /// Rebuilds the tiles if the set changed, then sets the indicators. Returns
    /// whether the size may have changed.
    pub fn update(
        &mut self,
        apps: &Apps,
        windows: &HashMap<u64, Win>,
        launcher_open: bool,
        clock: Option<Local>,
    ) -> bool {
        let wanted = self.wanted(apps, windows);
        let tray_now = if self.tray_shown {
            (
                self.tray
                    .0
                    .iter()
                    .map(|t| (t.key, t.name.clone()))
                    .collect::<Vec<_>>(),
                self.tray.1,
                self.tray_gap,
            )
        } else {
            (Vec::new(), false, None)
        };
        let workspaces = self.workspaces.filter(|_| self.workspaces_shown);
        let rebuilt = wanted != self.wanted_built
            || self.time.is_none()
            || tray_now != self.tray_built
            || workspaces != self.workspaces_built
            || self.sharing != self.sharing_built
            || self.room != self.room_built;
        if rebuilt {
            self.tray_built = tray_now;
            self.workspaces_built = workspaces;
            self.sharing_built = self.sharing;
            self.room_built = self.room;
            self.build(&wanted, apps, windows);
            self.fit(&wanted, apps, windows);
            self.wanted_built = wanted;
        }
        self.front = None;
        for (node, item) in &self.items {
            let lit = self.lit == Some(Spot::Item(item.clone()));
            let (marks, count, lit) = match item {
                Item::Launcher => {
                    let open = lit || launcher_open;
                    let mut marks = Marks::default();
                    marks[0] = open.then_some(Mark::Front);
                    (marks, 0, open)
                }
                Item::App(i) => {
                    let mine = windows
                        .values()
                        .filter(|w| apps.for_app_id(&w.app_id) == Some(*i));
                    let count = self.counts.get(i).copied().unwrap_or(0);
                    (self.marks_of(mine), count, lit)
                }
                Item::Window(id) => {
                    let mine = windows.values().filter(|w| &w.identifier == id);
                    (self.marks_of(mine), 0, lit)
                }
            };
            if marks[0] == Some(Mark::Front) && *item != Item::Launcher {
                self.front = Some(item.clone());
            }
            self.ui.set_tile(*node, marks, count, lit);
        }
        if !rebuilt && std::mem::take(&mut self.tray_icons_new) && self.tray_shown {
            // The same items: only their pictures may be new.
            for (tile, (node, _)) in self.tray.0.iter().zip(&self.tray_nodes) {
                self.ui.set_icon(*node, tile.icon.clone());
            }
        }
        if let (Some(c), Some(t), Some(d)) = (clock, self.time, self.date) {
            let time = c.time();
            if self.side.vertical() {
                // The hour over the minute (the design); AM or PM is in the name.
                let digits = time.split(' ').next().unwrap_or_default();
                let (hour, minute) = digits.split_once(':').unwrap_or((digits, ""));
                self.ui.set_text(t, hour.to_owned());
                self.ui.set_text(d, minute.to_owned());
            } else {
                self.ui.set_text(t, time.clone());
                self.ui.set_text(d, c.date());
            }
            if let Some(node) = self.clock {
                self.ui
                    .set_name(node, format!("Clock: {time}, {}", c.day_and_month()));
            }
        }
        if rebuilt {
            self.show_held();
            self.status_drawn = None;
            self.sync_lit();
        }
        self.sync_status();
        self.sync_tray_arrow();
        rebuilt
    }

    /// The marks of an app with `windows`: the one in front first, then those on screen,
    /// then those out of sight; three at most.
    fn marks_of<'a>(&self, windows: impl Iterator<Item = &'a Win>) -> Marks {
        let mut found: Vec<Mark> = windows
            .map(|w| {
                if w.state & MINIMIZED != 0 || !self.on_shown(w) {
                    Mark::Hidden
                } else if w.state & FOCUSED != 0 {
                    Mark::Front
                } else {
                    Mark::Window
                }
            })
            .collect();
        found.sort_by_key(|m| match m {
            Mark::Front => 0,
            Mark::Window => 1,
            Mark::Hidden => 2,
        });
        let mut marks = Marks::default();
        for (slot, mark) in marks.iter_mut().zip(found) {
            *slot = Some(mark);
        }
        marks
    }

    /// Too long for the screen: the icons a size smaller, one step at a time, as large
    /// as fits; when the smallest do not fit either, the last tiles are left out (the
    /// launcher and Alt+Tab still reach those apps).
    fn fit(&mut self, wanted: &[Item], apps: &Apps, windows: &HashMap<u64, Win>) {
        let along = |dock: &mut Self| {
            let (w, h) = dock.ui.natural_size();
            if dock.side.vertical() { h } else { w }
        };
        let tiles = wanted.len() as i32;
        let long = along(self);
        let size = match self.room {
            None => self.icon,
            Some(room) => ICON_SIZES
                .into_iter()
                .rev()
                .filter(|size| *size <= self.icon)
                .find(|size| long + tiles * (size - self.fitted) <= room)
                .unwrap_or(ICON_SIZES[0]),
        };
        if size != self.fitted {
            self.fitted = size;
            self.build(wanted, apps, windows);
        }
        let over = self.room.map_or(0, |room| along(self) - room);
        if over > 0 && size == ICON_SIZES[0] {
            let out = (over + size + GAP - 1) / (size + GAP);
            let kept = (tiles - out).clamp(1, tiles) as usize;
            self.build(&wanted[..kept], apps, windows);
        }
    }

    /// Makes every part again: the tiles, then each group after its line.
    fn build(&mut self, wanted: &[Item], apps: &Apps, windows: &HashMap<u64, Win>) {
        let children = self.ui.tree().get(self.row).map(|n| n.children().to_vec());
        for child in children.unwrap_or_default() {
            self.ui.remove(child);
        }
        self.items.clear();
        let vertical = self.side.vertical();
        let side = match self.side {
            Side::Bottom => MarkSide::Below,
            Side::Left => MarkSide::Left,
            Side::Right => MarkSide::Right,
        };
        let icon = self.fitted;
        self.tiles = self.group(self.row, GAP);
        for item in wanted {
            let node = match item {
                // The apps glyph, without a plate.
                Item::Launcher => Node::tile(
                    Rc::new(AppsGlyph {
                        size: icon,
                        drawn: Default::default(),
                    }),
                    "Apps",
                    icon,
                    false,
                )
                .bare(),
                Item::App(i) => Node::tile(self.icon_for(apps, *i), apps.name(*i), icon, false),
                Item::Window(id) => {
                    let w = windows.values().find(|w| &w.identifier == id);
                    let app_id = w.map_or("", |w| w.app_id.as_str());
                    let name = w.map(|w| w.title.clone()).unwrap_or_default();
                    let name = if name.is_empty() {
                        ClientText::from("Window")
                    } else {
                        name
                    };
                    Node::tile(self.window_icon(apps, app_id), name, icon, false)
                }
            };
            let node = node.mark_side(side).halo(LIT_OUT, lit_radius(icon));
            let id = self.ui.add(self.tiles, node);
            self.items.push((id, item.clone()));
        }
        // The first line is longer than the others, and 13 from what follows it.
        let mut first = true;
        self.build_workspaces(&mut first);
        self.build_tray(&mut first);
        self.build_sharing(&mut first);
        self.line(&mut first, LINE_GAP, LINE_BUTTON);
        let button = self.ui.add(
            self.row,
            Node::stack()
                .width(Size::Fixed(status::BUTTON))
                .height(Size::Fixed(status::BUTTON))
                .align(Align::Center)
                .radius(status::RADIUS)
                .pressable(self.status.name()),
        );
        let glyph = self.ui.add(
            button,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Wifi))
                .icon_size(status::BUTTON),
        );
        self.status_button = Some(button);
        self.status_icon = Some(glyph);
        self.line(&mut first, LINE_BUTTON, LINE_CLOCK);
        // The time over the date: 21, 1 between, 17; upright the hour over the minute.
        let (width, top) = if vertical {
            (CLOCK.1, (CLOCK.1 - 42) / 2)
        } else {
            (CLOCK.0, (CLOCK.1 - 39) / 2)
        };
        let clock = self.ui.add(
            self.row,
            Node::column()
                .width(Size::Fixed(width))
                .height(Size::Fixed(CLOCK.1))
                .align(Align::Center)
                .padding(Insets {
                    top,
                    ..Insets::default()
                })
                .spacing(if vertical { 0 } else { 1 })
                .radius(CLOCK_RADIUS)
                .pressable("Clock"),
        );
        self.clock = Some(clock);
        self.time = Some(
            self.ui.add(
                clock,
                Node::label("")
                    .text_style(TextStyle::CLOCK)
                    .height(Size::Fixed(21)),
            ),
        );
        let second = if vertical {
            Node::label("")
                .text_style(TextStyle::CLOCK)
                .height(Size::Fixed(21))
        } else {
            Node::label("")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
                .height(Size::Fixed(17))
        };
        self.date = Some(self.ui.add(clock, second));
    }

    /// A row along the dock (a column on a side dock) with `spacing` between its parts.
    fn group(&mut self, parent: NodeId, spacing: i32) -> NodeId {
        let node = if self.side.vertical() {
            Node::column()
        } else {
            Node::row()
        };
        self.ui
            .add(parent, node.spacing(spacing).align(Align::Center))
    }

    /// The thin line between two groups, `before` and `after` it clear. The first one,
    /// after the apps, is longer.
    fn line(&mut self, first: &mut bool, before: i32, after: i32) {
        let (long, before) = if std::mem::take(first) {
            (LINE_LONG, LINE_GAP)
        } else {
            (LINE, before)
        };
        let vertical = self.side.vertical();
        let (around, w, h) = if vertical {
            let around = Insets {
                top: before,
                bottom: after,
                ..Insets::default()
            };
            (around, long, 1)
        } else {
            let around = Insets {
                left: before,
                right: after,
                ..Insets::default()
            };
            (around, 1, long)
        };
        let wrap = self.ui.add(self.row, Node::stack().padding(around));
        self.ui.add(
            wrap,
            Node::row()
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .fill(Paint::Hairline)
                .radius(0.0),
        );
    }

    /// Whether the screen sharing indicator shows (sash-wm says capture sessions are
    /// live). Takes effect at `update`.
    pub fn set_sharing(&mut self, on: bool) {
        self.sharing = on;
    }

    /// The indicator's button, while it shows (tests).
    pub fn sharing_button(&self) -> Option<NodeId> {
        self.sharing_button
    }

    /// The screen sharing indicator (owner, 2026-12-17): while sash-wm serves capture
    /// sessions, a red button before the status button. It cannot be hidden by apps (it
    /// follows sash-wm's count); a click lists what is shared, with Stop.
    fn build_sharing(&mut self, first: &mut bool) {
        self.sharing_button = None;
        if !self.sharing {
            return;
        }
        self.line(first, LINE_GAP, LINE_GAP);
        let button = self.ui.add(
            self.row,
            Node::stack()
                .width(Size::Fixed(SHARING))
                .height(Size::Fixed(SHARING))
                .align(Align::Center)
                .radius(SHARING_RADIUS)
                .fill(Paint::DangerAt(16))
                .pressable("Screen sharing: show what is shared"),
        );
        self.ui.add(
            button,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Desktop))
                .icon_size(SHARING_GLYPH)
                .level(TextLevel::Danger),
        );
        self.sharing_button = Some(button);
    }

    /// What the status button shows (the shell reads it).
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
        self.sync_status();
    }

    pub fn status(&self) -> Status {
        self.status
    }

    /// Quick settings opened or closed: the status button's fill says so.
    pub fn set_quick_open(&mut self, open: bool) {
        self.quick_open = open;
        self.sync_lit();
    }

    /// The look changed: the status button's picture has the theme's colours in it, the
    /// rest is drawn in the new ones by itself.
    pub fn set_theme(&mut self, theme: Theme) {
        self.ui.set_theme(theme);
        self.sync_status();
    }

    /// The status button's picture (drawn again only when the state or the theme's
    /// colours changed) and its name.
    fn sync_status(&mut self) {
        let (Some(button), Some(icon)) = (self.status_button, self.status_icon) else {
            return;
        };
        let theme = *self.ui.theme();
        let text = theme.text_token(TextLevel::Primary);
        let danger = theme.text_token(TextLevel::Danger);
        let drawn = (self.status, text, danger);
        if self.status_drawn != Some(drawn) {
            self.ui
                .set_icon(icon, StatusIcon::new(&self.status, text, danger));
            self.ui.set_name(button, self.status.name());
            self.status_drawn = Some(drawn);
        }
    }

    /// What the tray shows: the icons in it, whether the arrow shows (some are in the
    /// popup), and the gap a dragged icon opens. Takes effect at `update`.
    pub fn set_tray(&mut self, tiles: Vec<TrayTile>, more: bool, gap: Option<usize>) {
        self.tray = (tiles, more);
        self.tray_gap = gap;
        self.tray_icons_new = true;
    }

    /// The popup opened or closed: the arrow points back at the dock while it is open.
    pub fn set_tray_open(&mut self, open: bool) {
        self.tray_open = open;
        self.sync_tray_arrow();
    }

    fn sync_tray_arrow(&mut self) {
        let Some(arrow) = self.chevron else {
            return;
        };
        let symbol = match (self.side, self.tray_open) {
            (Side::Bottom, false) => Symbol::ChevronUp,
            (Side::Bottom, true) => Symbol::ChevronDown,
            (Side::Left, false) | (Side::Right, true) => Symbol::ChevronRight,
            (Side::Right, false) | (Side::Left, true) => Symbol::ChevronLeft,
        };
        let lit = self.tray_open || self.lit == Some(Spot::Arrow);
        self.ui.set_checked(arrow, self.tray_open);
        self.ui.set_decor(
            arrow,
            Decor {
                fill: lit.then_some(Paint::Overlay(Overlay::Strong)),
                radius: Some(TRAY_ARROW_RADIUS),
                ring: None,
            },
        );
        let glyph = self
            .ui
            .tree()
            .get(arrow)
            .and_then(|n| n.children().first().copied());
        if let Some(glyph) = glyph {
            self.ui
                .set_icon(glyph, SymbolIcon::new(self.loader.clone(), symbol));
            self.ui.set_level(
                glyph,
                if self.tray_open {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                },
            );
        }
    }

    /// The tray icon under the pointer.
    pub fn tray_at(&self, x: f64, y: f64) -> Option<u64> {
        let (icons, _) = self.tray_rects();
        icons
            .into_iter()
            .find(|(_, r)| within(*r, x, y))
            .map(|(k, _)| k)
    }

    /// Where in the tray a dragged icon is, across the dock's whole thickness (None:
    /// beside the tray).
    pub fn tray_spot(&self, x: f64, y: f64) -> Option<TraySpot> {
        let group = self.ui.tree().get(self.tray_group?)?.rect();
        let vertical = self.side.vertical();
        let (at, from, to) = if vertical {
            (y, group.y - TRAY_GAP, group.bottom() + TRAY_GAP)
        } else {
            (x, group.x - TRAY_GAP, group.right() + TRAY_GAP)
        };
        if at < f64::from(from) || at >= f64::from(to) {
            return None;
        }
        let (icons, arrow) = self.tray_rects();
        let start = |r: &Rect| f64::from(if vertical { r.y } else { r.x });
        if arrow.is_some_and(|a| at < start(&a) + f64::from(TRAY_ARROW)) {
            return Some(TraySpot::Arrow);
        }
        let half = f64::from(TRAY_ICON) / 2.0;
        let before = icons.iter().filter(|(_, r)| start(r) + half < at).count();
        Some(TraySpot::Slot(before))
    }

    /// The tray's icons and their rectangles, and the arrow's.
    pub fn tray_rects(&self) -> (Vec<(u64, Rect)>, Option<Rect>) {
        let rect = |n: NodeId| self.ui.tree().get(n).map(|n| n.rect());
        (
            self.tray_nodes
                .iter()
                .filter_map(|(n, k)| rect(*n).map(|r| (*k, r)))
                .collect(),
            self.chevron.and_then(rect),
        )
    }

    /// Where the tray's icons are drawn now, for [`Dock::glide_tray`] after a change.
    pub fn tray_drawn(&self) -> crate::tray::popup::Drawn {
        crate::tray::popup::drawn(&self.ui, self.tray_nodes.iter().copied())
    }

    /// The tray icons that changed place glide there, one just dropped from the pointer.
    pub fn glide_tray(
        &mut self,
        before: &crate::tray::popup::Drawn,
        landed: Option<(u64, (f64, f64))>,
        now: Duration,
    ) {
        let icons = self.tray_nodes.iter().copied();
        crate::tray::popup::glide(&mut self.ui, icons, before, landed, now);
    }

    /// The tray, when there is something to show: the arrow, then the icons.
    fn build_tray(&mut self, first: &mut bool) {
        self.tray_nodes.clear();
        self.chevron = None;
        self.tray_group = None;
        let (tiles, more) = self.tray.clone();
        let gap = self.tray_gap;
        if !self.tray_shown || (tiles.is_empty() && !more && gap.is_none()) {
            return;
        }
        let long = *first;
        self.line(
            first,
            LINE_GAP,
            if more && !long { LINE_BUTTON } else { LINE_GAP },
        );
        let group = self.group(self.row, TRAY_ARROW_GAP);
        self.tray_group = Some(group);
        if more {
            let arrow = self.ui.add(
                group,
                Node::stack()
                    .width(Size::Fixed(TRAY_ARROW))
                    .height(Size::Fixed(TRAY_ARROW))
                    .align(Align::Center)
                    .radius(TRAY_ARROW_RADIUS)
                    .pressable("Hidden icons"),
            );
            // Its direction and look: `sync_tray_arrow`.
            self.ui.add(
                arrow,
                Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::ChevronUp))
                    .icon_size(TRAY_CHEVRON),
            );
            self.chevron = Some(arrow);
        }
        if tiles.is_empty() && gap.is_none() {
            return;
        }
        let icons = self.group(group, TRAY_GAP);
        let count = tiles.len();
        for (i, tile) in tiles.into_iter().map(Some).chain([None]).enumerate() {
            if gap.is_some_and(|g| g.min(count) == i) {
                self.ui.add(
                    icons,
                    Node::stack()
                        .width(Size::Fixed(TRAY_ICON))
                        .height(Size::Fixed(TRAY_ICON))
                        .radius(TRAY_ARROW_RADIUS)
                        .fill(Paint::Overlay(Overlay::Strong)),
                );
            }
            let Some(tile) = tile else {
                continue;
            };
            let node = self.ui.add(
                icons,
                Node::tile(tile.icon.clone(), tile.name.clone(), TRAY_ICON, false)
                    .bare()
                    .halo(TRAY_LIT.0, TRAY_LIT.1),
            );
            self.tray_nodes.push((node, tile.key));
        }
    }

    /// The workspaces' numbers, once more than one is in use (the empty one at the end
    /// counts only while it is the one shown): the segmented control, its fill sliding to
    /// the one shown, upright on a side dock.
    /// Nothing until sash-wm told the workspaces.
    fn build_workspaces(&mut self, first: &mut bool) {
        self.workspace_nodes.clear();
        let Some((count, active)) = self.workspaces.filter(|_| self.workspaces_shown) else {
            return;
        };
        let used = if active + 1 == count {
            count
        } else {
            count - 1
        };
        if used < 2 {
            return;
        }
        self.line(first, LINE_GAP, LINE_GAP);
        let names: Vec<Text> = (0..used)
            .map(|index| match index == active {
                true => format!("Workspace {} (shown)", index + 1).into(),
                false => format!("Workspace {}", index + 1).into(),
            })
            .collect();
        let upright = self.side.vertical();
        let squares = controls::add_segmented_numbers(
            &mut self.ui,
            self.row,
            "Workspaces",
            &names,
            Some(active),
            upright,
        );
        self.workspace_nodes = squares.into_iter().zip(0..).collect();
    }

    /// The item a tile stands for.
    pub fn item(&self, node: NodeId) -> Option<&Item> {
        self.items.iter().find(|(n, _)| *n == node).map(|(_, i)| i)
    }

    /// What the dock was asked to do since the last call.
    pub fn take_events(&mut self) -> Vec<DockEvent> {
        self.ui
            .take_events()
            .into_iter()
            .filter_map(|e| match e {
                UiEvent::Activated(node) if Some(node) == self.status_button => self
                    .ui
                    .tree()
                    .get(node)
                    .map(|n| DockEvent::QuickSettings(n.rect())),
                UiEvent::Activated(node) if Some(node) == self.sharing_button => self
                    .ui
                    .tree()
                    .get(node)
                    .map(|n| DockEvent::Sharing(n.rect())),
                UiEvent::Activated(node) if Some(node) == self.clock => self
                    .ui
                    .tree()
                    .get(node)
                    .map(|n| DockEvent::Calendar(n.rect())),
                UiEvent::Activated(node) if Some(node) == self.chevron => Some(DockEvent::TrayMore),
                UiEvent::Activated(node)
                    if self.workspace_nodes.iter().any(|(n, _)| *n == node) =>
                {
                    self.workspace_nodes
                        .iter()
                        .find(|(n, _)| *n == node)
                        .map(|(_, w)| DockEvent::Workspace(*w))
                }
                UiEvent::Activated(node) if self.tray_nodes.iter().any(|(n, _)| *n == node) => self
                    .tray_nodes
                    .iter()
                    .find(|(n, _)| *n == node)
                    .map(|(_, key)| DockEvent::Tray(*key)),
                UiEvent::Activated(node) => self.item(node).cloned().map(DockEvent::Activated),
                UiEvent::Menu(node) => self
                    .spot_of(node)
                    .map(|(spot, rect)| DockEvent::Menu(spot, rect)),
                _ => None,
            })
            .collect()
    }

    /// The rectangle of `item`'s tile (the dock surface's coordinates).
    pub fn tile_rect(&self, item: &Item) -> Option<Rect> {
        let node = self
            .items
            .iter()
            .find(|(_, i)| i == item)
            .map(|(n, _)| *n)?;
        self.ui.tree().get(node).map(|n| n.rect())
    }

    /// The tile under (x, y), the dock surface's coordinates.
    pub fn item_at(&self, x: f64, y: f64) -> Option<&Item> {
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        self.items
            .iter()
            .find(|(n, _)| {
                self.ui
                    .tree()
                    .get(*n)
                    .is_some_and(|n| n.rect().contains(x, y))
            })
            .map(|(_, i)| i)
    }

    /// Every tile shown, in order.
    pub fn items(&self) -> Vec<Item> {
        self.items.iter().map(|(_, i)| i.clone()).collect()
    }

    /// The app tiles shown, in order: the ones that can be moved.
    pub fn app_tiles(&self) -> Vec<Item> {
        self.items
            .iter()
            .filter(|(_, i)| matches!(i, Item::App(_)))
            .map(|(_, i)| i.clone())
            .collect()
    }

    /// Where `item` is among the app tiles, and how many there are.
    pub fn place(&self, item: &Item) -> Option<(usize, usize)> {
        let tiles = self.app_tiles();
        let at = tiles.iter().position(|i| i == item)?;
        Some((at, tiles.len()))
    }

    /// Moves app tile `item` to place `to` among the app tiles shown (clamped); returns
    /// whether it moved. The dock is rebuilt by the next `update`.
    pub fn move_tile(&mut self, item: &Item, to: usize) -> bool {
        let tiles = self.app_tiles();
        let Some(from) = tiles.iter().position(|i| i == item) else {
            return false;
        };
        let to = to.min(tiles.len() - 1);
        if from == to {
            return false;
        }
        // Placed before (moving back) or after (moving on) the tile now at `to`, in the
        // full order (which also holds apps with every window minimized).
        let target = tiles[to].clone();
        if self.moved_from.is_none() {
            let drawn: HashMap<Item, Rect> = self
                .items
                .iter()
                .filter(|(_, i)| matches!(i, Item::App(_)))
                .filter_map(|(n, i)| Some((i.clone(), self.ui.drawn_rect(*n)?)))
                .collect();
            self.moved_from = Some(drawn);
        }
        self.order.retain(|i| i != item);
        let at = self
            .order
            .iter()
            .position(|i| *i == target)
            .unwrap_or(self.order.len());
        let at = if to > from { at + 1 } else { at };
        self.order.insert(at.min(self.order.len()), item.clone());
        true
    }

    fn node_of(&self, item: &Item) -> Option<NodeId> {
        self.items.iter().find(|(_, i)| i == item).map(|(n, _)| *n)
    }

    /// After a move and the `update` that showed it: the tiles that changed place
    /// glide there from where they were drawn (`animate`), else they are there at once.
    pub fn settle(&mut self, now: Duration, animate: bool) {
        let Some(before) = self.moved_from.take() else {
            return;
        };
        if !animate {
            return;
        }
        let held = self.held.as_ref().map(|(i, _)| i.clone());
        for (item, from) in before {
            if Some(&item) == held.as_ref() {
                continue;
            }
            let Some(node) = self.node_of(&item) else {
                continue;
            };
            let place = self.ui.tree().get(node).map(|n| n.rect());
            if place.is_some_and(|p| (p.x, p.y) != (from.x, from.y)) {
                self.ui.slide_from(node, from, now, TRAVEL);
            }
        }
    }

    /// Holds app tile `item` with its start edge at `along` (logical, along the dock),
    /// kept between the first and the last app tile's places.
    pub fn hold(&mut self, item: &Item, along: i32) {
        self.held = Some((item.clone(), along));
        self.show_held();
    }

    /// Puts the held tile down: it glides from where it is drawn into its place
    /// (`animate`), else it is there at once.
    pub fn put_down(&mut self, now: Duration, animate: bool) {
        let Some((item, _)) = self.held.take() else {
            return;
        };
        let drawn = self.node_of(&item).and_then(|n| self.ui.drawn_rect(n));
        self.ui.lift(None);
        if animate && let (Some(node), Some(from)) = (self.node_of(&item), drawn) {
            self.ui.slide_from(node, from, now, TRAVEL);
        }
    }

    /// Draws the held tile where it is held (again after a rebuild: new nodes).
    fn show_held(&mut self) {
        let Some((item, along)) = self.held.clone() else {
            return;
        };
        let Some(node) = self.node_of(&item) else {
            self.held = None;
            self.ui.lift(None);
            return;
        };
        let vertical = self.side.vertical();
        let start = |r: Rect| if vertical { r.y } else { r.x };
        let places: Vec<i32> = self
            .app_tiles()
            .iter()
            .filter_map(|i| self.tile_rect(i))
            .map(start)
            .collect();
        let (Some(&first), Some(&last), Some(place)) = (
            places.iter().min(),
            places.iter().max(),
            self.tile_rect(&item),
        ) else {
            return;
        };
        let d = (along.clamp(first, last) - start(place)) as f32;
        let offset = if vertical { (0.0, d) } else { (d, 0.0) };
        self.ui.lift(Some((node, offset)));
    }

    /// The pinned apps in dock order (what pins.rs saves).
    pub fn pinned_order(&self, apps: &Apps) -> Vec<usize> {
        let mut pinned: Vec<usize> = self
            .order
            .iter()
            .filter_map(|item| match item {
                Item::App(i) if apps.pinned.contains(i) => Some(*i),
                _ => None,
            })
            .collect();
        // Pinned since the last update: at the end, as `wanted` will put them.
        let new: Vec<usize> = apps
            .pinned
            .iter()
            .copied()
            .filter(|i| !pinned.contains(i))
            .collect();
        pinned.extend(new);
        pinned
    }

    /// Where a dragged app tile goes with the pointer at (x, y): the place among the
    /// app tiles whose span along the dock holds the pointer (before the first one:
    /// the first place; past the last one: the last).
    pub fn slot_at(&self, x: f64, y: f64) -> Option<usize> {
        let along = if self.side.vertical() { y } else { x };
        let spans: Vec<(i32, i32)> = self
            .app_tiles()
            .iter()
            .filter_map(|item| self.tile_rect(item))
            .map(|r| {
                if self.side.vertical() {
                    (r.y, r.bottom())
                } else {
                    (r.x, r.right())
                }
            })
            .collect();
        if spans.is_empty() {
            return None;
        }
        let at = along.floor() as i32;
        // The gap between two tiles belongs to the nearer one.
        let slot = spans
            .iter()
            .position(|&(_, end)| at < end + GAP / 2)
            .unwrap_or(spans.len() - 1);
        Some(slot)
    }

    /// The size the dock asks for: its content along its edge, its thickness (81 at
    /// the default size) across.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        let thick = self.height();
        if self.side.vertical() {
            (thick as u32, h.max(thick) as u32)
        } else {
            (w.max(thick) as u32, thick as u32)
        }
    }

    /// The width the dock asks for (a bottom dock).
    pub fn width(&mut self) -> u32 {
        self.size().0
    }
}

#[cfg(test)]
mod tests {
    use sash_ui::View;

    use super::*;
    use crate::desktop;
    use crate::sliding;

    fn apps() -> Apps {
        let entry = |id: &str, name: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
            desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        Apps::from_entries(vec![
            entry("foot.desktop", "Terminal"),
            entry("firefox.desktop", "Browser"),
            entry("org.example.Other.desktop", "Other"),
            entry("org.example.Fourth.desktop", "Fourth"),
        ])
    }

    fn win(identifier: &str, app_id: &str, state: u32) -> Win {
        Win {
            identifier: identifier.into(),
            title: ClientText::from(identifier),
            app_id: app_id.into(),
            state,
            focused_at: 0,
            workspace: 0,
        }
    }

    fn dock() -> Dock {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        Dock::new(Theme::dark(), loader, Side::Bottom)
    }

    fn marks(dock: &Dock, item: &Item) -> Marks {
        let node = dock.node_of(item).expect("a tile");
        match &dock.ui.tree().get(node).unwrap().kind {
            sash_ui::tree::Kind::Button(b) => b.marks,
            _ => Marks::default(),
        }
    }

    fn shown(dock: &mut Dock, apps: &Apps, windows: &HashMap<u64, Win>) -> Vec<Item> {
        dock.update(apps, windows, false, None);
        let size = dock.size();
        View::configure(&mut dock.ui, size);
        dock.app_tiles()
    }

    /// `dock.icon_size` (owner, 2026-12-16): the tiles, the dock's thickness and its zone
    /// follow the icon size; a remade dock keeps the app tiles' order.
    #[test]
    fn the_icon_size_sizes_the_tiles_the_thickness_and_the_zone() {
        assert_eq!((height(ICON), zone(ICON)), (HEIGHT, ZONE));
        assert_eq!((HEIGHT, ZONE), (81, 94), "the default: 13 + 81 = 94");
        assert_eq!(icon_size(""), ICON);
        assert_eq!(icon_size("56"), ICON);
        assert_eq!(icon_size("89"), 89);
        let apps = apps();
        let mut windows = HashMap::new();
        windows.insert(1, win("o", "org.example.Other", 0));
        windows.insert(2, win("f", "org.example.Fourth", 0));
        let mut small = dock();
        let order = shown(&mut small, &apps, &windows);
        assert!(small.move_tile(&order[1], 0));
        let order = shown(&mut small, &apps, &windows);
        let width = small.size().0;
        for icon in ICON_SIZES {
            let mut d = small.remade(Side::Bottom, icon);
            assert_eq!(
                shown(&mut d, &apps, &windows),
                order,
                "{icon}: the order kept"
            );
            assert_eq!(d.size().1, (icon + 2 * PADDING) as u32, "{icon}: thickness");
            assert_eq!(d.zone(), icon + 2 * PADDING + MARGIN);
            for item in d.items() {
                let r = d.tile_rect(&item).expect("a tile");
                assert_eq!((r.w, r.h), (icon, icon), "{icon}: a square tile");
                assert_eq!(r.y, PADDING, "{icon}: 13 from the dock's edge");
            }
            // Larger icons, a longer dock.
            assert_eq!(d.size().0 > width, icon > ICON, "{icon}");
            let mut side = small.remade(Side::Left, icon);
            let _ = shown(&mut side, &apps, &windows);
            assert_eq!(side.size().0, (icon + 2 * PADDING) as u32, "{icon}: across");
        }
    }

    /// Too many apps (design 76): the icons get a size smaller, one step at a time, only
    /// as far as needed, and grow back; only then are the last tiles left out.
    #[test]
    fn too_many_apps_make_the_icons_smaller_before_any_is_left_out() {
        let entries = (0..30)
            .map(|i| {
                let text =
                    format!("[Desktop Entry]\nType=Application\nName=App {i}\nExec=/bin/true\n");
                desktop::parse(text.as_bytes(), &format!("app{i}.desktop"), "", None)
                    .expect("entry")
            })
            .collect();
        let mut apps = Apps::from_entries(entries);
        let windows = HashMap::new();
        for side in [Side::Bottom, Side::Left] {
            let mut dock = dock().remade(side, 72);
            let mut sizes = Vec::new();
            for n in 1..=30 {
                apps.pinned = (0..n).collect();
                dock.set_room(Some(1254));
                let tiles = shown(&mut dock, &apps, &windows).len();
                let (w, h) = dock.size();
                let long = if side.vertical() { h } else { w };
                assert!(long <= 1254, "{side:?}, {n} apps: {long} long");
                assert!(
                    tiles == n || dock.icon_shown() == 34,
                    "left out only at the smallest"
                );
                assert_eq!(dock.height(), dock.icon_shown() + 26);
                if sizes.last() != Some(&dock.icon_shown()) {
                    sizes.push(dock.icon_shown());
                }
            }
            assert_eq!(sizes, [72, 55, 44, 34], "{side:?}: one step at a time");
            assert!(dock.app_tiles().len() < 30);
            apps.pinned.truncate(5);
            shown(&mut dock, &apps, &windows);
            assert_eq!((dock.icon_shown(), dock.icon_wanted()), (72, 72), "back");
        }
    }

    /// The marks (design 76): one per window, the one in front first, then those on
    /// screen, then those minimized or on another workspace; three at most.
    #[test]
    fn a_mark_per_window_the_one_in_front_first() {
        let mut apps = apps();
        apps.pinned = vec![0, 1];
        let mut dock = dock();
        dock.set_workspaces(3, 0);
        let mut windows = HashMap::new();
        shown(&mut dock, &apps, &windows);
        assert_eq!(marks(&dock, &Item::App(0)), [None; 3], "not open");
        windows.insert(1, win("a", "foot", MINIMIZED));
        windows.insert(2, win("b", "foot", 0));
        windows.insert(3, win("c", "foot", FOCUSED));
        let mut far = win("d", "firefox", 0);
        far.workspace = 1;
        windows.insert(4, far);
        shown(&mut dock, &apps, &windows);
        assert_eq!(
            marks(&dock, &Item::App(0)),
            [Some(Mark::Front), Some(Mark::Window), Some(Mark::Hidden)]
        );
        assert_eq!(
            marks(&dock, &Item::App(1)),
            [Some(Mark::Hidden), None, None]
        );
        windows.insert(5, win("e", "foot", 0));
        shown(&mut dock, &apps, &windows);
        assert_eq!(
            marks(&dock, &Item::App(0)),
            [Some(Mark::Front), Some(Mark::Window), Some(Mark::Window)]
        );
        // A window of no known app has its own tile, minimized or not.
        windows.insert(6, win("x", "unknown", MINIMIZED));
        shown(&mut dock, &apps, &windows);
        let own = Item::Window("x".into());
        assert_eq!(marks(&dock, &own), [Some(Mark::Hidden), None, None]);
    }

    /// The numbers show once more than one workspace is in use (the empty one at the end
    /// only while it is shown), and never with `dock.workspaces` off.
    #[test]
    fn the_workspaces_show_from_two_in_use() {
        let apps = apps();
        let windows = HashMap::new();
        let mut dock = dock();
        for (count, active, want) in [(1, 0, 0), (2, 0, 0), (2, 1, 2), (3, 0, 2), (3, 2, 3)] {
            dock.set_workspaces(count, active);
            shown(&mut dock, &apps, &windows);
            let chips = dock.workspace_chips();
            assert_eq!(chips.len(), want, "{count} workspaces, {active} shown");
            if want > 0 {
                assert_eq!(chips.iter().position(|(_, on)| *on), Some(active));
            }
        }
        dock.set_workspaces_shown(false);
        shown(&mut dock, &apps, &windows);
        assert_eq!(dock.workspace_chips(), []);
    }

    /// The design's own numbers along the bar, with everything shown.
    #[test]
    fn the_bar_is_the_design() {
        let mut apps = apps();
        apps.pinned = vec![0, 1, 2, 3];
        let windows = HashMap::new();
        let mut d = dock();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let tile = |key| TrayTile {
            key,
            icon: SymbolIcon::new(loader.clone(), Symbol::App),
            name: "Item".into(),
        };
        d.set_tray(vec![tile(1), tile(2)], true, None);
        d.set_workspaces(3, 0);
        d.set_sharing(true);
        for side in [Side::Bottom, Side::Left] {
            let mut d = d.remade(side, ICON);
            d.set_sharing(true);
            shown(&mut d, &apps, &windows);
            let at = |spot: Spot| {
                let r = d.spot_rect(&spot).unwrap_or_else(|| panic!("{spot:?}"));
                if side.vertical() {
                    (r.y, r.h, r.x, r.w)
                } else {
                    (r.x, r.w, r.y, r.h)
                }
            };
            assert_eq!(at(Spot::Item(Item::Launcher)), (13, 55, 13, 55));
            assert_eq!(at(Spot::Item(Item::App(3))), (265, 55, 13, 55), "63 apart");
            // The line at 333; what follows 13 after it.
            // The box from 347, its two squares 3 in and 2 apart.
            assert_eq!(at(Spot::Workspace(0)), (350, 28, 26, 28));
            assert_eq!(at(Spot::Workspace(1)).0, 380);
            // The line at 424.
            assert_eq!(at(Spot::Arrow), (433, 21, 30, 21));
            assert_eq!(at(Spot::Tray(1)), (462, 21, 30, 21));
            assert_eq!(at(Spot::Tray(2)).0, 496);
            // The line at 530.
            assert_eq!((at(Spot::Sharing).0, at(Spot::Sharing).1), (544, 34));
            // The line at 591, then the one at 663.
            assert_eq!(at(Spot::Status), (600, 55, 13, 55));
            let long = if side.vertical() { 55 } else { 84 };
            assert_eq!(at(Spot::Clock), (669, long, 13, 55));
            let size = d.size();
            let whole = if side.vertical() { size.1 } else { size.0 };
            assert_eq!(whole as i32, 669 + long + 8);
        }
    }

    /// Another workspace: the fill slides to its number, though the dock is built again,
    /// also when it is a new one and the whole dock is longer for it. Its menu open lights
    /// a number that is not shown without moving the fill.
    #[test]
    fn the_shown_workspace_slides() {
        let apps = apps();
        let windows = HashMap::new();
        for side in [Side::Bottom, Side::Left] {
            let mut d = dock().remade(side, ICON);
            d.set_workspaces(3, 0);
            shown(&mut d, &apps, &windows);
            let (place, mut from) = sliding::segment(&mut d.ui, "Workspace 1 (shown)", 1000);
            assert_eq!(place, from);
            for (count, active) in [(3, 1), (4, 2)] {
                let start = 1000 * count as u64;
                d.set_workspaces(count, active);
                shown(&mut d, &apps, &windows);
                let name = format!("Workspace {} (shown)", active + 1);
                let (to, first) = sliding::segment(&mut d.ui, &name, start);
                assert_eq!(first, from, "{side:?}: sets out from the old one");
                let (_, part) = sliding::segment(&mut d.ui, &name, start + 40);
                assert!(from < part && part < to, "{side:?}: {from} {part} {to}");
                assert_eq!(sliding::segment(&mut d.ui, &name, start + 144).1, to);
                from = to;
            }
            d.set_lit(Some(Spot::Workspace(0)));
            assert_eq!(sliding::segment(&mut d.ui, "Workspace 1", 9000).1, from);
            assert_eq!(d.ui.is_on(d.workspace_nodes[0].0), Some(false));
            assert!(!d.ui.animating());
        }
    }

    /// `dock.tray` off (owner, 2026-12-16): no icons and no arrow; the items are
    /// kept, so on again they show at once.
    #[test]
    fn the_tray_can_be_hidden_and_keeps_its_items() {
        let apps = apps();
        let windows = HashMap::new();
        let mut d = dock();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let tile = |key| TrayTile {
            key,
            icon: SymbolIcon::new(loader.clone(), Symbol::App),
            name: "Item".into(),
        };
        d.set_tray(vec![tile(1), tile(2)], true, None);
        let _ = shown(&mut d, &apps, &windows);
        let with = d.size().0;
        assert_eq!(d.tray_rects().0.len(), 2);
        assert!(d.tray_rects().1.is_some(), "the chevron");
        d.set_tray_shown(false);
        let _ = shown(&mut d, &apps, &windows);
        assert_eq!(d.tray_rects(), (Vec::new(), None), "nothing of the tray");
        assert!(d.size().0 < with, "the dock is shorter");
        d.set_tray_shown(true);
        let _ = shown(&mut d, &apps, &windows);
        assert_eq!(d.tray_rects().0.len(), 2, "back at once");
        assert_eq!(d.size().0, with);
    }

    /// The app list read again with a new app sorted in front (CLAUDE.md, "Software"):
    /// the tiles keep their order under their new indexes; a removed app drops out.
    #[test]
    fn a_rescanned_list_keeps_the_tile_order() {
        let mut apps = apps();
        let (foot, browser, fourth) = (0, 1, 3);
        apps.pinned = vec![foot, browser];
        let mut dock = dock();
        let mut windows = HashMap::new();
        windows.insert(1, win("o", "org.example.Other", 0));
        windows.insert(2, win("f", "org.example.Fourth", 0));
        let app = Item::App;
        let _ = shown(&mut dock, &apps, &windows);
        assert!(dock.move_tile(&app(fourth), 0));
        // Read again: a new app, the others under new indexes, the browser gone.
        let entry = |id: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true\n");
            desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        let mut new = Apps::from_entries(vec![
            entry("foot.desktop"),
            entry("org.example.New.desktop"),
            entry("org.example.Fourth.desktop"),
            entry("org.example.Other.desktop"),
        ]);
        new.set_pinned_ids(&apps.pinned_ids());
        dock.remap(|i| new.by_id(&apps.entries[i].id));
        let (foot, fourth, other) = (0, 2, 3);
        assert_eq!(
            shown(&mut dock, &new, &windows),
            vec![app(fourth), app(foot), app(other)]
        );
    }

    /// A removed app's tile goes from what is drawn too, pinned or not.
    #[test]
    fn a_removed_app_leaves_no_tile() {
        let mut apps = apps();
        apps.pinned = vec![0, 1];
        let mut dock = dock();
        let windows = HashMap::new();
        let _ = shown(&mut dock, &apps, &windows);
        let tiles = |d: &Dock| d.ui.tree().get(d.tiles).unwrap().children().len();
        let (before, wide) = (tiles(&dock), dock.size().0);
        let mut new = Apps::from_entries(vec![apps.entries[1].clone()]);
        new.set_pinned_ids(&apps.pinned_ids());
        dock.remap(|i| new.moved(&apps, i));
        assert!(dock.update(&new, &windows, false, None), "built again");
        assert_eq!(tiles(&dock), before - 1);
        assert_eq!(dock.items(), vec![Item::Launcher, Item::App(0)]);
        assert!(dock.size().0 < wide);
    }

    /// Owner, 2026-12-12: every app tile moves, pinned or running ("like on Windows on
    /// the taskbar"); a running app's place lasts while it has a window, minimized
    /// windows included; the pinned order follows the dock and is what is saved.
    #[test]
    fn every_app_tile_moves_and_keeps_its_place_while_it_is_there() {
        let mut apps = apps();
        let (foot, browser, other, fourth) = (0, 1, 2, 3);
        apps.pinned = vec![foot, browser];
        let mut dock = dock();
        let mut windows = HashMap::new();
        windows.insert(1, win("o", "org.example.Other", 0));
        windows.insert(2, win("f", "org.example.Fourth", 0));
        let app = Item::App;
        assert_eq!(
            shown(&mut dock, &apps, &windows),
            vec![app(foot), app(browser), app(other), app(fourth)],
            "pinned first, then running apps as they came"
        );
        // A running app moves in front of the pinned ones; the pinned order is unchanged.
        assert!(dock.move_tile(&app(fourth), 0));
        assert_eq!(
            shown(&mut dock, &apps, &windows),
            vec![app(fourth), app(foot), app(browser), app(other)]
        );
        assert_eq!(dock.pinned_order(&apps), vec![foot, browser]);
        assert_eq!(dock.place(&app(browser)), Some((2, 4)));
        // A pinned one moves past a running one: the saved order follows.
        assert!(dock.move_tile(&app(foot), 3));
        assert_eq!(
            shown(&mut dock, &apps, &windows),
            vec![app(fourth), app(browser), app(other), app(foot)]
        );
        assert_eq!(dock.pinned_order(&apps), vec![browser, foot]);
        assert!(!dock.move_tile(&app(foot), 9), "clamped: already last");
        // Every window of Fourth minimized: its tile stays, its mark dims.
        windows.get_mut(&2).unwrap().state = MINIMIZED;
        assert_eq!(shown(&mut dock, &apps, &windows)[0], app(fourth));
        assert_eq!(marks(&dock, &app(fourth)), [Some(Mark::Hidden), None, None]);
        windows.get_mut(&2).unwrap().state = 0;
        shown(&mut dock, &apps, &windows);
        assert_eq!(marks(&dock, &app(fourth)), [Some(Mark::Window), None, None]);
        // Pinning a running app keeps its place; the saved order takes it there.
        apps.pinned.push(other);
        assert_eq!(dock.pinned_order(&apps), vec![browser, other, foot]);
        // Its last window closed, an unpinned app's place is forgotten: it comes back
        // at the end.
        windows.remove(&2);
        shown(&mut dock, &apps, &windows);
        windows.insert(3, win("f2", "org.example.Fourth", 0));
        assert_eq!(
            shown(&mut dock, &apps, &windows),
            vec![app(browser), app(other), app(foot), app(fourth)]
        );
    }

    /// The tile under the pointer decides the place; gaps go to the nearer tile; past
    /// the ends, the first or the last place.
    #[test]
    fn a_drag_takes_the_place_of_the_tile_under_the_pointer() {
        let mut apps = apps();
        apps.pinned = vec![0, 1];
        let mut dock = dock();
        let mut windows = HashMap::new();
        windows.insert(1, win("o", "org.example.Other", 0));
        let tiles = shown(&mut dock, &apps, &windows);
        let centre = |dock: &Dock, item: &Item| {
            let r = dock.tile_rect(item).unwrap();
            (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
        };
        for (at, item) in tiles.iter().enumerate() {
            let (x, y) = centre(&dock, item);
            assert_eq!(dock.slot_at(x, y), Some(at));
        }
        assert_eq!(dock.slot_at(-50.0, 40.0), Some(0));
        assert_eq!(dock.slot_at(5000.0, 40.0), Some(2));
    }

    /// Rearranging glides (owner, 2026-12-12): after a move the tiles that changed
    /// place are drawn from where they were and reach their places after 233 ms; the
    /// held tile follows the pointer (kept within the app tiles) and glides into its
    /// place when put down; with Animations off everything is at its place at once.
    #[test]
    fn rearranging_glides_and_the_held_tile_follows_the_pointer() {
        use sash_ui::anim::TRAVEL;
        let at = |ms: u64| Duration::from_millis(ms);
        let mut apps = apps();
        apps.pinned = vec![0, 1, 2];
        let mut dock = dock();
        let windows = HashMap::new();
        shown(&mut dock, &apps, &windows);
        let (a, b, c) = (Item::App(0), Item::App(1), Item::App(2));
        let node = |dock: &Dock, item: &Item| dock.node_of(item).unwrap();
        let drawn = |dock: &Dock, item: &Item| dock.ui.drawn_rect(node(dock, item)).unwrap();
        let x0 = |dock: &Dock, item: &Item| dock.tile_rect(item).unwrap().x;
        let (xa, xb) = (x0(&dock, &a), x0(&dock, &b));

        // Move right from the menu: a and b swap; both glide.
        assert!(dock.move_tile(&a, 1));
        shown(&mut dock, &apps, &windows);
        dock.settle(at(1000), true);
        assert_eq!(dock.app_tiles(), vec![b.clone(), a.clone(), c.clone()]);
        assert_eq!(x0(&dock, &a), xb, "its place is final at once");
        assert_eq!(drawn(&dock, &a).x, xa, "drawn where it was");
        assert_eq!(drawn(&dock, &b).x, xb);
        assert!(dock.ui.animating());
        View::frame(&mut dock.ui, at(1000) + TRAVEL / 2);
        let mid = drawn(&dock, &a).x;
        assert!(xa < mid && mid < xb, "on its way: {xa} < {mid} < {xb}");
        View::frame(&mut dock.ui, at(1000) + TRAVEL);
        assert_eq!(drawn(&dock, &a).x, xb);
        assert_eq!(drawn(&dock, &b).x, xa);
        assert!(!dock.ui.animating());

        // Held: drawn at the pointer, never past the first or last app tile.
        dock.hold(&c, xa + 7);
        assert_eq!(drawn(&dock, &c).x, xa + 7);
        assert_eq!(dock.ui.lifted(), Some(node(&dock, &c)));
        dock.hold(&c, -500);
        assert_eq!(drawn(&dock, &c).x, xa, "kept at the first tile");
        // Moved to the front while held: the others glide, the held one stays put.
        assert!(dock.move_tile(&c, 0));
        shown(&mut dock, &apps, &windows);
        dock.settle(at(2000), true);
        assert_eq!(
            drawn(&dock, &c).x,
            xa,
            "still under the pointer after the rebuild"
        );
        assert_eq!(dock.ui.lifted(), Some(node(&dock, &c)));
        assert!(dock.ui.animating(), "the others make room");
        // Put down 20 px away from its place: it glides in.
        dock.hold(&c, xa + 20);
        dock.put_down(at(2100), true);
        assert_eq!(dock.ui.lifted(), None);
        assert_eq!(drawn(&dock, &c).x, xa + 20);
        View::frame(&mut dock.ui, at(2100) + TRAVEL);
        assert_eq!(drawn(&dock, &c).x, xa);
        assert!(!dock.ui.animating());

        // Animations off: at the new places at once.
        assert!(dock.move_tile(&c, 2));
        shown(&mut dock, &apps, &windows);
        dock.settle(at(3000), false);
        assert!(!dock.ui.animating());
        for item in dock.app_tiles() {
            assert_eq!(drawn(&dock, &item), dock.tile_rect(&item).unwrap());
        }
        dock.hold(&c, xa);
        dock.put_down(at(3100), false);
        assert_eq!(drawn(&dock, &c), dock.tile_rect(&c).unwrap());
        assert!(!dock.ui.animating());
    }
}
