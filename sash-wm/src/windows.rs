// SPDX-License-Identifier: Apache-2.0

//! Window management: connects the monitor layout to Wayland windows. Window ids,
//! configures, positions, keyboard focus, keybind actions and drags.
//!
//! A toplevel enters the layout on its initial commit. A tiled window's initial
//! configure carries its tile size; a floating one gets 0x0 (the client chooses) and is
//! placed when its first buffer arrives. It leaves the layout when it unmaps (null
//! buffer) or is destroyed.
//!
//! Resize synchronisation: every changed window is configured in the same batch. Tiled
//! windows are drawn at their tile origin and clipped to the tile; floating, maximized
//! and fullscreen windows are drawn unclipped.
//!
//! Drags: a move follows the pointer, snaps window edges to nearby edges (not with
//! Shift held) and, when the pointer is in a snap zone, shows a preview and snaps the
//! window on release. Pulling a snapped window out restores its pre-snap size.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use smithay::{
    desktop::{Window, WindowSurfaceType, utils::under_from_surface_tree},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, SERIAL_COUNTER, Size},
    wayland::{compositor, shell::xdg::SurfaceCachedState},
};

use crate::{
    keybinds::Action,
    layout::{
        Direction, Edges, Layer, Mode, MonitorLayout, NewWindow, Presentation, Rect, STEP,
        SizeLimits, TiledResize, WindowId, ZoneId,
        decor::{Decoration, Part},
        layers::{self, LayerSurface},
        quadrant_corner, resize_rect, resize_zone,
        workspaces::Workspaces,
    },
    popups::popups_of,
    state::Sash,
};

/// A debug-only override of a geometry constant (0 to 64 px), to compare by eye; no
/// setting. Absent from release builds (tools/check-release.sh).
#[cfg(debug_assertions)]
fn debug_px(var: &str) -> Option<i32> {
    let px = std::env::var(var)
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|px| (0..=64).contains(px))?;
    tracing::info!(px, var, "debug override");
    Some(px)
}

/// The gaps of the setting `windows.gaps` (sash-theme has the sizes; normal is outer 13
/// and inner 8). Debug builds only: SASH_DEBUG_OUTER_GAP_PX and SASH_DEBUG_INNER_GAP_PX
/// each win over the setting.
fn chosen_gaps(chosen: sash_theme::WindowGaps) -> crate::layout::gaps::Gaps {
    use crate::layout::gaps::Gaps;
    let gaps = Gaps::of(chosen);
    #[cfg(debug_assertions)]
    let gaps = Gaps::new(
        debug_px("SASH_DEBUG_OUTER_GAP_PX").unwrap_or(gaps.outer),
        debug_px("SASH_DEBUG_INNER_GAP_PX").unwrap_or(gaps.inner),
    );
    gaps
}

/// The corner radius of the setting `windows.corners` (normal is 13 px). Debug builds only:
/// SASH_DEBUG_RADIUS_PX wins over the setting.
fn chosen_radius(chosen: sash_theme::WindowCorners) -> i32 {
    #[cfg(debug_assertions)]
    if let Some(px) = debug_px("SASH_DEBUG_RADIUS_PX") {
        return px;
    }
    chosen.radius()
}

/// How long drag configures wait for a frame before they are sent anyway.
const FRAME_FALLBACK: Duration = Duration::from_millis(16);

/// What was last sent to a client in a configure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sent {
    presentation: Presentation,
    resizing: bool,
    /// The xdg activated state: the window has keyboard focus (owner, M19a).
    activated: bool,
    /// The xdg suspended state: on a workspace that is not shown (owner, 2026-12-16).
    suspended: bool,
}

impl Sent {
    fn size(&self) -> (i32, i32) {
        self.presentation.size.unwrap_or((0, 0))
    }
}

/// A toplevel known to the compositor.
pub struct Managed {
    pub id: WindowId,
    pub window: Window,
    /// Whether the client has committed a buffer since entering the layout.
    pub mapped: bool,
    /// The client negotiated xdg-decoration (always answered server-side).
    pub server_side: bool,
    /// A first-party app's things in the window's bar (window_bar.rs).
    pub row: Option<crate::window_bar::Row>,
    sent: Option<Sent>,
    /// Send a configure even if nothing changed (a client request needs an answer).
    reply_due: bool,
    /// When a configure with a new size was sent and not yet answered by a buffer of
    /// that size (stale-content measurement).
    resize_sent_at: Option<Instant>,
    /// When it last entered the layout (an activation token made before goes with it
    /// to the token's monitor; activation.rs).
    pub opened_at: Instant,
}

/// An interactive move or resize.
#[derive(Clone, Copy, Debug)]
pub enum DragKind {
    Move,
    Resize(Edges),
}

/// A drag in progress.
#[derive(Clone, Debug)]
pub struct Drag {
    pub window: WindowId,
    pub kind: DragKind,
    /// A resize of a tiled window: the splits being moved.
    tiled: Option<TiledResize>,
    /// The window's rectangle and the pointer position the drag is measured from
    /// (moved when a snapped window is pulled out of its zone).
    from: Rect,
    pressed_at: Point<f64, Logical>,
    /// The snap zone the pointer is in (moves only).
    zone: Option<ZoneId>,
    /// The last motion handled, with Shift's state (it only matters to a floating
    /// window's drag and to old replays): a motion that changes neither (the pointer
    /// pinned at a screen edge) changes nothing and draws no frame.
    last: Option<(Point<f64, Logical>, bool)>,
    /// A move that started on a tile: tiled again at the pointer on release (owner,
    /// M19c; in either default mode, owner 2026-12-16), whatever is under the pointer
    /// (owner, 2026-12-19: no snap zone, Shift or missed spot floats it; only mod+F).
    retile: Option<Retile>,
}

impl Drag {
    /// Whether this drag keeps a tile tiled (owner, 2026-12-19): a move that started
    /// on a tile. Snap zones do not apply to it and Shift does not float it.
    fn keeps_tile(&self, layout: &Workspaces) -> bool {
        #[cfg(test)]
        if layout.old_drops() {
            return false;
        }
        let _ = layout;
        self.retile.is_some()
    }
}

/// The workspaces a monitor took with it when it went away (M3): their hotplug tags in
/// order, and which of them was shown.
#[derive(Clone, Debug)]
struct Departed {
    connector: String,
    homes: Vec<u64>,
    shown: Option<u64>,
}

/// A monitor's origin (0, 0 for an index out of range).
fn to_origin(monitors: &[crate::monitors::Monitor], index: usize) -> (i32, i32) {
    monitors.get(index).map_or((0, 0), |m| m.origin)
}

/// A dragged tile (owner, M19c; docs/plan.md, "M19c rules").
#[derive(Clone, Copy, Debug)]
struct Retile {
    /// Its visible rectangle at the press: a release inside returns it to its leaf.
    origin: Rect,
    /// mod+F during the drag: float at release instead.
    float: bool,
}

pub struct Windows {
    /// The monitors in arrangement order (monitors.rs: the connector order; their
    /// numbers); never empty. The primary is `primary_name`'s, else the first.
    /// `Windows` dereferences to the focus monitor (or the monitor being
    /// drawn), so `windows.layout` is its workspaces.
    monitors: Vec<crate::monitors::Monitor>,
    /// The monitor holding the keyboard-focused window (monitors.rs).
    focus_monitor: usize,
    /// The active monitor: where the last real input was (monitors.rs).
    active_monitor: usize,
    /// While one monitor is drawn or hit-tested: that monitor (`Windows::view`).
    view: std::cell::Cell<Option<usize>>,
    next_monitor: u32,
    /// When each window last had the keyboard (a counter), across monitors: the
    /// window switcher's order with several monitors (M1.7).
    focus_stamps: HashMap<WindowId, u64>,
    focus_stamp: u64,
    /// Hotplug (multi-monitor M3): the workspaces of monitors that went away, per
    /// connector, to take back when it returns in this session.
    departed: Vec<Departed>,
    /// The next hotplug tag for a workspace (`MonitorLayout::home`).
    next_home: u64,
    /// Multi-monitor M4.1: the origin chosen for each output (by its name), kept for
    /// the session; the arrangement is normalised from them (monitors.rs). An output
    /// without one goes to the right of the others.
    wanted_origins: Vec<(String, (i32, i32))>,
    /// The output chosen as the primary (`monitors.primary`), if it is connected.
    primary_name: Option<String>,
    list: Vec<Managed>,
    next_id: u64,
    /// The drag in progress.
    pub drag: Option<Drag>,
    /// A drag changed the layout; its configures are due with the next frame.
    arrange_pending: bool,
    /// The FRAME_FALLBACK timer is running.
    fallback_armed: bool,
    /// Buttons whose press started a drag or was mod+click; their release is not
    /// delivered either.
    pub swallowed_buttons: Vec<u32>,
    /// mod+scroll wheel: the part of a notch not used yet (v120 units; workspace.rs).
    pub scroll_v120: i32,
    /// When the oldest input whose effect is not on screen yet arrived (latency logging).
    pub input_pending_since: Option<Instant>,
}

impl std::ops::Deref for Windows {
    type Target = crate::monitors::Monitor;

    fn deref(&self) -> &crate::monitors::Monitor {
        &self.monitors[self.current_index()]
    }
}

impl std::ops::DerefMut for Windows {
    fn deref_mut(&mut self) -> &mut crate::monitors::Monitor {
        let i = self.current_index();
        &mut self.monitors[i]
    }
}

/// Restores the view when dropped (`Windows::view`).
pub struct ViewGuard<'a> {
    cell: &'a std::cell::Cell<Option<usize>>,
    before: Option<usize>,
}

impl Drop for ViewGuard<'_> {
    fn drop(&mut self) {
        self.cell.set(self.before);
    }
}

impl Windows {
    pub fn new() -> Self {
        let mut layout = MonitorLayout::new(Rect::default());
        layout.set_gaps(chosen_gaps(Default::default()));
        layout.set_radius(chosen_radius(Default::default()));
        Self {
            monitors: vec![crate::monitors::Monitor::new(
                crate::monitors::MonitorId(0),
                Workspaces::new(layout),
            )],
            focus_monitor: 0,
            active_monitor: 0,
            view: std::cell::Cell::new(None),
            next_monitor: 1,
            focus_stamps: HashMap::new(),
            focus_stamp: 0,
            departed: Vec::new(),
            next_home: 1,
            wanted_origins: Vec::new(),
            primary_name: None,
            list: Vec::new(),
            next_id: 1,
            drag: None,
            arrange_pending: false,
            fallback_armed: false,
            swallowed_buttons: Vec::new(),
            scroll_v120: 0,
            input_pending_since: None,
        }
    }

    /// The monitor `Windows` dereferences to: the view while one is set, else the focus
    /// monitor.
    fn current_index(&self) -> usize {
        self.view.get().unwrap_or(self.focus_monitor)
    }

