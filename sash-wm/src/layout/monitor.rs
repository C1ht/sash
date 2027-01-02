// SPDX-License-Identifier: Apache-2.0

//! One monitor's windows: the BSP tree (every window has a leaf), the floating layout,
//! each window's mode, and focus with its history.
//!
//! A window's effective mode is floating if it is forced floating (dialog, fixed
//! size) and otherwise its own mode. Mode changes only flip leaf modes in the tree,
//! so tiling again restores the tree exactly.

use std::collections::BTreeMap;

use super::{
    BspTree, Direction, Edges, FloatingLayout, InsertHint, Layout, MIN_TILE_SIZE, Mode, Rect, Side,
    SizeLimits, SplitHandle, WindowId,
    decor::Decoration,
    gaps::{Frame, Gapped, Gaps},
    geometry::{pick_in_direction, tile_in_direction},
    snap::{SnapStep, ZoneId, Zones, snap_step},
};

/// Keyboard move and resize step, in pixels (docs/design.md: 34).
pub const STEP: i32 = 34;

#[derive(Clone, Debug, PartialEq)]
struct WindowState {
    /// The mode the user (or the default) chose; ignored while forced.
    own_mode: Mode,
    forced: bool,
    /// The client's own limits (the layout works with outer limits: `outer_limits`).
    limits: SizeLimits,
    /// The client negotiated server-side decorations (xdg-decoration): it gets a bar
    /// while floating.
    server_side: bool,
    /// A first-party app fills the bar with its own things (owner, 2026-12-25): its
    /// surface starts at the bar's top, and in a tile the row stays without the buttons.
    row: bool,
    parent: Option<WindowId>,
    /// Where the window was the last time it floated.
    last_floating: Option<Rect>,
    /// The zone the window is snapped to. Kept while tile-all has it tiled, so floating
    /// again restores the zone.
    snap: Option<Snapped>,
    /// Maximized while tiled: drawn over the whole output, keeping its leaf and tile.
    maximized_tiled: bool,
    /// Moved by the user (a mouse drag or a keyboard move) since it last floated: mod+F
    /// tiles it where it is now, not back in its old leaf (owner, 2026-12-16).
    moved: bool,
    /// Minimized (docs/plan.md, "Usable desktop", decision 6): not drawn, not hit, never
    /// focused; with where it returns to.
    minimized: Option<Restore>,
    /// A tile lifted by a mouse move (owner, 2026-12-19): it floats only for the drag
    /// and is still a tile, so it is drawn and configured as one: no bar, the tiled
    /// states, its size untouched. Cleared when the drag ends (mod+F during the drag
    /// gives the bar at the release) and whenever its mode changes.
    lifted: bool,
    /// Kept on top of the other floating windows (the window menu; owner, 2026-12-25).
    /// Only a place in the stacking while it floats, no mode: a tile keeps the choice and
    /// shows nothing of it.
    on_top: bool,
}

/// Where a minimized window returns to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restore {
    /// Its leaf (a placeholder while minimized), or the pointer's tile.
    Tile,
    /// Its floating rectangle (None: it had none yet).
    Float(Option<Rect>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Snapped {
    zone: ZoneId,
    /// The floating rectangle before snapping.
    restore: Rect,
}

/// How a window is drawn, bottom to top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// In its tile, clipped to it.
    Tiled,
    /// A maximized tiled window over the whole output.
    Maximized,
    Floating,
    Fullscreen,
}

/// What a window's configure says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation {
    /// None: the client chooses (a floating window without a rectangle yet).
    pub size: Option<(i32, i32)>,
    /// The xdg tiled states, one per edge.
    pub tiled: Edges,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl WindowState {
    fn mode(&self) -> Mode {
        if self.forced || self.minimized.is_some() {
            Mode::Floating
        } else {
            self.own_mode
        }
    }

    /// The decorations while floating: a bar and border, or only the border for a
    /// client that draws its own.
    fn floating_decoration(&self) -> Decoration {
        // A lifted tile has a tile's decoration (owner, 2026-12-19): bars only on
        // windows that really float.
        if self.server_side && !self.lifted {
            Decoration {
                row: self.row,
                ..Decoration::FULL
            }
        } else {
            self.tiled_decoration()
        }
    }

    /// The decorations of a tile: the border, and the row of an app that fills its bar.
    fn tiled_decoration(&self) -> Decoration {
        Decoration {
            row: self.server_side && self.row,
            ..Decoration::BORDER
        }
    }

    /// Limits of the floating (outer) rectangle.
    fn outer_limits(&self) -> SizeLimits {
        self.floating_decoration().outer_limits(self.limits)
    }
}

/// A window on its way to another workspace (`MonitorLayout::take` and `adopt`).
#[derive(Clone, Debug)]
pub struct Departing {
    state: WindowState,
    /// Its floating rectangle (a snapped window's pre-snap one).
    rect: Option<Rect>,
    fullscreen: bool,
}

impl Departing {
    /// Moves its floating rectangles by (dx, dy): to another monitor's coordinates
    /// (monitors.rs), keeping the global place.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        let shift = |r: &mut Rect| {
            r.x += dx;
            r.y += dy;
        };
        if let Some(r) = self.rect.as_mut() {
            shift(r);
        }
        if let Some(r) = self.state.last_floating.as_mut() {
            shift(r);
        }
    }

    /// A lifted tile dropped on another monitor (monitors.rs): it is a tile again.
    pub fn into_tile(mut self) -> Self {
        self.state.lifted = false;
        self.state.moved = false;
        if !self.state.forced {
            self.state.own_mode = Mode::Tiled;
        }
        self
    }
}

/// A mouse resize of a tiled window: the divider pulled on each moving axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TiledResize {
    horizontal: Option<Pull>,
    vertical: Option<Pull>,
}

/// A divider a resize pulls (owner, 2026-12-19, R7): the split on one of the window's
/// edges, the length of its first part when the resize started, and the window's divider
/// on the other side when that one lies inside the pulled split (it would move with it):
/// it is held at its absolute position, so only the window and its neighbour across
/// the pulled divider change (Hyprland's smart resizing).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pull {
    handle: SplitHandle,
    start: i32,
    hold: Option<(SplitHandle, i32)>,
}

/// A tile floated from a degenerate area (tiles may be 0 px wide, since nothing floats
/// for room any more: owner, 2026-12-19) is never empty, or it could not be kept
/// visible.
fn non_empty(r: Rect) -> Rect {
    Rect::new(r.x, r.y, r.w.max(1), r.h.max(1))
}

/// Tests only: how replays of bundles recorded before the dwindle rules (owner,
/// 2026-12-19) place new windows. The rest of the layout follows today's rules.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Legacy {
    /// Today's rules.
    Dwindle,
    /// Bundles with no placement field (before M19b): rule A, the longer side of the
    /// tile under the pointer or the focused tile, the new window second.
    RuleA,
    /// Bundles recorded with "m19b" or "m19c": the M19b zones, the minimum tile with the
    /// other axis, else floating.
    M19b,
}

/// What the compositor knows about a window when it opens.
#[derive(Clone, Copy, Debug, Default)]
pub struct NewWindow {
    pub forced: bool,
    pub parent: Option<WindowId>,
    pub limits: SizeLimits,
    /// Server-side decorations negotiated.
    pub server_side: bool,
    /// The app fills the bar with its own things.
    pub row: bool,
    /// Where the pointer is (rule A: a new tiled window splits the tile under it).
    pub pointer: Option<(i32, i32)>,
}

#[derive(Clone, Debug)]
pub struct MonitorLayout {
    /// The whole output: fullscreen windows, the border rule, decoration hit-testing.
    output: Rect,
    /// The usable area: the output minus layer-shell reservations (layers.rs). Tiles,
    /// snap zones, maximize, the 64 px rule and the top-edge rule use it.
    area: Rect,
    /// This workspace's mode: how new windows open here (owner, 2026-12-19).
    default_mode: Mode,
    /// The user chose `default_mode` (quick settings' Layout switch).
    mode_chosen: bool,
    tree: BspTree,
    floating: FloatingLayout,
    windows: BTreeMap<WindowId, WindowState>,
    focused: Option<WindowId>,
    /// Focus history, most recent last.
    history: Vec<WindowId>,
    zones: Zones,
    /// At most one fullscreen window per monitor.
    fullscreen: Option<WindowId>,
    /// The gaps (owner, M18a): visible rectangles come from `gaps::visible`.
    gaps: Gaps,
    /// The corner radius of windows with server-side decorations (M15b step 2).
    radius: i32,
    /// Hotplug (multi-monitor M3): set while this workspace waits on another monitor
    /// for the monitor it came from to return; cleared when it empties.
    home: Option<u64>,
    /// Tests only: how replays of older bundles place new windows (see `Legacy`).
    #[cfg(test)]
    legacy: Legacy,
    /// Tests only: replays of bundles recorded before M19c have no drop rule (a
    /// dragged tile stays floating where it is released).
    #[cfg(test)]
    no_drop_rule: bool,
    /// Tests only: replays of bundles recorded before 2026-12-19's sticky drops keep
    /// the older drop of a dragged tile: snap zones and Shift float it, and a pointer
    /// outside every cell uses the nearest (or the focused) tile.
    #[cfg(test)]
    old_drops: bool,
    /// Tests only: replays of bundles recorded before 2026-12-10 keep the old top-edge
    /// rule for mouse drags (the top edge stops at the top of the usable area).
    #[cfg(test)]
    strict_top: bool,
}

impl MonitorLayout {
    pub fn new(area: Rect) -> Self {
        Self {
            output: area,
            area,
            default_mode: Mode::Tiled,
            mode_chosen: false,
            tree: BspTree::new(area),
            floating: FloatingLayout::new(area),
            windows: BTreeMap::new(),
            focused: None,
            history: Vec::new(),
            zones: Zones::default(),
            fullscreen: None,
            // The compositor sets the gaps and the radius (windows.rs); a bare layout
            // has none.
            gaps: Gaps::NONE,
            radius: 0,
            home: None,
            #[cfg(test)]
            legacy: Legacy::Dwindle,
            #[cfg(test)]
            no_drop_rule: false,
            #[cfg(test)]
            old_drops: false,
            #[cfg(test)]
            strict_top: false,
        }
    }

    /// Tests only: how new windows are placed in replays of older bundles.
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_legacy(&mut self, legacy: Legacy) {
        self.legacy = legacy;
    }

