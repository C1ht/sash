// SPDX-License-Identifier: Apache-2.0

//! The dock (docs/design.md, "Dock"; docs/design-reference/): 97 high (55 icons plus
//! 2 x 21), radius 34, gap 8, 13 from the screen edge, reserving 13 + 97 = 110 (at the
//! default icon size; `dock.icon_size` scales the icons, the thickness and the zone,
//! and `dock.tray` off hides the tray capsule). Left to
//! right: the launcher, the pinned apps, other running apps, one separator, the
//! minimized windows, the clock. Indicators: none (not running), a 5 px dot (running),
//! a 21 x 5 accent pill (focused; the launcher while it is open). The right zone holds
//! the tray capsule (only while there are tray items; CLAUDE.md, "The tray"), the
//! status button (status.rs: the network, the volume and the power source, one button
//! that opens quick settings; the bottom dock close-up 10) and the clock.
//!
//! Workspaces (owner, 2026-12-16; step W2; docs/design.md, "Dock", PROPOSAL): once
//! sash-wm has told the workspaces, the right zone shows a capsule after the tray with
//! a numbered chip per workspace in use and a + chip for the empty one at the end (a
//! click shows it); the shown workspace's chip is the accent fill. The dock lists the
//! windows of every workspace: an app whose windows are all on other workspaces shows
//! a hollow dot (a 5 px ring) instead of the running dot, and a click on it shows the
//! workspace of its most recent window.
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
//!
//! Opaque for now (the spec's reduce-transparency look: the chrome colour) until the
//! compositor draws blur (docs/plan.md, "Usable desktop", decision 8).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Align, Indicator, IndicatorSide, Insets, Node, NodeId, Paint, Rect, Size, Text, TextStyle, Ui,
    UiEvent,
    anim::TRAVEL,
    icon::{IconLoader, IconSource, Symbol, SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::Decor,
};

use crate::{
    apps::Apps,
    clock::Local,
    status::{self, Status, StatusIcon},
};

/// Metrics (docs/design.md), at the default icon size; `dock.icon_size` (owner,
/// 2026-12-16) changes the icon, and with it the tile, the dock's thickness and its
/// zone (`height` and `zone`): the padding, gap and margin stay.
pub const ICON: i32 = 55;
pub const PADDING: i32 = 21;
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
pub const RADIUS: f32 = 34.0;
/// The separator's length, and its margin on each side (docs/design.md, "PANELS":
/// 1 x 34, margin 0 9).
const SEPARATOR: i32 = 34;
const SEPARATOR_MARGIN: i32 = 9;
/// The right zone: glyphs 21, the clock 72 wide; between its items a 9 px spacer in
/// the dock's 8 px gap, so 25 between them (the mockup).
const ZONE_GLYPH: i32 = 21;
const ZONE_GAP: i32 = 25;
const CLOCK_WIDTH: i32 = 72;
/// A right-zone glyph's hit area: the glyph centred in a 34 square (34, the button
/// height), drawn without a fill until hovered.
const ZONE_BUTTON: i32 = 34;
/// The tray capsule (docs/design.md, "PANELS"; mockup 09): 34 high, radius 13, the
/// overlay at 8%, padding 8 at the ends, items 8 apart; icons 21; the chevron 13, in a
/// 21 square of radius 6 that reaches 4 into the padding and the gap (mockup 60); the
/// gap a dragged icon opens is as an icon, radius 6.
const TRAY_HEIGHT: i32 = 34;
const TRAY_RADIUS: f32 = 13.0;
const TRAY_PADDING: i32 = 8;
const TRAY_GAP: i32 = 8;
const TRAY_ICON: i32 = 21;
const TRAY_CHEVRON: i32 = 13;
const TRAY_ARROW: i32 = 21;
const TRAY_ARROW_RADIUS: f32 = 6.0;
/// The workspaces' chips (PROPOSAL W2): 21 square (the switcher's number chip), radius
/// 6 (the minimized badge's), the + glyph 15.
const WORKSPACE_CHIP: i32 = 21;
const WORKSPACE_CHIP_RADIUS: f32 = 6.0;
const WORKSPACE_PLUS: i32 = 15;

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

/// What a dock tile stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Launcher,
    /// An app (an index into `Apps::entries`).
    App(usize),
    /// A window shown on its own (minimized, or of no known app): its identifier.
    Window(String),
}