    /// Dereferences to monitor `index` until the guard is dropped (drawing and
    /// hit-testing one monitor; takes `&self`, hence the cell).
    pub fn view(&self, index: usize) -> ViewGuard<'_> {
        let before = self.view.replace(Some(index.min(self.monitors.len() - 1)));
        ViewGuard {
            cell: &self.view,
            before,
        }
    }

    /// The monitor being drawn or hit-tested, else the focus monitor.
    pub fn current(&self) -> usize {
        self.current_index()
    }

    /// Every monitor, in arrangement order.
    pub fn monitors(&self) -> &[crate::monitors::Monitor] {
        &self.monitors
    }

    pub fn monitor(&self, index: usize) -> &crate::monitors::Monitor {
        &self.monitors[index]
    }

    pub fn monitor_mut(&mut self, index: usize) -> &mut crate::monitors::Monitor {
        &mut self.monitors[index]
    }

    /// The primary monitor: the one chosen (`monitors.primary`, M4.1) while it is
    /// connected, else the first in the arrangement.
    pub fn primary(&self) -> &crate::monitors::Monitor {
        &self.monitors[self.primary_index()]
    }

    /// The primary monitor's index.
    pub fn primary_index(&self) -> usize {
        self.primary_name
            .as_deref()
            .and_then(|name| self.index_named(name))
            .unwrap_or(0)
    }

    /// The index of the monitor whose output is `name`.
    pub fn index_named(&self, name: &str) -> Option<usize> {
        self.monitors
            .iter()
            .position(|m| m.output.as_ref().is_some_and(|o| o.name() == name))
    }

    /// Chooses the primary by its output's name (None: the first). Returns whether
    /// the primary changed.
    pub fn set_primary_name(&mut self, name: Option<String>) -> bool {
        let before = self.primary_index();
        self.primary_name = name;
        self.primary_index() != before
    }

    /// The origin wanted for output `name` (M4.1), if one was chosen.
    pub fn wanted_origin(&self, name: &str) -> Option<(i32, i32)> {
        self.wanted_origins
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, o)| *o)
    }

    /// Chooses output `name`'s origin (None: forgotten); applied by the next
    /// `rearrange_monitors`.
    pub fn set_wanted_origin(&mut self, name: &str, origin: Option<(i32, i32)>) {
        self.wanted_origins.retain(|(n, _)| n != name);
        if let Some(origin) = origin {
            self.wanted_origins.push((name.to_owned(), origin));
        }
    }

    /// The focus monitor's index.
    pub fn focus_monitor(&self) -> usize {
        self.focus_monitor
    }

    /// The active monitor's index.
    pub fn active_monitor(&self) -> usize {
        self.active_monitor
    }

    pub fn active(&self) -> &crate::monitors::Monitor {
        &self.monitors[self.active_monitor]
    }

    /// Makes monitor `index` active. Returns whether it changed.
    pub fn set_active_monitor(&mut self, index: usize) -> bool {
        let index = index.min(self.monitors.len() - 1);
        std::mem::replace(&mut self.active_monitor, index) != index
    }

    /// Makes monitor `index` the focus monitor (and the active one): its focused
    /// window gets the keyboard. Returns whether the focus monitor changed.
    pub fn set_focus_monitor(&mut self, index: usize) -> bool {
        let index = index.min(self.monitors.len() - 1);
        self.active_monitor = index;
        std::mem::replace(&mut self.focus_monitor, index) != index
    }

    /// The monitor a window is on (any workspace).
    pub fn monitor_of(&self, window: WindowId) -> Option<usize> {
        self.monitors
            .iter()
            .position(|m| m.layout.workspace_of(window).is_some())
    }

    /// The layout of the workspace a window is on, on whichever monitor.
    pub fn layout_of(&self, window: WindowId) -> Option<&MonitorLayout> {
        self.monitors
            .iter()
            .find_map(|m| m.layout.layout_of(window))
    }

    /// How a window is decorated now, whatever workspace it is on.
    pub fn decoration_of(&self, window: WindowId) -> Decoration {
        self.layout_of(window)
            .map_or(Decoration::NONE, |l| l.decoration(window))
    }

    /// The layout of the workspace a window is on, on whichever monitor.
    pub fn layout_of_mut(&mut self, window: WindowId) -> Option<&mut MonitorLayout> {
        self.monitors
            .iter_mut()
            .find_map(|m| m.layout.layout_of_mut(window))
    }

    /// Whether a window is on a shown workspace (of any monitor): drawn, not suspended.
    pub fn is_shown(&self, window: WindowId) -> bool {
        self.monitors.iter().any(|m| m.layout.is_on_active(window))
    }

    /// The layout of a window's monitor's shown workspace, if the window is on it.
    pub fn shown_layout(&self, window: WindowId) -> Option<&MonitorLayout> {
        self.monitors
            .iter()
            .find(|m| m.layout.is_on_active(window))
            .map(|m| &*m.layout)
    }

    /// Every monitor's workspaces: the dynamic rule (layout/workspaces.rs).
    pub fn normalize(&mut self) {
        for m in &mut self.monitors {
            m.layout.normalize();
        }
    }

    /// The workspace a window is on, on its own monitor.
    pub fn workspace_of(&self, window: WindowId) -> Option<usize> {
        self.monitors
            .iter()
            .find_map(|m| m.layout.workspace_of(window))
    }

    /// Whether any monitor's layout holds the window.
    pub fn contains(&self, window: WindowId) -> bool {
        self.monitor_of(window).is_some()
    }

    /// Focuses a window wherever it is: its monitor becomes the focus monitor (and the
    /// active one) and its layout focuses it (ending that monitor's fullscreen if it is
    /// another window's). Returns whether anything changed.
    /// Notes that `window` has the keyboard now (`sync_keyboard_focus`).
    pub fn note_keyboard(&mut self, window: WindowId) {
        if self.focus_stamps.get(&window) != Some(&self.focus_stamp) {
            self.focus_stamp += 1;
            self.focus_stamps.insert(window, self.focus_stamp);
        }
        self.focus_stamps
            .retain(|w, _| self.list.iter().any(|m| m.id == *w));
    }

    /// Every monitor's shown workspace's windows, most recently used first (the window
    /// switcher, M1.7). One monitor: its layout's own order.
    pub fn recent_first_everywhere(&self) -> Vec<WindowId> {
        if self.monitors.len() == 1 {
            return self.monitors[0].layout.recent_first_all();
        }
        let mut order: Vec<WindowId> = self
            .monitors
            .iter()
            .flat_map(|m| m.layout.recent_first_all())
            .collect();
        order.sort_by_key(|w| std::cmp::Reverse(self.focus_stamps.get(w).copied().unwrap_or(0)));
        order
    }

    pub fn focus(&mut self, window: WindowId) -> bool {
        let Some(m) = self.monitor_of(window) else {
            return false;
        };
        let moved = self.set_focus_monitor(m);
        self.monitors[m].layout.focus(window) || moved
    }

    /// Focuses a window the pointer entered (sloppy focus) wherever it is: as the
    /// layout's `pointer_focus` (never raised, never in place of that monitor's
    /// fullscreen window); its monitor becomes the focus monitor if it took focus.
    pub fn pointer_focus(&mut self, window: WindowId) -> bool {
        let Some(m) = self.monitor_of(window) else {
            return false;
        };
        if !self.monitors[m].layout.pointer_focus(window) {
            // Already its monitor's focused window, but another monitor has the keyboard.
            if m != self.focus_monitor && self.monitors[m].layout.focused() == Some(window) {
                self.set_focus_monitor(m);
                return true;
            }
            return false;
        }
        self.set_focus_monitor(m);
        true
    }

    /// The window with keyboard focus (the focus monitor's focused window), whatever
    /// monitor is being drawn.
    pub fn focused(&self) -> Option<WindowId> {
        self.monitors[self.focus_monitor].layout.focused()
    }

    /// The global rectangles of every monitor, in arrangement order.
    pub fn monitor_rects(&self) -> Vec<Rect> {
        self.monitors.iter().map(|m| m.global()).collect()
    }

    /// The monitor whose output holds a global point.
    pub fn monitor_at(&self, x: f64, y: f64) -> Option<usize> {
        crate::monitors::index_at(&self.monitor_rects(), x, y)
    }

    /// The monitor showing `output`.
    pub fn monitor_of_output(&self, output: &smithay::output::Output) -> Option<usize> {
        self.monitors
            .iter()
            .position(|m| m.output.as_ref() == Some(output))
    }

    /// Adds a monitor for a new output with this monitor's gaps, radius and zones (the
    /// first output takes the monitor that was there from the start), at its place in
    /// the arrangement by `order` (monitors.rs: the connector order on DRM; outputs
    /// without one go to the right). Returns its index.
    pub(crate) fn add_monitor(
        &mut self,
        output: smithay::output::Output,
        order: Option<u32>,
    ) -> usize {
        if let Some(i) = self.monitors.iter().position(|m| m.output.is_none()) {
            self.monitors[i].output = Some(output);
            if let Some(order) = order {
                self.monitors[i].order = order;
            }
            return i;
        }
        let order = order.unwrap_or_else(|| {
            self.monitors
                .iter()
                .map(|m| m.order.saturating_add(1))
                .max()
                .unwrap_or(0)
                .max(self.next_monitor)
        });
        let x = self
            .monitors
            .iter()
            .map(|m| m.origin.0 + m.local.w)
            .max()
            .unwrap_or(0);
        let mut layout = self.monitors[0].layout.empty_like();
        layout.set_geometry(Rect::default(), Rect::default());
        layout.set_home(None);
        let mut workspaces = Workspaces::new(layout);
        workspaces.set_new_mode(self.monitors[0].layout.new_mode());
        let mut monitor = crate::monitors::Monitor::new(
            crate::monitors::MonitorId(self.next_monitor),
            workspaces,
        );
        self.next_monitor += 1;
        monitor.output = Some(output);
        monitor.origin = (x, 0);
        monitor.order = order;
        let at = self
            .monitors
            .iter()
            .position(|m| m.order > order)
            .unwrap_or(self.monitors.len());
        self.monitors.insert(at, monitor);
        for index in [&mut self.focus_monitor, &mut self.active_monitor] {
            if *index >= at {
                *index += 1;
            }
        }
        if at + 1 < self.monitors.len() {
            self.rearrange_monitors();
        }
        at
    }

    /// Hotplug (multi-monitor M3, plan section 3.8): monitor `m` goes away. Its
    /// workspaces with windows move whole and in order to the primary (or, if the
    /// primary itself goes, to the next monitor), before its empty workspace: trees,
    /// floating rectangles, snapped groups and fullscreen kept. They are remembered for
    /// `connector` so they go back if it returns in this session. Keyboard focus stays
    /// where it was if its monitor stays; else it goes to the receiving monitor's
    /// focused window. The last monitor is never removed (None).
    pub(crate) fn remove_monitor(
        &mut self,
        m: usize,
        connector: &str,
    ) -> Option<crate::monitors::Monitor> {
        if self.monitors.len() <= 1 || m >= self.monitors.len() {
            return None;
        }
        let primary = self.primary_index();
        let to = if m == primary {
            if m == 0 { 1 } else { 0 }
        } else {
            primary
        };
        let (mut used, shown_at) = self.monitors[m].layout.take_used();
        let mut homes = Vec::new();
        for layout in &mut used {
            let home = self.next_home;
            self.next_home += 1;
            layout.set_home(Some(home));
            homes.push(home);
        }
        let shown = shown_at.map(|i| homes[i]);
        self.departed.retain(|d| d.connector != connector);
        if !homes.is_empty() {
            self.departed.push(Departed {
                connector: connector.to_owned(),
                homes,
                shown,
            });
        }
        self.monitors[to].layout.append_before_empty(used);
        let removed = self.monitors.remove(m);
        let to = if to > m { to - 1 } else { to };
        for index in [&mut self.focus_monitor, &mut self.active_monitor] {
            if *index == m {
                *index = to;
            } else if *index > m {
                *index -= 1;
            }
        }
        self.view.set(None);
        self.rearrange_monitors();
        self.normalize();
        Some(removed)
    }

    /// Hotplug (M3): monitor `m` is back on `connector` (or new). The workspaces that
    /// came from it and still exist (not emptied in the meantime) come back from
    /// wherever they are, in their old order; the one shown on it when it went is
    /// shown again. Keyboard focus follows its window if that came back shown. Returns
    /// whether any came back.
    pub(crate) fn return_workspaces(&mut self, m: usize, connector: &str) -> bool {
        let Some(at) = self.departed.iter().position(|d| d.connector == connector) else {
            return false;
        };
        let departed = self.departed.remove(at);
        let focused = self.focused();
        let mut back = Vec::new();
        let mut shown_at = None;
        for home in &departed.homes {
            let found = (0..self.monitors.len())
                .filter(|&i| i != m)
                .find_map(|i| self.monitors[i].layout.take_home(*home));
            if let Some(mut layout) = found {
                layout.set_home(None);
                if departed.shown == Some(*home) {
                    shown_at = Some(back.len());
                }
                back.push(layout);
            }
        }
        if back.is_empty() {
            return false;
        }
        let first = self.monitors[m].layout.count() - 1;
        self.monitors[m].layout.append_before_empty(back);
        self.monitors[m]
            .layout
            .switch(first + shown_at.unwrap_or(0));
        self.normalize();
        if let Some(w) = focused
            && let Some(k) = self.monitor_of(w)
            && self.monitors[k].layout.is_on_active(w)
        {
            self.focus_monitor = k;
        }
        true
    }

    /// Tests: the connectors whose workspaces wait to go back (M3).
    #[cfg(test)]
    pub fn departed_connectors(&self) -> Vec<String> {
        self.departed.iter().map(|d| d.connector.clone()).collect()
    }

    /// Moves `window` with its dialogs from its monitor to monitor `to`'s shown
    /// workspace (monitors.rs). Floating rectangles keep their global place (made
    /// visible on the new monitor); a tile goes in at `point` (`to`'s coordinates) by
    /// the insertion rule, a lifted tile (`as_tile`) too. Focus moves with it if it had
    /// it. Returns whether it moved.
    pub fn move_to_monitor(
        &mut self,
        window: WindowId,
        to: usize,
        point: Option<(i32, i32)>,
        as_tile: bool,
    ) -> bool {
        let Some(from) = self.monitor_of(window) else {
            return false;
        };
        let (o1, o2) = (self.monitors[from].origin, to_origin(&self.monitors, to));
        self.move_to_monitor_by(window, to, point, as_tile, (o1.0 - o2.0, o1.1 - o2.1))
    }

    /// `move_to_monitor` with floating rectangles moved by `shift` (from the old
    /// monitor's coordinates to the new one's). A snapped or maximized window keeps
    /// its zone on the new monitor.
    pub fn move_to_monitor_by(
        &mut self,
        window: WindowId,
        to: usize,
        point: Option<(i32, i32)>,
        as_tile: bool,
        shift: (i32, i32),
    ) -> bool {
        let Some(from) = self.monitor_of(window) else {
            return false;
        };
        if from == to || to >= self.monitors.len() {
            return false;
        }
        let had_focus = self.focused() == Some(window);
        let zone = self.monitors[from].layout.snapped_zone(window);
        let (taken, focused) = self.monitors[from].layout.take_family(window);
        let taken: Vec<_> = taken
            .into_iter()
            .map(|(w, mut d)| {
                d.translate(shift.0, shift.1);
                let d = if as_tile && w == window {
                    d.into_tile()
                } else {
                    d
                };
                (w, d)
            })
            .collect();
        self.monitors[to].layout.adopt_family(taken, point, focused);
        if let Some(zone) = zone.filter(|_| !as_tile) {
            self.monitors[to].layout.snap(window, zone);
        }
        self.monitors[from].layout.normalize();
        self.monitors[to].layout.normalize();
        if had_focus {
            self.set_focus_monitor(to);
        }
        true
    }

    /// Places every monitor again (sizes or wanted origins changed): with no origin
    /// chosen, left to right in arrangement order, tops aligned (M1); else each at its
    /// chosen origin, normalised to touch with no overlap (M4.1, monitors.rs). Returns
    /// whether an origin moved.
    pub(crate) fn rearrange_monitors(&mut self) -> bool {
        self.rearrange_monitors_moving(None)
    }

    /// `rearrange_monitors`, with monitor `moved` (just given a new origin) placed
    /// last, so the others keep their places and it adapts to them.
    pub(crate) fn rearrange_monitors_moving(&mut self, moved: Option<usize>) -> bool {
        let sizes: Vec<(i32, i32)> = self
            .monitors
            .iter()
            .map(|m| (m.local.w, m.local.h))
            .collect();
        let wanted: Vec<Option<(i32, i32)>> = self
            .monitors
            .iter()
            .map(|m| {
                m.output
                    .as_ref()
                    .and_then(|o| self.wanted_origin(&o.name()))
            })
            .collect();
        let origins = if wanted.iter().all(Option::is_none) {
            crate::monitors::arrange_left_to_right(&sizes)
        } else {
            let mut order: Vec<usize> = (0..sizes.len()).filter(|i| Some(*i) != moved).collect();
            order.extend(moved);
            crate::monitors::normalize_arrangement(&sizes, &wanted, &order)
        };
        let mut moved = false;
        for (m, origin) in self.monitors.iter_mut().zip(origins) {
            moved |= m.origin != origin;
            m.origin = origin;
        }
        moved
    }

    pub fn all(&self) -> impl Iterator<Item = &Managed> {
        self.list.iter()
    }

    pub fn by_surface(&self, surface: &WlSurface) -> Option<&Managed> {
        self.list
            .iter()
            .find(|m| is_toplevel_of(&m.window, surface))
    }

    /// The windows whose last configure had the activated state (tests).
    #[cfg(test)]
    pub fn activated_for_tests(&self) -> Vec<WindowId> {
        self.list
            .iter()
            .filter(|m| m.sent.is_some_and(|s| s.activated))
            .map(|m| m.id)
            .collect()
    }

    pub fn by_id(&self, id: WindowId) -> Option<&Managed> {
        self.list.iter().find(|m| m.id == id)
    }

    /// Whether `client` has a mapped window, on any workspace.
    pub fn has_window_of(
        &self,
        client: &smithay::reexports::wayland_server::backend::ClientId,
    ) -> bool {
        use smithay::reexports::wayland_server::Resource;
        self.list.iter().any(|m| {
            m.mapped
                && m.window
                    .toplevel()
                    .and_then(|t| t.wl_surface().client())
                    .is_some_and(|c| c.id() == *client)
        })
    }

    pub(crate) fn by_id_mut(&mut self, id: WindowId) -> Option<&mut Managed> {
        self.list.iter_mut().find(|m| m.id == id)
    }

    /// Notes whether the client negotiated server-side decorations.
    pub fn set_server_side(&mut self, id: WindowId, server_side: bool) {
        if let Some(managed) = self.by_id_mut(id) {
            managed.server_side = server_side;
        }
    }

    /// The client gets a configure with the next arrange even if nothing changed.
    pub fn reply_due(&mut self, id: WindowId) {
        if let Some(managed) = self.by_id_mut(id) {
            managed.reply_due = true;
        }
    }

    /// The edges an interactive resize of `id` moves, if one is in progress.
    fn resizing(&self, id: WindowId) -> Option<Edges> {
        match &self.drag {
            Some(Drag {
                window,
                kind: DragKind::Resize(edges),
                tiled: None,
                ..
            }) if *window == id => Some(*edges),
            _ => None,
        }
    }

    /// Marks that an input changed what should be on screen.
    pub fn note_input(&mut self, at: Instant) {
        self.input_pending_since.get_or_insert(at);
    }
}