    /// Tests only: no drop rule (replays of bundles recorded before M19c).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_no_drop_rule(&mut self, on: bool) {
        self.no_drop_rule = on;
    }

    /// Tests only: the drop of a dragged tile from before 2026-12-19 (replays).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_old_drops(&mut self, on: bool) {
        self.old_drops = on;
    }

    /// Tests only: whether a dragged tile drops by the rule from before 2026-12-19.
    #[cfg(test)]
    pub fn old_drops(&self) -> bool {
        self.old_drops
    }

    /// Tests only: mouse drags keep the old top-edge rule (replays of bundles recorded
    /// before 2026-12-10).
    #[cfg(all(test, feature = "debug-record"))]
    pub fn set_strict_top(&mut self, on: bool) {
        self.strict_top = on;
    }

    /// Tests only: whether mouse drags keep the old top-edge rule.
    #[cfg(test)]
    pub fn strict_top(&self) -> bool {
        self.strict_top
    }

    pub fn gaps(&self) -> Gaps {
        self.gaps
    }

    /// The corner radius.
    pub fn radius(&self) -> i32 {
        self.radius
    }

    /// Sets the corner radius (never negative).
    pub fn set_radius(&mut self, radius: i32) {
        self.radius = radius.max(0);
    }

    /// A window's rounded shape at `scale` (owner, M15b step 2): every window but a
    /// fullscreen one, also one that draws its own decorations (owner, 2026-12-17: GTK's
    /// header bars get Sash's rounding and outline); its visible rectangle with the
    /// radius on all four corners (owner, M18a: the corner rule is removed). At
    /// radius 0 the shape is square, and still a shape: the blur, the mask and the outline
    /// follow it. None for a fullscreen window.
    pub fn shape(
        &self,
        window: WindowId,
        px: impl Into<super::gaps::Px>,
    ) -> Option<super::shape::Shape> {
        let px: super::gaps::Px = px.into();
        self.windows.get(&window)?;
        if self.fullscreen == Some(window) {
            return None;
        }
        let frame = self.frame(window, px)?;
        Some(super::shape::Shape::from_physical(
            frame.physical,
            self.radius,
            px.scale as f32,
        ))
    }

    /// A window's rectangle in logical and physical pixels at `scale`: gapped windows
    /// through `gaps::visible_physical` (each gap rounded once per scale), others with
    /// each edge rounded on its own.
    pub fn frame(&self, window: WindowId, px: impl Into<super::gaps::Px>) -> Option<Frame> {
        let px: super::gaps::Px = px.into();
        if self.gapped(window) {
            let cell = self.cell(window)?;
            return Some(Frame::gapped(cell, self.area, self.gaps, px));
        }
        Some(Frame::plain(self.shown_rect(window)?, px))
    }

    /// What a window snapped to `zone` shows, at any scale (the snap preview).
    pub fn zone_gapped(&self, zone: ZoneId) -> Option<Gapped> {
        Some(Gapped {
            cell: self.zone_rect(zone)?,
            usable: self.area,
            gaps: self.gaps,
        })
    }

    /// Sets the gaps. Larger gaps shrink every visible rectangle; nothing floats for it
    /// (owner, 2026-12-19: no shrink rule).
    pub fn set_gaps(&mut self, gaps: Gaps) {
        self.gaps = gaps;
    }

    /// What a window in `cell` shows: `gaps::visible`, the only gap computation.
    pub fn inset(&self, cell: Rect) -> Rect {
        super::gaps::visible(cell, self.area, self.gaps)
    }

    /// Whether the window keeps gaps: tiles (maximized too) and snapped windows (the
    /// top zone too); plain floating and fullscreen windows do not.
    fn gapped(&self, window: WindowId) -> bool {
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        if self.fullscreen == Some(window) {
            return false;
        }
        match state.mode() {
            Mode::Tiled => true,
            Mode::Floating => self.snapped_zone(window).is_some(),
        }
    }

    /// The cell a gapped window's visible rectangle comes from: its tile, the usable
    /// area for a maximized tile, its zone for a snapped window.
    pub fn cell(&self, window: WindowId) -> Option<Rect> {
        let state = self.windows.get(&window)?;
        if state.maximized_tiled && state.mode() == Mode::Tiled {
            return Some(self.area);
        }
        self.rect_of(window)
    }

    /// The usable area.
    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn output(&self) -> Rect {
        self.output
    }

    /// An output resize with no reservations: the usable area is the whole output.
    #[cfg(test)]
    pub fn set_area(&mut self, area: Rect) {
        self.set_geometry(area, area);
    }

    /// A new output rectangle, usable area, or both at once (one coherent update):
    /// tiles are recomputed over the usable area, floating windows clamped back into
    /// it (64 px rule, top edge), snapped and maximized windows follow it. A window a
    /// shrinking area pushed is not moved back when the area grows again.
    pub fn set_geometry(&mut self, output: Rect, usable: Rect) {
        debug_assert!(
            usable.x >= output.x
                && usable.y >= output.y
                && usable.right() <= output.right()
                && usable.bottom() <= output.bottom(),
            "usable area {usable:?} outside the output {output:?}"
        );
        self.output = output;
        let area = usable;
        self.area = area;
        self.tree.set_area(area);
        self.floating.set_output(output);
        self.floating.set_area(area);
        // Snapped windows follow their zone.
        let snapped: Vec<(WindowId, ZoneId)> = self
            .windows
            .iter()
            .filter(|(_, s)| s.mode() == Mode::Floating)
            .filter_map(|(w, s)| s.snap.map(|snap| (*w, snap.zone)))
            .collect();
        for (window, zone) in snapped {
            if let Some(rect) = self.zone_rect(zone) {
                self.floating.set_rect(window, rect);
            }
        }
        // Tiles shrink with the area; nothing floats for it (owner, 2026-12-19: the
        // M19b shrink rule is gone, as in Hyprland).
    }

    pub fn zones(&self) -> &Zones {
        &self.zones
    }

    /// What a window snapped to `zone` shows: the zone through `gaps::visible` (the top
    /// zone too: 13 px on every side). The snap preview draws this.
    #[cfg(test)]
    pub fn zone_visible_rect(&self, zone: ZoneId) -> Option<Rect> {
        self.zone_rect(zone).map(|r| self.inset(r))
    }

    /// The window a gap at (x, y) belongs to, if (x, y) is in a gap: inside the layout
    /// rectangle of a tile, snapped or maximized window, where no window is shown. That is
    /// outside the visible rectangle or in a cut-off corner: with no gaps four round
    /// corners leave a hole, and it is a gap like any other. Drag-and-drop targets the
    /// window (owner, after M15b step 1). Never on the backdrop of a fixed-size fullscreen
    /// window, which covers the gaps too.
    pub fn gap_owner(&self, x: i32, y: i32) -> Option<WindowId> {
        if self.window_at(x, y).is_some()
            || self.fullscreen_backdrop().is_some_and(|b| b.contains(x, y))
        {
            return None;
        }
        self.stacking()
            .into_iter()
            .rev()
            .filter(|(w, _, l)| {
                matches!(l, Layer::Tiled | Layer::Floating | Layer::Maximized) && self.gapped(*w)
            })
            .find(|(w, _, _)| self.cell(*w).is_some_and(|r| r.contains(x, y)))
            .map(|(w, _, _)| w)
    }

    /// A zone's rectangle on this monitor.
    pub fn zone_rect(&self, zone: ZoneId) -> Option<Rect> {
        self.zones.get(zone).map(|z| z.rect(self.area))
    }

    /// This workspace's mode (owner, 2026-12-19: per workspace): how new windows open
    /// here.
    pub fn default_mode(&self) -> Mode {
        self.default_mode
    }

    /// Sets this workspace's mode (a new workspace's start, tests).
    pub fn set_default_mode(&mut self, mode: Mode) {
        self.default_mode = mode;
    }

    /// Quick settings' Layout switch (owner, 2026-12-19): this workspace's mode, chosen
    /// by the user, so the setting no longer changes it even while it is empty.
    pub fn choose_mode(&mut self, mode: Mode) {
        self.default_mode = mode;
        self.mode_chosen = true;
    }

    /// Whether the mode was chosen with `choose_mode`.
    pub fn mode_chosen(&self) -> bool {
        self.mode_chosen
    }

    #[cfg(any(test, feature = "debug-record"))]
    pub fn tree(&self) -> &BspTree {
        &self.tree
    }

    pub fn windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.windows.keys().copied()
    }

    pub fn contains(&self, window: WindowId) -> bool {
        self.windows.contains_key(&window)
    }

    /// The window's parent (a dialog's), if it is here.
    pub fn parent_of(&self, window: WindowId) -> Option<WindowId> {
        self.windows.get(&window)?.parent
    }

    /// No window at all (workspaces.rs: an empty workspace).
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    /// A layout with no windows and this one's monitor settings: the output, the
    /// usable area, the snap zones, the gaps and the radius (a new workspace on the same
    /// monitor). Its mode is this one's until the caller sets it (workspaces.rs: the
    /// monitor's default mode); it is not chosen.
    /// The hotplug tag of a workspace that came from a monitor now gone (M3).
    pub fn home(&self) -> Option<u64> {
        self.home
    }

    /// Sets or clears the hotplug tag (M3).
    pub fn set_home(&mut self, home: Option<u64>) {
        self.home = home;
    }

    pub fn empty_like(&self) -> Self {
        let mut empty = Self::new(self.output);
        empty.area = self.area;
        empty.tree.set_area(self.area);
        empty.floating.set_output(self.output);
        empty.floating.set_area(self.area);
        empty.default_mode = self.default_mode;
        empty.zones = self.zones.clone();
        empty.gaps = self.gaps;
        empty.radius = self.radius;
        #[cfg(test)]
        {
            empty.legacy = self.legacy;
            empty.no_drop_rule = self.no_drop_rule;
            empty.old_drops = self.old_drops;
            empty.strict_top = self.strict_top;
        }
        empty
    }

    /// Takes a window out to move it to another workspace (workspaces.rs): it leaves
    /// like a close (a tile's sibling takes the space; focus moves on as after a
    /// close), keeping what it is: tiled or floating, its floating rectangle (a
    /// snapped window leaves its group with its pre-snap rectangle), maximized,
    /// fullscreen or minimized. None if the window is not here.
    pub fn take(&mut self, window: WindowId) -> Option<Departing> {
        let mut state = self.windows.get(&window)?.clone();
        let fullscreen = self.fullscreen == Some(window);
        let mut rect = self.floating.rect_of(window);
        if let Some(snap) = state.snap.take()
            && state.mode() == Mode::Floating
        {
            rect = Some(snap.restore);
        }
        self.close(window);
        Some(Departing {
            state,
            rect,
            fullscreen,
        })
    }

    /// Puts a window taken from another workspace here (workspaces.rs): a tile splits
    /// the focused tile by the dwindle rules (`place_tiled`, no pointer: second); a
    /// floating window keeps its rectangle; a minimized window
    /// keeps its placeholder; a fullscreen one is this workspace's fullscreen window
    /// now (the old one keeps its previous state). It is the most recently focused
    /// window here unless it is minimized.
    pub fn adopt(&mut self, window: WindowId, departing: Departing) {
        debug_assert!(!self.contains(window), "{window:?} adopted twice");
        let Departing {
            mut state,
            rect,
            fullscreen,
        } = departing;
        state.parent = state.parent.filter(|p| self.contains(*p));
        let minimized = state.minimized.is_some();
        let mode = state.mode();
        self.windows.insert(window, state);
        match mode {
            Mode::Tiled => self.place_tiled(window, None),
            Mode::Floating => self
                .tree
                .insert_with_mode(window, self.focused, Mode::Floating),
        }
        if !minimized
            && self.mode(window) == Some(Mode::Floating)
            && !self.floating.contains(window)
        {
            let state = &self.windows[&window];
            if let Some(rect) = rect.or(state.last_floating.map(non_empty)) {
                self.floating.insert_at(window, rect);
            }
        }
        if minimized {
            return;
        }
        if fullscreen {
            self.fullscreen = Some(window);
        }
        self.focus(window);
    }

    /// `adopt`, for a window from another monitor (monitors.rs): a tile goes in at
    /// `point` by the insertion rule (`insert_at_point`: the tile under it, else the
    /// nearest, else the focused tile; an empty workspace is filled).
    pub fn adopt_at(&mut self, window: WindowId, departing: Departing, point: Option<(i32, i32)>) {
        if departing.state.mode() != Mode::Tiled || departing.state.minimized.is_some() {
            return self.adopt(window, departing);
        }
        debug_assert!(!self.contains(window), "{window:?} adopted twice");
        let Departing {
            mut state,
            fullscreen,
            ..
        } = departing;
        state.parent = state.parent.filter(|p| self.contains(*p));
        self.windows.insert(window, state);
        self.insert_at_point(window, point);
        if fullscreen {
            self.fullscreen = Some(window);
        }
        self.focus(window);
    }

    /// The effective mode.
    pub fn mode(&self, window: WindowId) -> Option<Mode> {
        self.windows.get(&window).map(WindowState::mode)
    }

    pub fn is_forced(&self, window: WindowId) -> bool {
        self.windows.get(&window).is_some_and(|s| s.forced)
    }

    /// The limits of the window's floating (outer) rectangle: the client's limits plus
    /// its decorations.
    pub fn limits(&self, window: WindowId) -> SizeLimits {
        self.windows
            .get(&window)
            .map(WindowState::outer_limits)
            .unwrap_or_default()
    }

    /// Whether the window has server-side decorations. Returns true if that changed.
    pub fn set_server_side(&mut self, window: WindowId, server_side: bool) -> bool {
        let Some(state) = self.windows.get_mut(&window) else {
            return false;
        };
        let changed = state.server_side != server_side;
        state.server_side = server_side;
        changed
    }

    /// Whether the window's app fills the bar with its own things. Returns true if that
    /// changed.
    pub fn set_row(&mut self, window: WindowId, row: bool) -> bool {
        let Some(state) = self.windows.get_mut(&window) else {
            return false;
        };
        let changed = state.row != row;
        state.row = row;
        changed
    }

    /// How the window is decorated now: nothing while fullscreen; the border only
    /// while tiled; bar and border while floating, snapped or maximized (the border
    /// only for a client that draws its own decorations). The row of an app that fills its
    /// bar stays in each. Every edge has its border
    /// (owner, M18a: the no-border-on-screen-edge rule is removed).
    pub fn decoration(&self, window: WindowId) -> Decoration {
        let Some(state) = self.windows.get(&window) else {
            return Decoration::NONE;
        };
        if self.fullscreen == Some(window) {
            return Decoration {
                border: Edges::NONE,
                ..state.tiled_decoration()
            };
        }
        if state.mode() == Mode::Floating || self.is_maximized(window) {
            state.floating_decoration()
        } else {
            state.tiled_decoration()
        }
    }

    /// The edges of the window that have resize zones: all four on a plain floating
    /// window; on a snapped or maximized floating window those not on the output
    /// boundary; on a tile, maximized or not, those not on the usable area's boundary
    /// (moving that split would change hidden tiles; owner, after M13b step 2); none
    /// while fullscreen.
    pub fn resize_zones(&self, window: WindowId) -> Edges {
        if !self.contains(window) || self.fullscreen == Some(window) {
            return Edges::NONE;
        }
        let tiled = self.mode(window) == Some(Mode::Tiled);
        match self.boundary_placed(window) {
            Some(rect) if tiled => self.edges_inside(rect, self.area),
            Some(rect) => self.interior_edges(rect),
            None => Edges::ALL,
        }
    }

    /// The cell of a window the layout places (a tile, a maximized or a snapped
    /// window); None for a plain floating window. Resize zones go by the cell, so the
    /// gaps do not move them (owner, M18a: zones unchanged).
    fn boundary_placed(&self, window: WindowId) -> Option<Rect> {
        let state = self.windows.get(&window)?;
        match state.mode() {
            Mode::Tiled => self.cell(window),
            Mode::Floating => self.snapped_zone(window).and_then(|_| self.cell(window)),
        }
    }

    /// The edges of `r` that are not on the true output boundary (an edge against a
    /// panel keeps its border).
    fn interior_edges(&self, r: Rect) -> Edges {
        self.edges_inside(r, self.output)
    }

    /// The edges of `r` that are not on the boundary of `a`.
    fn edges_inside(&self, r: Rect, a: Rect) -> Edges {
        Edges {
            left: r.x > a.x,
            right: r.right() < a.right(),
            top: r.y > a.y,
            bottom: r.bottom() < a.bottom(),
        }
    }

    pub fn set_limits(&mut self, window: WindowId, limits: SizeLimits) {
        let Some(state) = self.windows.get_mut(&window) else {
            return;
        };
        state.limits = limits;
        // Fixed-size windows never snap or maximize.
        if limits.is_fixed() {
            state.maximized_tiled = false;
            if state.snap.is_some() {
                self.unsnap_restore(window);
            }
        }
    }

    /// Opens a window and focuses it, as if it mapped at once (tests).
    #[cfg(test)]
    pub fn open(&mut self, window: WindowId, new: NewWindow) {
        self.open_unfocused(window, new);
        self.focus(window);
    }

    /// Opens a window: its leaf splits the tile under the pointer or the focused
    /// window's leaf; it starts in the default mode (or floating if forced). Focus stays
    /// where it is until the window maps. A floating window has no rectangle until
    /// `place` is called with the size the client chose.
    pub fn open_unfocused(&mut self, window: WindowId, new: NewWindow) {
        debug_assert!(!self.contains(window), "{window:?} opened twice");
        let state = WindowState {
            own_mode: self.default_mode,
            forced: new.forced,
            limits: new.limits,
            server_side: new.server_side,
            row: new.row,
            parent: new.parent.filter(|p| self.contains(*p)),
            last_floating: None,
            snap: None,
            maximized_tiled: false,
            moved: false,
            minimized: None,
            lifted: false,
            on_top: false,
        };
        let mode = state.mode();
        self.windows.insert(window, state);
        match mode {
            Mode::Tiled => self.place_tiled(window, new.pointer),
            // Dialogs, parented and fixed-size windows, and every window while the
            // default mode is floating: a placeholder next to the focused window.
            Mode::Floating => self
                .tree
                .insert_with_mode(window, self.focused, Mode::Floating),
        }
    }

    /// Where a new tiled window goes (owner, 2026-12-19, Hyprland's dwindle with its
    /// example config; docs/tiling-investigation.md, R1): it splits the focused window
    /// if that is tiled; else the tile under the pointer (its cell, so a gap counts);
    /// else the tile nearest the pointer; else the most recently focused tile. The
    /// split follows `insert_tile`. It never floats for lack of room and never tries
    /// another axis (R2). `pointer` is None when the pointer never moved or is over a
    /// layer surface above the windows (the compositor decides).
    fn place_tiled(&mut self, window: WindowId, pointer: Option<(i32, i32)>) {
        #[cfg(test)]
        match self.legacy {
            Legacy::RuleA => {
                let next_to = pointer
                    .and_then(|(x, y)| self.tile_at(x, y))
                    .or(self.focused);
                self.tree.insert_with_mode(window, next_to, Mode::Tiled);
                return;
            }
            Legacy::M19b => return self.place_m19b(window, pointer),
            Legacy::Dwindle => {}
        }
        let target = self
            .focused
            .filter(|w| self.mode(*w) == Some(Mode::Tiled))
            .or_else(|| pointer.and_then(|(x, y)| self.tile_for_point(x, y)))
            .or_else(|| self.focused_tile());
        self.insert_tile(window, target, pointer);
    }

    /// The one insertion rule (R1): `window` splits `target`'s tile 50:50, side by side
    /// when the tile's cell is at least as wide as it is high (Sash's square rule, M3)
    /// and stacked otherwise. It goes first (left or top) only when `point` lies inside
    /// that cell before its midpoint on the split's axis; otherwise, and with no point,
    /// second. Sash never warps the pointer, so a point elsewhere never decides (Q12).
    /// Placeholders are never targets, and a placeholder next to the target stays where
    /// it is. With no tiled target the window fills the usable area.
    fn insert_tile(
        &mut self,
        window: WindowId,
        target: Option<WindowId>,
        point: Option<(i32, i32)>,
    ) {
        let found = target.and_then(|t| Some((t, self.tree.rect_of(t)?)));
        let Some((target, cell)) = found else {
            self.tree
                .insert_with_mode(window, self.focused, Mode::Tiled);
            return;
        };
        let side_by_side = cell.w >= cell.h;
        let new_first = point.is_some_and(|(x, y)| {
            cell.contains(x, y)
                && if side_by_side {
                    2 * (i64::from(x) - i64::from(cell.x)) < i64::from(cell.w)
                } else {
                    2 * (i64::from(y) - i64::from(cell.y)) < i64::from(cell.h)
                }
        });
        self.tree
            .insert_split(window, target, side_by_side, new_first);
    }

    /// Inserts `window` (not in the tree) by the insertion rule at `point`: the tile
    /// there (`tile_for_point`), else the most recently focused tile.
    fn insert_at_point(&mut self, window: WindowId, point: Option<(i32, i32)>) {
        #[cfg(test)]
        if self.legacy == Legacy::M19b {
            return self.place_m19b(window, point);
        }
        let target = point
            .and_then(|(x, y)| self.tile_for_point(x, y))
            .or_else(|| self.focused_tile());
        self.insert_tile(window, target, point);
    }

    /// The tile whose cell contains (x, y), else the tile whose cell is nearest to it
    /// (ties: the most recently focused, then the first in the tree).
    fn tile_for_point(&self, x: i32, y: i32) -> Option<WindowId> {
        if let Some(tile) = self.tile_at(x, y) {
            return Some(tile);
        }
        let distance = |r: Rect| {
            let dx = i64::from((r.x - x).max(x - (r.right() - 1)).max(0));
            let dy = i64::from((r.y - y).max(y - (r.bottom() - 1)).max(0));
            dx * dx + dy * dy
        };
        self.tiled_rects()
            .into_iter()
            .min_by_key(|(w, r)| (distance(*r), std::cmp::Reverse(self.recency(*w))))
            .map(|(w, _)| w)
    }

    /// Tests only: the M19b placement (owner, M19b; docs/plan.md, "M19b rules"), for
    /// replays of bundles recorded with it: the zone of the tile under the pointer
    /// (`placement::drop_side` on its visible rectangle), else the focused tile split as
    /// centre; the minimum tile with the other axis, else the window floats.
    #[cfg(test)]
    fn place_m19b(&mut self, window: WindowId, pointer: Option<(i32, i32)>) {
        use super::placement::{DropSide, drop_side};
        let under = pointer.and_then(|(x, y)| self.tile_at(x, y).map(|t| (t, (x, y))));
        let (target, at) = match under {
            Some((tile, at)) => (Some(tile), Some(at)),
            None => (self.focused_tile(), None),
        };
        let Some(target) = target.filter(|t| self.tree.rect_of(*t).is_some()) else {
            self.tree
                .insert_with_mode(window, self.focused, Mode::Tiled);
            if !self.holds_minimum(window, true) {
                if let Some(state) = self.windows.get_mut(&window) {
                    state.own_mode = Mode::Floating;
                }
                self.tree.set_mode(window, Mode::Floating);
            }
            return;
        };
        let visible = self.inset(self.tree.rect_of(target).expect("filtered"));
        let side = at.map_or(DropSide::Centre, |(x, y)| drop_side(visible, x, y));
        for side in [side, side.other_axis(visible, at)] {
            let (side_by_side, new_first) = match side {
                DropSide::Left => (true, true),
                DropSide::Right => (true, false),
                DropSide::Top => (false, true),
                DropSide::Bottom => (false, false),
                DropSide::Centre => (visible.w >= visible.h, false),
            };
            self.tree
                .insert_split(window, target, side_by_side, new_first);
            if self.holds_minimum(window, true) && self.holds_minimum(target, true) {
                return;
            }
            self.tree.remove_returning_sibling(window);
        }
        if let Some(state) = self.windows.get_mut(&window) {
            state.own_mode = Mode::Floating;
        }
        self.tree
            .insert_with_mode(window, Some(target), Mode::Floating);
    }

    /// The focused tile, for placement without a pointer: the focused window if it is
    /// tiled, else the most recently focused tiled window, else the last tiled leaf.
    pub(super) fn focused_tile(&self) -> Option<WindowId> {
        // By the tree: a window on its way back in has no leaf yet.
        let tiled = |w: &WindowId| self.tree.mode_of(*w) == Some(Mode::Tiled);
        self.focused
            .filter(tiled)
            .or_else(|| self.history.iter().rev().copied().find(tiled))
            .or_else(|| self.tree.rects().last().map(|(w, _)| *w))
    }

    /// The smallest visible size a tile of `window` may have: MIN_TILE_SIZE, or the
    /// client's minimum plus its 1 px border where that is larger (`with_client`).
    fn required(&self, window: WindowId, with_client: bool) -> (i32, i32) {
        let (w, h) = MIN_TILE_SIZE;
        let Some(state) = self.windows.get(&window).filter(|_| with_client) else {
            return (w, h);
        };
        let (cw, ch) = Decoration::BORDER.outer_size(state.limits.min);
        (w.max(cw), h.max(ch))
    }

    /// Whether `window`'s tile (if tiled) shows at least its client's own minimum plus
    /// its border (R6; no minimum tile).
    fn holds_client_minimum(&self, window: WindowId) -> bool {
        let (Some(cell), Some(state)) = (self.tree.rect_of(window), self.windows.get(&window))
        else {
            return true;
        };
        let visible = self.inset(cell);
        let (w, h) = Decoration::BORDER.outer_size(state.limits.min);
        visible.w >= w && visible.h >= h
    }

    /// Whether `window`'s tile (if tiled) shows at least its required size (the M19b
    /// placement of old replays).
    #[cfg(test)]
    pub(super) fn holds_minimum(&self, window: WindowId, with_client: bool) -> bool {
        let Some(cell) = self.tree.rect_of(window) else {
            return true;
        };
        let visible = self.inset(cell);
        let (w, h) = self.required(window, with_client);
        visible.w >= w && visible.h >= h
    }

    /// The tiled window whose tile contains (x, y), whatever is drawn above it.
    pub fn tile_at(&self, x: i32, y: i32) -> Option<WindowId> {
        self.tiled_rects()
            .into_iter()
            .find(|(_, r)| {
                r.w > 0 && r.h > 0 && (r.x..r.x + r.w).contains(&x) && (r.y..r.y + r.h).contains(&y)
            })
            .map(|(id, _)| id)
    }

    /// Gives a floating window without a rectangle its first one: the client's size
    /// (plus its decorations), clamped; forced windows centered over their parent (or
    /// the output), others cascaded. Returns the window's rectangle.
    pub fn place(&mut self, window: WindowId, size: (i32, i32)) -> Option<Rect> {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return None;
        }
        let state = self.windows.get(&window)?;
        if state.mode() == Mode::Floating
            && !self.floating.contains(window)
            && let Some(zone) = state.snap.and_then(|s| self.zone_rect(s.zone))
        {
            self.floating.insert_at(window, zone);
        } else if state.mode() == Mode::Floating && !self.floating.contains(window) {
            let center_over = state.forced.then(|| {
                state
                    .parent
                    .and_then(|p| self.rect_of(p))
                    .unwrap_or(self.area)
            });
            let hint = InsertHint {
                next_to: None,
                size: state.floating_decoration().outer_size(size),
                center_over,
                limits: state.outer_limits(),
            };
            self.floating.insert(window, &hint);
        }
        self.rect_of(window)
    }

    /// False for a floating window still waiting for its first rectangle.
    #[cfg(test)]
    pub fn is_placed(&self, window: WindowId) -> bool {
        self.rect_of(window).is_some()
    }

    /// Closes a window. If it had focus: after a tiled window, the most recently
    /// focused window of the sibling subtree that took its place; after a floating
    /// window, the most recently focused window overall.
    pub fn close(&mut self, window: WindowId) -> bool {
        let Some(state) = self.windows.remove(&window) else {
            return false;
        };
        self.floating.remove(window);
        let siblings = self
            .tree
            .remove_returning_sibling(window)
            .unwrap_or_default();
        self.history.retain(|w| *w != window);
        if self.fullscreen == Some(window) {
            self.fullscreen = None;
        }
        if self.focused == Some(window) {
            self.focused = None;
            let siblings: Vec<WindowId> = siblings
                .into_iter()
                .filter(|w| !self.is_minimized(*w))
                .collect();
            let next = match state.mode() {
                Mode::Tiled => self.most_recent_of(&siblings),
                Mode::Floating => None,
            }
            .or_else(|| self.most_recent_shown());
            if let Some(next) = next {
                self.focus(next);
            }
        }
        for other in self.windows.values_mut() {
            if other.parent == Some(window) {
                other.parent = None;
            }
        }
        true
    }

    fn recency(&self, window: WindowId) -> u64 {
        self.history
            .iter()
            .position(|w| *w == window)
            .map_or(0, |i| i as u64 + 1)
    }

    fn most_recent_of(&self, candidates: &[WindowId]) -> Option<WindowId> {
        candidates.iter().copied().max_by_key(|w| self.recency(*w))
    }

    pub fn focused(&self) -> Option<WindowId> {
        self.focused
    }

    /// Focuses and raises a window and records it as the most recent.
    pub fn focus(&mut self, window: WindowId) -> bool {
        if !self.preview_focus(window) {
            return false;
        }
        self.commit_focus();
        true
    }

    /// Focuses a window because the pointer entered it (owner, M19a): recorded as the
    /// most recent, never raised, and never in place of a fullscreen window (pointer
    /// focus never ends fullscreen). Returns whether focus changed.
    pub fn pointer_focus(&mut self, window: WindowId) -> bool {
        if !self.contains(window)
            || self.focused == Some(window)
            || self.fullscreen.is_some_and(|f| f != window)
        {
            return false;
        }
        self.focused = Some(window);
        self.history.retain(|w| *w != window);
        self.history.push(window);
        true
    }

    /// Focuses and raises a window without recording it in the history (while
    /// cycling with mod+Tab).
    pub fn preview_focus(&mut self, window: WindowId) -> bool {
        if !self.contains(window) || self.is_minimized(window) {
            return false;
        }
        self.focused = Some(window);
        self.floating.raise(window);
        true
    }

    /// Records the focused window as the most recent (the end of a mod+Tab cycle).
    /// Focusing a window other than the fullscreen one ends fullscreen.
    pub fn commit_focus(&mut self) {
        if self.fullscreen.is_some() && self.fullscreen != self.focused {
            self.fullscreen = None;
        }
        if let Some(window) = self.focused {
            self.history.retain(|w| *w != window);
            self.history.push(window);
        }
    }

    /// All windows, most recently focused first.
    #[cfg_attr(
        not(any(test, feature = "debug-record")),
        expect(dead_code, reason = "the recorder's snapshots and tests use it")
    )]
    pub fn recent_first(&self) -> Vec<WindowId> {
        let mut order = self.recent_first_all();
        order.retain(|w| !self.is_minimized(*w));
        order
    }

    /// Every window, minimized ones too, most recently focused first (the window
    /// switcher).
    pub fn recent_first_all(&self) -> Vec<WindowId> {
        let mut order: Vec<WindowId> = self.history.iter().rev().copied().collect();
        order.extend(self.windows().filter(|w| !self.history.contains(w)));
        order
    }

    /// Where the window is: its tile, or its floating rectangle.
    pub fn rect_of(&self, window: WindowId) -> Option<Rect> {
        match self.mode(window)? {
            Mode::Tiled => self.tree.rect_of(window),
            Mode::Floating => self.floating.rect_of(window),
        }
    }

    pub fn tiled_rects(&self) -> Vec<(WindowId, Rect)> {
        self.tree.rects()
    }

    /// Floating windows in stacking order, bottom first.
    pub fn floating_rects(&self) -> Vec<(WindowId, Rect)> {
        self.floating.rects()
    }

    /// The topmost window at a point. A fixed-size fullscreen window's backdrop
    /// covers the rest of the output: points there hit nothing.
    pub fn window_at(&self, x: i32, y: i32) -> Option<WindowId> {
        if self.fullscreen_backdrop().is_some_and(|b| b.contains(x, y)) {
            let f = self.fullscreen?;
            return self.shown_rect(f).filter(|r| r.contains(x, y)).map(|_| f);
        }
        // A cut-off corner falls through to what is below (M15b step 2).
        self.stacking()
            .into_iter()
            .rev()
            .find(|(w, r, _)| {
                r.contains(x, y)
                    && self
                        .shape(*w, 1.0)
                        .is_none_or(|shape| shape.contains_logical(x, y, 1.0))
            })
            .map(|(w, _, _)| w)
    }

    /// Where the window is drawn: fullscreen and maximized windows cover the output
    /// (a fixed-size fullscreen window is centered at its size), others are at their
    /// tile or floating rectangle.
    pub fn shown_rect(&self, window: WindowId) -> Option<Rect> {
        let state = self.windows.get(&window)?;
        if self.fullscreen == Some(window) {
            let limits = state.limits;
            return Some(if limits.is_fixed() {
                let (w, h) = limits.min;
                Rect::new(
                    self.output.x + (self.output.w - w).div_euclid(2),
                    self.output.y + (self.output.h - h).div_euclid(2),
                    w,
                    h,
                )
            } else {
                self.output
            });
        }
        let cell = self.cell(window)?;
        Some(if self.gapped(window) {
            self.inset(cell)
        } else {
            cell
        })
    }

    /// Behind a fixed-size fullscreen window, an opaque backdrop covers the output.
    pub fn fullscreen_backdrop(&self) -> Option<Rect> {
        let f = self.fullscreen?;
        self.windows
            .get(&f)?
            .limits
            .is_fixed()
            .then_some(self.output)
    }

    /// Every placed window in drawing order, bottom first: tiled, maximized tiled
    /// (focused last), floating by stacking order (those kept on top last), then the
    /// fullscreen window.
    pub fn stacking(&self) -> Vec<(WindowId, Rect, Layer)> {
        let fullscreen = self.fullscreen;
        let maximized = |w: &WindowId| self.windows.get(w).is_some_and(|s| s.maximized_tiled);
        let mut out: Vec<(WindowId, Rect, Layer)> = self
            .tree
            .rects()
            .into_iter()
            .filter(|(w, _)| Some(*w) != fullscreen && !maximized(w))
            .map(|(w, r)| (w, self.inset(r), Layer::Tiled))
            .collect();
        let mut maxed: Vec<(WindowId, Rect)> = self
            .tree
            .rects()
            .into_iter()
            .filter(|(w, _)| Some(*w) != fullscreen && maximized(w))
            .collect();
        maxed.sort_by_key(|(w, _)| Some(*w) == self.focused);
        out.extend(
            maxed
                .into_iter()
                .map(|(w, _)| (w, self.inset(self.area), Layer::Maximized)),
        );
        // Those kept on top after the others, each group in its own order.
        let (kept, others): (Vec<_>, Vec<_>) = self
            .floating
            .rects()
            .into_iter()
            .partition(|(w, _)| self.is_on_top(*w));
        out.extend(
            others
                .into_iter()
                .chain(kept)
                .filter(|(w, _)| Some(*w) != fullscreen)
                .map(|(w, r)| {
                    let r = if self.gapped(w) { self.inset(r) } else { r };
                    (w, r, Layer::Floating)
                }),
        );
        if let Some(f) = fullscreen
            && let Some(rect) = self.shown_rect(f)
        {
            out.push((f, rect, Layer::Fullscreen));
        }
        out
    }

    pub fn fullscreen(&self) -> Option<WindowId> {
        self.fullscreen
    }

    /// Whether a window is kept on top of the other floating ones: itself, or as a dialog
    /// of a window that is.
    pub fn is_on_top(&self, window: WindowId) -> bool {
        let mut at = Some(window);
        // Parents never form a ring for long; bounded anyway.
        for _ in 0..=self.windows.len() {
            let Some(state) = at.and_then(|w| self.windows.get(&w)) else {
                return false;
            };
            if state.on_top {
                return true;
            }
            at = state.parent;
        }
        false
    }

    /// Whether "Keep on top" means something for the window now: it floats (snapped and
    /// maximized too) and is neither fullscreen nor put away.
    pub fn can_be_on_top(&self, window: WindowId) -> bool {
        self.windows
            .get(&window)
            .is_some_and(|s| s.mode() == Mode::Floating && s.minimized.is_none() && !s.lifted)
            && self.fullscreen != Some(window)
    }

    /// Keeps a floating window on top of the others, or no longer. Returns whether that
    /// changed; nothing for a tile or a fullscreen window.
    pub fn set_on_top(&mut self, window: WindowId, on: bool) -> bool {
        if !self.can_be_on_top(window) {
            return false;
        }
        let Some(state) = self.windows.get_mut(&window) else {
            return false;
        };
        let changed = state.on_top != on;
        state.on_top = on;
        changed
    }

    /// Whether the window can be maximized at all (a fixed-size one cannot).
    pub fn can_maximize(&self, window: WindowId) -> bool {
        self.windows
            .get(&window)
            .is_some_and(|s| !s.limits.is_fixed() && s.minimized.is_none())
    }

    /// The zone a floating window is snapped to.
    pub fn snapped_zone(&self, window: WindowId) -> Option<ZoneId> {
        let state = self.windows.get(&window)?;
        (state.mode() == Mode::Floating).then_some(state.snap?.zone)
    }

    /// Maximized: tiled and maximized, or snapped to a maximized zone.
    pub fn is_maximized(&self, window: WindowId) -> bool {
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        (state.maximized_tiled && state.mode() == Mode::Tiled)
            || self
                .snapped_zone(window)
                .and_then(|z| self.zones.get(z))
                .is_some_and(|z| z.maximized)
    }

    /// What the window's configure should say: the client's size is its rectangle
    /// minus its decorations.
    pub fn presentation(&self, window: WindowId) -> Option<Presentation> {
        let state = self.windows.get(&window)?;
        let decoration = self.decoration(window);
        let size = |r: Rect| Some(decoration.client_size((r.w, r.h)));
        let plain = Presentation {
            size: None,
            tiled: Edges::default(),
            maximized: false,
            fullscreen: false,
        };
        if self.fullscreen == Some(window) {
            return Some(Presentation {
                size: size(self.output),
                fullscreen: true,
                ..plain
            });
        }
        if self.is_maximized(window) {
            return Some(Presentation {
                // The usable area through the gaps (13 on every side, owner M18a).
                size: size(self.inset(self.area)),
                maximized: true,
                ..plain
            });
        }
        // The visible rectangle (through the gaps for tiles and snapped windows).
        let rect = self.shown_rect(window);
        Some(match state.mode() {
            Mode::Tiled => Presentation {
                size: rect.and_then(size),
                tiled: Edges::ALL,
                ..plain
            },
            // A lifted tile keeps a tile's states (owner, 2026-12-19): the lift sends
            // its client nothing new.
            Mode::Floating if state.lifted => Presentation {
                size: rect.and_then(size),
                tiled: Edges::ALL,
                ..plain
            },
            Mode::Floating => Presentation {
                size: rect.and_then(size),
                tiled: self
                    .snapped_zone(window)
                    .and_then(|z| self.zones.get(z))
                    .map(|z| z.output_edges())
                    .unwrap_or_default(),
                ..plain
            },
        })
    }

    /// Snaps a window to a zone. A tiled window floats first (its tile becomes the
    /// pre-snap rectangle). Fixed-size windows never snap. Returns false if nothing
    /// happened.
    pub fn snap(&mut self, window: WindowId, zone: ZoneId) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        let Some(rect) = self.zone_rect(zone) else {
            return false;
        };
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        if state.limits.is_fixed() {
            return false;
        }
        if state.mode() == Mode::Tiled {
            self.float_in_place(window);
        }
        let Some(current) = self.floating.rect_of(window) else {
            return false;
        };
        let state = self.windows.get_mut(&window).expect("checked above");
        let restore = state.snap.map_or(current, |s| s.restore);
        state.snap = Some(Snapped { zone, restore });
        self.floating.set_rect(window, rect);
        true
    }

    /// Unsnaps a window back to its pre-snap rectangle. Returns false if it was not
    /// snapped.
    pub fn unsnap_restore(&mut self, window: WindowId) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        if self.mode(window) != Some(Mode::Floating) {
            return false;
        }
        let Some(snap) = self.windows.get_mut(&window).and_then(|s| s.snap.take()) else {
            return false;
        };
        self.set_floating_rect(window, snap.restore);
        true
    }

    /// A drag pulls a snapped window out of its zone: it takes its pre-snap size, and
    /// the point where it was grabbed stays at the same relative position in the
    /// window, now under the pointer. Returns the new rectangle, or None if the window
    /// was not snapped.
    pub fn unsnap_for_drag(
        &mut self,
        window: WindowId,
        grabbed: (i32, i32),
        pointer: (i32, i32),
    ) -> Option<Rect> {
        if self.is_minimized(window) {
            return None;
        }
        let snap = self
            .snapped_zone(window)
            .and(self.windows.get(&window)?.snap)?;
        let current = self.floating.rect_of(window)?;
        let (w, h) = (snap.restore.w, snap.restore.h);
        let fraction = |pos: i32, start: i32, len: i32| (pos - start) as f64 / len.max(1) as f64;
        let x = pointer.0 - (fraction(grabbed.0, current.x, current.w) * w as f64).round() as i32;
        let y = pointer.1 - (fraction(grabbed.1, current.y, current.h) * h as f64).round() as i32;
        // A mouse drag: the grab point stays under the pointer, also above the top.
        self.drag_floating_rect(window, Rect::new(x, y, w, h))
    }

    /// mod+Y/U/B/N: snaps straight to `zone` from any state (a tiled window floats
    /// first; the pre-snap rectangle is kept as for other snaps). A fullscreen window
    /// ignores it, and so does a window already in `zone`.
    pub fn snap_quarter(&mut self, window: WindowId, zone: ZoneId) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        if self.fullscreen == Some(window) || self.snapped_zone(window) == Some(zone) {
            return false;
        }
        let Some(state) = self.windows.get_mut(&window) else {
            return false;
        };
        if state.limits.is_fixed() || self.zones.get(zone).is_none() {
            return false;
        }
        // A maximized tiled window leaves its maximize as it floats.
        state.maximized_tiled = false;
        self.snap(window, zone)
    }

    /// mod+arrow, by the state table (snap::snap_step). Maximize on a tiled window
    /// keeps its leaf; other zones float a tiled window first.
    pub fn snap_key(&mut self, window: WindowId, key: Direction) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        if state.limits.is_fixed() {
            return false;
        }
        let tiled = state.mode() == Mode::Tiled;
        let current = if tiled {
            state
                .maximized_tiled
                .then(|| self.zones_maximized())
                .flatten()
        } else {
            state.snap.map(|s| s.zone)
        };
        match snap_step(current, key) {
            SnapStep::To(zone) => {
                let maximized = self.zones.get(zone).is_some_and(|z| z.maximized);
                if tiled && maximized {
                    self.windows
                        .get_mut(&window)
                        .expect("checked")
                        .maximized_tiled = true;
                    true
                } else {
                    self.snap(window, zone)
                }
            }
            SnapStep::Restore if tiled => {
                let state = self.windows.get_mut(&window).expect("checked");
                std::mem::replace(&mut state.maximized_tiled, false)
            }
            SnapStep::Restore => self.unsnap_restore(window),
            SnapStep::Nothing => false,
        }
    }

    /// The id of the maximized (whole-output) zone.
    fn zones_maximized(&self) -> Option<ZoneId> {
        [ZoneId::FULL]
            .into_iter()
            .find(|z| self.zones.get(*z).is_some_and(|z| z.maximized))
    }

    /// Client set_maximized / unset_maximized. A tiled window keeps its leaf; a
    /// floating one snaps to the maximized zone. Fixed-size windows never maximize.
    pub fn set_maximized(&mut self, window: WindowId, maximized: bool) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        let tiled = state.mode() == Mode::Tiled;
        if maximized {
            if state.limits.is_fixed() {
                return false;
            }
            if tiled {
                self.windows
                    .get_mut(&window)
                    .expect("checked")
                    .maximized_tiled = true;
                return true;
            }
            return self.zones_maximized().is_some_and(|z| self.snap(window, z));
        }
        if tiled {
            let state = self.windows.get_mut(&window).expect("checked");
            return std::mem::replace(&mut state.maximized_tiled, false);
        }
        if self.is_maximized(window) {
            return self.unsnap_restore(window);
        }
        false
    }

    /// Client set_fullscreen / unset_fullscreen. One fullscreen window per monitor: a
    /// new one replaces the old, which keeps its previous state. A window that goes
    /// fullscreen gets focus.
    pub fn set_fullscreen(&mut self, window: WindowId, fullscreen: bool) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        if !self.contains(window) {
            return false;
        }
        if fullscreen {
            self.fullscreen = Some(window);
            self.focus(window);
            true
        } else if self.fullscreen == Some(window) {
            self.fullscreen = None;
            true
        } else {
            false
        }
    }

    /// The window in `direction` from `window`. From a tile (owner, 2026-12-19, R4):
    /// only tiles count, the one touching it that way (the most recently focused of
    /// several), wrapping to the far side at the usable area's edge
    /// (`geometry::tile_in_direction`). From a floating window (mod+arrows snap those, so
    /// only tests ask): every window by geometry (`geometry::pick_in_direction`).
    pub fn neighbour(&self, window: WindowId, direction: Direction) -> Option<WindowId> {
        if self.mode(window) == Some(Mode::Tiled) {
            let from = self.tree.rect_of(window)?;
            let tiles = self.tiled_rects().into_iter().filter(|(w, _)| *w != window);
            return tile_in_direction(from, self.area, tiles, direction, |w| self.recency(w));
        }
        let from = self.rect_of(window)?;
        let candidates = self
            .tiled_rects()
            .into_iter()
            .chain(self.floating_rects())
            .filter(|(w, _)| *w != window);
        pick_in_direction(from, candidates, direction, |w| self.recency(w))
    }

    /// `neighbour` from a tile without the wrap at the usable area's edge (several
    /// monitors, M1.4: past the edge lies another monitor): only a tile touching it
    /// that way. `tile_in_direction` with the tile's own cell as the "area" never
    /// wraps.
    pub fn touching_tile(&self, window: WindowId, direction: Direction) -> Option<WindowId> {
        if self.mode(window) != Some(Mode::Tiled) {
            return None;
        }
        let from = self.tree.rect_of(window)?;
        let tiles = self.tiled_rects().into_iter().filter(|(w, _)| *w != window);
        tile_in_direction(from, from, tiles, direction, |w| self.recency(w))
    }

    /// The tile reached entering this monitor moving `direction` (M1.4): among the
    /// tiles touching the usable area's far edge (moving right: its left edge), those
    /// sharing `span` (on the other axis, this monitor's coordinates) if any, else all
    /// of them; the most recently focused, then the topmost or leftmost.
    pub fn entry_tile(&self, direction: Direction, span: (i32, i32)) -> Option<WindowId> {
        let area = self.area;
        let horizontal = matches!(direction, Direction::Left | Direction::Right);
        let edge: Vec<(WindowId, Rect)> = self
            .tiled_rects()
            .into_iter()
            .filter(|(_, r)| r.w > 0 && r.h > 0)
            .filter(|(_, r)| match direction {
                Direction::Right => r.x == area.x,
                Direction::Left => r.right() == area.right(),
                Direction::Down => r.y == area.y,
                Direction::Up => r.bottom() == area.bottom(),
            })
            .collect();
        let shares = |r: &Rect| {
            if horizontal {
                r.y < span.1 && span.0 < r.bottom()
            } else {
                r.x < span.1 && span.0 < r.right()
            }
        };
        let pick = |only_sharing: bool| {
            edge.iter()
                .filter(|(_, r)| !only_sharing || shares(r))
                .max_by_key(|(w, r)| {
                    let position = if horizontal { r.y } else { r.x };
                    (self.recency(*w), std::cmp::Reverse(position))
                })
                .map(|(w, _)| *w)
        };
        pick(true).or_else(|| pick(false))
    }

    /// mod+J (owner, 2026-12-19, Hyprland's togglesplit): the split the focused tile
    /// shows next to (`BspTree::shown_parent`) turns the other way, side by side or
    /// stacked, keeping its children and ratio. Not for a floating or fullscreen
    /// window, nor a tile alone. Returns whether the tree changed.
    pub fn toggle_split(&mut self) -> bool {
        let Some(focused) = self
            .focused
            .filter(|w| self.mode(*w) == Some(Mode::Tiled) && self.fullscreen != Some(*w))
        else {
            return false;
        };
        match self.tree.shown_parent(focused) {
            Some(parent) => self.tree.flip_split(&parent.path),
            None => false,
        }
    }

    /// mod+Shift+arrows (owner, 2026-12-19, R3: Hyprland's movewindow). The focused
    /// tile, not fullscreen:
    /// 1. If the split it shows next to (`BspTree::shown_parent`) divides across the
    ///    move and its other side is one tile, the two exchange places (the tree is
    ///    unchanged but for the order).
    /// 2. Else the point 1 px beyond the middle of its cell's edge that way: outside the
    ///    usable area nothing happens (Q4); otherwise the window leaves its leaf (its
    ///    sibling takes the space) and splits the tile whose cell then contains that
    ///    point by the insertion rule, the point standing in for the pointer.
    ///
    /// Never refused for size, never floats; focus stays on it. Returns whether the
    /// tree changed.
    pub fn move_focused_tile(&mut self, direction: Direction) -> bool {
        let Some(focused) = self
            .focused
            .filter(|w| self.mode(*w) == Some(Mode::Tiled) && self.fullscreen != Some(*w))
        else {
            return false;
        };
        let Some(cell) = self.tree.rect_of(focused) else {
            return false;
        };
        if let Some(parent) = self.tree.shown_parent(focused) {
            let across = match direction {
                Direction::Left => parent.side_by_side && parent.window_second,
                Direction::Right => parent.side_by_side && !parent.window_second,
                Direction::Up => !parent.side_by_side && parent.window_second,
                Direction::Down => !parent.side_by_side && !parent.window_second,
            };
            if across && parent.other_tiles == 1 {
                return self.tree.swap_children(&parent.path);
            }
        }
        let point = match direction {
            Direction::Left => (cell.x - 1, cell.y + cell.h / 2),
            Direction::Right => (cell.right(), cell.y + cell.h / 2),
            Direction::Up => (cell.x + cell.w / 2, cell.y - 1),
            Direction::Down => (cell.x + cell.w / 2, cell.bottom()),
        };
        if !self.area.contains(point.0, point.1) {
            return false;
        }
        self.tree.remove_returning_sibling(focused);
        let target = self.tile_for_point(point.0, point.1);
        self.insert_tile(focused, target, Some(point));
        true
    }

    fn set_own_mode(&mut self, window: WindowId, mode: Mode) {
        if let Some(state) = self.windows.get_mut(&window) {
            if state.own_mode != mode {
                state.lifted = false;
            }
            state.own_mode = mode;
            let effective = state.mode();
            self.tree.set_mode(window, effective);
        }
    }

    /// mod+F. A tiled window floats at its last floating rectangle (or, the first time,
    /// where its tile is); a floating window returns to its leaf, or, if the user moved
    /// it since it floated or its leaf cannot hold it, is tiled at its centre by the
    /// insertion rule (owner, 2026-12-16 and 2026-12-19, R6). Does nothing on a
    /// forced-floating window.
    pub fn toggle(&mut self, window: WindowId) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        if state.forced {
            return false;
        }
        match state.mode() {
            Mode::Tiled => {
                // A remembered zone wins over the last floating rectangle.
                let zone_rect = state.snap.and_then(|s| self.zone_rect(s.zone));
                // A tile floats from its visible (inset) rectangle: nothing jumps.
                let rect = zone_rect
                    .or(state.last_floating.map(non_empty))
                    .or_else(|| self.tree.rect_of(window).map(|r| non_empty(self.inset(r))));
                self.windows
                    .get_mut(&window)
                    .expect("checked")
                    .maximized_tiled = false;
                self.set_own_mode(window, Mode::Floating);
                if let Some(rect) = rect {
                    self.floating.insert_at(window, rect);
                }
            }
            Mode::Floating => {
                // Owner, 2026-12-19 (R6): back to its leaf unless the user moved it
                // since it floated or its leaf cannot hold it (under its client's own
                // minimum, often a placeholder deep in a chain opened while the default
                // mode was floating); then at its centre by the insertion rule. A leaf
                // merely under the 233 x 144 minimum tile is used (with R2 such tiles
                // are ordinary), so floating and tiling again is lossless. Never
                // refused for room.
                let moved = state.moved;
                let mut leaf = self.clone();
                leaf.tile(window);
                if !moved && leaf.holds_client_minimum(window) {
                    *self = leaf;
                    return true;
                }
                if let Some(rect) = self.floating.rect_of(window)
                    && self.tile_at_centre(window, rect)
                {
                    return true;
                }
                *self = leaf;
                return true;
            }
        }
        true
    }

    /// Tiles floating `window` (now at `rect`) by the insertion rule at its centre (the
    /// cell there, its aspect, the centre's half, 50:50). Returns false, changing
    /// nothing, only for a window that cannot tile (forced, or not floating).
    fn tile_at_centre(&mut self, window: WindowId, rect: Rect) -> bool {
        let centre = (rect.x + rect.w / 2, rect.y + rect.h / 2);
        self.tile_at_point(window, centre, rect)
    }

    /// Tiles floating `window` (now at `rect`) by the drop rules at `at`; see
    /// `tile_at_centre`.
    fn tile_at_point(&mut self, window: WindowId, at: (i32, i32), rect: Rect) -> bool {
        // An empty origin: never "home", so the old leaf does not win.
        let Some(mut plan) = self.plan_drop(window, Some(at), Rect::new(0, 0, 0, 0)) else {
            return false;
        };
        // mod+F floats it here again later (`plan_drop` kept the older rectangle).
        if let Some(state) = plan.windows.get_mut(&window) {
            state.last_floating = Some(rect);
        }
        *self = plan;
        true
    }

    /// The user moved `window` (a drag ended, a keyboard move): see `moved`.
    pub fn note_moved(&mut self, window: WindowId) {
        if self.mode(window) == Some(Mode::Floating)
            && let Some(state) = self.windows.get_mut(&window)
        {
            state.moved = true;
        }
    }

    /// Returns a non-forced floating window to its leaf, remembering its rectangle.
    fn tile(&mut self, window: WindowId) {
        if let Some(rect) = self.floating.rect_of(window)
            && let Some(state) = self.windows.get_mut(&window)
        {
            state.last_floating = Some(rect);
        }
        if let Some(state) = self.windows.get_mut(&window) {
            state.moved = false;
        }
        self.floating.remove(window);
        self.set_own_mode(window, Mode::Tiled);
    }

    /// Where a dragged tile released at `pointer` goes (owner, M19c; docs/plan.md,
    /// "M19c rules" and "Layout switch sets the default; dragged tiles stay tiled"),
    /// worked out on a copy of the layout: inside `origin` (its visible rectangle at
    /// the press) it returns to its own leaf; over another tile's cell (a gap counts)
    /// it is inserted there by the dwindle rule (`insert_tile`; owner, 2026-12-19, R5);
    /// anywhere else (outside the usable area, or `pointer` None: over a layer surface
    /// above the windows such as the dock) it returns to its own leaf, which it kept as
    /// a placeholder while it floated (owner, 2026-12-19: a dragged tile stays tiled).
    /// None: the window stays floating (it is forced, or it is not floating).
    fn plan_drop(
        &self,
        window: WindowId,
        pointer: Option<(i32, i32)>,
        origin: Rect,
    ) -> Option<MonitorLayout> {
        #[cfg(test)]
        if self.no_drop_rule {
            return None;
        }
        let state = self.windows.get(&window)?;
        if state.forced || state.mode() != Mode::Floating {
            return None;
        }
        // The drag was a tiling operation: the window's last floating rectangle (for a
        // later mod+F) stays what it was before the drag.
        let last_floating = state.last_floating;
        let mut plan = self.clone();
        let home = pointer.is_some_and(|(x, y)| {
            (origin.x..origin.x + origin.w).contains(&x)
                && (origin.y..origin.y + origin.h).contains(&y)
        });
        let keep_last = |plan: &mut MonitorLayout| {
            if let Some(state) = plan.windows.get_mut(&window) {
                state.last_floating = last_floating;
            }
        };
        // The tile whose cell is under the pointer (never the dragged window: it
        // floats, its placeholder takes no space).
        let over_tile = pointer.is_some_and(|(x, y)| self.tile_at(x, y).is_some());
        #[cfg(test)]
        let over_tile = over_tile || self.old_drops;
        if home || !over_tile {
            plan.tile(window);
            keep_last(&mut plan);
            return Some(plan);
        }
        // Out of its leaf (a placeholder takes no space, so no tile moves), then in
        // again by the insertion rule (owner, 2026-12-19, R5): the cell under the
        // pointer, its aspect, the pointer's half. (Old replays: else the nearest
        // cell, or with no pointer the most recently focused tile.)
        plan.tile(window);
        plan.tree.remove_returning_sibling(window);
        plan.insert_at_point(window, pointer);
        if plan.mode(window) != Some(Mode::Tiled) {
            return None;
        }
        keep_last(&mut plan);
        Some(plan)
    }

    /// What a dragged tile released at `pointer` would show: the drop preview.
    pub fn drop_preview(
        &self,
        window: WindowId,
        pointer: Option<(i32, i32)>,
        origin: Rect,
    ) -> Option<Gapped> {
        let plan = self.plan_drop(window, pointer, origin)?;
        Some(Gapped {
            cell: plan.tree.rect_of(window)?,
            usable: self.area,
            gaps: self.gaps,
        })
    }

    /// Releases a dragged tile at `pointer` (see `plan_drop`). Returns whether it was
    /// tiled; if not, nothing changed.
    pub fn drop_tile(
        &mut self,
        window: WindowId,
        pointer: Option<(i32, i32)>,
        origin: Rect,
    ) -> bool {
        match self.plan_drop(window, pointer, origin) {
            Some(plan) => {
                *self = plan;
                true
            }
            None => false,
        }
    }

    /// Whether `window` is minimized.
    pub fn is_minimized(&self, window: WindowId) -> bool {
        self.windows
            .get(&window)
            .is_some_and(|s| s.minimized.is_some())
    }

    /// The most recently focused window that is not minimized.
    fn most_recent_shown(&self) -> Option<WindowId> {
        self.history
            .iter()
            .rev()
            .copied()
            .find(|w| !self.is_minimized(*w))
    }

    /// Minimizes a window (docs/plan.md, "Usable desktop", decision 6): a tile's leaf
    /// becomes a placeholder (its sibling takes the space), a floating window leaves
    /// the stack; it ends fullscreen first. Focus goes to the most recently focused
    /// window still shown. Returns false if it was minimized already or is unknown.
    pub fn minimize(&mut self, window: WindowId) -> bool {
        let Some(state) = self.windows.get(&window) else {
            return false;
        };
        if state.minimized.is_some() {
            return false;
        }
        if self.fullscreen == Some(window) {
            self.set_fullscreen(window, false);
        }
        let state = self.windows.get(&window).expect("checked");
        let restore = match state.mode() {
            Mode::Tiled => Restore::Tile,
            Mode::Floating => Restore::Float(self.floating.rect_of(window)),
        };
        self.windows.get_mut(&window).expect("checked").minimized = Some(restore);
        self.tree.set_mode(window, Mode::Floating);
        self.floating.remove(window);
        if self.focused == Some(window) {
            self.focused = None;
            if let Some(next) = self.most_recent_shown() {
                self.focus(next);
            }
        }
        true
    }

    /// Restores a minimized window and focuses it. A tile goes to the tile under
    /// `pointer` by the insertion rule when the pointer is over one, otherwise back to
    /// its own leaf. A floating window returns to its rectangle. Returns false if it was not
    /// minimized.
    pub fn restore(&mut self, window: WindowId, pointer: Option<(i32, i32)>) -> bool {
        let Some(restore) = self
            .windows
            .get_mut(&window)
            .and_then(|s| s.minimized.take())
        else {
            return false;
        };
        let mode = self.windows.get(&window).expect("known").mode();
        self.tree.set_mode(window, mode);
        // By the mode it has now: it may have become forced or unforced meanwhile. A
        // tile with the pointer over a tile goes there by the insertion rule (the cell
        // under the pointer, its aspect, the pointer's half); else to its own leaf. It
        // never floats for room (owner, 2026-12-19, R2).
        if mode == Mode::Tiled
            && let Some((x, y)) = pointer
            && self.tile_at(x, y).is_some()
        {
            self.tree.remove_returning_sibling(window);
            let target = self.tile_at(x, y);
            self.insert_tile(window, target, Some((x, y)));
        }
        if self.mode(window) == Some(Mode::Floating) && !self.floating.contains(window) {
            // A snapped window returns to its zone as it is now (the area may have
            // changed while it was minimized); else its rectangle from before.
            let state = self.windows.get(&window).expect("known");
            let saved = match restore {
                Restore::Float(rect) => rect,
                Restore::Tile => None,
            };
            // An unsnapped window is never restored empty: a tile floated from a
            // degenerate area (a 1 px high usable area split in two gives a tile 0 px
            // high) could not be kept visible otherwise.
            let unsnapped = saved
                .or(state.last_floating)
                .map(|r| Rect::new(r.x, r.y, r.w.max(1), r.h.max(1)));
            let rect = state
                .snap
                .and_then(|z| self.zone_rect(z.zone))
                .or(unsnapped);
            if let Some(rect) = rect {
                self.floating.insert_at(window, rect);
            }
        }
        self.focus(window);
        true
    }

    /// Floats a tiled window where its tile is (a drag or keyboard move on a tiled
    /// window). Returns false if it was not tiled.
    pub fn float_in_place(&mut self, window: WindowId) -> bool {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return false;
        }
        if self.mode(window) != Some(Mode::Tiled) {
            return false;
        }
        // From its visible (inset) rectangle, so the window does not jump (M15b).
        let Some(rect) = self.tree.rect_of(window).map(|r| non_empty(self.inset(r))) else {
            return false;
        };
        if let Some(state) = self.windows.get_mut(&window) {
            state.maximized_tiled = false;
            state.snap = None;
        }
        self.set_own_mode(window, Mode::Floating);
        self.floating.insert_at(window, rect);
        true
    }

    /// Marks a tile floated for a mouse move as lifted, or not (owner, 2026-12-19): see
    /// `WindowState::lifted`. Only a floating window that is not forced can be lifted.
    pub fn set_lifted(&mut self, window: WindowId, lifted: bool) {
        if let Some(state) = self.windows.get_mut(&window) {
            state.lifted = lifted && state.mode() == Mode::Floating && !state.forced;
        }
    }

    /// Whether the window is a lifted tile (see `set_lifted`).
    pub fn is_lifted(&self, window: WindowId) -> bool {
        self.windows.get(&window).is_some_and(|s| s.lifted)
    }

    /// mod+Shift+F: every tiled window floats at its current tile, or in its zone if
    /// it was snapped before tile-all.
    pub fn float_all(&mut self) {
        let tiles = self.tree.rects();
        for (window, tile) in tiles {
            let state = self
                .windows
                .get_mut(&window)
                .expect("every leaf is a window");
            state.maximized_tiled = false;
            let zone = state.snap.map(|s| s.zone);
            let rect = zone
                .and_then(|z| self.zone_rect(z))
                .unwrap_or(non_empty(self.inset(tile)));
            self.set_own_mode(window, Mode::Floating);
            self.floating.insert_at(window, rect);
        }
        if let Some(focused) = self.focused {
            self.floating.raise(focused);
        }
    }

    /// mod+Shift+T: every floating window that is not forced (and not minimized)
    /// returns to its leaf: lossless, and nothing is refused for room (owner,
    /// 2026-12-19, R2: no minimum at insertion).
    pub fn tile_all(&mut self) {
        let floating: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, s)| s.mode() == Mode::Floating && !s.forced && s.minimized.is_none())
            .map(|(w, _)| *w)
            .collect();
        for window in floating {
            self.tile(window);
        }
    }

    /// Updates whether a window is forced floating (checked on every commit). A
    /// window that becomes forced floats centered over its parent (or the output) at
    /// its current size; one that stops being forced follows its own mode again.
    /// Returns true if anything changed.
    pub fn set_forced(&mut self, window: WindowId, forced: bool, parent: Option<WindowId>) -> bool {
        let parent = parent.filter(|p| *p != window && self.contains(*p));
        let Some(state) = self.windows.get_mut(&window) else {
            return false;
        };
        let parent_changed = state.parent != parent;
        state.parent = parent;
        if state.forced == forced {
            return parent_changed;
        }
        let before = state.mode();
        state.forced = forced;
        let after = state.mode();
        let limits = state.outer_limits();
        if before == after {
            return true;
        }
        match after {
            Mode::Floating => {
                // Forced windows are centered: a zone remembered from before tile-all
                // no longer applies.
                if let Some(state) = self.windows.get_mut(&window) {
                    state.snap = None;
                }
                let tile = self.tree.rect_of(window);
                self.tree.set_mode(window, Mode::Floating);
                if let Some(tile) = tile {
                    let hint = InsertHint {
                        next_to: None,
                        size: (tile.w, tile.h),
                        center_over: Some(
                            parent.and_then(|p| self.rect_of(p)).unwrap_or(self.area),
                        ),
                        limits,
                    };
                    self.floating.insert(window, &hint);
                }
            }
            Mode::Tiled => self.tile(window),
        }
        true
    }

    /// Sets a floating window's rectangle (drag, resize, client-chosen size): the size
    /// is clamped to the window's limits, the position by the visibility rule. A
    /// snapped window stops being snapped.
    pub fn set_floating_rect(&mut self, window: WindowId, rect: Rect) -> Option<Rect> {
        self.place_floating(window, rect, false)
    }

    /// As `set_floating_rect`, for a mouse drag (move or resize): the top edge may go
    /// above the usable area; only the visibility rule holds (owner, 2026-12-10).
    pub fn drag_floating_rect(&mut self, window: WindowId, rect: Rect) -> Option<Rect> {
        self.place_floating(window, rect, true)
    }

    fn place_floating(&mut self, window: WindowId, rect: Rect, dragged: bool) -> Option<Rect> {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return None;
        }
        let state = self.windows.get_mut(&window)?;
        if state.mode() == Mode::Floating {
            state.snap = None;
        }
        let limits = state.outer_limits();
        // A lifted tile keeps its tile's size (it may be under the client's minimum;
        // owner, 2026-12-19: the lift changes nothing for its client).
        let (w, h) = if state.lifted {
            (rect.w, rect.h)
        } else {
            limits.clamp((rect.w, rect.h))
        };
        let rect = Rect::new(rect.x, rect.y, w, h);
        #[cfg(test)]
        let dragged = dragged && !self.strict_top;
        if dragged {
            self.floating.drag_rect(window, rect)
        } else {
            self.floating.set_rect(window, rect)
        }
    }

    /// Keyboard move by (dx, dy). A tiled window is floated in place first.
    pub fn move_by(&mut self, window: WindowId, dx: i32, dy: i32) -> Option<Rect> {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return None;
        }
        self.float_in_place(window);
        let r = self.floating.rect_of(window)?;
        let moved = self.set_floating_rect(window, Rect::new(r.x + dx, r.y + dy, r.w, r.h));
        self.note_moved(window);
        moved
    }

    /// Keyboard resize by (dw, dh). A floating window keeps its top-left corner. A tiled
    /// window (owner, 2026-12-19, R7) keeps the meaning (positive: wider, taller): the
    /// divider on its right (dw) or bottom (dh) edge moves; where that edge lies on the
    /// usable area's boundary, the left or top divider moves instead, the other way; the
    /// window's other divider on that axis is held (`Pull`). Nothing only when both edges
    /// of the axis lie on the boundary.
    pub fn resize_by(&mut self, window: WindowId, dw: i32, dh: i32) -> Option<Rect> {
        // A minimized window is left alone until it is restored.
        if self.is_minimized(window) {
            return None;
        }
        if self.mode(window) == Some(Mode::Tiled) {
            for (far, near, delta) in [(Side::Right, Side::Left, dw), (Side::Bottom, Side::Top, dh)]
            {
                if delta == 0 {
                    continue;
                }
                if let Some(pull) = self.pull(window, far, near) {
                    self.move_divider(&pull, pull.start + delta);
                } else if let Some(pull) = self.pull(window, near, far) {
                    self.move_divider(&pull, pull.start - delta);
                }
            }
            return self.rect_of(window);
        }
        let r = self.floating.rect_of(window)?;
        self.set_floating_rect(window, Rect::new(r.x, r.y, r.w + dw, r.h + dh))
    }

    /// The divider on `window`'s `side` edge, holding the one on its `other` edge when
    /// that lies inside it. None on the usable area's boundary.
    fn pull(&self, window: WindowId, side: Side, other: Side) -> Option<Pull> {
        let (handle, start) = self.tree.edge_split(window, side)?;
        let hold = self
            .tree
            .edge_split(window, other)
            .filter(|(inner, _)| inner.inside(&handle))
            .and_then(|(inner, _)| Some((inner.clone(), self.tree.split_position(&inner)?)));
        Some(Pull {
            handle,
            start,
            hold,
        })
    }

    /// Starts a mouse resize of a tiled window from `edges` (the press's quadrant, or a
    /// decoration zone; owner, 2026-12-19, R7): the dividers on those edges; an edge on
    /// the usable area's boundary pulls the opposite divider instead, which follows the
    /// pointer. None if nothing can move.
    pub fn begin_tiled_resize(&self, window: WindowId, edges: Edges) -> Option<TiledResize> {
        let pick = |want: Option<(Side, Side)>| {
            let (side, other) = want?;
            self.pull(window, side, other)
                .or_else(|| self.pull(window, other, side))
        };
        let horizontal = pick(if edges.left {
            Some((Side::Left, Side::Right))
        } else if edges.right {
            Some((Side::Right, Side::Left))
        } else {
            None
        });
        let vertical = pick(if edges.top {
            Some((Side::Top, Side::Bottom))
        } else if edges.bottom {
            Some((Side::Bottom, Side::Top))
        } else {
            None
        });
        (horizontal.is_some() || vertical.is_some()).then_some(TiledResize {
            horizontal,
            vertical,
        })
    }

    /// Applies a mouse resize of a tiled window: each divider moves by the pointer's
    /// offset since the press. Returns whether any ratio changed.
    pub fn drag_tiled_resize(&mut self, resize: &TiledResize, dx: i32, dy: i32) -> bool {
        let mut changed = false;
        if let Some(pull) = &resize.horizontal {
            changed |= self.move_divider(pull, pull.start + dx);
        }
        if let Some(pull) = &resize.vertical {
            changed |= self.move_divider(pull, pull.start + dy);
        }
        changed
    }

    /// Moves a pulled divider toward `want` (its first part's length).
    fn move_divider(&mut self, pull: &Pull, want: i32) -> bool {
        self.move_split_holding(&pull.handle, pull.hold.as_ref(), want)
    }

    /// Moves a divider (keyboard or mouse resize) toward `want` (its first part's
    /// length) as far as the tiles allow (owner, M19b): no tile on the shrinking side
    /// goes below MIN_TILE_SIZE, or its client's minimum plus border where that is
    /// larger, measured on the visible rectangle. A tile already smaller (a client that
    /// raised its minimum after mapping) may not get smaller. `hold`, a divider inside
    /// this one, stays at its absolute position at every step. Returns whether the
    /// divider moved.
    fn move_split_holding(
        &mut self,
        handle: &SplitHandle,
        hold: Option<&(SplitHandle, i32)>,
        want: i32,
    ) -> bool {
        let Some((now, length)) = self.tree.split_first(handle) else {
            return false;
        };
        let want = want.clamp(0, length.max(0));
        if want == now {
            return false;
        }
        // Each tile's floor: its required size, or its size now if it is smaller.
        let floors: Vec<(WindowId, i32, i32)> = self
            .tree
            .rects()
            .into_iter()
            .map(|(w, cell)| {
                let visible = self.inset(cell);
                let (rw, rh) = self.required(w, true);
                (w, rw.min(visible.w), rh.min(visible.h))
            })
            .collect();
        let holds = |layout: &Self| {
            floors.iter().all(|&(w, fw, fh)| {
                layout
                    .tree
                    .rect_of(w)
                    .map(|cell| layout.inset(cell))
                    .is_none_or(|v| v.w >= fw && v.h >= fh)
            })
        };
        let place = |layout: &mut Self, first: i32| {
            layout.tree.set_split_first(handle, first);
            if let Some((inner, at)) = hold {
                layout.tree.set_split_position(inner, *at);
            }
        };
        // Tiles shrink monotonically as the divider moves on, so the positions that
        // hold form a range from `now`: find its end toward `want`.
        let (mut good, mut bad) = (now, want);
        place(self, want);
        if holds(self) {
            good = want;
        } else {
            while (bad - good).abs() > 1 {
                let mid = good + (bad - good) / 2;
                place(self, mid);
                if holds(self) {
                    good = mid;
                } else {
                    bad = mid;
                }
            }
        }
        place(self, good);
        good != now
    }

    /// Consistency checks used by tests: every window has exactly one leaf, leaf
    /// modes match effective modes, and exactly the placed floating windows are in the
    /// stacking order, once each.
    #[cfg(test)]
    pub fn check_invariants(&self) {
        use super::{bsp::tests::check_invariants as check_tree, geometry::is_reachable};
        check_tree(&self.tree);
        let mut tree_windows = self.tree.windows();
        tree_windows.sort();
        let known: Vec<WindowId> = self.windows().collect();
        assert_eq!(tree_windows, known, "every window has exactly one leaf");
        // No minimum tile here any more (owner, 2026-12-19, R2): only dividers the user
        // moves keep it (`move_split_holding`); tiles may get small, as in Hyprland.
        let stack: Vec<WindowId> = self.floating.rects().iter().map(|(w, _)| *w).collect();
        let mut unique = stack.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            stack.len(),
            "a window is in the stacking order twice"
        );
        for (window, state) in &self.windows {
            assert_eq!(
                self.tree.mode_of(*window),
                Some(state.mode()),
                "leaf mode of {window:?}"
            );
            if state.mode() == Mode::Tiled {
                assert!(
                    !stack.contains(window),
                    "tiled {window:?} is in the stacking order"
                );
            }
        }
        for (window, rect) in self.floating.rects() {
            assert_eq!(
                self.mode(window),
                Some(Mode::Floating),
                "{window:?} in stack but not floating"
            );
            assert!(
                is_reachable(rect, self.area, self.output),
                "{window:?} at {rect:?} breaks the visibility rule"
            );
            // A mouse drag may leave a window above the usable area, past its sides
            // (inside the output) or under a panel at the bottom (owner, 2026-12-10).
        }
        match self.focused {
            Some(f) => {
                assert!(self.contains(f), "focus on an unknown window");
                assert!(!self.is_minimized(f), "focus on minimized {f:?}");
            }
            // Only windows that never had focus (opened, not mapped yet: M9e), or
            // minimized ones.
            None => assert!(
                self.windows
                    .keys()
                    .all(|w| !self.history.contains(w) || self.is_minimized(*w)),
                "windows that had focus exist but none is focused"
            ),
        }
        for (window, state) in &self.windows {
            if state.minimized.is_some() {
                assert!(
                    !stack.contains(window),
                    "minimized {window:?} is in the stacking order"
                );
            }
        }
        for (window, state) in &self.windows {
            if let (Mode::Floating, Some(snap), Some(rect)) =
                (state.mode(), state.snap, self.floating.rect_of(*window))
            {
                assert_eq!(
                    Some(rect),
                    self.zone_rect(snap.zone),
                    "{window:?} is not in its zone"
                );
            }
            if state.snap.is_some() || state.maximized_tiled {
                assert!(
                    !state.limits.is_fixed(),
                    "fixed-size {window:?} is snapped or maximized"
                );
            }
            if state.lifted {
                assert_eq!(state.mode(), Mode::Floating, "lifted {window:?} floats");
                assert!(state.snap.is_none(), "lifted {window:?} is not snapped");
            }
        }
        if let Some(f) = self.fullscreen {
            assert!(self.contains(f), "fullscreen window is unknown");
        }
        // Kept on top: after every other floating window, below a fullscreen one.
        let floating: Vec<bool> = self
            .stacking()
            .into_iter()
            .filter(|(_, _, l)| *l == Layer::Floating)
            .map(|(w, _, _)| self.is_on_top(w))
            .collect();
        assert!(
            floating.windows(2).all(|w| w[0] <= w[1]),
            "a window is above one kept on top"
        );
        // Decorations (M11b): inside the outer rectangle; the client gets the rest.
        for (window, rect, layer) in self.stacking() {
            let state = &self.windows[&window];
            let decoration = self.decoration(window);
            let plain_floating = layer == Layer::Floating && self.snapped_zone(window).is_none();
            let expected = match layer {
                Layer::Fullscreen => Decoration {
                    row: state.server_side && state.row,
                    ..Decoration::NONE
                },
                Layer::Tiled => state.tiled_decoration(),
                Layer::Floating | Layer::Maximized => state.floating_decoration(),
            };
            assert_eq!(decoration, expected, "{window:?} ({layer:?}) decorations");
            // Every edge keeps its hairline, screen edges too (owner, M18a).
            if layer != Layer::Fullscreen && decoration.border != Edges::NONE {
                assert_eq!(
                    decoration.border,
                    Edges::ALL,
                    "{window:?} ({layer:?}): a border edge is missing"
                );
            }
            // The title (M18b) sits in the bar, the slots and a margin off both ends.
            if let Some(title) = decoration.title_rect(rect) {
                let bar = decoration.bar_rect(rect).expect("a title needs a bar");
                let reserve =
                    super::decor::SLOTS * super::decor::BUTTON + super::decor::TITLE_MARGIN;
                assert!(
                    title.w > 0
                        && title.x >= bar.x + reserve
                        && title.right() <= bar.right() - reserve
                        && title.y == bar.y
                        && title.h == bar.h,
                    "{window:?}: title {title:?} outside its place in the bar {bar:?}"
                );
            }
            let inner = decoration.inner(rect);
            assert!(
                inner.x >= rect.x
                    && inner.y >= rect.y
                    && inner.right() <= rect.right().max(inner.x)
                    && inner.bottom() <= rect.bottom().max(inner.y),
                "{window:?}: client {inner:?} outside {rect:?}"
            );
            if layer != Layer::Fullscreen {
                let presentation = self.presentation(window).expect("known");
                assert_eq!(
                    presentation.size,
                    Some(decoration.client_size((rect.w, rect.h))),
                    "{window:?}: configure size is the outer size minus decorations"
                );
            }
            let zones = self.resize_zones(window);
            if !plain_floating {
                // Zones go by the cell (M18a: unchanged by the gaps).
                let rect = self.cell(window).unwrap_or(rect);
                // No zone on the output boundary; a tile none on the usable area's
                // boundary either (an edge against a panel).
                let a = match layer {
                    Layer::Tiled | Layer::Maximized => self.area,
                    _ => self.output,
                };
                assert!(
                    !(zones.left && rect.x <= a.x
                        || zones.right && rect.right() >= a.right()
                        || zones.top && rect.y <= a.y
                        || zones.bottom && rect.bottom() >= a.bottom()),
                    "{window:?}: a resize zone on the boundary of {a:?}"
                );
                // A snapped or maximized window keeps its zones against a panel.
                if layer == Layer::Floating {
                    let o = self.output;
                    assert!(
                        (zones.left || rect.x <= o.x)
                            && (zones.right || rect.right() >= o.right())
                            && (zones.top || rect.y <= o.y)
                            && (zones.bottom || rect.bottom() >= o.bottom()),
                        "{window:?}: a floating window lost a zone away from the output edge"
                    );
                }
            }
            // Everything but a fullscreen window lies inside the usable area.
            if layer != Layer::Fullscreen {
                let u = self.area;
                if matches!(layer, Layer::Tiled | Layer::Maximized)
                    || self.snapped_zone(window).is_some()
                {
                    assert!(
                        rect.x >= u.x
                            && rect.y >= u.y
                            && rect.right() <= u.right()
                            && rect.bottom() <= u.bottom(),
                        "{window:?} ({layer:?}) at {rect:?} outside the usable area {u:?}"
                    );
                }
            } else if !state.limits.is_fixed() {
                assert_eq!(rect, self.output, "fullscreen covers the whole output");
            }
        }
        // Gaps (owner, M18a): a gapped window shows its cell inset by the outer gap on
        // edges on the usable area's boundary and by half the inner gap (floor, then
        // the rest) inside; others show their rectangle as it is.
        let Gaps { outer, inner } = self.gaps;
        let (head, tail) = (inner / 2, inner - inner / 2);
        let room = 2 * outer.max(inner) + 1;
        for (window, shown, layer) in self.stacking() {
            if layer == Layer::Fullscreen {
                continue;
            }
            let cell = self.cell(window).expect("placed");
            if !self.gapped(window) {
                assert_eq!(shown, cell, "{window:?}: an ungapped window is not inset");
                continue;
            }
            let inside = self.edges_inside(cell, self.area);
            let l = shown.x - cell.x;
            let t = shown.y - cell.y;
            let r = cell.right() - shown.right();
            let b = cell.bottom() - shown.bottom();
            assert!(
                l >= 0 && t >= 0 && r >= 0 && b >= 0,
                "{window:?}: {shown:?} outside {cell:?}"
            );
            assert!(shown.w >= cell.w.min(1) && shown.h >= cell.h.min(1));
            let gap = |interior: bool, half: i32| if interior { half } else { outer };
            if cell.w > room {
                assert_eq!(
                    (l, r),
                    (gap(inside.left, head), gap(inside.right, tail)),
                    "{window:?}: horizontal inset of {shown:?} in {cell:?}"
                );
            }
            if cell.h > room {
                assert_eq!(
                    (t, b),
                    (gap(inside.top, head), gap(inside.bottom, tail)),
                    "{window:?}: vertical inset of {shown:?} in {cell:?}"
                );
            }
        }
        // Two tiles side by side (or one above the other) are exactly `inner` apart.
        let tiles: Vec<(WindowId, Rect, Rect)> = self
            .tree
            .rects()
            .into_iter()
            .filter(|(w, _)| {
                self.mode(*w) == Some(Mode::Tiled)
                    && !self.is_maximized(*w)
                    && self.fullscreen != Some(*w)
            })
            .filter_map(|(w, r)| Some((w, r, self.shown_rect(w)?)))
            .collect();
        for (a, ra, va) in &tiles {
            for (b, rb, vb) in &tiles {
                let big = |r: &Rect| r.w > room && r.h > room;
                if a == b || !big(ra) || !big(rb) {
                    continue;
                }
                if ra.right() == rb.x && ra.y < rb.bottom() && rb.y < ra.bottom() {
                    assert_eq!(vb.x - va.right(), inner, "{a:?} | {b:?}");
                }
                if ra.bottom() == rb.y && ra.x < rb.right() && rb.x < ra.right() {
                    assert_eq!(vb.y - va.bottom(), inner, "{a:?} / {b:?}");
                }
            }
        }
        let drawn: Vec<WindowId> = self.stacking().iter().map(|(w, _, _)| *w).collect();
        let mut unique = drawn.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), drawn.len(), "a window is drawn twice");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 800, 600);

    fn id(n: u64) -> WindowId {
        WindowId(n)
    }

    /// Opens windows 1..=n with defaults (tiled).
    fn layout_with(n: u64) -> MonitorLayout {
        let mut layout = MonitorLayout::new(AREA);
        for i in 1..=n {
            layout.open(id(i), NewWindow::default());
        }
        layout
    }

    fn rect(layout: &MonitorLayout, n: u64) -> Rect {
        layout.rect_of(id(n)).expect("window has a rectangle")
    }

    /// The tree as indented text: "split left|right 1/2", "window 3 tiled".
    fn tree_text(layout: &MonitorLayout) -> String {
        let mut out = String::new();
        for node in layout.tree().outline() {
            match node {
                crate::layout::OutlineNode::Split {
                    depth,
                    side_by_side,
                    ratio,
                } => {
                    out += &format!(
                        "{}split {} {}/{}\n",
                        "  ".repeat(depth),
                        if side_by_side {
                            "left|right"
                        } else {
                            "top/bottom"
                        },
                        ratio.num(),
                        ratio.den()
                    )
                }
                crate::layout::OutlineNode::Leaf {
                    depth,
                    window,
                    mode,
                } => out += &format!("{}window {} {mode:?}\n", "  ".repeat(depth), window.0),
            }
        }
        out
    }

    /// Where the pointer is when each window opens, for the placement table.
    #[derive(Clone, Copy, Debug)]
    enum Pointer {
        OverNewest,
        OverFirst,
        Nowhere,
        /// Parked at a fixed point (a spawn by keybind with the mouse left alone).
        ParkedAt(i32, i32),
    }

    fn open_with(layout: &mut MonitorLayout, n: u64, pointer: Pointer) {
        let center = |layout: &MonitorLayout, w: Option<WindowId>| {
            w.and_then(|w| layout.rect_of(w))
                .map(|r| (r.x + r.w / 2, r.y + r.h / 2))
        };
        let at = match pointer {
            Pointer::OverNewest => center(layout, layout.focused()),
            Pointer::OverFirst => center(layout, Some(id(1))),
            Pointer::Nowhere => None,
            Pointer::ParkedAt(x, y) => Some((x, y)),
        };
        let new = NewWindow {
            pointer: at,
            ..Default::default()
        };
        layout.open(id(n), new);
        assert_eq!(
            layout.focused(),
            Some(id(n)),
            "focus follows the new window"
        );
    }

    /// The dwindle rule (owner, 2026-12-19, R1; it replaced rule A and M19b): where 1 to
    /// 6 windows go on 5120x1440 and 1920x1080, with the pointer over the newest window,
    /// over the first, over none, and parked at a fixed point while windows are spawned
    /// by keybind. Run with `cargo test new_window_placement_table -- --nocapture` to see
    /// the table.
    #[test]
    fn new_window_placement_table() {
        for (w, h) in [(5120, 1440), (1920, 1080)] {
            let parked = Pointer::ParkedAt(w / 4, h / 4);
            for pointer in [
                Pointer::OverNewest,
                Pointer::OverFirst,
                Pointer::Nowhere,
                parked,
            ] {
                let mut layout = MonitorLayout::new(Rect::new(0, 0, w, h));
                for n in 1..=6u64 {
                    open_with(&mut layout, n, pointer);
                    let mut rects = layout.tiled_rects();
                    rects.sort_by_key(|(id, _)| id.0);
                    let row: Vec<String> = rects
                        .iter()
                        .map(|(id, r)| format!("{}:{},{} {}x{}", id.0, r.x, r.y, r.w, r.h))
                        .collect();
                    println!("{w}x{h} {pointer:?} n={n}: {}", row.join("  "));
                    layout.check_invariants();
                }
                println!("{w}x{h} {pointer:?} tree:\n{}", tree_text(&layout));
            }
        }
        // Owner, 2026-12-19 (R1): every new window splits the focused (newest) window
        // by its aspect, the new one second: the dwindle spiral, wherever the pointer
        // rests outside the target (or at its centre).
        let spiral = [
            Rect::new(0, 0, 2560, 1440),
            Rect::new(2560, 0, 1280, 1440),
            Rect::new(3840, 0, 1280, 720),
            Rect::new(3840, 720, 640, 720),
            Rect::new(4480, 720, 640, 360),
            Rect::new(4480, 1080, 640, 360),
        ];
        for pointer in [Pointer::OverNewest, Pointer::OverFirst, Pointer::Nowhere] {
            let mut layout = MonitorLayout::new(Rect::new(0, 0, 5120, 1440));
            for n in 1..=6 {
                open_with(&mut layout, n, pointer);
            }
            for (n, want) in (1..=6).zip(spiral) {
                assert_eq!(rect(&layout, n), want, "window {n}, {pointer:?}");
            }
        }
        // A pointer parked at (1280, 360) decides only the side, and only while it is
        // inside the target: 2 goes left of 1, 3 right of 2 (the pointer on 2's
        // midpoint), 4 above 3 and 5 left of 4.
        let mut parked = MonitorLayout::new(Rect::new(0, 0, 5120, 1440));
        for n in 1..=5 {
            open_with(&mut parked, n, Pointer::ParkedAt(1280, 360));
        }
        assert_eq!(rect(&parked, 1), Rect::new(2560, 0, 2560, 1440));
        assert_eq!(rect(&parked, 2), Rect::new(0, 0, 1280, 1440));
        assert_eq!(rect(&parked, 3), Rect::new(1280, 720, 1280, 720));
        assert_eq!(rect(&parked, 5), Rect::new(1280, 0, 640, 720));
        assert_eq!(rect(&parked, 4), Rect::new(1920, 0, 640, 720));
    }

    /// Replays of bundles recorded with "m19b" or "m19c" keep the M19b placement in test
    /// builds (owner, 2026-12-19): the zone of the tile under the pointer, the minimum
    /// with the other axis, else floating; bundles with no field keep rule A.
    #[test]
    fn replays_of_m19b_bundles_keep_the_m19b_placement() {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 1600, 800));
        layout.legacy = Legacy::M19b;
        layout.open(id(1), NewWindow::default());
        // The top zone of a wide tile: stacked, the new window on top (dwindle would
        // split it side by side).
        let top = NewWindow {
            pointer: Some((800, 20)),
            ..Default::default()
        };
        layout.open(id(2), top);
        assert_eq!(rect(&layout, 2), Rect::new(0, 0, 1600, 400));
        assert_eq!(rect(&layout, 1), Rect::new(0, 400, 1600, 400));
        // A tiny area: no axis holds the minimum, so the new window floats.
        let mut tiny = MonitorLayout::new(Rect::new(0, 0, 300, 200));
        tiny.legacy = Legacy::M19b;
        tiny.open(id(1), NewWindow::default());
        tiny.open(id(2), NewWindow::default());
        assert_eq!(tiny.mode(id(2)), Some(Mode::Floating));
        // Bundles with no placement field (rule A): the tile under the pointer, not
        // the focused one, split on its longer side (a square side by side), the new
        // window second.
        let mut rule_a = MonitorLayout::new(Rect::new(0, 0, 1600, 800));
        rule_a.legacy = Legacy::RuleA;
        rule_a.open(id(1), NewWindow::default());
        rule_a.open(id(2), NewWindow::default()); // 1 | 2, focus 2
        let over_1 = NewWindow {
            pointer: Some((100, 100)),
            ..Default::default()
        };
        rule_a.open(id(3), over_1);
        assert_eq!(rect(&rule_a, 1), Rect::new(0, 0, 400, 800));
        assert_eq!(rect(&rule_a, 3), Rect::new(400, 0, 400, 800));
        assert_eq!(rect(&rule_a, 2), Rect::new(800, 0, 800, 800));
        // The same with today's rules: tiled, side by side.
        let mut today = MonitorLayout::new(Rect::new(0, 0, 300, 200));
        today.open(id(1), NewWindow::default());
        today.open(id(2), NewWindow::default());
        assert_eq!(rect(&today, 2), Rect::new(150, 0, 150, 200));
    }

    #[test]
    fn floating_one_window_refills_the_others_and_toggle_restores() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        let tree = layout.tree().clone();
        assert!(layout.toggle(id(2)));
        assert_eq!(layout.mode(id(2)), Some(Mode::Floating));
        assert_eq!(
            rect(&layout, 2),
            Rect::new(400, 0, 400, 300),
            "floats where its tile was"
        );
        assert_eq!(
            rect(&layout, 3),
            Rect::new(400, 0, 400, 600),
            "its sibling takes the space"
        );
        layout.move_by(id(2), -100, 50);
        assert!(layout.toggle(id(2)));
        assert_eq!(layout.tree(), &tree, "identical tree after toggling back");
        assert_eq!(rect(&layout, 2), Rect::new(400, 0, 400, 300));
        // Floating again restores the last floating rectangle, not the tile.
        layout.toggle(id(2));
        assert_eq!(rect(&layout, 2), Rect::new(300, 50, 400, 300));
        layout.check_invariants();
    }

    #[test]
    fn float_all_then_tile_all_is_lossless() {
        let mut layout = layout_with(4);
        let tree = layout.tree().clone();
        let tiles = layout.tiled_rects();
        layout.float_all();
        assert!(layout.tiled_rects().is_empty());
        // Each window floats exactly where its tile was.
        for (window, tile) in &tiles {
            assert_eq!(layout.rect_of(*window), Some(*tile));
        }
        layout.check_invariants();
        layout.move_by(id(1), 37, 11);
        layout.resize_by(id(3), 80, -40);
        layout.tile_all();
        assert_eq!(layout.tree(), &tree, "identical tree");
        assert_eq!(layout.tiled_rects(), tiles, "identical rectangles");
        layout.check_invariants();
    }

    #[test]
    fn output_resize_between_float_all_and_tile_all_keeps_structure() {
        let mut layout = layout_with(3);
        let mut expected = layout.tree().clone();
        layout.float_all();
        layout.set_area(Rect::new(0, 0, 1000, 1001));
        layout.check_invariants();
        layout.tile_all();
        expected.set_area(Rect::new(0, 0, 1000, 1001));
        assert_eq!(layout.tree(), &expected, "same structure, new area");
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 500, 1001));
        assert_eq!(rect(&layout, 2), Rect::new(500, 0, 500, 500));
        assert_eq!(rect(&layout, 3), Rect::new(500, 500, 500, 501));
    }

    /// 1 | (2 / 3) with the vertical split at 520 (13/20) and 2's bottom at 340 (17/30)
    /// (deltas of 120 and 40 px, independent of the keyboard step).
    fn resized_layout() -> MonitorLayout {
        let mut layout = layout_with(3);
        assert_eq!(
            layout.resize_by(id(1), 120, 0),
            Some(Rect::new(0, 0, 520, 600))
        );
        assert_eq!(
            layout.resize_by(id(2), 0, 40),
            Some(Rect::new(520, 0, 280, 340))
        );
        assert_eq!(
            layout.mode(id(1)),
            Some(Mode::Tiled),
            "tiled resize does not float"
        );
        layout
    }

    /// Keyboard resize keeps its meaning at the usable area's boundary (owner,
    /// 2026-12-19, R7): a right-column window still gets wider (its left divider moves),
    /// a bottom one taller; a window alone does nothing.
    #[test]
    fn keyboard_resize_at_the_boundary_moves_the_other_divider() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        assert_eq!(
            layout.resize_by(id(3), STEP, STEP),
            Some(Rect::new(400 - STEP, 300 - STEP, 400 + STEP, 300 + STEP))
        );
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 400 - STEP, 600));
        assert_eq!(
            layout.resize_by(id(3), -STEP, -STEP),
            Some(Rect::new(400, 300, 400, 300))
        );
        // 1's left edge is the boundary: its right divider, as before.
        assert_eq!(
            layout.resize_by(id(1), STEP, 0),
            Some(Rect::new(0, 0, 400 + STEP, 600))
        );
        let mut alone = layout_with(1);
        assert_eq!(alone.resize_by(id(1), STEP, STEP), Some(AREA));
        layout.check_invariants();
    }

    /// Smart resizing (owner, 2026-12-19, R7): in (1 | 3) | 2, widening 3 moves the outer
    /// divider and holds 3's left divider, which lies inside it; 1 and 2's far edge stay
    /// exactly where they were, on the visible rectangles at gap 8 and in physical
    /// pixels at scales 1, 1.5 and 2. The mouse does the same; dividers stop at the
    /// minimum tile.
    #[test]
    fn resizing_holds_the_windows_other_divider() {
        let area = Rect::new(0, 0, 3000, 1000);
        let mut layout = built(area, &[1, 1]);
        layout.set_gaps(Gaps::new(13, 8));
        assert_eq!(shape(&layout), "((1 | 3) | 2)");
        let visible =
            |layout: &MonitorLayout, n: u64| layout.inset(layout.tree().rect_of(id(n)).unwrap());
        let before = [1, 2, 3].map(|n| visible(&layout, n));
        let mut keyboard = layout.clone();
        keyboard.resize_by(id(3), 100, 0);
        assert_eq!(
            keyboard.tree().rect_of(id(1)),
            Some(Rect::new(0, 0, 750, 1000))
        );
        assert_eq!(
            keyboard.tree().rect_of(id(3)),
            Some(Rect::new(750, 0, 850, 1000))
        );
        assert_eq!(
            keyboard.tree().rect_of(id(2)),
            Some(Rect::new(1600, 0, 1400, 1000))
        );
        let after = [1, 2, 3].map(|n| visible(&keyboard, n));
        assert_eq!(after[0], before[0], "1 untouched");
        assert_eq!(after[1].right(), before[1].right(), "2's far edge");
        assert_eq!(after[2].x, before[2].x, "3's other edge held");
        assert_eq!(after[2].right() + 8, after[1].x, "the inner gap");
        for scale in [1.0, 1.5, 2.0] {
            let p = |v: i32| super::super::gaps::physical_edge(v, scale);
            assert_eq!(p(after[0].right()), p(before[0].right()));
            assert_eq!(p(after[2].x), p(before[2].x));
            assert_eq!(p(after[1].right()), p(before[1].right()));
        }
        // The mouse, from 3's bottom-right quadrant: the same pull (nothing stacked).
        let mut mouse = layout.clone();
        let resize = mouse
            .begin_tiled_resize(id(3), Edges::BOTTOM_RIGHT)
            .unwrap();
        assert!(mouse.drag_tiled_resize(&resize, 100, 40));
        assert_eq!(mouse.tree(), keyboard.tree());
        // Narrowing 3 stops at the minimum tile; 1 still does not move.
        let mut narrow = layout.clone();
        narrow.resize_by(id(3), -2000, 0);
        let v3 = visible(&narrow, 3);
        assert!(
            v3.w >= MIN_TILE_SIZE.0 && v3.w < MIN_TILE_SIZE.0 + 2,
            "{v3:?}"
        );
        assert_eq!(visible(&narrow, 1), before[0]);
        for layout in [&keyboard, &mouse, &narrow] {
            layout.check_invariants();
        }
    }

    #[test]
    fn toggling_keeps_tiled_resize_ratios() {
        let mut layout = resized_layout();
        let tree = layout.tree().clone();
        let tiles = layout.tiled_rects();
        assert!(layout.toggle(id(2)));
        assert!(layout.toggle(id(2)));
        assert_eq!(layout.tree(), &tree, "identical tree, ratios included");
        layout.float_all();
        layout.resize_by(id(1), -STEP, STEP);
        layout.tile_all();
        assert_eq!(layout.tree(), &tree, "identical tree, ratios included");
        assert_eq!(layout.tiled_rects(), tiles, "identical rectangles");
        layout.check_invariants();
    }

    #[test]
    fn output_resize_keeps_tiled_resize_ratios() {
        let mut layout = resized_layout();
        layout.set_area(Rect::new(0, 0, 1000, 1001));
        // 1000 * 13/20 = 650; 1001 * 17/30 = 567.2, floored.
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 650, 1001));
        assert_eq!(rect(&layout, 2), Rect::new(650, 0, 350, 567));
        assert_eq!(rect(&layout, 3), Rect::new(650, 567, 350, 434));
        // The same while everything floats, applied at tile-all.
        let mut floated = resized_layout();
        floated.float_all();
        floated.set_area(Rect::new(0, 0, 1000, 1001));
        floated.tile_all();
        assert_eq!(floated.tree(), layout.tree());
        layout.check_invariants();
    }

    #[test]
    fn windows_opened_and_closed_while_floating_follow_the_tiled_rules() {
        // 1 | (2 / 3) on 1600x1200, float all, open 4 (focused: 3), close 2 (3's old
        // sibling), tile all.
        let big = Rect::new(0, 0, 1600, 1200);
        let with = |n: u64| {
            let mut layout = MonitorLayout::new(big);
            for i in 1..=n {
                layout.open(id(i), NewWindow::default());
            }
            layout
        };
        let mut layout = with(3);
        layout.float_all();
        layout.open(id(4), NewWindow::default()); // default tiled: takes the whole area
        assert_eq!(rect(&layout, 4), big, "placeholders take no space");
        layout.close(id(2));
        layout.tile_all();
        // Expected: the tree as if everything had stayed tiled. 4 split 3's 800x600 tile
        // side by side; closing 2 promotes (3 | 4) to the right half.
        let mut expected = with(3);
        expected.open(id(4), NewWindow::default());
        expected.close(id(2));
        assert_eq!(layout.tree(), expected.tree());
        assert_eq!(layout.tiled_rects(), expected.tiled_rects());
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 800, 1200));
        assert_eq!(rect(&layout, 3), Rect::new(800, 0, 400, 1200));
        assert_eq!(rect(&layout, 4), Rect::new(1200, 0, 400, 1200));
        layout.check_invariants();
        // At 800x600 the same steps leave 3 and 4 200 px wide, under the 233 px minimum
        // tile: they tile anyway (owner, 2026-12-19, R2: tile-all never leaves a window
        // floating for room; it was left floating under M19b).
        let mut small = layout_with(3);
        small.float_all();
        small.open(id(4), NewWindow::default());
        small.close(id(2));
        small.tile_all();
        assert_eq!(small.mode(id(3)), Some(Mode::Tiled));
        assert_eq!(rect(&small, 1), Rect::new(0, 0, 400, 600));
        assert_eq!(rect(&small, 3), Rect::new(400, 0, 200, 600));
        assert_eq!(rect(&small, 4), Rect::new(600, 0, 200, 600));
        small.check_invariants();
    }

    #[test]
    fn new_window_in_floating_default_gets_a_placeholder_and_moves_nothing() {
        let mut layout = layout_with(2);
        let tiles = layout.tiled_rects();
        layout.set_default_mode(Mode::Floating);
        layout.open(id(3), NewWindow::default());
        assert_eq!(layout.tiled_rects(), tiles, "no tiled rectangle changes");
        assert!(!layout.is_placed(id(3)), "waits for the client's size");
        // The outer rectangle: the client's size plus its 1 px border (M11b).
        assert_eq!(
            layout.place(id(3), (300, 200)),
            Some(Rect::new(249, 199, 302, 202))
        );
        assert_eq!(layout.focused(), Some(id(3)));
        // Tiling it puts it next to the leaf that was focused when it opened (2).
        layout.toggle(id(3));
        assert_eq!(rect(&layout, 2), Rect::new(400, 0, 400, 300));
        assert_eq!(rect(&layout, 3), Rect::new(400, 300, 400, 300));
        layout.check_invariants();
    }

    #[test]
    fn closing_a_floating_window_removes_its_placeholder() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        layout.toggle(id(2));
        layout.focus(id(1));
        layout.focus(id(2));
        assert!(layout.close(id(2)));
        assert_eq!(
            rect(&layout, 3),
            Rect::new(400, 0, 400, 600),
            "sibling takes the parent's place"
        );
        assert!(layout.floating_rects().is_empty());
        assert_eq!(
            layout.focused(),
            Some(id(1)),
            "most recently focused overall"
        );
        layout.check_invariants();
    }

    #[test]
    fn closing_a_tiled_window_focuses_the_sibling_subtree() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        layout.focus(id(2));
        layout.focus(id(1));
        layout.close(id(1));
        assert_eq!(
            layout.focused(),
            Some(id(2)),
            "most recent in the sibling subtree (2 / 3)"
        );
        layout.close(id(2));
        layout.close(id(3));
        assert_eq!(layout.focused(), None);
        layout.check_invariants();
    }

    #[test]
    fn forced_floating_windows_are_centered_and_untouched_by_tile_all() {
        let mut layout = layout_with(2); // 1 | 2
        let dialog = NewWindow {
            forced: true,
            parent: Some(id(1)),
            ..Default::default()
        };
        layout.open(id(3), dialog);
        assert_eq!(layout.mode(id(3)), Some(Mode::Floating));
        assert_eq!(
            layout.place(id(3), (200, 100)),
            Some(Rect::new(99, 249, 202, 102)),
            "over its parent (outer: the client plus its border)"
        );
        let fixed = NewWindow {
            forced: true,
            limits: SizeLimits {
                min: (300, 300),
                max: (300, 300),
            },
            ..Default::default()
        };
        layout.open(id(4), fixed);
        assert_eq!(
            layout.place(id(4), (300, 300)),
            Some(Rect::new(249, 149, 302, 302)),
            "on the output"
        );
        assert!(
            !layout.toggle(id(3)),
            "mod+F does nothing on a forced window"
        );
        layout.tile_all();
        assert_eq!(layout.mode(id(3)), Some(Mode::Floating));
        assert_eq!(layout.mode(id(4)), Some(Mode::Floating));
        layout.float_all();
        layout.tile_all();
        assert_eq!(
            rect(&layout, 3),
            Rect::new(99, 249, 202, 102),
            "not moved by bulk actions"
        );
        layout.check_invariants();
    }

    #[test]
    fn forced_status_is_rechecked() {
        let mut layout = layout_with(2); // 1 | 2
        // 2 becomes a dialog of 1: floats centered over 1 at its tile size.
        assert!(layout.set_forced(id(2), true, Some(id(1))));
        assert_eq!(rect(&layout, 1), AREA);
        assert_eq!(rect(&layout, 2), Rect::new(200, 0, 400, 600));
        // No longer forced: back to its own mode (tiled) and its leaf.
        assert!(layout.set_forced(id(2), false, None));
        assert_eq!(rect(&layout, 2), Rect::new(400, 0, 400, 600));
        assert!(!layout.set_forced(id(2), false, None), "nothing changed");
        layout.check_invariants();
    }

    #[test]
    fn keyboard_move_floats_tiled_windows_and_resize_respects_limits() {
        let mut layout = layout_with(2);
        layout.set_limits(
            id(2),
            SizeLimits {
                min: (100, 100),
                max: (420, 0),
            },
        );
        assert_eq!(
            layout.move_by(id(2), STEP, 0),
            Some(Rect::new(434, 0, 400, 600))
        );
        assert_eq!(layout.mode(id(2)), Some(Mode::Floating));
        assert_eq!(
            layout.resize_by(id(2), STEP, -STEP),
            Some(Rect::new(434, 0, 422, 566)),
            "max client width 420, plus the border"
        );
        for _ in 0..20 {
            layout.resize_by(id(2), -STEP, -STEP);
        }
        assert_eq!(
            rect(&layout, 2),
            Rect::new(434, 0, 102, 102),
            "min client size 100x100"
        );
        for _ in 0..40 {
            layout.move_by(id(2), STEP, STEP);
        }
        assert_eq!(
            rect(&layout, 2),
            Rect::new(745, 545, 102, 102),
            "55 px stay visible"
        );
        layout.check_invariants();
    }

    /// From a tile, mod+arrows reach tiles only (owner, 2026-12-19, R4; floating windows
    /// counted before): the tile touching it that way, the most recently focused of
    /// several, else position; at the usable area's edge focus wraps to the far side.
    #[test]
    fn directional_focus_among_tiles_wraps_and_skips_floating_windows() {
        let mut layout = layout_with(2); // 1 | 2
        layout.open(id(3), NewWindow::default()); // splits 2: 2 / 3
        layout.toggle(id(3)); // floats at (400, 300, 400, 300)
        layout.set_floating_rect(id(3), Rect::new(150, 150, 200, 200));
        layout.focus(id(1));
        // From 1: 3 floats over it, more recent than 2: skipped.
        assert_eq!(layout.neighbour(id(1), Direction::Right), Some(id(2)));
        // Left of 1 is the edge: wraps to 2 at the far right.
        assert_eq!(layout.neighbour(id(1), Direction::Left), Some(id(2)));
        assert_eq!(layout.neighbour(id(2), Direction::Right), Some(id(1)));
        // 1 spans the whole height: up and down go nowhere.
        assert_eq!(layout.neighbour(id(1), Direction::Up), None);
        assert_eq!(layout.neighbour(id(1), Direction::Down), None);
        // 1 | (2 / 4): from 1 rightwards the more recent of 2 and 4; with no history
        // the topmost.
        let mut layout = layout_with(2);
        layout.open(id(4), NewWindow::default());
        let mut fresh = layout.clone();
        fresh.history.clear();
        assert_eq!(
            fresh.neighbour(id(1), Direction::Right),
            Some(id(2)),
            "topmost"
        );
        layout.focus(id(2));
        layout.focus(id(4));
        layout.focus(id(1));
        assert_eq!(layout.neighbour(id(1), Direction::Right), Some(id(4)));
        layout.focus(id(2));
        layout.focus(id(1));
        assert_eq!(layout.neighbour(id(1), Direction::Right), Some(id(2)));
        // Down from 2 is 4; down from 4 wraps to 2 (the top of the right column).
        assert_eq!(layout.neighbour(id(2), Direction::Down), Some(id(4)));
        assert_eq!(layout.neighbour(id(4), Direction::Down), Some(id(2)));
        assert_eq!(layout.neighbour(id(4), Direction::Up), Some(id(2)));
        // From 4 rightwards wraps to 1, which shares its height.
        assert_eq!(layout.neighbour(id(4), Direction::Right), Some(id(1)));
    }

    /// The tree as nested text: `(1 | 2)`, `(1 / 2)`.
    fn shape(layout: &MonitorLayout) -> String {
        fn walk(nodes: &[crate::layout::OutlineNode], i: &mut usize) -> String {
            let node = nodes[*i];
            *i += 1;
            match node {
                crate::layout::OutlineNode::Leaf { window, .. } => window.0.to_string(),
                crate::layout::OutlineNode::Split { side_by_side, .. } => {
                    let a = walk(nodes, i);
                    let b = walk(nodes, i);
                    format!("({a} {} {b})", if side_by_side { "|" } else { "/" })
                }
            }
        }
        let nodes = layout.tree().outline();
        if nodes.is_empty() {
            return String::new();
        }
        walk(&nodes, &mut 0)
    }

    /// A layout from a shape: windows 1..n opened in order, each splitting the window
    /// named by `targets[i]` (focused first) by the insertion rule with no pointer.
    fn built(area: Rect, targets: &[u64]) -> MonitorLayout {
        let mut layout = MonitorLayout::new(area);
        layout.open(id(1), NewWindow::default());
        for (i, target) in targets.iter().enumerate() {
            layout.focus(id(*target));
            layout.open(id(i as u64 + 2), NewWindow::default());
        }
        layout
    }

    /// The hand-traced cases of docs/tiling-investigation.md, section 2.1, by R3 with
    /// Q4 (owner, 2026-12-19). W x H areas, no gaps.
    #[test]
    fn moving_a_tile_follows_the_hand_traced_cases() {
        let wide = Rect::new(0, 0, 5120, 1440);
        let hd = Rect::new(0, 0, 1920, 1080);
        // A. 1 | 2, 2 moves left: the single sibling across the divider: 2 | 1.
        let mut a = built(hd, &[1]);
        assert!(a.move_focused_tile(Direction::Left));
        assert_eq!(shape(&a), "(2 | 1)");
        assert_eq!(a.focused(), Some(id(2)), "focus stays on the moved window");
        assert_eq!(rect(&a, 2), Rect::new(0, 0, 960, 1080));
        // ...and right again: the start.
        assert!(a.move_focused_tile(Direction::Right));
        assert_eq!(shape(&a), "(1 | 2)");
        // B. 1 | 2, 2 moves up: the point is above the usable area: nothing.
        let mut b = built(hd, &[1]);
        let tree = b.tree().clone();
        assert!(!b.move_focused_tile(Direction::Up));
        assert_eq!(b.tree(), &tree);
        // C. 1 | (2 / 3) on 1920 x 1080, 3 moves left: the point (959, 810) is in 1
        // (960 x 1080, tall: stacked), in its lower half: (1 / 3) | 2.
        let mut c = built(hd, &[1, 2]);
        assert_eq!(shape(&c), "(1 | (2 / 3))");
        assert!(c.move_focused_tile(Direction::Left));
        assert_eq!(shape(&c), "((1 / 3) | 2)");
        assert_eq!(rect(&c, 3), Rect::new(0, 540, 960, 540));
        // On 5120 x 1440 the left column is wide: (1 | 3) | 2. (Insertion would split
        // the wide right column side by side: turned to stacked by hand.)
        let mut c = built(wide, &[1, 2]);
        assert!(c.tree.flip_split(&[true]));
        assert_eq!(shape(&c), "(1 | (2 / 3))");
        assert!(c.move_focused_tile(Direction::Left));
        assert_eq!(shape(&c), "((1 | 3) | 2)");
        // D. 1 | (2 / 3) on 5120 x 1440, 3 moves right: the screen edge: nothing.
        let mut d = built(wide, &[1, 2]);
        assert!(d.tree.flip_split(&[true]));
        let tree = d.tree().clone();
        assert!(!d.move_focused_tile(Direction::Right));
        assert_eq!(d.tree(), &tree);
        // E. 1 | (2 / (3 | 4)) on 5120 x 1440, 1 moves right: the point (2560, 720)
        // lies, once 1 is out, in 4 (2560..5120 x 720..1440, wide), at its left edge:
        // 2 / (3 | (1 | 4)).
        let mut e = built(wide, &[1, 2, 3]);
        assert!(e.tree.flip_split(&[true]) && e.tree.flip_split(&[true, true]));
        assert_eq!(shape(&e), "(1 | (2 / (3 | 4)))");
        e.focus(id(1));
        assert!(e.move_focused_tile(Direction::Right));
        assert_eq!(shape(&e), "(2 / (3 | (1 | 4)))");
        assert_eq!(rect(&e, 1), Rect::new(2560, 720, 1280, 720));
        for layout in [&a, &b, &c, &d, &e] {
            layout.check_invariants();
        }
    }

    /// 1 | (2 | 3): 1 moved right leaves its leaf and the point past its edge lies in 3
    /// (cells are half-open), so it lands between 2 and 3; then 3 is its single sibling
    /// and they swap; then the screen edge stops it.
    #[test]
    fn moving_a_tile_takes_one_step_at_a_time() {
        let mut layout = built(Rect::new(0, 0, 3000, 1000), &[1, 2]);
        assert_eq!(shape(&layout), "(1 | (2 | 3))");
        layout.focus(id(1));
        let x = |layout: &MonitorLayout, n: u64| layout.tree().rect_of(id(n)).unwrap().x;
        let order = |layout: &MonitorLayout| {
            let mut ids = vec![1, 2, 3];
            ids.sort_by_key(|n| x(layout, *n));
            ids
        };
        assert!(layout.move_focused_tile(Direction::Right));
        assert_eq!(shape(&layout), "(2 | (1 | 3))");
        assert_eq!(order(&layout), [2, 1, 3]);
        assert!(layout.move_focused_tile(Direction::Right));
        assert_eq!(
            shape(&layout),
            "(2 | (3 | 1))",
            "the single sibling: swapped"
        );
        assert_eq!(order(&layout), [2, 3, 1]);
        assert!(
            !layout.move_focused_tile(Direction::Right),
            "the screen edge"
        );
        assert!(layout.move_focused_tile(Direction::Left));
        assert_eq!(shape(&layout), "(2 | (1 | 3))");
        assert_eq!(layout.focused(), Some(id(1)));
        layout.check_invariants();
    }

    /// mod+J (owner, 2026-12-19): the focused tile's split turns the other way, its
    /// children and ratio kept; twice is the start. Placeholders are skipped; a floating
    /// or lone window does nothing.
    #[test]
    fn toggle_split_turns_the_focused_tiles_split() {
        let mut layout = layout_with(3); // 1 | (2 / 3), focus 3
        let start = layout.tree().clone();
        assert!(layout.toggle_split());
        assert_eq!(shape(&layout), "(1 | (2 | 3))");
        assert_eq!(rect(&layout, 2), Rect::new(400, 0, 200, 600));
        assert_eq!(rect(&layout, 3), Rect::new(600, 0, 200, 600));
        assert_eq!(layout.focused(), Some(id(3)));
        assert!(layout.toggle_split());
        assert_eq!(layout.tree(), &start, "twice: the start");
        // 2 floats: 3's shown split is the root.
        layout.toggle(id(2));
        layout.focus(id(3));
        assert!(layout.toggle_split());
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 800, 300));
        assert_eq!(rect(&layout, 3), Rect::new(0, 300, 800, 300));
        layout.focus(id(2));
        let tree = layout.tree().clone();
        assert!(!layout.toggle_split(), "a floating window");
        assert_eq!(layout.tree(), &tree);
        let mut alone = layout_with(1);
        assert!(!alone.toggle_split(), "a tile alone");
        layout.check_invariants();
    }

    /// A minimized window keeps a placeholder that takes no space: next to it, the
    /// visible sibling still counts as the single neighbour and the two swap.
    #[test]
    fn moving_swaps_past_a_minimized_placeholder() {
        let mut layout = built(AREA, &[1, 1]);
        assert_eq!(shape(&layout), "((1 / 3) | 2)");
        assert!(layout.minimize(id(3)));
        layout.focus(id(2));
        // The other side of 2's split holds 1 and the minimized 3: one tile, a swap.
        assert!(layout.move_focused_tile(Direction::Left));
        assert_eq!(shape(&layout), "(2 | (1 / 3))");
        assert_eq!(rect(&layout, 2), Rect::new(0, 0, 400, 600));
        assert_eq!(rect(&layout, 1), Rect::new(400, 0, 400, 600));
        layout.check_invariants();
    }

    #[test]
    fn moving_is_for_tiled_windows_only() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        layout.toggle(id(2));
        layout.focus(id(3)); // 3 fills the right half
        assert!(
            layout.move_focused_tile(Direction::Left),
            "3 swaps with 1, its single sibling now (2 is a placeholder)"
        );
        assert_eq!(rect(&layout, 3), Rect::new(0, 0, 400, 600));
        assert_eq!(rect(&layout, 1), Rect::new(400, 0, 400, 600));
        layout.focus(id(2));
        let tree = layout.tree().clone();
        assert!(
            !layout.move_focused_tile(Direction::Right),
            "focused window floats: no move"
        );
        assert_eq!(layout.tree(), &tree);
        // A fullscreen tile does not move either.
        layout.focus(id(1));
        layout.set_fullscreen(id(1), true);
        assert!(!layout.move_focused_tile(Direction::Left));
        layout.check_invariants();
    }

    #[test]
    fn hit_testing_prefers_the_topmost_floating_window() {
        let mut layout = layout_with(2);
        layout.toggle(id(2));
        layout.set_floating_rect(id(2), Rect::new(100, 100, 200, 200));
        assert_eq!(layout.window_at(150, 150), Some(id(2)));
        assert_eq!(layout.window_at(50, 50), Some(id(1)));
        assert_eq!(layout.window_at(-1, -1), None);
    }

    #[test]
    fn cycle_preview_does_not_change_history_until_committed() {
        let mut layout = layout_with(3); // history 1, 2, 3
        assert_eq!(layout.recent_first(), vec![id(3), id(2), id(1)]);
        layout.preview_focus(id(2));
        layout.preview_focus(id(1));
        assert_eq!(layout.recent_first(), vec![id(3), id(2), id(1)]);
        layout.commit_focus();
        assert_eq!(layout.recent_first(), vec![id(1), id(3), id(2)]);
    }

    #[test]
    fn window_larger_than_the_output_and_tiny_output() {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 3, 2));
        layout.set_default_mode(Mode::Floating);
        for i in 1..=3 {
            layout.open(id(i), NewWindow::default());
            layout.place(id(i), (500, 500));
        }
        layout.check_invariants();
        layout.tile_all();
        layout.check_invariants();
        let mut big = MonitorLayout::new(AREA);
        let fixed = NewWindow {
            forced: true,
            limits: SizeLimits {
                min: (2000, 1500),
                max: (2000, 1500),
            },
            ..Default::default()
        };
        big.open(id(1), fixed);
        assert_eq!(
            big.place(id(1), (2000, 1500)),
            Some(Rect::new(-601, 0, 2002, 1502))
        );
        big.move_by(id(1), 5000, 5000);
        big.check_invariants();
    }

    fn snapped(layout: &MonitorLayout, n: u64) -> Option<ZoneId> {
        layout.snapped_zone(id(n))
    }

    #[test]
    fn snapping_remembers_and_restores_the_pre_snap_rectangle() {
        let mut layout = layout_with(2); // 1 | 2
        layout.toggle(id(2));
        layout.set_floating_rect(id(2), Rect::new(100, 120, 300, 200));
        assert!(layout.snap(id(2), ZoneId::LEFT));
        assert_eq!(rect(&layout, 2), Rect::new(0, 0, 400, 600));
        // Moving between zones keeps the original pre-snap rectangle.
        assert!(layout.snap(id(2), ZoneId::TOP_RIGHT));
        assert_eq!(rect(&layout, 2), Rect::new(400, 0, 400, 300));
        assert!(layout.unsnap_restore(id(2)));
        assert_eq!(rect(&layout, 2), Rect::new(100, 120, 300, 200));
        assert_eq!(snapped(&layout, 2), None);
        assert!(!layout.unsnap_restore(id(2)), "not snapped any more");
        layout.check_invariants();
    }

    #[test]
    fn snapping_a_tiled_window_floats_it_with_its_tile_as_pre_snap_rectangle() {
        let mut layout = layout_with(2);
        assert!(layout.snap(id(1), ZoneId::RIGHT));
        assert_eq!(layout.mode(id(1)), Some(Mode::Floating));
        assert_eq!(rect(&layout, 2), AREA, "the other window refills");
        layout.unsnap_restore(id(1));
        assert_eq!(
            rect(&layout, 1),
            Rect::new(0, 0, 400, 600),
            "restored to where its tile was"
        );
        layout.check_invariants();
    }

    #[test]
    fn drag_out_restores_the_size_under_the_pointer() {
        let mut layout = layout_with(1);
        layout.toggle(id(1));
        layout.set_floating_rect(id(1), Rect::new(200, 200, 200, 100));
        layout.snap(id(1), ZoneId::LEFT); // (0, 0, 400, 600)
        // Pointer at 25% across and 10% down the snapped window.
        let r = layout
            .unsnap_for_drag(id(1), (100, 60), (100, 60))
            .expect("was snapped");
        assert_eq!(r, Rect::new(50, 50, 200, 100), "pointer stays at 25% / 10%");
        assert_eq!(snapped(&layout, 1), None);
        assert_eq!(layout.unsnap_for_drag(id(1), (100, 60), (100, 60)), None);
        // Grabbed at 25% / 10%, pointer already moved to (300, 300) on the first motion:
        // the grab point keeps its relative position under the pointer.
        layout.snap(id(1), ZoneId::LEFT);
        let r = layout
            .unsnap_for_drag(id(1), (100, 60), (300, 300))
            .expect("was snapped");
        assert_eq!(r, Rect::new(250, 290, 200, 100));
        // Grabbed 90% down, pointer near the top: a mouse drag may take the top edge
        // above the area (owner, 2026-12-10) until only 55 px stay inside; the grab
        // point keeps its horizontal position (25%).
        layout.snap(id(1), ZoneId::LEFT);
        let r = layout
            .unsnap_for_drag(id(1), (100, 540), (300, 20))
            .expect("was snapped");
        assert_eq!(r, Rect::new(250, -45, 200, 100));
        layout.check_invariants();
    }

    #[test]
    fn snap_keys_follow_the_state_table() {
        let mut layout = layout_with(2); // 1 | 2, focus 2
        // Tiled: Up maximizes and keeps the leaf; Down restores the tile.
        assert!(layout.snap_key(id(2), Direction::Up));
        assert_eq!(layout.mode(id(2)), Some(Mode::Tiled));
        assert!(layout.is_maximized(id(2)));
        assert_eq!(layout.shown_rect(id(2)), Some(AREA));
        assert_eq!(
            rect(&layout, 1),
            Rect::new(0, 0, 400, 600),
            "the tile stays reserved"
        );
        assert!(layout.snap_key(id(2), Direction::Down));
        assert!(!layout.is_maximized(id(2)));
        assert_eq!(layout.shown_rect(id(2)), Some(Rect::new(400, 0, 400, 600)));
        // Tiled + Left: floats and snaps to the left half.
        assert!(layout.snap_key(id(2), Direction::Left));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::LEFT));
        assert!(layout.snap_key(id(2), Direction::Left));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::BOTTOM_LEFT));
        assert!(layout.snap_key(id(2), Direction::Up));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::TOP_LEFT));
        assert!(layout.snap_key(id(2), Direction::Up));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::FULL));
        assert!(layout.is_maximized(id(2)));
        assert!(layout.snap_key(id(2), Direction::Down));
        assert_eq!(snapped(&layout, 2), None);
        assert_eq!(
            rect(&layout, 2),
            Rect::new(400, 0, 400, 600),
            "pre-snap = its old tile"
        );
        assert!(
            !layout.snap_key(id(2), Direction::Down),
            "unsnapped: Down does nothing"
        );
        // Maximized tiled + Right: floats and snaps to the right half.
        layout.toggle(id(2));
        layout.snap_key(id(2), Direction::Up);
        assert!(layout.snap_key(id(2), Direction::Right));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::RIGHT));
        assert!(!layout.is_maximized(id(2)));
        // Quarters (owner, 2026-12-20): Right from the top-right quarter takes the
        // right half; Down from it goes to the bottom-right quarter, then the half,
        // then restores.
        assert!(layout.snap_key(id(2), Direction::Up));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::TOP_RIGHT));
        assert!(layout.snap_key(id(2), Direction::Right));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::RIGHT));
        assert!(layout.snap_key(id(2), Direction::Up));
        assert!(layout.snap_key(id(2), Direction::Down));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::BOTTOM_RIGHT));
        assert!(layout.snap_key(id(2), Direction::Right));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::RIGHT));
        assert!(layout.snap_key(id(2), Direction::Right));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::BOTTOM_RIGHT));
        assert!(layout.snap_key(id(2), Direction::Down));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::RIGHT));
        assert!(layout.snap_key(id(2), Direction::Down));
        assert_eq!(snapped(&layout, 2), None);
        layout.check_invariants();
    }

    #[test]
    fn tile_all_then_float_again_restores_the_zone_for_the_current_output() {
        let mut layout = layout_with(2);
        layout.snap(id(1), ZoneId::TOP_RIGHT);
        layout.tile_all();
        assert_eq!(layout.mode(id(1)), Some(Mode::Tiled));
        layout.set_area(Rect::new(0, 0, 1000, 801));
        layout.float_all();
        assert_eq!(snapped(&layout, 1), Some(ZoneId::TOP_RIGHT));
        assert_eq!(
            rect(&layout, 1),
            Rect::new(500, 0, 500, 400),
            "recomputed for 1000x801"
        );
        // The same with mod+F.
        layout.tile_all();
        layout.toggle(id(1));
        assert_eq!(rect(&layout, 1), Rect::new(500, 0, 500, 400));
        layout.check_invariants();
    }

    #[test]
    fn output_resize_recomputes_snapped_windows() {
        let mut layout = layout_with(1);
        layout.snap(id(1), ZoneId::BOTTOM_RIGHT);
        layout.set_area(Rect::new(0, 0, 1001, 701));
        assert_eq!(rect(&layout, 1), Rect::new(500, 350, 501, 351));
        layout.check_invariants();
    }

    #[test]
    fn manual_moves_and_resizes_unsnap_and_keep_the_rectangle() {
        let mut layout = layout_with(1);
        layout.snap(id(1), ZoneId::LEFT);
        layout.move_by(id(1), STEP, 0);
        assert_eq!(snapped(&layout, 1), None);
        assert_eq!(rect(&layout, 1), Rect::new(STEP, 0, 400, 600));
        layout.snap(id(1), ZoneId::RIGHT);
        layout.resize_by(id(1), -STEP, 0);
        assert_eq!(rect(&layout, 1), Rect::new(400, 0, 400 - STEP, 600));
        layout.check_invariants();
    }

    #[test]
    fn fixed_size_windows_never_snap_or_maximize() {
        let mut layout = MonitorLayout::new(AREA);
        let fixed = NewWindow {
            forced: true,
            limits: SizeLimits {
                min: (300, 200),
                max: (300, 200),
            },
            ..Default::default()
        };
        layout.open(id(1), fixed);
        layout.place(id(1), (300, 200));
        assert!(!layout.snap(id(1), ZoneId::LEFT));
        assert!(!layout.snap_key(id(1), Direction::Up));
        assert!(!layout.set_maximized(id(1), true));
        assert_eq!(rect(&layout, 1), Rect::new(249, 199, 302, 202));
        layout.check_invariants();
    }

    #[test]
    fn client_maximize_on_floating_and_tiled_windows() {
        let mut layout = layout_with(2);
        assert!(layout.set_maximized(id(1), true));
        assert_eq!(
            layout.mode(id(1)),
            Some(Mode::Tiled),
            "tiled windows keep their leaf"
        );
        assert_eq!(
            layout.presentation(id(1)).map(|p| (p.size, p.maximized)),
            Some((Some((798, 598)), true)),
            "the whole output (no gaps in this layout), the border on every edge"
        );
        assert!(layout.set_maximized(id(1), false));
        assert_eq!(
            layout.presentation(id(1)).map(|p| (p.size, p.maximized)),
            Some((Some((398, 598)), false)),
            "the left tile: the border on every edge"
        );
        layout.toggle(id(2));
        layout.set_floating_rect(id(2), Rect::new(10, 20, 300, 200));
        assert!(layout.set_maximized(id(2), true));
        assert_eq!(snapped(&layout, 2), Some(ZoneId::FULL));
        assert!(layout.set_maximized(id(2), false));
        assert_eq!(rect(&layout, 2), Rect::new(10, 20, 300, 200));
        layout.check_invariants();
    }

    #[test]
    fn one_fullscreen_window_ends_on_focus_and_close() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        assert!(layout.set_fullscreen(id(2), true));
        assert_eq!(layout.fullscreen(), Some(id(2)));
        assert_eq!(
            layout.stacking().last().map(|(w, r, l)| (*w, *r, *l)),
            Some((id(2), AREA, Layer::Fullscreen))
        );
        assert_eq!(
            rect(&layout, 2),
            Rect::new(400, 0, 400, 300),
            "keeps its leaf and tile"
        );
        assert_eq!(layout.window_at(10, 10), Some(id(2)), "above everything");
        // A new fullscreen window replaces it.
        layout.set_fullscreen(id(3), true);
        assert_eq!(layout.fullscreen(), Some(id(3)));
        // Previewing another window (mod+Tab) does not end it; committing does.
        layout.preview_focus(id(1));
        assert_eq!(layout.fullscreen(), Some(id(3)));
        layout.commit_focus();
        assert_eq!(layout.fullscreen(), None);
        // Closing the fullscreen window restores the layout normally.
        layout.set_fullscreen(id(1), true);
        layout.close(id(1));
        assert_eq!(layout.fullscreen(), None);
        assert_eq!(rect(&layout, 2), Rect::new(0, 0, 800, 300));
        layout.check_invariants();
    }

    #[test]
    fn fixed_size_fullscreen_is_centered_over_a_backdrop() {
        let mut layout = layout_with(1);
        let fixed = NewWindow {
            forced: true,
            limits: SizeLimits {
                min: (300, 200),
                max: (300, 200),
            },
            ..Default::default()
        };
        layout.open(id(2), fixed);
        layout.place(id(2), (300, 200));
        assert!(layout.set_fullscreen(id(2), true));
        assert_eq!(
            layout.shown_rect(id(2)),
            Some(Rect::new(250, 200, 300, 200))
        );
        assert_eq!(layout.fullscreen_backdrop(), Some(AREA));
        assert_eq!(layout.window_at(300, 300), Some(id(2)));
        assert_eq!(layout.window_at(10, 10), None, "the backdrop takes clicks");
        layout.check_invariants();
    }

    #[test]
    fn snapping_on_a_tiny_output_keeps_the_rules() {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 3, 2));
        for i in 1..=3 {
            layout.open(id(i), NewWindow::default());
            // Too small for the minimum tile, tiled anyway (owner, 2026-12-19, R2; it
            // floated under M19b); floated here to snap.
            assert_eq!(layout.mode(id(i)), Some(Mode::Tiled));
        }
        for i in 1..=3 {
            assert!(layout.toggle(id(i)));
        }
        for (i, zone) in [
            (1, ZoneId::LEFT),
            (2, ZoneId::BOTTOM_RIGHT),
            (3, ZoneId::FULL),
        ] {
            assert!(layout.snap(id(i), zone));
            layout.check_invariants();
        }
        layout.set_area(Rect::new(0, 0, 1, 1));
        layout.check_invariants();
    }

    /// Timing of a zone lookup (every pointer motion of a drag) and of snapping and
    /// restoring a window. Run in release: `cargo test --release -- --ignored bench_`.
    #[test]
    #[ignore = "benchmark"]
    fn bench_zone_lookup_and_snap() {
        use std::{hint::black_box, time::Instant};
        let layout = layout_with(3);
        let area = layout.area();
        let n = 1_000_000;
        let start = Instant::now();
        let mut hits = 0;
        for i in 0..n {
            let (x, y) = ((i * 7919) % area.w, (i * 104729) % area.h);
            hits += black_box(layout.zones().at(area, x, y)).is_some() as u32;
        }
        let lookup = start.elapsed();
        let mut layout = layout_with(3);
        let rounds = 100_000;
        let start = Instant::now();
        for i in 0..rounds {
            let zone = [ZoneId::LEFT, ZoneId::TOP_RIGHT, ZoneId::FULL][i % 3];
            black_box(layout.snap(id(3), zone));
            black_box(layout.unsnap_restore(id(3)));
        }
        let snap = start.elapsed();
        println!(
            "zone lookup: {:.1} ns/op ({hits} hits in {n}); snap + restore: {:.1} ns/op",
            lookup.as_nanos() as f64 / n as f64,
            snap.as_nanos() as f64 / rounds as f64
        );
    }

    /// Timing of a tiled resize step during a drag (ratio update) and of recomputing
    /// every tiled rectangle afterwards. Run in release:
    /// `cargo test --release -- --ignored bench_`.
    #[test]
    #[ignore = "benchmark"]
    fn bench_tiled_resize() {
        use std::{hint::black_box, time::Instant};
        for n in [3, 16] {
            let mut layout = layout_with(n);
            layout.set_area(Rect::new(0, 0, 2560, 1440));
            let resize = layout
                .begin_tiled_resize(id(n - 1), Edges::BOTTOM_RIGHT)
                .expect("window n-1 has splits");
            let rounds = 1_000_000;
            let start = Instant::now();
            for i in 0..rounds {
                let d = i % 200 - 100;
                black_box(layout.drag_tiled_resize(&resize, d, -d));
            }
            let update = start.elapsed();
            let start = Instant::now();
            for _ in 0..rounds {
                black_box(layout.tiled_rects());
            }
            let rects = start.elapsed();
            println!(
                "{n} windows: ratio update {:.1} ns/op; recompute all rects {:.1} ns/op",
                update.as_nanos() as f64 / rounds as f64,
                rects.as_nanos() as f64 / rounds as f64
            );
        }
    }

    /// The drop preview (owner, M19c), computed on every motion of a dragged tile:
    /// p50/p99 per call at 5120 x 1440 with 10 windows and the real gaps.
    /// `cargo test --release -- --ignored bench_drop_preview --nocapture`.
    #[test]
    #[ignore = "benchmark"]
    fn bench_drop_preview() {
        use std::{hint::black_box, time::Instant};
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 5120, 1440));
        layout.set_gaps(Gaps::DEFAULT);
        for i in 1..=10 {
            // Each window splits the largest tile at its centre: a balanced grid.
            let pointer = layout
                .tiled_rects()
                .into_iter()
                .max_by_key(|(_, r)| r.w * r.h)
                .map(|(_, r)| (r.x + r.w / 2, r.y + r.h / 2));
            let new = NewWindow {
                pointer,
                ..NewWindow::default()
            };
            layout.open(id(i), new);
        }
        assert_eq!(layout.tiled_rects().len(), 10);
        let dragged = id(5);
        assert!(layout.float_in_place(dragged));
        let origin = layout.rect_of(dragged).expect("floating");
        let mut samples = Vec::with_capacity(100_000);
        for i in 0..100_000i32 {
            let at = ((i * 37) % 5120, (i * 13) % 1440);
            let start = Instant::now();
            black_box(layout.drop_preview(dragged, Some(at), origin));
            samples.push(start.elapsed().as_nanos() as u64);
        }
        samples.sort_unstable();
        let pick = |q: f64| samples[((samples.len() - 1) as f64 * q) as usize];
        println!(
            "drop preview, 10 windows at 5120x1440: p50 {:.2} us, p99 {:.2} us, max {:.2} us",
            pick(0.5) as f64 / 1000.0,
            pick(0.99) as f64 / 1000.0,
            pick(1.0) as f64 / 1000.0
        );
    }

    const QUARTERS: [ZoneId; 4] = [
        ZoneId::TOP_LEFT,
        ZoneId::TOP_RIGHT,
        ZoneId::BOTTOM_LEFT,
        ZoneId::BOTTOM_RIGHT,
    ];

    /// The starting states a quarter chord can meet, on window 2 of 1 | 2.
    #[derive(Clone, Copy, Debug)]
    enum Start {
        Tiled,
        MaximizedTiled,
        Floating,
        Snapped(ZoneId),
        Fullscreen,
    }

    fn starts() -> Vec<Start> {
        let mut starts = vec![
            Start::Tiled,
            Start::MaximizedTiled,
            Start::Floating,
            Start::Fullscreen,
        ];
        for zone in [
            ZoneId::FULL,
            ZoneId::LEFT,
            ZoneId::RIGHT,
            ZoneId::TOP_LEFT,
            ZoneId::TOP_RIGHT,
            ZoneId::BOTTOM_LEFT,
            ZoneId::BOTTOM_RIGHT,
        ] {
            starts.push(Start::Snapped(zone));
        }
        starts
    }

    fn layout_in(area: Rect, start: Start) -> MonitorLayout {
        let mut layout = MonitorLayout::new(area);
        layout.open(id(1), NewWindow::default());
        layout.open(id(2), NewWindow::default());
        // On an output too small for the minimum tile (3x2) they float (owner, M19b):
        // they get their first rectangle as they would when mapping.
        for n in [1, 2] {
            layout.place(id(n), (1, 1));
        }
        match start {
            Start::Tiled => {}
            Start::MaximizedTiled => assert!(layout.set_maximized(id(2), true)),
            Start::Floating => {
                layout.toggle(id(2));
            }
            Start::Snapped(zone) => assert!(layout.snap(id(2), zone)),
            Start::Fullscreen => assert!(layout.set_fullscreen(id(2), true)),
        }
        layout
    }

    #[test]
    fn quarter_chords_from_every_state() {
        for area in [
            Rect::new(0, 0, 800, 600),
            Rect::new(0, 0, 801, 601),
            Rect::new(0, 0, 3, 2),
        ] {
            for start in starts() {
                for zone in QUARTERS {
                    let mut layout = layout_in(area, start);
                    let before = layout.rect_of(id(2));
                    let changed = layout.snap_quarter(id(2), zone);
                    let case = format!("{area:?} {start:?} {zone:?}");
                    match start {
                        Start::Fullscreen => {
                            assert!(!changed, "{case}: fullscreen ignores it");
                            assert_eq!(layout.fullscreen(), Some(id(2)), "{case}");
                        }
                        Start::Snapped(z) if z == zone => {
                            assert!(!changed, "{case}: already there");
                            assert_eq!(layout.rect_of(id(2)), before, "{case}");
                        }
                        _ => {
                            assert!(changed, "{case}");
                            assert_eq!(layout.mode(id(2)), Some(Mode::Floating), "{case}");
                            assert_eq!(layout.snapped_zone(id(2)), Some(zone), "{case}");
                            assert_eq!(layout.rect_of(id(2)), layout.zone_rect(zone), "{case}");
                            assert!(!layout.is_maximized(id(2)), "{case}");
                        }
                    }
                    layout.check_invariants();
                }
            }
        }
    }

    #[test]
    fn the_four_quarters_cover_the_output_exactly() {
        for area in [
            Rect::new(0, 0, 800, 600),
            Rect::new(0, 0, 801, 601),
            Rect::new(0, 0, 3, 2),
            Rect::new(0, 0, 1, 1),
        ] {
            let layout = MonitorLayout::new(area);
            let rects: Vec<Rect> = QUARTERS
                .iter()
                .map(|z| layout.zone_rect(*z).expect("default zone"))
                .collect();
            let total: i64 = rects.iter().map(|r| r.w as i64 * r.h as i64).sum();
            assert_eq!(total, area.w as i64 * area.h as i64, "{area:?}");
            for (i, a) in rects.iter().enumerate() {
                assert!(a.x >= 0 && a.y >= 0 && a.right() <= area.w && a.bottom() <= area.h);
                for b in &rects[i + 1..] {
                    let overlap =
                        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom();
                    assert!(!overlap, "{area:?}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn quarter_chords_keep_the_pre_snap_rectangle() {
        // From a floating rectangle.
        let mut layout = layout_in(AREA, Start::Floating);
        let start = Rect::new(120, 80, 300, 200);
        layout.set_floating_rect(id(2), start);
        assert!(layout.snap_quarter(id(2), ZoneId::TOP_RIGHT));
        assert!(layout.snap_quarter(id(2), ZoneId::BOTTOM_LEFT));
        assert!(layout.unsnap_restore(id(2)));
        assert_eq!(layout.rect_of(id(2)), Some(start));
        // From a half: the rectangle before the half, not the half.
        layout.set_floating_rect(id(2), start);
        assert!(layout.snap_key(id(2), Direction::Left));
        assert!(layout.snap_quarter(id(2), ZoneId::BOTTOM_RIGHT));
        assert!(layout.snap_key(id(2), Direction::Down)); // quarter -> right half
        assert!(layout.snap_key(id(2), Direction::Down)); // restore
        assert_eq!(layout.rect_of(id(2)), Some(start));
        // From a tiled window: its tile.
        let mut layout = layout_in(AREA, Start::Tiled);
        let tile = layout.rect_of(id(2)).expect("tile");
        assert!(layout.snap_quarter(id(2), ZoneId::TOP_LEFT));
        assert!(layout.unsnap_restore(id(2)));
        assert_eq!(layout.rect_of(id(2)), Some(tile));
        layout.check_invariants();
    }

    #[test]
    fn fixed_size_windows_ignore_quarter_chords() {
        let mut layout = MonitorLayout::new(AREA);
        layout.open(
            id(1),
            NewWindow {
                limits: SizeLimits {
                    min: (200, 100),
                    max: (200, 100),
                },
                ..NewWindow::default()
            },
        );
        layout.place(id(1), (200, 100));
        let before = layout.rect_of(id(1));
        for zone in QUARTERS {
            assert!(!layout.snap_quarter(id(1), zone));
        }
        assert_eq!(layout.rect_of(id(1)), before);
    }

    /// A 30 px top panel on AREA.
    const UNDER_TOP_PANEL: Rect = Rect::new(0, 30, 800, 570);

    #[test]
    fn tiles_and_maximize_use_the_usable_area_and_fullscreen_the_output() {
        let mut layout = layout_with(2);
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        assert_eq!(rect(&layout, 1), Rect::new(0, 30, 400, 570));
        assert_eq!(rect(&layout, 2), Rect::new(400, 30, 400, 570));
        layout.set_maximized(id(1), true);
        assert_eq!(layout.shown_rect(id(1)), Some(UNDER_TOP_PANEL));
        layout.set_fullscreen(id(2), true);
        assert_eq!(layout.shown_rect(id(2)), Some(AREA));
        let size = |n| layout.presentation(id(n)).and_then(|p| p.size);
        assert_ne!(size(1), size(2), "maximize and fullscreen differ");
        layout.check_invariants();
    }

    #[test]
    fn snapped_and_maximized_windows_follow_the_usable_area() {
        let mut layout = layout_with(2);
        assert!(layout.snap(id(1), ZoneId::LEFT));
        assert!(layout.snap(id(2), ZoneId::FULL));
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        assert_eq!(rect(&layout, 1), Rect::new(0, 30, 400, 570));
        assert_eq!(rect(&layout, 2), UNDER_TOP_PANEL);
        layout.set_geometry(AREA, AREA);
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 400, 600));
        assert_eq!(rect(&layout, 2), AREA);
        layout.check_invariants();
    }

    #[test]
    fn every_edge_keeps_its_border_and_only_a_tile_loses_its_zone_at_a_panel() {
        let mut layout = layout_with(2);
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        // Tile 1: left and bottom on the output edge, top against the panel; the
        // border on all four (owner, M18a).
        let border = layout.decoration(id(1)).border;
        assert_eq!(border, Edges::ALL);
        let zones = layout.resize_zones(id(1));
        assert_eq!(
            (zones.left, zones.right, zones.top, zones.bottom),
            (false, true, false, false),
            "a tile has no zone against the panel"
        );
        // Snapped to the left half: a floating window keeps its zone on the panel edge.
        assert!(layout.snap(id(2), ZoneId::LEFT));
        let zones = layout.resize_zones(id(2));
        assert_eq!(
            (zones.left, zones.right, zones.top, zones.bottom),
            (false, true, true, false)
        );
        let border = layout.decoration(id(2)).border;
        assert_eq!(border, Edges::ALL);
        layout.check_invariants();
    }

    #[test]
    fn a_maximized_tile_has_no_zone_on_the_usable_boundary_a_maximized_float_does() {
        let mut layout = layout_with(2);
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        layout.set_maximized(id(1), true);
        assert_eq!(layout.resize_zones(id(1)), Edges::NONE, "maximized tile");
        assert!(layout.snap(id(2), ZoneId::FULL));
        let zones = layout.resize_zones(id(2));
        assert_eq!(
            (zones.left, zones.right, zones.top, zones.bottom),
            (false, false, true, false),
            "a maximized floating window keeps its zone against the panel"
        );
        layout.check_invariants();
    }

    #[test]
    fn a_floating_window_under_a_new_top_panel_moves_down_and_stays() {
        let mut layout = layout_with(1);
        layout.toggle(id(1));
        layout.set_floating_rect(id(1), Rect::new(100, 10, 300, 200));
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        assert_eq!(rect(&layout, 1), Rect::new(100, 30, 300, 200));
        layout.set_geometry(AREA, AREA);
        assert_eq!(
            rect(&layout, 1),
            Rect::new(100, 30, 300, 200),
            "not moved back"
        );
        layout.check_invariants();
    }

    #[test]
    fn a_mouse_drag_goes_under_a_bottom_panel_and_nothing_else_pushes_it_further() {
        // Owner, 2026-12-10 (the first hardware run of the desktop): a drag towards the
        // dock stopped with 55 px above it while the pointer went on.
        let mut layout = layout_with(1);
        layout.toggle(id(1));
        let above_panel = Rect::new(0, 0, 800, 490);
        layout.set_geometry(AREA, above_panel);
        layout.set_floating_rect(id(1), Rect::new(100, 100, 300, 200));
        // The pointer bounds it: the drag goes under the panel to the output's edge.
        layout.drag_floating_rect(id(1), Rect::new(100, 580, 300, 200));
        assert_eq!(rect(&layout, 1), Rect::new(100, 580, 300, 200));
        // The layout alone keeps its top edge on the output.
        layout.drag_floating_rect(id(1), Rect::new(100, 900, 300, 200));
        assert_eq!(rect(&layout, 1), Rect::new(100, 599, 300, 200));
        layout.drag_floating_rect(id(1), Rect::new(100, 580, 300, 200));
        layout.check_invariants();
        // Keyboard steps: down does not push it further, up moves it (not pulled in).
        layout.move_by(id(1), 0, 34);
        assert_eq!(rect(&layout, 1), Rect::new(100, 580, 300, 200));
        layout.move_by(id(1), 0, -34);
        assert_eq!(rect(&layout, 1), Rect::new(100, 546, 300, 200));
        layout.move_by(id(1), 0, -34);
        assert_eq!(rect(&layout, 1), Rect::new(100, 512, 300, 200));
        // The sides: 55 px stay inside the output (a side panel does not stop a drag).
        let right_of_panel = Rect::new(110, 0, 690, 600);
        layout.set_geometry(AREA, right_of_panel);
        layout.drag_floating_rect(id(1), Rect::new(-400, 200, 300, 200));
        assert_eq!(rect(&layout, 1), Rect::new(-245, 200, 300, 200));
        // A keyboard step left keeps it, right moves it.
        layout.move_by(id(1), -34, 0);
        assert_eq!(rect(&layout, 1).x, -245);
        layout.move_by(id(1), 34, 0);
        assert_eq!(rect(&layout, 1).x, -211);
        layout.check_invariants();
        // A real change of the usable area moves it back inside (55 px in the area).
        layout.set_geometry(AREA, Rect::new(110, 0, 690, 590));
        assert_eq!(rect(&layout, 1), Rect::new(-135, 200, 300, 200));
        layout.check_invariants();
    }

    #[test]
    fn the_visibility_rule_counts_pixels_inside_the_usable_area() {
        let mut layout = layout_with(1);
        layout.toggle(id(1));
        layout.set_floating_rect(id(1), Rect::new(100, 560, 300, 200));
        // A 100 px bottom panel: at least MIN_VISIBLE (55) px must stay above it.
        let above_panel = Rect::new(0, 0, 800, 500);
        layout.set_geometry(AREA, above_panel);
        assert_eq!(rect(&layout, 1), Rect::new(100, 445, 300, 200));
        // A drag towards the panel stops at the same place.
        layout.set_floating_rect(id(1), Rect::new(100, 590, 300, 200));
        assert_eq!(rect(&layout, 1), Rect::new(100, 445, 300, 200));
        layout.check_invariants();
    }

    #[test]
    fn gaps_inset_interior_edges_by_floor_and_remainder() {
        let mut layout = layout_with(2);
        layout.set_gaps(Gaps::new(0, 8));
        assert_eq!(layout.shown_rect(id(1)), Some(Rect::new(0, 0, 396, 600)));
        assert_eq!(layout.shown_rect(id(2)), Some(Rect::new(404, 0, 396, 600)));
        // The layout rectangles stay exact.
        assert_eq!(rect(&layout, 1), Rect::new(0, 0, 400, 600));
        layout.set_gaps(Gaps::new(0, 7));
        assert_eq!(
            layout.shown_rect(id(1)),
            Some(Rect::new(0, 0, 396, 600)),
            "4 on the right"
        );
        assert_eq!(
            layout.shown_rect(id(2)),
            Some(Rect::new(403, 0, 397, 600)),
            "3 on the left"
        );
        layout.check_invariants();
    }

    #[test]
    fn gaps_stop_at_the_usable_area_and_skip_floating_maximized_fullscreen() {
        let mut layout = layout_with(3);
        layout.set_gaps(Gaps::new(0, 8));
        layout.set_geometry(AREA, UNDER_TOP_PANEL);
        // A panel edge is the usable area's boundary: no gap there.
        for n in 1..=3 {
            let shown = layout.shown_rect(id(n)).expect("shown");
            let tile = rect(&layout, n);
            if tile.y == UNDER_TOP_PANEL.y {
                assert_eq!(shown.y, tile.y, "window {n}: no gap against the panel");
            }
        }
        // Snapped: inset like a tile; maximized: the usable area.
        assert!(layout.snap(id(1), ZoneId::LEFT));
        assert_eq!(layout.shown_rect(id(1)), Some(Rect::new(0, 30, 396, 570)));
        assert!(layout.snap(id(1), ZoneId::FULL));
        assert_eq!(layout.shown_rect(id(1)), Some(UNDER_TOP_PANEL));
        // Plain floating: its own rectangle.
        layout.unsnap_restore(id(1));
        layout.set_floating_rect(id(1), Rect::new(100, 100, 300, 200));
        assert_eq!(
            layout.shown_rect(id(1)),
            Some(Rect::new(100, 100, 300, 200))
        );
        // Fullscreen: the whole output.
        layout.set_fullscreen(id(2), true);
        assert_eq!(layout.shown_rect(id(2)), Some(AREA));
        layout.check_invariants();
    }

    #[test]
    fn a_gap_never_shrinks_a_window_below_one_pixel() {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 9, 9));
        for n in 1..=6 {
            layout.open(id(n), NewWindow::default());
        }
        layout.set_gaps(Gaps::new(0, 64));
        for (w, r, _) in layout.stacking() {
            assert!(
                r.w >= 1.min(rect(&layout, w.0).w) && r.h >= 1.min(rect(&layout, w.0).h),
                "{w:?} {r:?}"
            );
        }
        layout.check_invariants();
    }

    #[test]
    fn resize_zones_and_hits_follow_the_visible_rectangle() {
        let mut layout = layout_with(2);
        layout.set_gaps(Gaps::new(0, 8));
        // The gap belongs to nothing; the tiles are hit inside their visible rectangles.
        assert_eq!(layout.window_at(398, 300), None);
        assert_eq!(layout.window_at(395, 300), Some(id(1)));
        assert_eq!(layout.window_at(404, 300), Some(id(2)));
        // Rule A still uses the layout rectangles.
        assert_eq!(layout.tile_at(398, 300), Some(id(1)));
        // Tile 1's right zone is inside its visible rectangle.
        let shown = layout.shown_rect(id(1)).expect("shown");
        let zones = layout.resize_zones(id(1));
        assert!(zones.right && !zones.left);
        let hit = layout
            .decoration(id(1))
            .hit(shown, zones, AREA, &[], shown.right() - 2, 300);
        assert!(
            matches!(hit, Some(super::super::decor::Part::Resize(e)) if e.right),
            "{hit:?}"
        );
    }

    /// A tile floats from its visible (inset) rectangle, and tile-all at gap 8 still
    /// restores the identical tree and layout rectangles.
    #[test]
    fn a_tile_floats_from_its_visible_rectangle_and_tile_all_is_lossless() {
        let mut layout = layout_with(3);
        layout.set_gaps(Gaps::new(0, 8));
        let shown = layout.shown_rect(id(1)).expect("shown");
        assert!(layout.float_in_place(id(1)));
        assert_eq!(rect(&layout, 1), shown, "drag: no jump");
        layout.tile_all();
        let tree = layout.tree().clone();
        let tiles = layout.tiled_rects();
        let visible: Vec<Rect> = (1..=3)
            .map(|n| layout.shown_rect(id(n)).expect("shown"))
            .collect();
        layout.float_all();
        for n in 1..=3 {
            assert_eq!(
                Some(rect(&layout, n)),
                Some(visible[n as usize - 1]),
                "float-all: window {n}"
            );
        }
        layout.tile_all();
        assert_eq!(layout.tree(), &tree, "identical tree");
        assert_eq!(layout.tiled_rects(), tiles, "identical layout rectangles");
        // The keybind (toggle) too, the first time a tile floats.
        let shown = layout.shown_rect(id(2)).expect("shown");
        assert!(layout.toggle(id(2)));
        assert_eq!(rect(&layout, 2), shown);
        layout.check_invariants();
    }

    #[test]
    fn the_snap_preview_is_the_visible_rectangle() {
        let mut layout = layout_with(1);
        layout.set_gaps(Gaps::new(0, 8));
        assert_eq!(
            layout.zone_visible_rect(ZoneId::LEFT),
            Some(Rect::new(0, 0, 396, 600))
        );
        assert_eq!(
            layout.zone_visible_rect(ZoneId::TOP_RIGHT),
            Some(Rect::new(404, 0, 396, 296))
        );
        assert_eq!(
            layout.zone_visible_rect(ZoneId::FULL),
            Some(AREA),
            "the top zone is exact"
        );
        assert!(layout.snap(id(1), ZoneId::LEFT));
        assert_eq!(
            layout.shown_rect(id(1)),
            layout.zone_visible_rect(ZoneId::LEFT)
        );
    }

    /// Which corners of a window are rounded, top-left, top-right, bottom-right,
    /// bottom-left (None: drawn square).
    fn corners(layout: &MonitorLayout, n: u64) -> Option<[bool; 4]> {
        layout.shape(id(n), 1.0).map(|s| s.radii.map(|r| r > 0.0))
    }

    /// No corner rule any more (owner, M18a): every tile, snapped and maximized window
    /// is rounded on all four corners, at every output corner and edge, with a panel
    /// and the gaps.
    #[test]
    fn every_corner_is_rounded_with_panels_gaps_maximize_and_snaps() {
        let mut layout = layout_with(3); // 1 | (2 / 3)
        for n in 1..=3 {
            layout.set_server_side(id(n), true);
        }
        layout.set_gaps(Gaps::DEFAULT);
        layout.set_radius(13);
        // A 32 px top panel: the window sits 13 px below it.
        layout.set_geometry(AREA, Rect::new(0, 32, 800, 568));
        assert_eq!(layout.shown_rect(id(1)), Some(Rect::new(13, 45, 383, 542)));
        let all = Some([true; 4]);
        for n in 1..=3 {
            assert_eq!(corners(&layout, n), all, "tile {n}");
        }
        let shape = layout.shape(id(2), 2.0).expect("rounded");
        assert_eq!(shape.radii, [26.0; 4], "13 px at scale 2");
        assert!(layout.set_maximized(id(1), true));
        assert_eq!(corners(&layout, 1), all, "maximized");
        assert!(layout.set_maximized(id(1), false));
        assert!(layout.float_in_place(id(1)));
        for zone in [
            ZoneId::LEFT,
            ZoneId::TOP_RIGHT,
            ZoneId::BOTTOM_LEFT,
            ZoneId::FULL,
        ] {
            assert!(layout.snap(id(1), zone));
            assert_eq!(corners(&layout, 1), all, "{zone:?}");
        }
        layout.set_floating_rect(id(1), Rect::new(100, 100, 300, 200));
        assert_eq!(corners(&layout, 1), all, "floating");
        // Fullscreen is square; windows with their own decorations are rounded too
        // (owner, 2026-12-17).
        assert!(layout.set_fullscreen(id(1), true));
        assert_eq!(corners(&layout, 1), None, "fullscreen");
        assert!(layout.set_fullscreen(id(1), false));
        layout.set_server_side(id(2), false);
        assert_eq!(corners(&layout, 2), all, "client-side decorations");
        // Radius 0 (the setting's None): square, and still a shape, which the blur and
        // the outline need; fullscreen still has none.
        layout.set_radius(0);
        assert_eq!(corners(&layout, 3), Some([false; 4]), "radius 0");
        assert!(layout.set_fullscreen(id(1), true));
        assert_eq!(corners(&layout, 1), None, "fullscreen at radius 0");
    }

    /// Five app windows (each with Files' client minimum, 720 x 480 plus the bar) opened
    /// one after another while the default mode is floating, on the owner's 5120 x 1440
    /// with the dock: each placeholder splits the newest one side by side (a floating
    /// target has no tile, so the whole area decides), so the leaves halve: 2560, 1280,
    /// 640... The windows whose leaf is under their client's minimum did not tile
    /// (owner, 2026-12-18: "Text Editor, Gallery and System monitor do nothing when
    /// tiled"; it was the order they were opened in, not the apps).
    fn floating_apps(min: (i32, i32)) -> MonitorLayout {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 5120, 1330));
        layout.set_default_mode(Mode::Floating);
        for n in 1..=5 {
            let new = NewWindow {
                limits: SizeLimits { min, max: (0, 0) },
                server_side: true,
                ..Default::default()
            };
            layout.open(id(n), new);
            layout.place(id(n), (1500, 1000));
        }
        layout
    }

    /// Tile-all returns every window to its leaf, lossless, whatever its minimum
    /// (owner, 2026-12-19, R2; under the 2026-12-18 rule apps whose minimum did not fit
    /// their leaf were tiled elsewhere, and others stayed floating).
    #[test]
    fn tile_all_returns_every_window_to_its_leaf_whatever_its_minimum() {
        let mut control = floating_apps((0, 0));
        control.tile_all();
        assert!((1..=5).all(|n| control.mode(id(n)) == Some(Mode::Tiled)));
        let mut layout = floating_apps((720, 480));
        layout.tile_all();
        for n in 1..=5 {
            assert_eq!(layout.mode(id(n)), Some(Mode::Tiled), "window {n}");
        }
        assert_eq!(
            tree_text(&layout),
            tree_text(&control),
            "the leaves as made"
        );
        layout.check_invariants();
        // Floating them all and tiling them again gives the same tree.
        let tree = tree_text(&layout);
        layout.float_all();
        layout.tile_all();
        assert_eq!(tree_text(&layout), tree);
        // Two apps that cannot both hold their minimum tile anyway.
        let mut small = MonitorLayout::new(Rect::new(0, 0, 1000, 700));
        small.set_default_mode(Mode::Floating);
        for n in 1..=2 {
            let new = NewWindow {
                limits: SizeLimits {
                    min: (720, 480),
                    max: (0, 0),
                },
                server_side: true,
                ..Default::default()
            };
            small.open(id(n), new);
            small.place(id(n), (800, 500));
        }
        small.tile_all();
        assert_eq!(small.mode(id(1)), Some(Mode::Tiled));
        assert_eq!(small.mode(id(2)), Some(Mode::Tiled));
        assert_eq!(rect(&small, 1), Rect::new(0, 0, 500, 700));
        assert_eq!(rect(&small, 2), Rect::new(500, 0, 500, 700));
        small.check_invariants();
    }

    /// mod+F on a floating window that was not moved returns it to its leaf; when that
    /// leaf cannot hold it (under the minimum tile or its client's minimum) it is
    /// inserted at its centre by the insertion rule instead, and never refused (owner,
    /// 2026-12-19, R6).
    /// A tile under the 233 x 144 minimum (ordinary with R2) floated with mod+F and
    /// tiled again unmoved returns to its leaf, ratios and all (owner, 2026-12-19, R6);
    /// only a client minimum the leaf cannot hold sends it to its centre.
    #[test]
    fn toggle_twice_restores_a_small_tile_exactly() {
        let mut layout = MonitorLayout::new(Rect::new(0, 0, 800, 400));
        for n in 1..=4 {
            layout.open(id(n), NewWindow::default());
        }
        // 1 | (2 | (3 / 4)): 3 and 4 are 200 x 200, under the minimum width.
        let small = rect(&layout, 4);
        assert!(small.w < MIN_TILE_SIZE.0, "{small:?}");
        let tree = layout.tree().clone();
        assert!(layout.toggle(id(4)));
        assert_eq!(layout.mode(id(4)), Some(Mode::Floating));
        assert!(layout.toggle(id(4)));
        assert_eq!(layout.tree(), &tree, "the identical tree");
        assert_eq!(rect(&layout, 4), small);
        layout.check_invariants();
    }

    #[test]
    fn toggle_tiles_an_app_whose_leaf_is_under_its_minimum_at_its_centre() {
        let mut layout = floating_apps((720, 480));
        let mut at_centre = 0;
        for n in 1..=5 {
            let mut leaf = layout.clone();
            leaf.tile(id(n));
            let rect = layout.rect_of(id(n)).expect("placed");
            let centre = (rect.x + rect.w / 2, rect.y + rect.h / 2);
            assert!(layout.toggle(id(n)), "mod+F tiles window {n}");
            assert_eq!(layout.mode(id(n)), Some(Mode::Tiled), "window {n}");
            if leaf.holds_client_minimum(id(n)) {
                assert_eq!(layout.tree(), leaf.tree(), "window {n} back in its leaf");
            } else {
                at_centre += 1;
                let mut plan = layout.clone();
                plan.tree.remove_returning_sibling(id(n));
                let under = plan.tile_for_point(centre.0, centre.1);
                assert_eq!(
                    layout.tree().sibling_leaf(id(n)),
                    under,
                    "window {n} split the tile at its centre"
                );
            }
            layout.check_invariants();
        }
        assert!(at_centre > 0, "some leaf was too small");
        // Floating it again and back is lossless where it fits.
        let tree = tree_text(&layout);
        assert!(layout.toggle(id(1)));
        assert!(layout.toggle(id(1)));
        assert_eq!(tree_text(&layout), tree);
    }
}