/// What the dock's tiles asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockEvent {
    Activated(Item),
    /// A tile's menu, with the tile's rectangle (the dock surface's coordinates).
    Menu(Item, Rect),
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
    /// A tray item's menu (a right click).
    TrayMenu(u64),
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

    pub fn vertical(self) -> bool {
        self != Side::Bottom
    }
}

pub struct Dock {
    pub ui: Ui,
    pub side: Side,
    /// The icon size (`dock.icon_size`).
    icon: i32,
    /// Whether the tray capsule shows (`dock.tray`); the items are kept either way.
    tray_shown: bool,
    row: NodeId,
    items: Vec<(NodeId, Item)>,
    /// The app tiles' order (`Item::App` only): those shown, and running apps whose
    /// windows are all minimized (they keep their place).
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
    status_drawn: Option<(Status, sash_theme::Color, sash_theme::Color)>,
    /// The tray: what the shell wants shown (the capsule's items, and whether the
    /// chevron shows), and what is built (keys and names; a change rebuilds the dock,
    /// a new icon only swaps the picture).
    tray: (Vec<TrayTile>, bool),
    /// The gap a dragged icon opens, and whether the popup is open.
    tray_gap: Option<usize>,
    tray_open: bool,
    tray_capsule: Option<NodeId>,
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
    /// The clock's place on the dock (the calendar popover opens over it).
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
        let thickness = height(icon);
        // A row along the bottom; a column on the left or right edge.
        let root = if side.vertical() {
            Node::column().width(Size::Fixed(thickness))
        } else {
            Node::row().height(Size::Fixed(thickness))
        }
        .padding(Insets::all(PADDING))
        .spacing(GAP)
        .align(Align::Center)
        .named("Dock");
        let mut ui = Ui::new(root, theme, Surface::Chrome);
        ui.set_panel(RADIUS);
        let row = ui.root();
        Self {
            ui,
            side,
            icon,
            tray_shown: true,
            row,
            items: Vec::new(),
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
            status_drawn: None,
            tray: (Vec::new(), false),
            tray_gap: None,
            tray_open: false,
            tray_capsule: None,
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
        dock.ui.set_glass(self.ui.glass());
        dock
    }

    /// The icon size.
    pub fn icon(&self) -> i32 {
        self.icon
    }

    /// The dock's thickness (97 at the default size).
    pub fn height(&self) -> i32 {
        height(self.icon)
    }

    /// The dock's zone from its edge (110 at the default size).
    pub fn zone(&self) -> i32 {
        zone(self.icon)
    }

    /// Shows or hides the tray capsule (`dock.tray`); takes effect at `update`. The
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
        // order; `shown` leaves out those whose windows are all minimized.
        let mut there: Vec<usize> = apps.pinned.clone();
        let mut shown: Vec<usize> = apps.pinned.clone();
        for key in &keys {
            let w = &windows[key];
            if let Some(i) = apps.for_app_id(&w.app_id) {
                if !there.contains(&i) {
                    there.push(i);
                }
                if w.state & MINIMIZED == 0 && !shown.contains(&i) {
                    shown.push(i);
                }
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
        items.extend(
            self.order
                .iter()
                .filter(|item| matches!(item, Item::App(i) if shown.contains(i)))
                .cloned(),
        );
        // Windows of no known app, then minimized windows, after the separator.
        for key in &keys {
            let w = &windows[key];
            if w.state & MINIMIZED == 0 && apps.for_app_id(&w.app_id).is_none() {
                items.push(Item::Window(w.identifier.clone()));
            }
        }
        for key in &keys {
            let w = &windows[key];
            if w.state & MINIMIZED != 0 {
                items.push(Item::Window(w.identifier.clone()));
            }
        }
        items
    }

    /// Rebuilds the tiles if the set changed, then sets the indicators. Returns
    /// whether the size may have changed.
    /// The app list was read again: app tiles keep their order under their new
    /// indexes (`map`, by desktop file id); apps that are gone drop out.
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
        self.moved_from = None;
        self.held = None;
    }