fn is_toplevel_of(window: &Window, surface: &WlSurface) -> bool {
    // An X11 window's wl_surface too, once Xwayland associated it (xwayland.rs).
    crate::xwayland::surface_of(window).is_some_and(|s| s == *surface)
}

const TILED: [xdg_toplevel::State; 4] = [
    xdg_toplevel::State::TiledLeft,
    xdg_toplevel::State::TiledRight,
    xdg_toplevel::State::TiledTop,
    xdg_toplevel::State::TiledBottom,
];

/// Where the window's buffer goes so that its visible geometry starts at `rect`'s origin
/// (clients may draw shadows outside their window geometry).
fn buffer_position(window: &Window, rect: Rect) -> Point<i32, Logical> {
    Point::from((rect.x, rect.y)) - window.geometry().loc
}

/// The client's committed min/max size.
fn size_limits(surface: &WlSurface) -> SizeLimits {
    compositor::with_states(surface, |states| {
        let mut cached = states.cached_state.get::<SurfaceCachedState>();
        let current = cached.current();
        SizeLimits {
            min: (current.min_size.w, current.min_size.h),
            max: (current.max_size.w, current.max_size.h),
        }
    })
}

/// A surface under the pointer and the global position of its origin.
pub type SurfaceHit = (WlSurface, Point<f64, Logical>);

/// A global point made local to one monitor for hit-testing (`Sash::localize`).
pub struct Localized<'a> {
    /// Holds the view on the monitor; None when a view was already set.
    _view: Option<ViewGuard<'a>>,
    /// The point in the monitor's coordinates.
    pub local: Point<f64, Logical>,
    /// What to add to origins found, so the caller gets them in its own coordinates:
    /// the monitor's origin for a global caller, nothing for a caller already working
    /// in the monitor's coordinates (a view set).
    pub shift: Point<f64, Logical>,
    /// The monitor's origin (global = local + origin).
    pub origin: Point<f64, Logical>,
    /// Its index.
    pub monitor: usize,
}

/// A window drawn on the output.
pub struct Visible<'a> {
    pub id: WindowId,
    pub window: &'a Window,
    /// The client's rectangle (inside the decorations).
    pub rect: Rect,
    /// The whole window, decorations included.
    pub outer: Rect,
    pub decoration: Decoration,
    pub position: Point<i32, Logical>,
    pub layer: Layer,
    /// A window of another monitor reaching onto the one viewed (`visible_windows`).
    pub foreign: bool,
}

impl Sash {
    /// The settings `windows.gaps` and `windows.corners` on every workspace of every
    /// display (owner, 2027-01-02). New displays and workspaces copy them from one that is
    /// there. The caller arranges: the clients' new sizes go out then.
    pub fn apply_window_look(&mut self) {
        record_context!(self, "window look");
        let chosen = &self.settings.values;
        let gaps = chosen_gaps(chosen.window_gaps);
        let radius = chosen_radius(chosen.window_corners);
        for m in 0..self.windows.monitors().len() {
            let workspaces = &mut self.windows.monitor_mut(m).layout;
            workspaces.set_gaps(gaps);
            workspaces.set_radius(radius);
        }
    }