    pub fn update(
        &mut self,
        apps: &Apps,
        windows: &HashMap<u64, Win>,
        launcher_open: bool,
        clock: Option<Local>,
    ) -> bool {
        let wanted = self.wanted(apps, windows);
        let current: Vec<Item> = self.items.iter().map(|(_, i)| i.clone()).collect();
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
        let rebuilt = wanted != current
            || self.time.is_none()
            || tray_now != self.tray_built
            || self.workspaces != self.workspaces_built
            || self.sharing != self.sharing_built;
        if rebuilt {
            for child in self
                .ui
                .tree()
                .get(self.row)
                .map(|n| n.children().to_vec())
                .unwrap_or_default()
            {
                self.ui.remove(child);
            }
            self.items.clear();
            let mut separated = false;
            let side = match self.side {
                Side::Bottom => IndicatorSide::Below,
                Side::Left => IndicatorSide::Left,
                Side::Right => IndicatorSide::Right,
            };
            let vertical = self.side.vertical();
            let separator = |ui: &mut Ui, row: NodeId| {
                let (line, margin) = if vertical {
                    (
                        Node::separator(SEPARATOR)
                            .width(Size::Fixed(SEPARATOR))
                            .height(Size::Fixed(1)),
                        Insets {
                            top: SEPARATOR_MARGIN,
                            bottom: SEPARATOR_MARGIN,
                            ..Insets::default()
                        },
                    )
                } else {
                    (
                        Node::separator(SEPARATOR),
                        Insets {
                            left: SEPARATOR_MARGIN,
                            right: SEPARATOR_MARGIN,
                            ..Insets::default()
                        },
                    )
                };
                let wrap = ui.add(row, Node::stack().padding(margin).align(Align::Center));
                ui.add(wrap, line);
            };
            for item in wanted {
                if matches!(item, Item::Window(_)) && !separated {
                    // Minimized windows and window tiles follow the separator.
                    separator(&mut self.ui, self.row);
                    separated = true;
                }
                let node = match &item {
                    // The launcher's glyph, without a plate (docs/design.md, "PANELS").
                    Item::Launcher => Node::tile(
                        SymbolIcon::new(self.loader.clone(), Symbol::Apps),
                        "Launcher",
                        self.icon,
                        false,
                    )
                    .bare(),
                    Item::App(i) => {
                        let e = &apps.entries[*i];
                        Node::tile(self.icon_for(apps, *i), e.name.clone(), self.icon, false)
                    }
                    Item::Window(id) => {
                        let w = windows.values().find(|w| &w.identifier == id);
                        let app_id = w.map_or("", |w| w.app_id.as_str());
                        let name = w.map(|w| w.title.clone()).unwrap_or_default();
                        let name = if name.is_empty() {
                            ClientText::from("Window")
                        } else {
                            name
                        };
                        let minimized = w.is_some_and(|w| w.state & MINIMIZED != 0);
                        Node::tile(self.window_icon(apps, app_id), name, self.icon, false)
                            .minimized(minimized)
                    }
                };
                let id = self.ui.add(self.row, node.indicator_side(side));
                self.items.push((id, item));
            }
            if !separated {
                separator(&mut self.ui, self.row);
            }
            // The right zone (docs/design.md, "PANELS"): the tray capsule (only with
            // tray items), the network and volume glyphs (quick settings), then the
            // clock (the calendar). Its items are ZONE_GAP apart, the
            // first one a 9 px spacer past the dock's gap.
            let reach = (ZONE_BUTTON - ZONE_GLYPH) / 2;
            let lead = ZONE_GAP - GAP - reach;
            let between = ZONE_GAP - 2 * reach;
            let zone = if vertical {
                Node::column().padding(Insets {
                    top: lead,
                    ..Insets::default()
                })
            } else {
                Node::row().padding(Insets {
                    left: lead,
                    ..Insets::default()
                })
            };
            let zone = self
                .ui
                .add(self.row, zone.spacing(between).align(Align::Center));
            self.build_tray(zone, reach, vertical);
            self.tray_built = tray_now;
            self.build_workspaces(zone, reach, vertical);
            self.workspaces_built = self.workspaces;
            self.build_sharing(zone, reach, vertical);
            self.sharing_built = self.sharing;
            // The status button, with `reach` on both sides like the other items, so
            // its own edge is ZONE_GAP from its neighbours'.
            let around = if vertical {
                Insets {
                    top: reach,
                    bottom: reach,
                    ..Insets::default()
                }
            } else {
                Insets {
                    left: reach,
                    right: reach,
                    ..Insets::default()
                }
            };
            let wrap = self.ui.add(zone, Node::stack().padding(around));
            let button = self.ui.add(
                wrap,
                Node::stack()
                    .width(Size::Fixed(status::BUTTON))
                    .height(Size::Fixed(status::BUTTON))
                    .align(Align::Center)
                    .radius(status::RADIUS)
                    .pressable(self.status.name()),
            );
            let icon = self.ui.add(
                button,
                Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Wifi))
                    .icon_size(status::BUTTON),
            );
            self.status_button = Some(button);
            self.status_icon = Some(icon);
            self.status_drawn = None;
            // The clock is ZONE_GAP from the status button: the zone's spacing reaches
            // the button's wrap, the clock's leading inset the rest.
            let (width, inset) = if vertical {
                (
                    CLOCK_WIDTH,
                    Insets {
                        top: reach,
                        ..Insets::default()
                    },
                )
            } else {
                (
                    CLOCK_WIDTH + reach,
                    Insets {
                        left: reach,
                        ..Insets::default()
                    },
                )
            };
            let column = self.ui.add(
                zone,
                Node::column()
                    .align(Align::Center)
                    .width(Size::Fixed(width))
                    .padding(inset)
                    .radius(8.0)
                    .pressable("Clock: calendar"),
            );
            self.clock = Some(column);
            self.time = Some(
                self.ui
                    .add(column, Node::label("").text_style(TextStyle::CLOCK)),
            );
            self.date = Some(
                self.ui.add(
                    column,
                    Node::label("")
                        .text_style(TextStyle::SMALL)
                        .level(TextLevel::Secondary),
                ),
            );
        }
        for (node, item) in &self.items {
            let indicator = match item {
                Item::Launcher if launcher_open => Indicator::Pill,
                Item::Launcher => Indicator::None,
                Item::App(i) => {
                    let mine = windows
                        .values()
                        .filter(|w| apps.for_app_id(&w.app_id) == Some(*i));
                    let mut ind = Indicator::None;
                    for w in mine {
                        if w.state & FOCUSED != 0 {
                            ind = Indicator::Pill;
                        } else if self.on_shown(w) && ind != Indicator::Pill {
                            ind = Indicator::Dot;
                        } else if ind == Indicator::None {
                            // Only on other workspaces (so far): the hollow dot.
                            ind = Indicator::Elsewhere;
                        }
                    }
                    ind
                }
                Item::Window(id) => {
                    let found = windows.values().find(|w| &w.identifier == id);
                    let state = found.map_or(0, |w| w.state);
                    let shown = match found {
                        Some(w) => self.on_shown(w),
                        None => self.active_workspace() == 0,
                    };
                    if state & FOCUSED != 0 {
                        Indicator::Pill
                    } else if state & MINIMIZED != 0 {
                        // The badge says it (the mockup: no dot under a minimized
                        // window).
                        Indicator::None
                    } else if !shown {
                        Indicator::Elsewhere
                    } else {
                        Indicator::Dot
                    }
                }
            };
            self.ui.set_indicator(*node, indicator);
        }
        if !rebuilt && std::mem::take(&mut self.tray_icons_new) && self.tray_shown {
            // The same items: only their pictures may be new.
            for (tile, (node, _)) in self.tray.0.iter().zip(&self.tray_nodes) {
                self.ui.set_icon(*node, tile.icon.clone());
            }
        }
        if let (Some(c), Some(t), Some(d)) = (clock, self.time, self.date) {
            self.ui.set_text(t, c.time());
            self.ui.set_text(d, c.date());
        }
        if rebuilt {
            self.show_held();
        }
        self.sync_status();
        self.sync_tray_arrow();
        rebuilt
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

    /// The screen sharing indicator (owner, 2026-12-17; docs/design.md, "Dock",
    /// PROPOSAL): while sash-wm serves capture sessions, a button the size of the status
    /// button, before it: the desktop glyph in the danger token on the danger colour at
    /// 16% (the destructive button's fill), named "Screen sharing". It cannot be hidden
    /// by apps (it follows sash-wm's count); a click lists what is shared, with Stop.
    fn build_sharing(&mut self, zone: NodeId, reach: i32, vertical: bool) {
        self.sharing_button = None;
        if !self.sharing {
            return;
        }
        let around = if vertical {
            Insets {
                top: reach,
                bottom: reach,
                ..Insets::default()
            }
        } else {
            Insets {
                left: reach,
                right: reach,
                ..Insets::default()
            }
        };
        let wrap = self.ui.add(zone, Node::stack().padding(around));
        let button = self.ui.add(
            wrap,
            Node::stack()
                .width(Size::Fixed(status::BUTTON))
                .height(Size::Fixed(status::BUTTON))
                .align(Align::Center)
                .radius(status::RADIUS)
                .fill(Paint::DangerAt(16))
                .pressable("Screen sharing: show what is shared"),
        );
        self.ui.add(
            button,
            Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Desktop))
                .icon_size(ZONE_GLYPH)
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
        self.sync_status();
    }

    /// The status button's picture (drawn again only when the state or the theme's
    /// colours changed), its name, and its fill: none at rest, 12% while quick
    /// settings is open.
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
        self.ui.set_checked(button, self.quick_open);
        self.ui.set_decor(
            button,
            Decor {
                fill: self.quick_open.then_some(Paint::Overlay(Overlay::Strong)),
                radius: Some(status::RADIUS),
                ring: None,
            },
        );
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
        self.ui.set_checked(arrow, self.tray_open);
        self.ui.set_decor(
            arrow,
            Decor {
                fill: self.tray_open.then_some(Paint::Overlay(Overlay::Strong)),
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
        let capsule = self.ui.tree().get(self.tray_capsule?)?.rect();
        let vertical = self.side.vertical();
        let (at, from, to) = if vertical {
            (y, capsule.y, capsule.bottom())
        } else {
            (x, capsule.x, capsule.right())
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

    /// The capsule's tray items and their rectangles, and the chevron's.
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

    /// The capsule, first in the right zone, when there is something to show: the
    /// chevron (pointing away from the screen edge), then the items. It sits
    /// ZONE_GAP from its neighbours' glyphs: the zone's spacing reaches their boxes,
    /// `reach` more on each side the rest.
    fn build_tray(&mut self, zone: NodeId, reach: i32, vertical: bool) {
        self.tray_nodes.clear();
        self.chevron = None;
        self.tray_capsule = None;
        let (tiles, more) = self.tray.clone();
        let gap = self.tray_gap;
        if !self.tray_shown || (tiles.is_empty() && !more && gap.is_none()) {
            return;
        }
        let around = if vertical {
            Insets {
                top: reach,
                bottom: reach,
                ..Insets::default()
            }
        } else {
            Insets {
                left: reach,
                right: reach,
                ..Insets::default()
            }
        };
        let wrap = self.ui.add(zone, Node::stack().padding(around));
        // The arrow's square starts 4 in and ends 4 before the first icon.
        let lead = if more {
            TRAY_PADDING - (TRAY_ARROW - TRAY_CHEVRON) / 2
        } else {
            TRAY_PADDING
        };
        let (capsule, icons, ends) = if vertical {
            (
                Node::column().width(Size::Fixed(TRAY_HEIGHT)),
                Node::column(),
                Insets {
                    top: lead,
                    bottom: TRAY_PADDING,
                    ..Insets::default()
                },
            )
        } else {
            (
                Node::row().height(Size::Fixed(TRAY_HEIGHT)),
                Node::row(),
                Insets {
                    left: lead,
                    right: TRAY_PADDING,
                    ..Insets::default()
                },
            )
        };
        let capsule = self.ui.add(
            wrap,
            capsule
                .padding(ends)
                .spacing(TRAY_GAP - (TRAY_ARROW - TRAY_CHEVRON) / 2)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TRAY_RADIUS)
                .group()
                .named("Tray"),
        );
        self.tray_capsule = Some(capsule);
        if more {
            let arrow = self.ui.add(
                capsule,
                Node::stack()
                    .width(Size::Fixed(TRAY_ARROW))
                    .height(Size::Fixed(TRAY_ARROW))
                    .align(Align::Center)
                    .radius(TRAY_ARROW_RADIUS)
                    .pressable("Hidden tray icons"),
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
        let icons = self
            .ui
            .add(capsule, icons.spacing(TRAY_GAP).align(Align::Center));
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
                Node::tile(tile.icon.clone(), tile.name.clone(), TRAY_ICON, false).bare(),
            );
            self.tray_nodes.push((node, tile.key));
        }
    }

    /// The workspaces' capsule (docs/design.md, "Dock", PROPOSAL W2), after the tray:
    /// as the tray capsule (34 across, radius 13, the 8% fill, ends 8, gap 8), a chip
    /// 21 square, radius 6, per workspace in use, its number 13/600; the shown one the
    /// accent fill with the on-accent text, the others the secondary text with no fill;
    /// then a + chip (the glyph 15) for the empty workspace at the end, unless it is
    /// the shown one (then it has its number). Nothing until sash-wm told the
    /// workspaces.
    fn build_workspaces(&mut self, zone: NodeId, reach: i32, vertical: bool) {
        self.workspace_nodes.clear();
        let Some((count, active)) = self.workspaces else {
            return;
        };
        let around = if vertical {
            Insets {
                top: reach,
                bottom: reach,
                ..Insets::default()
            }
        } else {
            Insets {
                left: reach,
                right: reach,
                ..Insets::default()
            }
        };
        let wrap = self.ui.add(zone, Node::stack().padding(around));
        let (capsule, ends) = if vertical {
            (
                Node::column().width(Size::Fixed(TRAY_HEIGHT)),
                Insets {
                    top: TRAY_PADDING,
                    bottom: TRAY_PADDING,
                    ..Insets::default()
                },
            )
        } else {
            (
                Node::row().height(Size::Fixed(TRAY_HEIGHT)),
                Insets {
                    left: TRAY_PADDING,
                    right: TRAY_PADDING,
                    ..Insets::default()
                },
            )
        };
        let capsule = self.ui.add(
            wrap,
            capsule
                .padding(ends)
                .spacing(TRAY_GAP)
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(TRAY_RADIUS)
                .group()
                .named("Workspaces"),
        );
        // The empty one at the end shows as + unless it is the shown one.
        let numbered = if active + 1 == count {
            count
        } else {
            count - 1
        };
        for index in 0..count {
            let shown = index == active;
            let name = if index < numbered {
                if shown {
                    format!("Workspace {} (shown)", index + 1)
                } else {
                    format!("Workspace {}", index + 1)
                }
            } else {
                "New workspace".to_owned()
            };
            let mut chip = Node::stack()
                .width(Size::Fixed(WORKSPACE_CHIP))
                .height(Size::Fixed(WORKSPACE_CHIP))
                .align(Align::Center)
                .radius(WORKSPACE_CHIP_RADIUS)
                .pressable(name);
            if shown {
                chip = chip.fill(Paint::Accent);
            }
            let chip = self.ui.add(capsule, chip);
            if index < numbered {
                self.ui.add(
                    chip,
                    Node::label((index + 1).to_string())
                        .text_style(TextStyle::HEADER)
                        .level(if shown {
                            TextLevel::OnAccent
                        } else {
                            TextLevel::Secondary
                        }),
                );
            } else {
                self.ui.add(
                    chip,
                    Node::icon(SymbolIcon::new(self.loader.clone(), Symbol::Plus))
                        .icon_size(WORKSPACE_PLUS)
                        .level(TextLevel::Secondary),
                );
            }
            self.workspace_nodes.push((chip, index));
        }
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
                UiEvent::Menu(node) if self.tray_nodes.iter().any(|(n, _)| *n == node) => {
                    let key = self.tray_nodes.iter().find(|(n, _)| *n == node)?.1;
                    Some(DockEvent::TrayMenu(key))
                }
                // The launcher's tile has no menu.
                UiEvent::Menu(node) => self
                    .item(node)
                    .filter(|i| **i != Item::Launcher)
                    .cloned()
                    .zip(self.ui.tree().get(node).map(|n| n.rect()))
                    .map(|(item, rect)| DockEvent::Menu(item, rect)),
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

    /// The size the dock asks for: its content along its edge, its thickness (97 at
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
        assert_eq!((HEIGHT, ZONE), (97, 110), "the default: 13 + 97 = 110");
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
                assert_eq!(r.y, PADDING, "{icon}: 21 from the dock's edge");
            }
            // Larger icons, a longer dock.
            assert_eq!(d.size().0 > width, icon > ICON, "{icon}");
            let mut side = small.remade(Side::Left, icon);
            let _ = shown(&mut side, &apps, &windows);
            assert_eq!(side.size().0, (icon + 2 * PADDING) as u32, "{icon}: across");
        }
    }

    /// `dock.tray` off (owner, 2026-12-16): no capsule and no chevron; the items are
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
        // Every window of Fourth minimized: its tile goes, its place stays.
        windows.get_mut(&2).unwrap().state = MINIMIZED;
        assert_eq!(
            shown(&mut dock, &apps, &windows),
            vec![app(browser), app(other), app(foot)]
        );
        windows.get_mut(&2).unwrap().state = 0;
        assert_eq!(
            shown(&mut dock, &apps, &windows)[0],
            app(fourth),
            "restored where it was"
        );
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