    /// A point for hit-testing (monitors.rs): while a monitor is being drawn or
    /// hit-tested (a view is set), points are already in its coordinates; otherwise a
    /// global point goes to the monitor under it, which is viewed until the result is
    /// dropped. None: the point is on no monitor.
    pub fn localize(&self, location: Point<f64, Logical>) -> Option<Localized<'_>> {
        if let Some(m) = self.windows.view.get() {
            let o = self.windows.monitor(m).origin;
            return Some(Localized {
                _view: None,
                local: location,
                shift: (0.0, 0.0).into(),
                origin: (f64::from(o.0), f64::from(o.1)).into(),
                monitor: m,
            });
        }
        let m = if self.windows.monitors().len() == 1 {
            // One monitor: every point belongs to it, as before (pointers are kept on
            // it; tests ask outside it).
            0
        } else {
            self.windows.monitor_at(location.x, location.y)?
        };
        let o = self.windows.monitor(m).origin;
        let origin: Point<f64, Logical> = (f64::from(o.0), f64::from(o.1)).into();
        Some(Localized {
            _view: Some(self.windows.view(m)),
            local: location - origin,
            shift: origin,
            origin,
            monitor: m,
        })
    }

    /// Makes monitor `m` the active one (real pointer motion onto it; plan, section
    /// 2.2). Keyboard focus stays. The shell is told (sash_shell_output_v1.active).
    pub fn make_monitor_active(&mut self, m: usize) {
        if self.windows.set_active_monitor(m) {
            record!(self, "active_monitor", "monitor" => m);
            self.monitors_changed();
        }
    }

    /// Something the shell's per-output objects show changed: the active monitor, a
    /// monitor's workspaces or layout, the windows on it (window_list.rs).
    pub fn monitors_changed(&mut self) {
        self.refresh_window_list();
    }

    /// A new toplevel: known, but not in the layout until its initial commit.
    pub fn add_toplevel(&mut self, window: Window) -> WindowId {
        let id = WindowId(self.windows.next_id);
        self.windows.next_id += 1;
        self.windows.list.push(Managed {
            id,
            window,
            mapped: false,
            server_side: false,
            row: None,
            sent: None,
            reply_due: false,
            resize_sent_at: None,
            opened_at: Instant::now(),
        });
        id
    }

    /// Forced floating: a parent (dialog) or a fixed size. Returns (forced, parent, limits).
    fn classify(&self, window: &Window) -> (bool, Option<WindowId>, SizeLimits) {
        let toplevel = window.toplevel().expect("only toplevels are tracked");
        let limits = size_limits(toplevel.wl_surface());
        let parent = toplevel
            .parent()
            .and_then(|p| self.windows.by_surface(&p))
            .map(|m| m.id);
        // A file dialog always floats (owner, 2026-12-17): over its xdg parent, else
        // the X11 window the shell named, else centred on the output.
        let chooser = toplevel
            .wl_surface()
            .client()
            .filter(crate::file_chooser::is_chooser);
        let parent = parent.or_else(|| {
            chooser
                .as_ref()
                .and_then(|c| self.file_chooser_x11_parent(c))
        });
        (
            parent.is_some() || limits.is_fixed() || chooser.is_some(),
            parent,
            limits,
        )
    }

    /// A toplevel's parent changed (set_parent, xdg-foreign): forced floating and the
    /// parent it is centred over follow at once.
    pub fn toplevel_parent_changed(&mut self, surface: &WlSurface) {
        let Some(managed) = self.windows.by_surface(surface) else {
            return;
        };
        let (id, window) = (managed.id, managed.window.clone());
        if !self.windows.contains(id) {
            return;
        }
        let (forced, parent, _) = self.classify(&window);
        if self.windows.layout.set_forced(id, forced, parent) {
            self.arrange();
        }
    }

    /// Handles a commit on a toplevel's root surface (after the buffer was imported).
    pub fn toplevel_committed(&mut self, surface: &WlSurface, has_buffer: bool) {
        let Some(managed) = self.windows.by_surface(surface) else {
            return;
        };
        let (id, window, mapped, server_side, row) = (
            managed.id,
            managed.window.clone(),
            managed.mapped,
            managed.server_side,
            managed.row.is_some(),
        );
        window.on_commit();
        record!(
            self,
            "commit",
            "window" => id,
            "buffer" => has_buffer,
            "server_side" => server_side,
            "geometry" => {
                let g = window.geometry();
                vec![g.loc.x.into(), g.loc.y.into(), g.size.w.into(), g.size.h.into()]
            },
        );
        let toplevel = window
            .toplevel()
            .expect("only toplevels are tracked")
            .clone();
        let (forced, parent, limits) = self.classify(&window);

        if !mapped && !toplevel.is_initial_configure_sent() {
            // Initial commit (also after an unmap): enter the layout.
            // Placement at the pointer (owner, M19b): a new tiled window splits the tile
            // under the pointer; a pointer that has not moved since startup, or one
            // over a layer surface above the windows (the dock, the launcher), counts
            // as none (the focused tile).
            // The monitor (M1.3, plan section 3.3): a dialog's parent's, else the
            // active monitor. The pointer counts only on that monitor, in its
            // coordinates.
            let m = parent
                .and_then(|p| self.windows.monitor_of(p))
                .unwrap_or(self.windows.active_monitor());
            let origin = self.windows.monitor(m).origin;
            let pointer = self
                .seat
                .get_pointer()
                .filter(|_| self.pointer_has_moved)
                .map(|p| p.current_location())
                .filter(|at| self.layer_above(*at).is_none())
                .filter(|at| {
                    self.windows.monitors().len() == 1
                        || self.windows.monitor_at(at.x, at.y) == Some(m)
                })
                .map(|at| {
                    (
                        at.x.floor() as i32 - origin.0,
                        at.y.floor() as i32 - origin.1,
                    )
                });
            let new = NewWindow {
                forced,
                parent,
                limits,
                server_side,
                row,
                pointer,
            };
            record_context!(self, "open window");
            // Focus stays where it is until the window maps.
            if let Some(managed) = self.windows.by_id_mut(id) {
                managed.opened_at = Instant::now();
            }
            self.windows.monitor_mut(m).layout.open_unfocused(id, new);
            self.arrange();
            return;
        }
        let mut changed = false;
        // Its own workspace's layout: a window may commit while its workspace is hidden.
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.set_limits(id, limits);
            changed |= layout.set_forced(id, forced, parent);
        }
        if !mapped {
            if has_buffer {
                let geometry = window.geometry().size;
                self.window_mapped(id, (geometry.w, geometry.h));
                changed = true;
            }
        } else if !has_buffer {
            // A null buffer unmaps: leave the layout like a close; the client starts
            // over with an initial commit and is inserted as a new window.
            record!(self, "unmap", "window" => id);
            self.leave_layout(id);
            return;
        } else {
            self.note_client_caught_up(id, &window);
            changed |= self.adopt_client_size(id, &window);
        }
        if changed {
            self.arrange();
        } else {
            // The window geometry may have changed with this commit. Only the outputs
            // it is drawn on draw again (M1.1).
            self.position(id);
            self.schedule_pointer_refresh();
            self.request_redraw_for_window(id);
        }
    }

    /// Window `id`'s first buffer arrived (`size`: its client size): it joins the window
    /// list, is placed, and takes focus by the rules below. The caller arranges.
    pub(crate) fn window_mapped(&mut self, id: WindowId, size: (i32, i32)) {
        self.windows.by_id_mut(id).expect("managed").mapped = true;
        self.terminal_mapped(id);
        self.list_window(id);
        record!(self, "map", "window" => id);
        record_context!(self, "map");
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.place(id, size);
        }
        let shown = self.windows.is_shown(id);
        // A new window gets focus when it maps (the last one to map wins), unless
        // keyboard input came in the last TYPING_GUARD: then it maps unfocused in its
        // place. A window the shell launched has focus already (its token, before the
        // map) and keeps it whatever was typed (owner, 2026-12-13). The guard is asked
        // either way, so a launch's spawn exemption is used up by its own window.
        let guarded = self.focus.guard_on_map();
        let has_focus = self.windows.focused() == Some(id);
        if !shown {
            // It opened on a workspace that was left before it mapped: it is the most
            // recent window there, and needs attention in the dock.
            if let Some(layout) = self.windows.layout_of_mut(id) {
                layout.focus(id);
            }
            self.window_list.attention.insert(id);
            record!(self, "map_unfocused", "window" => id, "reason" => "hidden workspace");
        } else if guarded && !has_focus {
            record!(self, "map_unfocused", "window" => id, "reason" => "typing");
            tracing::debug!(window = id.0, "mapped unfocused: keyboard input just now");
        } else {
            self.windows.focus(id);
        }
    }

    /// Logs how long a client showed content of the old size after a resize: from the
    /// configure with the new size to its first buffer of that size.
    fn note_client_caught_up(&mut self, id: WindowId, window: &Window) {
        let size = window.geometry().size;
        let Some(managed) = self.windows.by_id_mut(id) else {
            return;
        };
        if let (Some(sent), Some(at)) = (managed.sent, managed.resize_sent_at)
            && (size.w, size.h) == sent.size()
        {
            managed.resize_sent_at = None;
            tracing::debug!(
                window = id.0,
                configure_to_commit_us = at.elapsed().as_micros() as u64,
                "client caught up"
            );
        }
    }

    /// A floating client may settle on a different size than configured (its own
    /// constraints). Once it has acked our latest configure, its committed geometry
    /// becomes the rectangle; during a resize the edges that do not move stay put.
    fn adopt_client_size(&mut self, id: WindowId, window: &Window) -> bool {
        // Its own monitor's shown workspace (none while it is on a hidden one).
        let Some(layout) = self.windows.shown_layout(id) else {
            return false;
        };
        // Only plain floating windows: snapped, maximized and fullscreen sizes are ours.
        if layout.mode(id) != Some(Mode::Floating)
            || layout.is_lifted(id)
            || layout.snapped_zone(id).is_some()
            || layout.is_maximized(id)
            || layout.fullscreen() == Some(id)
        {
            return false;
        }
        let (Some(rect), Some(sent)) = (
            layout.rect_of(id),
            self.windows.by_id(id).and_then(|m| m.sent),
        ) else {
            return false;
        };
        let toplevel = window.toplevel().expect("only toplevels are tracked");
        let acked = toplevel.current_state().size;
        if acked != Some(Size::from(sent.size())) {
            return false;
        }
        let client = window.geometry().size;
        let decoration = layout.decoration(id);
        if (client.w, client.h) == decoration.client_size((rect.w, rect.h))
            || client.w <= 0
            || client.h <= 0
        {
            return false;
        }
        let (w, h) = decoration.outer_size((client.w, client.h));
        let actual = Size::<i32, Logical>::from((w, h));
        let edges = self.windows.resizing(id).unwrap_or_default();
        let x = if edges.left {
            rect.right() - actual.w
        } else {
            rect.x
        };
        let y = if edges.top {
            rect.bottom() - actual.h
        } else {
            rect.y
        };
        self.windows
            .layout_of_mut(id)
            .and_then(|l| l.set_floating_rect(id, Rect::new(x, y, actual.w, actual.h)))
            .is_some()
    }

    /// The toplevel was destroyed (or its client disconnected).
    pub fn forget_toplevel(&mut self, surface: &WlSurface) {
        if let Some(id) = self.windows.by_surface(surface).map(|m| m.id) {
            self.forget_window(id);
        }
    }

    /// Window `id` is gone for good (an xdg toplevel destroyed, an X11 window unmapped
    /// or destroyed).
    pub fn forget_window(&mut self, id: WindowId) {
        record!(self, "destroy", "window" => id);
        self.leave_layout(id);
        self.windows.list.retain(|m| m.id != id);
        self.titles.forget(id);
    }

    pub(crate) fn leave_layout(&mut self, id: WindowId) {
        record_context!(self, "window left the layout");
        self.unlist_window(id);
        self.dismiss_popups(id);
        if self.dragged_window() == Some(id) {
            // The window is going away: no snap on the way out.
            if let Some(drag) = &mut self.windows.drag {
                drag.zone = None;
            }
            if let Some(pointer) = self.seat.get_pointer() {
                pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), 0);
            }
            self.windows.drag = None;
        }
        let Some(managed) = self.windows.by_id_mut(id) else {
            return;
        };
        managed.mapped = false;
        managed.sent = None;
        let window = managed.window.clone();
        self.space.unmap_elem(&window);
        // It fades out from how it was last drawn (ghosts.rs; owner, 2026-12-10), if it
        // was drawn: not from a hidden workspace.
        if self.motion.enabled() && self.windows.is_shown(id) {
            let now = self.motion.clock_now();
            self.ghosts.get_mut().close(id, now);
            self.request_redraw();
        }
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.close(id);
        }
        self.arrange();
    }

    /// Sets the output size (logical pixels) of the focus monitor (the only one in
    /// single-output use) and re-arranges.
    #[cfg(test)]
    pub fn set_layout_area(&mut self, size: Size<i32, Logical>) {
        let m = self.windows.current();
        self.set_monitor_area(m, size);
    }

    /// Sets monitor `m`'s output size (logical pixels) and re-arranges; the monitors to
    /// its right move with it (the arrangement stays left to right).
    pub fn set_monitor_area(&mut self, m: usize, size: Size<i32, Logical>) {
        let surfaces = self.windows.monitor(m).layer_surfaces.clone();
        self.set_monitor_output_and_layers(m, size, surfaces);
        // Layer surfaces are placed on the new size; those whose size changed get a
        // configure (a portrait output gives the dock a new width though no commit of
        // its own asks for one).
        self.update_layers();
        // The lock surface covers the output.
        self.lock_output_changed(m, size);
    }

    #[cfg(test)]
    /// Sets the focus monitor's layer surfaces and re-arranges.
    pub fn set_layer_surfaces(&mut self, surfaces: Vec<LayerSurface>) {
        let m = self.windows.current();
        self.set_monitor_layer_surfaces(m, surfaces);
    }

    /// Sets monitor `m`'s layer surfaces and re-arranges.
    pub fn set_monitor_layer_surfaces(&mut self, m: usize, surfaces: Vec<LayerSurface>) {
        let local = self.windows.monitor(m).local;
        self.set_monitor_output_and_layers(m, (local.w, local.h).into(), surfaces);
    }

    #[cfg(test)]
    /// The focus monitor's output size and layer surfaces together
    /// (`set_monitor_output_and_layers`).
    pub fn set_output_and_layers(&mut self, size: Size<i32, Logical>, surfaces: Vec<LayerSurface>) {
        let m = self.windows.current();
        self.set_monitor_output_and_layers(m, size, surfaces);
    }

    /// Monitor `m`'s output size and its layer surfaces together, as one layout update
    /// and one configure batch: a panel change in the same frame as an output resize
    /// gives one result. A real change of the output or the usable area also
    /// re-constrains or dismisses popups.
    pub fn set_monitor_output_and_layers(
        &mut self,
        m: usize,
        size: Size<i32, Logical>,
        surfaces: Vec<LayerSurface>,
    ) {
        let output = Rect::new(0, 0, size.w, size.h);
        let arrangement = layers::arrange(output, &surfaces);
        let monitor = self.windows.monitor(m);
        for id in &arrangement.ignored {
            if !monitor.arrangement.ignored.contains(id) {
                tracing::warn!(
                    layer_surface = id.0,
                    "exclusive zone ignored: it would reserve more than half the output \
                     or leave less than 640x360"
                );
            }
        }
        let layout = &monitor.layout;
        let changed = layout.output() != output || layout.area() != arrangement.usable;
        let resized = layout.output() != output;
        record_context!(self, "output size");
        let monitor = self.windows.monitor_mut(m);
        monitor.layout.set_geometry(output, arrangement.usable);
        monitor.local = output;
        monitor.layer_surfaces = surfaces;
        monitor.arrangement = arrangement;
        let moved = self.windows.rearrange_monitors();
        if moved {
            self.map_outputs();
        }
        self.arrange();
        if changed {
            self.reconstrain_popups(true);
        }
        // Settings' drawing and the docks' sides follow the arrangement (M4.1).
        if moved || resized {
            self.send_arrangement();
        }
    }

    /// Maps every monitor's output at its origin in the Space (wl_output enter and
    /// leave, frame callbacks).
    pub(crate) fn map_outputs(&mut self) {
        let placed: Vec<_> = self
            .windows
            .monitors()
            .iter()
            .filter_map(|m| m.output.clone().map(|o| (o, m.origin)))
            .collect();
        for (output, origin) in placed {
            self.space.map_output(&output, origin);
        }
    }

    /// Applies the layout: configures every window whose size or state changed (one
    /// batch), moves mapped windows into place and updates keyboard focus.
    pub fn arrange(&mut self) {
        // The dynamic rule (layout/workspaces.rs): one empty workspace at the end, no
        // other empty one but the shown one, on every monitor.
        self.windows.normalize();
        // A drag's preview follows the layout too (a window opening or closing under a
        // still pointer): it always shows where the release puts the window.
        if self.windows.drag.is_some() {
            let preview = self.drag_preview();
            self.overlay.set_preview(preview);
        }
        let ids: Vec<WindowId> = self.windows.list.iter().map(|m| m.id).collect();
        let active = self.activated_window();
        for id in ids {
            // The size is None (client chooses) for floating windows without a
            // rectangle yet; tiles on tiny outputs can be 0 wide and are sent as 1.
            // A window on a hidden workspace keeps its size and is suspended.
            let suspended = !self.windows.is_shown(id);
            let Some(presentation) = self.windows.layout_of(id).and_then(|l| l.presentation(id))
            else {
                continue;
            };
            let want = Sent {
                presentation,
                resizing: self.windows.resizing(id).is_some(),
                activated: active == Some(id),
                suspended,
            };
            let has_bar = self.windows.decoration_of(id).bar;
            let managed = self.windows.by_id_mut(id).expect("listed");
            let mut reply = std::mem::take(&mut managed.reply_due);
            // The buttons came or went: told with the configure of the same change.
            if let Some(row) = &mut managed.row {
                reply |= row.tell(if has_bar {
                    crate::window_bar::BUTTONS_WIDTH
                } else {
                    0
                });
            }
            // An X11 window: its states as _NET_WM_STATE, its rectangle by
            // configure_x11 (xwayland.rs).
            if let Some(x11) = managed.window.x11_surface().cloned() {
                if managed.sent != Some(want) || reply {
                    managed.sent = Some(want);
                    crate::xwayland::send_states(&x11, &presentation, want.activated);
                }
                self.configure_x11(id);
                continue;
            }
            let toplevel = managed
                .window
                .toplevel()
                .expect("only toplevels are tracked")
                .clone();
            if managed.sent != Some(want) || reply || !toplevel.is_initial_configure_sent() {
                if managed.mapped && managed.sent.map(|s| s.size()) != Some(want.size()) {
                    managed.resize_sent_at.get_or_insert_with(Instant::now);
                }
                managed.sent = Some(want);
                let server_side = managed.server_side;
                toplevel.with_pending_state(|state| {
                    state.size = presentation.size.map(Into::into);
                    // Every client that negotiates gets server-side decorations; the
                    // mode goes out with the size in the same configure.
                    state.decoration_mode = server_side.then_some(DecorationMode::ServerSide);
                    let tiled = presentation.tiled;
                    for (on, tiled_state) in [tiled.left, tiled.right, tiled.top, tiled.bottom]
                        .into_iter()
                        .zip(TILED)
                    {
                        set_state(&mut state.states, tiled_state, on);
                    }
                    set_state(
                        &mut state.states,
                        xdg_toplevel::State::Maximized,
                        presentation.maximized,
                    );
                    set_state(
                        &mut state.states,
                        xdg_toplevel::State::Fullscreen,
                        presentation.fullscreen,
                    );
                    set_state(
                        &mut state.states,
                        xdg_toplevel::State::Resizing,
                        want.resizing,
                    );
                    set_state(
                        &mut state.states,
                        xdg_toplevel::State::Activated,
                        want.activated,
                    );
                    set_state(
                        &mut state.states,
                        xdg_toplevel::State::Suspended,
                        want.suspended,
                    );
                });
                #[cfg_attr(not(feature = "debug-record"), expect(unused_variables))]
                // A reply is owed (a state request, granted or not: xdg-shell says
                // the compositor responds with a configure): sent even if nothing
                // changed, which send_pending_configure would skip.
                let serial = if toplevel.is_initial_configure_sent() && !reply {
                    toplevel.send_pending_configure()
                } else {
                    Some(toplevel.send_configure())
                };
                record!(
                    self,
                    "configure",
                    "window" => id,
                    "serial" => serial.map(u32::from),
                    "size" => presentation.size.map(|(w, h)| crate::record::Json::from(vec![w.into(), h.into()])),
                    "maximized" => presentation.maximized,
                    "fullscreen" => presentation.fullscreen,
                    "resizing" => want.resizing,
                    "activated" => want.activated,
                    "suspended" => want.suspended,
                );
            }
            if suspended {
                self.hide(id);
            } else {
                self.position(id);
            }
        }
        // One backdrop (a fixed-size fullscreen window): the focus monitor's, else the
        // first monitor that has one (M1: one at a time).
        let (backdrop_monitor, backdrop) = std::iter::once(self.windows.focus_monitor())
            .chain(0..self.windows.monitors().len())
            .find_map(|m| {
                self.windows
                    .monitor(m)
                    .layout
                    .fullscreen_backdrop()
                    .map(|b| (m, Some(b)))
            })
            .unwrap_or((self.windows.focus_monitor(), None));
        self.overlay.backdrop_monitor = backdrop_monitor;
        self.overlay.set_backdrop(backdrop);
        self.reconstrain_popups(false);
        self.sync_keyboard_focus();
        // What is under a still pointer may have changed (it never changes focus).
        self.schedule_pointer_refresh();
        // A window shown or hidden may hold an idle inhibitor (idle.rs).
        self.idle_refresh();
        self.request_redraw();
        #[cfg(feature = "debug-record")]
        if self.recorder.is_some() {
            let now = crate::record::layout_json(self);
            if let Some(recorder) = self.recorder.as_mut() {
                recorder.layout_after_arrange(now);
            }
        }
    }

    /// Puts a mapped window at its rectangle in the space (output enter/leave, frame
    /// callbacks). Drawing order comes from the layout, not the space.
    pub(crate) fn position(&mut self, id: WindowId) {
        let Some(managed) = self.windows.by_id(id).filter(|m| m.mapped) else {
            return;
        };
        let Some(m) = self.windows.monitor_of(id) else {
            return;
        };
        let monitor = self.windows.monitor(m);
        if let Some(rect) = monitor.layout.shown_rect(id) {
            // In the Space at its global place (monitors.rs: layouts are local).
            let rect = monitor.to_global(monitor.layout.decoration(id).inner(rect));
            let window = managed.window.clone();
            self.space
                .map_element(window.clone(), buffer_position(&window, rect), false);
        }
    }

    /// Takes a window on a hidden workspace out of the space: not drawn, no frame
    /// callbacks, no presentation feedback, no output enter.
    fn hide(&mut self, id: WindowId) {
        if let Some(managed) = self.windows.by_id(id).filter(|m| m.mapped) {
            let window = managed.window.clone();
            self.space.unmap_elem(&window);
        }
    }

    /// Gives keyboard focus to the layout's focused window if it is mapped, else to
    /// nothing. While that window has a grabbed popup chain, its topmost popup gets
    /// it; a grab on any other window ends.
    pub fn sync_keyboard_focus(&mut self) {
        // While the session lock is active only the lock surface has the keyboard
        // (session_lock.rs); else a layer surface holding the keyboard comes first
        // (layer_shell.rs).
        let locked = self.session_lock.active();
        if !locked {
            // A modal dialog keeps focus from its parent (xdg_hints.rs).
            self.keep_focus_on_modal_dialogs();
        }
        let focused = if locked {
            self.lock_keyboard_target()
        } else {
            self.layer_keyboard_target()
        };
        if !locked && let Some(id) = self.windows.focused() {
            self.windows.note_keyboard(id);
        }
        let focused = focused.or_else(|| {
            if locked {
                return None;
            }
            self.windows
                .focused()
                .and_then(|id| self.windows.by_id(id))
                .filter(|m| m.mapped)
                .and_then(|m| crate::xwayland::surface_of(&m.window))
        });
        let popup_target = if locked {
            None
        } else {
            self.popup_focus(focused.as_ref())
        };
        #[cfg(feature = "debug-record")]
        let popup = popup_target.is_some();
        let target = popup_target.or(focused);
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if keyboard.current_focus() != target {
            #[cfg(feature = "debug-record")]
            if self.recorder.is_some() {
                let window_of = |s: Option<&WlSurface>| {
                    s.and_then(|s| self.windows.by_surface(s).map(|m| m.id))
                };
                let from = window_of(keyboard.current_focus().as_ref());
                let to = window_of(target.as_ref());
                let reason = self.recorder.as_ref().map(|r| r.context());
                record!(
                    self,
                    "focus",
                    "from" => from,
                    "to" => to,
                    "to_popup" => popup,
                    "reason" => reason,
                );
            }
            let previous = keyboard.current_focus();
            // The kind of holder changing (window, layer surface, lock screen) is
            // logged with the keys held, so "focused but cannot type" can be told
            // apart from the log (stability fixes, 2026-12-17). Never a title.
            let (from, to) = (
                self.keyboard_holder(previous.as_ref()),
                self.keyboard_holder(target.as_ref()),
            );
            if from != to {
                let mods = keyboard.modifier_state();
                tracing::info!(
                    from,
                    to,
                    keys_held = keyboard.pressed_keys().len(),
                    shift = mods.shift,
                    ctrl = mods.ctrl,
                    alt = mods.alt,
                    logo = mods.logo,
                    "keyboard focus moved"
                );
            }
            keyboard.set_focus(self, target.clone(), SERIAL_COUNTER.next_serial());
            // X11 input focus follows (xwayland.rs).
            self.x11_focus_moved(previous.as_ref(), target.as_ref());
        }
        self.sync_activated();
        self.refresh_window_list();
        self.schedule_pointer_constraint();
    }

    /// What kind of surface holds (or would hold) the keyboard, for the log.
    fn keyboard_holder(&self, surface: Option<&WlSurface>) -> &'static str {
        let Some(surface) = surface else {
            return "nothing";
        };
        if self.windows.by_surface(surface).is_some() {
            "a window"
        } else if self.lock_keyboard_target().as_ref() == Some(surface) {
            "the lock screen"
        } else if self
            .layers
            .entries
            .iter()
            .any(|e| e.handle.wl_surface() == surface)
        {
            "a layer surface"
        } else {
            "a popup or another surface"
        }
    }

    /// Sends the activated state where it changed outside `arrange` (a layer surface
    /// took or gave back the keyboard, a mod+Tab step): set on the window with keyboard
    /// focus, cleared on every other one.
    fn sync_activated(&mut self) {
        let active = self.activated_window();
        for managed in &mut self.windows.list {
            let Some(sent) = managed.sent.as_mut() else {
                continue;
            };
            let want = active == Some(managed.id);
            if sent.activated == want {
                continue;
            }
            sent.activated = want;
            if let Some(x11) = managed.window.x11_surface() {
                crate::xwayland::send_activated(x11, want);
                continue;
            }
            let Some(toplevel) = managed.window.toplevel() else {
                continue;
            };
            if !toplevel.is_initial_configure_sent() {
                continue;
            }
            toplevel.with_pending_state(|state| {
                set_state(&mut state.states, xdg_toplevel::State::Activated, want);
            });
            toplevel.send_pending_configure();
        }
    }

    /// Focuses and raises a window (click or keyboard). Focusing another window ends
    /// fullscreen, which needs configures.
    pub fn focus_window(&mut self, id: WindowId) {
        self.layer_focus_lost();
        if self.windows.focus(id) {
            self.arrange();
        }
    }

    /// The mapped window at a global position, counting its popups: floating windows
    /// above tiled ones.
    /// None where a layer surface above the windows is.
    pub fn window_at(&self, location: Point<f64, Logical>) -> Option<WindowId> {
        let at = self.localize(location)?;
        if self.layer_above(at.local).is_some() {
            return None;
        }
        self.hit(at.local).map(|(id, _)| id)
    }

    /// The surface at a global position and the global position of its origin:
    /// layer surfaces above the windows, the windows, then layer surfaces below.
    pub fn surface_at(&self, location: Point<f64, Logical>) -> Option<SurfaceHit> {
        let at = self.localize(location)?;
        let found = if let Some((_, surface)) = self.layer_above(at.local) {
            Some(surface)
        } else {
            match self.hit(at.local) {
                Some((_, surface)) => surface,
                None => self.layer_below(at.local).map(|(_, surface)| surface),
            }
        };
        found.map(|(s, o)| (s, o + at.shift))
    }

    /// The surface a drag and drop targets at a global position: the surface there,
    /// or, in a gap or on a window's own decorations (its border on a screen edge,
    /// owner M18a), that window, at the nearest point of its surface (owner, after
    /// M15b step 1: a drop never lands on nothing because of a gap).
    pub fn drop_target_at(&self, location: Point<f64, Logical>) -> Option<SurfaceHit> {
        let at = self.localize(location)?;
        self.drop_target_local(at.local)
            .map(|(s, o)| (s, o + at.shift))
    }

    /// `drop_target_at` in the viewed monitor's coordinates.
    fn drop_target_local(&self, location: Point<f64, Logical>) -> Option<SurfaceHit> {
        let (x, y) = (location.x.floor() as i32, location.y.floor() as i32);
        // A gap is its tile's, also over the wallpaper (the desktop's items take drops
        // only where no window's cell is).
        let in_gap =
            self.layer_above(location).is_none() && self.windows.layout.gap_owner(x, y).is_some();
        if !in_gap && let Some(hit) = self.surface_at(location) {
            return Some(hit);
        }
        let decorated = || match self.hit(location) {
            Some((id, None)) if self.layer_above(location).is_none() => Some(id),
            _ => None,
        };
        let id = self.windows.layout.gap_owner(x, y).or_else(decorated)?;
        let visible = self.visible_windows().into_iter().find(|v| v.id == id)?;
        let surface = crate::xwayland::surface_of(visible.window)?;
        let r = visible.rect;
        let clamped = Point::<f64, Logical>::from((
            location
                .x
                .clamp(f64::from(r.x), f64::from(r.right() - 1).max(f64::from(r.x))),
            location.y.clamp(
                f64::from(r.y),
                f64::from(r.bottom() - 1).max(f64::from(r.y)),
            ),
        ));
        // The origin is shifted so that `location - origin` is the clamped point.
        let origin = visible.position.to_f64() + (location - clamped);
        Some((surface, origin))
    }

    /// The layer surface at a global position, if one is the topmost thing there.
    pub fn layer_at(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<crate::layout::layers::LayerId> {
        let at = self.localize(location)?;
        if let Some((id, _)) = self.layer_above(at.local) {
            return Some(id);
        }
        match self.hit(at.local) {
            Some(_) => None,
            None => self.layer_below(at.local).map(|(id, _)| id),
        }
    }

    /// What is at a global position, top first: a window's popups (anywhere, drawn
    /// directly above it; those of tiled windows above every tiled window), then the
    /// window itself (tiled windows only inside their tile). Returns the window and
    /// the surface under the point with its origin.
    pub fn hit(&self, location: Point<f64, Logical>) -> Option<(WindowId, Option<SurfaceHit>)> {
        let at = self.localize(location)?;
        // X11 menus and tooltips (override-redirect) are above every window; X11
        // positions are global.
        if let Some((id, surface)) = self.unmanaged_hit(at.local + at.origin) {
            let back = at.shift - at.origin;
            return Some((id, surface.map(|(s, o)| (s, o + back))));
        }
        self.hit_local(at.local)
            .map(|(id, surface)| (id, surface.map(|(s, o)| (s, o + at.shift))))
    }

    /// `hit` in the viewed monitor's coordinates, X11 override-redirect windows aside.
    fn hit_local(&self, location: Point<f64, Logical>) -> Option<(WindowId, Option<SurfaceHit>)> {
        let (x, y) = (location.x.floor() as i32, location.y.floor() as i32);
        let layout = &self.windows.layout;
        let target = layout.window_at(x, y);
        let backdrop = layout
            .fullscreen_backdrop()
            .is_some_and(|b| b.contains(x, y));
        let visible_windows = self.visible_windows();
        let popup_hit = |visible: &Visible<'_>| {
            popups_of(visible.window, visible.rect)
                .into_iter()
                .find_map(|(popup, origin)| {
                    under_from_surface_tree(
                        popup.wl_surface(),
                        location,
                        origin,
                        WindowSurfaceType::ALL,
                    )
                    .map(|(surface, at)| (visible.id, Some((surface, at.to_f64()))))
                })
        };
        // Popups of tiled windows are above every tiled window (see render.rs).
        let mut tiled_popups_checked = false;
        for visible in visible_windows.iter().rev() {
            let popups = if visible.layer != Layer::Tiled {
                popup_hit(visible)
            } else if !tiled_popups_checked {
                tiled_popups_checked = true;
                visible_windows
                    .iter()
                    .rev()
                    .filter(|v| v.layer == Layer::Tiled)
                    .find_map(popup_hit)
            } else {
                None
            };
            if popups.is_some() {
                return popups;
            }
            if Some(visible.id) == target {
                // The bar, border and resize zones are the compositor's.
                if self.decoration_part(visible, x, y).is_some() {
                    return Some((visible.id, None));
                }
                let origin = visible.position.to_f64();
                let surface = visible
                    .window
                    .surface_under(
                        location - origin,
                        WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE,
                    )
                    .map(|(surface, at)| (surface, origin + at.to_f64()));
                return Some((visible.id, surface));
            }
            // The backdrop of a fixed-size fullscreen window hides everything below.
            if backdrop && visible.layer == Layer::Fullscreen {
                return None;
            }
        }
        None
    }

    /// What (x, y) is on a window's decorations; None in the client's area.
    pub fn decoration_part(&self, visible: &Visible<'_>, x: i32, y: i32) -> Option<Part> {
        // Full screen the bar of an app that fills it is the app's alone.
        if visible.layer == Layer::Fullscreen {
            return None;
        }
        let layout = &self.windows.layout;
        let row = self.windows.by_id(visible.id).and_then(|m| m.row.as_ref());
        // In a tile an app's row may be content: no bar there, only the resize zones.
        let mut decoration = visible.decoration;
        decoration.row &= decoration.bar || !row.is_some_and(|r| r.content);
        decoration.hit(
            visible.outer,
            layout.resize_zones(visible.id),
            layout.output(),
            row.map_or(&[], |r| r.items.as_slice()),
            x,
            y,
        )
    }

    /// The decoration under a global position, if the topmost thing there is one
    /// (popups and windows above it win).
    pub fn decoration_at(&self, location: Point<f64, Logical>) -> Option<(WindowId, Part)> {
        let at = self.localize(location)?;
        let location = at.local;
        if self.layer_above(location).is_some() {
            return None;
        }
        let (id, surface) = self.hit(location)?;
        if surface.is_some() {
            return None;
        }
        let (x, y) = (location.x.floor() as i32, location.y.floor() as i32);
        let visible = self.visible_windows().into_iter().find(|v| v.id == id)?;
        self.decoration_part(&visible, x, y).map(|part| (id, part))
    }

    /// Mapped windows in drawing order, bottom first (see `MonitorLayout::stacking`), of
    /// the monitor being drawn or hit-tested (else the focus monitor), in its
    /// coordinates. While a monitor is viewed, windows of the other monitors that reach
    /// onto it (a floating window across a shared edge, a window being dragged) follow,
    /// translated, above its own windows and below a fullscreen one (plan, section
    /// 3.5); they are marked `foreign`.
    pub fn visible_windows(&self) -> Vec<Visible<'_>> {
        let mut out = self.own_visible_windows(self.windows.current());
        if self.windows.view.get().is_none() || self.windows.monitors().len() < 2 {
            return out;
        }
        let here = self.windows.current();
        let me = self.windows.monitor(here);
        let area = me.global();
        let mut foreign = Vec::new();
        for (i, other) in self.windows.monitors().iter().enumerate() {
            if i == here {
                continue;
            }
            let (dx, dy) = (other.origin.0 - me.origin.0, other.origin.1 - me.origin.1);
            for (id, outer, _) in other.layout.stacking() {
                if !other.to_global(outer).overlaps(&area) {
                    continue;
                }
                let Some(managed) = self.windows.by_id(id).filter(|m| m.mapped) else {
                    continue;
                };
                let outer = Rect::new(outer.x + dx, outer.y + dy, outer.w, outer.h);
                let decoration = other.layout.decoration(id);
                let rect = decoration.inner(outer);
                foreign.push(Visible {
                    id,
                    window: &managed.window,
                    rect,
                    outer,
                    decoration,
                    position: buffer_position(&managed.window, rect),
                    layer: Layer::Floating,
                    foreign: true,
                });
            }
        }
        let at = out
            .iter()
            .position(|v| v.layer == Layer::Fullscreen)
            .unwrap_or(out.len());
        out.splice(at..at, foreign);
        out
    }

    /// Monitor `m`'s own mapped windows in drawing order, bottom first, in its
    /// coordinates.
    pub fn own_visible_windows(&self, m: usize) -> Vec<Visible<'_>> {
        let layout = &self.windows.monitor(m).layout;
        layout
            .stacking()
            .into_iter()
            .filter_map(|(id, outer, layer)| {
                let managed = self.windows.by_id(id).filter(|m| m.mapped)?;
                let decoration = layout.decoration(id);
                let rect = decoration.inner(outer);
                Some(Visible {
                    id,
                    window: &managed.window,
                    rect,
                    outer,
                    decoration,
                    position: buffer_position(&managed.window, rect),
                    layer,
                    foreign: false,
                })
            })
            .collect()
    }

    /// Starts moving or resizing `id` with the pointer pressed at `pressed_at` (mod+drag
    /// or a client request). Moving a tiled window floats it where it is; resizing a
    /// tiled window moves the splits on the dragged edges (none on the output boundary).
    /// Returns false if the drag does not apply.
    pub fn begin_drag(
        &mut self,
        id: WindowId,
        kind: DragKind,
        pressed_at: Point<f64, Logical>,
    ) -> bool {
        let mut tiled = None;
        let mut retile = None;
        // Its own monitor's layout (monitors.rs).
        let Some(m) = self.windows.monitor_of(id) else {
            return false;
        };
        match kind {
            DragKind::Move => {
                // A tile dragged away is tiled again where it is released, whatever
                // the default mode (owner, 2026-12-16; it only decides how new
                // windows start).
                let layout = &mut self.windows.monitor_mut(m).layout;
                if layout.float_in_place(id) {
                    // It floats from its visible rectangle: that is its rectangle now.
                    retile = layout.rect_of(id).map(|origin| Retile {
                        origin,
                        float: false,
                    });
                }
            }
            DragKind::Resize(edges) => {
                let layout = &mut self.windows.monitor_mut(m).layout;
                if layout.mode(id) == Some(Mode::Tiled) {
                    match layout.begin_tiled_resize(id, edges) {
                        Some(resize) => tiled = Some(resize),
                        None => return false,
                    }
                }
            }
        }
        self.windows.focus(id);
        let Some(from) = self.windows.layout.rect_of(id) else {
            return false;
        };
        let drag = Drag {
            window: id,
            kind,
            tiled,
            from,
            pressed_at,
            zone: None,
            last: None,
            retile,
        };
        // A lifted tile is still a tile (owner, 2026-12-19): no bar while it is
        // dragged, and its client is told nothing new.
        if drag.keeps_tile(&self.windows.layout) {
            self.windows.layout.set_lifted(id, true);
        }
        self.windows.drag = Some(drag);
        record!(self, "grab_start", "grab" => format!("{kind:?}"), "window" => id);
        record_context!(self, format!("{kind:?} drag start"));
        self.arrange();
        // The rest of the drag is one layout operation, recorded when it ends.
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.set_in_drag(true);
        }
        true
    }

    /// The pointer moved to `now` during a drag. Returns false if the dragged window is
    /// gone (the drag must end). `free`: Shift held (kept with the motion; a dragged
    /// tile ignores it since 2026-12-19, old replays still float it).
    pub fn drag_motion(&mut self, now: Point<f64, Logical>, free: bool) -> bool {
        let Some(mut m) = self
            .windows
            .drag
            .as_ref()
            .and_then(|d| self.windows.monitor_of(d.window))
        else {
            return false;
        };
        // A floating window carried onto another monitor belongs to it from then on
        // (plan, section 3.5): its global place is kept. A dragged tile stays on its
        // own monitor until the release.
        if let Some(p) = self.windows.monitor_at(now.x, now.y)
            && p != m
            && self.windows.drag.as_ref().is_some_and(|d| {
                matches!(d.kind, DragKind::Move)
                    && d.tiled.is_none()
                    && !d.keeps_tile(&self.windows.monitor(m).layout)
            })
        {
            let id = self
                .windows
                .drag
                .as_ref()
                .map(|d| d.window)
                .expect("checked");
            let (o1, o2) = (
                self.windows.monitor(m).origin,
                self.windows.monitor(p).origin,
            );
            if self.windows.move_to_monitor(id, p, None, false) {
                if let Some(drag) = self.windows.drag.as_mut() {
                    drag.from.x += o1.0 - o2.0;
                    drag.from.y += o1.1 - o2.1;
                }
                // Told its new monitor's scale (surface_hints.rs).
                self.window_monitor_changed(id);
                m = p;
            }
        }
        let origin = self.windows.monitor(m).origin;
        let others: Vec<Rect> = self
            .windows
            .monitor_rects()
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i != m)
            .map(|(_, r)| r)
            .collect();
        let outer = crate::monitors::OuterEdges::of(self.windows.monitor(m).global(), &others);
        let Windows { monitors, drag, .. } = &mut self.windows;
        let layout = &mut monitors[m].layout;
        let Some(drag) = drag.as_mut() else {
            return false;
        };
        let id = drag.window;
        if !layout.contains(id) {
            return false;
        }
        if drag.last.replace((now, free)) == Some((now, free)) {
            return true;
        }
        // In the monitor's own coordinates.
        let (px, py) = (
            now.x.floor() as i32 - origin.0,
            now.y.floor() as i32 - origin.1,
        );
        let grabbed = (
            drag.pressed_at.x.floor() as i32 - origin.0,
            drag.pressed_at.y.floor() as i32 - origin.1,
        );
        // Pulling a snapped window out of its zone: pre-snap size, with the grab point
        // under the pointer.
        if matches!(drag.kind, DragKind::Move)
            && now != drag.pressed_at
            && let Some(rect) = layout.unsnap_for_drag(id, grabbed, (px, py))
        {
            drag.from = rect;
            drag.pressed_at = now;
        }
        let dx = (now.x - drag.pressed_at.x).round() as i32;
        let dy = (now.y - drag.pressed_at.y).round() as i32;
        let from = drag.from;
        #[cfg(test)]
        let area = layout.area();
        if let Some(resize) = &drag.tiled {
            // A tiled resize: the splits follow the pointer; no zones.
            layout.drag_tiled_resize(resize, dx, dy);
            self.windows.note_input(Instant::now());
            self.schedule_arrange();
            return true;
        }
        let rect = match drag.kind {
            DragKind::Move => {
                // The current size: a client may have settled on its own size since
                // the press (e.g. a terminal's cell grid after floating).
                let (w, h) = layout.rect_of(id).map_or((from.w, from.h), |r| (r.w, r.h));
                let moved = Rect::new(from.x + dx, from.y + dy, w, h);
                // A dragged tile stays a tile (owner, 2026-12-19): no snap zones.
                let no_zones = layout.limits(id).is_fixed() || drag.keeps_tile(layout);
                // Triggers at the true output edge, on its outer parts only (an edge
                // shared with another monitor carries the window across); the zone's
                // rectangle is in the usable area.
                let on_outer = |side: Direction, along: i32| match side {
                    Direction::Left => outer.left_at(along + origin.1),
                    Direction::Right => outer.right_at(along + origin.1),
                    Direction::Up => outer.top_at(along + origin.0),
                    Direction::Down => outer.bottom_at(along + origin.0),
                };
                drag.zone = (!no_zones)
                    .then(|| {
                        layout
                            .zones()
                            .at_outer(layout.output(), px, py, &on_outer)
                            .map(|z| z.id)
                    })
                    .flatten();
                // No edge snapping (owner, 2026-12-13): the window is where the
                // pointer puts it.
                moved
            }
            DragKind::Resize(edges) => {
                let limits = layout.limits(id);
                let resized = resize_rect(from, edges, dx, dy, limits);
                // Replays of bundles from before 2026-12-10: the old top-edge rule.
                #[cfg(test)]
                let resized = if layout.strict_top() {
                    crate::layout::stop_top_edge(resized, edges, area, limits)
                } else {
                    resized
                };
                resized
            }
        };
        // A mouse drag may take the top edge above the usable area (owner, 2026-12-10).
        layout.drag_floating_rect(id, rect);
        let preview = self.drag_preview();
        self.overlay.set_preview(preview);
        self.windows.note_input(Instant::now());
        self.schedule_arrange();
        true
    }

    /// Pointer drags change the layout on every motion; their configures go out at most
    /// once per frame: right before the next frame is drawn, or after FRAME_FALLBACK if
    /// no frame comes (the output is not presenting). Rendering already uses the new
    /// rectangles.
    fn schedule_arrange(&mut self) {
        self.windows.arrange_pending = true;
        self.request_redraw();
        if self.windows.fallback_armed {
            return;
        }
        self.windows.fallback_armed = true;
        let timer = Timer::from_duration(FRAME_FALLBACK);
        let inserted = self.loop_handle.insert_source(timer, |_, _, server| {
            server.state.windows.fallback_armed = false;
            server.state.flush_pending_arrange();
            server.flush();
            TimeoutAction::Drop
        });
        if inserted.is_err() {
            self.windows.fallback_armed = false;
            self.arrange();
        }
    }

    /// Sends the configures a drag scheduled, if any. Called before drawing a frame.
    pub fn flush_pending_arrange(&mut self) {
        if std::mem::take(&mut self.windows.arrange_pending) {
            self.arrange();
        }
    }

    /// Where the drag's pointer is (global), for the drop rule: None over a layer
    /// surface above the windows (the focused tile is used, as for a new window).
    fn drop_point(&self, drag: &Drag) -> Option<(i32, i32)> {
        let at = drag.last.map_or(drag.pressed_at, |(at, _)| at);
        self.layer_above(at)
            .is_none()
            .then(|| (at.x.floor() as i32, at.y.floor() as i32))
    }

    /// Where a dragged tile released at the global `at` goes when that is another
    /// monitor than its own (plan, section 3.5): that monitor and the point in its
    /// coordinates, if the point is in its usable area (a cell, or an empty workspace
    /// to fill). None: its own monitor decides (over the dock or a layer surface, or
    /// on its own monitor).
    fn cross_drop(&self, window: WindowId, at: Option<(i32, i32)>) -> Option<(usize, (i32, i32))> {
        let (x, y) = at?;
        let own = self.windows.monitor_of(window)?;
        let p = self.windows.monitor_at(f64::from(x), f64::from(y))?;
        if p == own {
            return None;
        }
        let monitor = self.windows.monitor(p);
        let local = (x - monitor.origin.0, y - monitor.origin.1);
        monitor
            .layout
            .area()
            .contains(local.0, local.1)
            .then_some((p, local))
    }

    /// The drop point in the dragged window's own monitor's coordinates.
    fn own_drop_point(&self, window: WindowId, at: Option<(i32, i32)>) -> Option<(i32, i32)> {
        let m = self.windows.monitor_of(window)?;
        let o = self.windows.monitor(m).origin;
        at.map(|(x, y)| (x - o.0, y - o.1))
    }

    /// The preview while dragging: the snap zone's rectangle (floating windows), else,
    /// for a dragged tile that will be tiled on release (owner, M19c; always, owner
    /// 2026-12-19), the visible rectangle it will get. Nothing with "float at release"
    /// (mod+F during the drag). With the monitor it is drawn on (the pointer's).
    fn drag_preview_on(&self) -> Option<(usize, crate::layout::gaps::Gapped)> {
        let drag = self.windows.drag.as_ref()?;
        let m = self.windows.monitor_of(drag.window)?;
        let layout = &self.windows.monitor(m).layout;
        if let Some(zone) = drag.zone {
            return layout.zone_gapped(zone).map(|z| (m, z));
        }
        let retile = drag.retile.filter(|r| !r.float)?;
        // Old replays: Shift held floated a dragged tile.
        let free = !drag.keeps_tile(layout) && drag.last.is_some_and(|(_, free)| free);
        if free || !matches!(drag.kind, DragKind::Move) {
            return None;
        }
        let at = self.drop_point(drag);
        if let Some((p, local)) = self.cross_drop(drag.window, at) {
            // What the other monitor would do with it, worked out on copies.
            let mut from: MonitorLayout = (**layout).clone();
            let mut to: MonitorLayout = (*self.windows.monitor(p).layout).clone();
            let mut departing = from.take(drag.window)?.into_tile();
            let (o1, o2) = (
                self.windows.monitor(m).origin,
                self.windows.monitor(p).origin,
            );
            departing.translate(o1.0 - o2.0, o1.1 - o2.1);
            to.adopt_at(drag.window, departing, Some(local));
            return Some((
                p,
                crate::layout::gaps::Gapped {
                    cell: to.cell(drag.window)?,
                    usable: to.area(),
                    gaps: to.gaps(),
                },
            ));
        }
        layout
            .drop_preview(
                drag.window,
                self.own_drop_point(drag.window, at),
                retile.origin,
            )
            .map(|z| (m, z))
    }

    /// The preview while dragging (`drag_preview_on`); the overlay is told which
    /// monitor draws it.
    fn drag_preview(&mut self) -> Option<crate::layout::gaps::Gapped> {
        let found = self.drag_preview_on();
        if let Some((m, _)) = found {
            self.overlay.preview_monitor = m;
        }
        found.map(|(_, z)| z)
    }

    /// mod+F during a drag of a tile: switches between tiling and floating at release
    /// (the window is never tiled mid-drag). Returns false if no such drag runs.
    fn toggle_drop(&mut self) -> bool {
        let Some(retile) = self.windows.drag.as_mut().and_then(|d| d.retile.as_mut()) else {
            return false;
        };
        retile.float = !retile.float;
        let preview = self.drag_preview();
        self.overlay.set_preview(preview);
        self.request_redraw();
        true
    }

    /// A drag ended: a floating window's move released in a zone snaps it there; a
    /// dragged tile is tiled again (at the pointer, else in its own leaf) unless mod+F
    /// chose floating (owner, 2026-12-19). Every way a drag ends comes here: the
    /// release, a lost grab, the session lock.
    pub fn end_drag(&mut self) {
        let Some(drag) = self.windows.drag.take() else {
            return;
        };
        // Whatever happens next the lift is over: a tile dropped is a tile again, and
        // one mod+F let float gets its bar now, with the release (owner, 2026-12-19).
        let m = self.windows.monitor_of(drag.window).unwrap_or(0);
        self.windows
            .monitor_mut(m)
            .layout
            .set_lifted(drag.window, false);
        let retiled = match (drag.kind, drag.zone, drag.retile) {
            (DragKind::Move, Some(zone), _) => {
                self.windows.monitor_mut(m).layout.snap(drag.window, zone);
                false
            }
            (DragKind::Move, None, Some(retile))
                if !retile.float
                    && (drag.keeps_tile(&self.windows.monitor(m).layout) || !self.shift_held()) =>
            {
                let at = self.drop_point(&drag);
                // Released over another monitor's usable area: tiled there at the
                // pointer (plan, section 3.5); else on its own monitor as before.
                if let Some((p, local)) = self.cross_drop(drag.window, at) {
                    let moved = self
                        .windows
                        .move_to_monitor(drag.window, p, Some(local), true);
                    if moved {
                        self.window_monitor_changed(drag.window);
                    }
                    moved
                } else {
                    let at = self.own_drop_point(drag.window, at);
                    self.windows
                        .monitor_mut(m)
                        .layout
                        .drop_tile(drag.window, at, retile.origin)
                }
            }
            _ => false,
        };
        if matches!(drag.kind, DragKind::Move)
            && drag.last.is_some()
            && !retiled
            && let Some(layout) = self.windows.layout_of_mut(drag.window)
        {
            layout.note_moved(drag.window);
        }
        tracing::debug!(window = ?drag.window, retiled, "drag end");
        record!(
            self,
            "grab_end",
            "grab" => format!("{:?}", drag.kind),
            "window" => drag.window,
            "snap_zone" => drag.zone.map(|z| format!("{z:?}")),
            "retiled" => retiled,
        );
        #[cfg(feature = "debug-record")]
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.set_in_drag(false);
            recorder.set_context(format!("{:?} drag", drag.kind));
        }
        self.overlay.end_preview();
        self.windows.arrange_pending = false;
        self.arrange();
    }

    /// The preview rectangle of the zone the current drag targets (benchmarks).
    #[cfg(test)]
    pub fn overlay_preview_for_bench(&self) -> Option<crate::layout::gaps::Gapped> {
        self.windows
            .drag
            .as_ref()
            .and_then(|d| d.zone)
            .and_then(|z| self.windows.layout.zone_gapped(z))
    }

    /// The window being dragged, if any.
    pub fn dragged_window(&self) -> Option<WindowId> {
        self.windows.drag.as_ref().map(|d| d.window)
    }

    /// The tile being dragged, if any (owner, 2026-12-19): it floats only for the
    /// drag, so nothing may snap, maximize, minimize or move it meanwhile; it is tiled
    /// again when the drag ends.
    pub(crate) fn dragged_tile(&self) -> Option<WindowId> {
        self.windows
            .drag
            .as_ref()
            .filter(|d| d.keeps_tile(&self.windows.layout))
            .map(|d| d.window)
    }

    /// A client's set/unset_maximized or set/unset_fullscreen. The client always gets a
    /// configure in reply, even if the request is refused.
    ///
    /// An app's own maximize is ignored on a tiled window, and before the window first
    /// appears (owner, 2026-12-12): apps that remember being maximized ask for it when
    /// they start (kitty: about 0.2 s after its first frame) and covered the tiles. The
    /// window stays in its tile and is told it is not maximized. The keybind and the
    /// bar's button still maximize a tiled window; a floating window still obeys its
    /// app; un-maximize and fullscreen requests are unchanged.
    pub fn client_state_request(&mut self, surface: &WlSurface, request: StateRequest) {
        if let Some(id) = self.windows.by_surface(surface).map(|m| m.id) {
            self.window_state_request(id, request);
        }
    }

    /// `client_state_request` for window `id` (an X11 window asks by its X id).
    pub fn window_state_request(&mut self, id: WindowId, request: StateRequest) {
        let Some(mapped) = self.windows.by_id(id).map(|m| m.mapped) else {
            return;
        };
        record_context!(self, format!("client request {request:?}"));
        // A dragged tile stays a tile (owner, 2026-12-19): it is tiled again at the
        // release, so it neither maximizes nor goes fullscreen meanwhile.
        let dragged_tile = self.dragged_tile() == Some(id);
        // Its own workspace's layout (a hidden window may ask too).
        let Some(layout) = self.windows.layout_of_mut(id) else {
            return;
        };
        match request {
            StateRequest::Maximize(true) | StateRequest::Fullscreen(true) if dragged_tile => {
                tracing::debug!(window = id.0, "a dragged tile's state request: ignored");
            }
            StateRequest::Maximize(true)
                if !mapped || layout.mode(id) == Some(crate::layout::Mode::Tiled) =>
            {
                let reason = if mapped { "tiled" } else { "before map" };
                tracing::debug!(window = id.0, reason, "an app's maximize: ignored");
                record!(self, "maximize_ignored", "window" => id, "reason" => reason);
            }
            StateRequest::Maximize(on) => {
                layout.set_maximized(id, on);
            }
            StateRequest::Fullscreen(on) => {
                layout.set_fullscreen(id, on);
            }
        };
        if let Some(managed) = self.windows.by_id_mut(id) {
            managed.reply_due = true;
        }
        self.arrange();
    }

    /// The edges a mod+right-drag starting at `location` resizes: for a tile the
    /// quadrant's corner (owner, 2026-12-19, R7, as Hyprland), for a floating window the
    /// cell of the 3x3 grid.
    pub fn resize_edges_at(&self, id: WindowId, location: Point<f64, Logical>) -> Option<Edges> {
        // In the window's own monitor's coordinates.
        let m = self.windows.monitor_of(id)?;
        let monitor = self.windows.monitor(m);
        let layout = &monitor.layout;
        let rect = layout.rect_of(id)?;
        let location = if self.windows.view.get().is_some() {
            location
        } else {
            let (lx, ly) = monitor.to_local(location.x, location.y);
            (lx, ly).into()
        };
        let (x, y) = (location.x.floor() as i32, location.y.floor() as i32);
        Some(if layout.mode(id) == Some(Mode::Tiled) {
            quadrant_corner(rect, x, y)
        } else {
            resize_zone(rect, x, y)
        })
    }

    /// After a keyboard focus move: the pointer goes to the newly focused window when
    /// the focus changed and `follow` (asked before the move) allows it.
    fn pointer_after_focus_move(&mut self, before: Option<WindowId>, follow: bool) {
        let after = self.windows.focused();
        if follow
            && after != before
            && let Some(id) = after
        {
            self.pointer_follows_focus(id);
        }
    }

    /// Runs a keybind action.
    pub fn run_action(&mut self, action: Action) {
        let start = Instant::now();
        record_context!(self, format!("keybind {action:?}"));
        let focused = self.windows.focused();
        // Every action first dismisses the focused window's popups, except a resize
        // (they follow it), the default-mode toggle (nothing on screen changes) and a
        // media key (it acts on no window).
        if !matches!(
            action,
            Action::Resize(_)
                | Action::ToggleDefaultMode
                | Action::Media(_)
                | Action::StartSystemMonitor
                | Action::Screenshot(_)
                | Action::EmojiPicker
                | Action::ToggleScreenReader
        ) {
            // The emoji picker ends too: the action may change what it types into.
            self.close_emoji_picker();
            if let Some(id) = focused {
                self.dismiss_popups(id);
            }
        }
        // While a tile is dragged it floats only for the drag (owner, 2026-12-19):
        // actions that would snap, move, minimize or re-tile windows wait for the
        // release (mod+F still switches tile or float at release).
        if self.dragged_tile().is_some()
            && matches!(
                action,
                Action::Move(_)
                    | Action::Resize(_)
                    | Action::FocusOrSnap(_)
                    | Action::FocusMonitor(_)
                    | Action::SnapQuarter(_)
                    | Action::Minimize
                    | Action::ShowDesktop
                    | Action::FocusDock
                    | Action::WindowMenu
                    | Action::MoveTile(_)
                    | Action::ToggleSplit
                    | Action::FloatAll
                    | Action::TileAll
            )
        {
            tracing::debug!(?action, "ignored while a tile is dragged");
            return;
        }
        match action {
            Action::SpawnTerminal => self.spawn_terminal(),
            Action::CloseFocused => {
                if let Some(managed) = focused.and_then(|id| self.windows.by_id(id)) {
                    self.request_close(&managed.window.clone());
                }
            }
            Action::Lock => self.ask_shell_to_lock(),
            Action::EmojiPicker => self.toggle_emoji_picker(),
            Action::Media(key) => self.send_media_key(key),
            Action::MoveTile(direction) => {
                if self.windows.layout.move_focused_tile(direction) {
                    self.arrange();
                } else if self.move_focused_toward_monitor(direction) {
                    // Onto the monitor that way (multi-monitor M1.4).
                    if let Some(id) = focused {
                        self.window_monitor_changed(id);
                    }
                    self.arrange();
                    self.refresh_window_list();
                }
            }
            Action::FocusMonitor(direction) => {
                // The pointer follows the keyboard (owner, 2026-12-20).
                let follow = self.pointer_may_follow_focus();
                self.focus_monitor_toward(direction);
                self.pointer_after_focus_move(focused, follow);
            }
            Action::ToggleSplit => {
                if self.windows.layout.toggle_split() {
                    self.arrange();
                }
            }
            Action::Quit => self.loop_signal.stop(),
            Action::ToggleFloating if self.toggle_drop() => {}
            Action::ToggleFloating => {
                if let Some(id) = focused
                    && self.windows.layout.toggle(id)
                {
                    self.arrange();
                }
            }
            Action::StartShell => self.restart_shell_by_hand(),
            Action::ToggleScreenReader => self.toggle_screen_reader(),
            Action::StartSystemMonitor => self.start_system_monitor(),
            // Its menus stay open: they are part of the picture.
            Action::Screenshot(kind) => self.want_screenshot(0, kind),
            Action::ShowDesktop => self.toggle_show_desktop(),
            Action::FocusDock => self.focus_dock(),
            Action::WindowMenu => self.window_menu_by_key(),
            Action::Minimize => {
                if let Some(id) = focused {
                    self.minimize_window(id);
                }
            }
            Action::ToggleLauncher => {
                let serial = SERIAL_COUNTER.next_serial();
                self.toggle_launcher(serial.into());
            }
            Action::FloatAll => {
                self.windows.layout.float_all();
                self.arrange();
            }
            Action::TileAll => {
                self.windows.layout.tile_all();
                self.arrange();
            }
            Action::Move(direction) => {
                if let Some(id) = focused {
                    let (dx, dy) = step(direction);
                    self.motion.next_takes(crate::motion::STEP);
                    self.windows.layout.move_by(id, dx, dy);
                    self.arrange();
                }
            }
            Action::Resize(direction) => {
                if let Some(id) = focused {
                    let (dw, dh) = step(direction);
                    self.motion.next_takes(crate::motion::STEP);
                    self.windows.layout.resize_by(id, dw, dh);
                    self.arrange();
                }
            }
            Action::FocusOrSnap(direction) => {
                let Some(id) = focused else {
                    return;
                };
                let layout = &self.windows.layout;
                // A tiled window moves focus, maximized or not (owner, after L2), also
                // across monitors (M1.4); a floating one snaps.
                if layout.mode(id) == Some(Mode::Tiled) {
                    // The pointer follows the keyboard (owner, 2026-12-20).
                    let follow = self.pointer_may_follow_focus();
                    self.focus_tile_toward(id, direction);
                    self.pointer_after_focus_move(focused, follow);
                } else if self.windows.layout.snap_key(id, direction) {
                    self.arrange();
                }
            }
            Action::SnapQuarter(zone) => {
                if let Some(id) = focused
                    && self.windows.layout.snap_quarter(id, zone)
                {
                    self.arrange();
                }
            }
            Action::SwitchNext => self.switcher_step(1),
            Action::SwitchPrevious => self.switcher_step(-1),
            Action::ToggleDefaultMode => {
                // The setting: the mode new workspaces start in (owner, 2026-12-19).
                let mode = match self.settings.values.default_mode {
                    Mode::Tiled => Mode::Floating,
                    Mode::Floating => Mode::Tiled,
                };
                // As Settings would: kept and shown (Settings, quick settings).
                self.set_default_mode_setting(mode);
                tracing::info!(?mode, "default mode");
            }
            Action::Workspace(n) => {
                self.switch_workspace(usize::from(n));
                // The switcher shows where you are for a moment (docs/design.md).
                self.workspace_glimpse();
            }
            Action::WorkspaceSwitchNext => {
                let hold = self.workspace_switcher_hold();
                self.workspace_switcher_step(1, hold);
            }
            Action::WorkspaceSwitchPrevious => {
                let hold = self.workspace_switcher_hold();
                self.workspace_switcher_step(-1, hold);
            }
            Action::MoveToWorkspace(n) => self.move_focused_to_workspace(usize::from(n)),
            // Pointer rows of the table; seat.rs handles them on button presses and
            // the scroll wheel.
            Action::MoveDrag
            | Action::ResizeDrag
            | Action::ClickFocus
            | Action::WorkspaceScroll => {
                return;
            }
        }
        self.windows.note_input(start);
        tracing::debug!(
            ?action,
            layout_us = start.elapsed().as_micros() as u64,
            "keybind"
        );
    }

    /// Asks the client to close the window (xdg_toplevel.close). The window leaves the
    /// layout when the client destroys the toplevel.
    pub fn request_close(&self, window: &Window) {
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_close();
        } else if let Some(x11) = window.x11_surface() {
            crate::xwayland::close(x11);
        }
    }
}

/// A client request to change its window state.
#[derive(Clone, Copy, Debug)]
pub enum StateRequest {
    Maximize(bool),
    Fullscreen(bool),
}

fn set_state(
    states: &mut smithay::wayland::shell::xdg::ToplevelStateSet,
    state: xdg_toplevel::State,
    on: bool,
) {
    if on {
        states.set(state);
    } else {
        states.unset(state);
    }
}

/// Keyboard move/resize step for a direction (resize: Right wider, Left narrower,
/// Down taller, Up shorter).
fn step(direction: Direction) -> (i32, i32) {
    match direction {
        Direction::Left => (-STEP, 0),
        Direction::Right => (STEP, 0),
        Direction::Up => (0, -STEP),
        Direction::Down => (0, STEP),
    }
}
