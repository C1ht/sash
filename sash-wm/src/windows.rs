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

#[cfg(not(test))]
use std::process::Command;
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

/// The gaps (layout::gaps, outer 13 and inner 8 px; owner, M18a). Debug builds only:
/// SASH_DEBUG_OUTER_GAP_PX and SASH_DEBUG_INNER_GAP_PX override them.
fn gaps() -> crate::layout::gaps::Gaps {
    use crate::layout::gaps::Gaps;
    #[cfg(debug_assertions)]
    return Gaps::new(
        debug_px("SASH_DEBUG_OUTER_GAP_PX").unwrap_or(Gaps::DEFAULT.outer),
        debug_px("SASH_DEBUG_INNER_GAP_PX").unwrap_or(Gaps::DEFAULT.inner),
    );
    #[cfg(not(debug_assertions))]
    Gaps::DEFAULT
}

/// The corner radius (layout::shape::RADIUS, 13 px; owner, M18a). Debug builds only:
/// SASH_DEBUG_RADIUS_PX overrides it.
fn radius_px() -> i32 {
    #[cfg(debug_assertions)]
    if let Some(px) = debug_px("SASH_DEBUG_RADIUS_PX") {
        return px;
    }
    crate::layout::shape::RADIUS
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
    /// A first-party app that draws its own top row (owner, 2026-12-14: the Text
    /// Editor): the outline, rounding, dim and resize zones are sash-wm's, the bar is
    /// the app's. Answered client_side.
    pub integrated: bool,
    sent: Option<Sent>,
    /// Send a configure even if nothing changed (a client request needs an answer).
    reply_due: bool,
    /// When a configure with a new size was sent and not yet answered by a buffer of
    /// that size (stale-content measurement).
    resize_sent_at: Option<Instant>,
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

/// A dragged tile (owner, M19c; docs/plan.md, "M19c rules").
#[derive(Clone, Copy, Debug)]
struct Retile {
    /// Its visible rectangle at the press: a release inside returns it to its leaf.
    origin: Rect,
    /// mod+F during the drag: float at release instead.
    float: bool,
}

pub struct Windows {
    /// The monitor's workspaces; dereferences to the shown one's layout
    /// (layout/workspaces.rs), so `layout.*` acts on the current workspace.
    pub layout: Workspaces,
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
    /// The output in logical pixels.
    output: Rect,
    /// The output's layer surfaces (M13b step 3 fills this from the protocol).
    layer_surfaces: Vec<LayerSurface>,
    /// Their arrangement on the output.
    pub arrangement: layers::Arrangement,
}

impl Windows {
    pub fn new() -> Self {
        let mut layout = MonitorLayout::new(Rect::default());
        layout.set_gaps(gaps());
        layout.set_radius(radius_px());
        Self {
            layout: Workspaces::new(layout),
            list: Vec::new(),
            next_id: 1,
            drag: None,
            arrange_pending: false,
            fallback_armed: false,
            swallowed_buttons: Vec::new(),
            scroll_v120: 0,
            input_pending_since: None,
            output: Rect::default(),
            layer_surfaces: Vec::new(),
            arrangement: layers::Arrangement::default(),
        }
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

    pub(crate) fn by_id_mut(&mut self, id: WindowId) -> Option<&mut Managed> {
        self.list.iter_mut().find(|m| m.id == id)
    }

    /// Notes whether the client negotiated server-side decorations, and whether it
    /// draws its own top row (`Managed::integrated`).
    pub fn set_server_side(&mut self, id: WindowId, server_side: bool, integrated: bool) {
        if let Some(managed) = self.by_id_mut(id) {
            managed.server_side = server_side;
            managed.integrated = server_side && integrated;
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
}

impl Sash {
    /// A new toplevel: known, but not in the layout until its initial commit.
    pub fn add_toplevel(&mut self, window: Window) -> WindowId {
        let id = WindowId(self.windows.next_id);
        self.windows.next_id += 1;
        self.windows.list.push(Managed {
            id,
            window,
            mapped: false,
            server_side: false,
            integrated: false,
            sent: None,
            reply_due: false,
            resize_sent_at: None,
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
        if !self.windows.layout.contains(id) {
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
        let (id, window, mapped, server_side, integrated) = (
            managed.id,
            managed.window.clone(),
            managed.mapped,
            managed.server_side,
            managed.integrated,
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
            let pointer = self
                .seat
                .get_pointer()
                .filter(|_| self.pointer_has_moved)
                .map(|p| p.current_location())
                .filter(|at| self.layer_above(*at).is_none())
                .map(|at| (at.x.floor() as i32, at.y.floor() as i32));
            let new = NewWindow {
                forced,
                parent,
                limits,
                server_side,
                integrated,
                pointer,
            };
            record_context!(self, "open window");
            // Focus stays where it is until the window maps.
            self.windows.layout.open_unfocused(id, new);
            self.arrange();
            return;
        }
        let mut changed = false;
        // Its own workspace's layout: a window may commit while its workspace is hidden.
        if let Some(layout) = self.windows.layout.layout_of_mut(id) {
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
            // The window geometry may have changed with this commit.
            self.position(id);
            self.schedule_pointer_refresh();
            self.request_redraw();
        }
    }

    /// Window `id`'s first buffer arrived (`size`: its client size): it joins the window
    /// list, is placed, and takes focus by the rules below. The caller arranges.
    pub(crate) fn window_mapped(&mut self, id: WindowId, size: (i32, i32)) {
        self.windows.by_id_mut(id).expect("managed").mapped = true;
        self.list_window(id);
        record!(self, "map", "window" => id);
        record_context!(self, "map");
        if let Some(layout) = self.windows.layout.layout_of_mut(id) {
            layout.place(id, size);
        }
        let shown = self.windows.layout.is_on_active(id);
        // A new window gets focus when it maps (the last one to map wins), unless
        // keyboard input came in the last TYPING_GUARD: then it maps unfocused in its
        // place. A window the shell launched has focus already (its token, before the
        // map) and keeps it whatever was typed (owner, 2026-12-13). The guard is asked
        // either way, so a launch's spawn exemption is used up by its own window.
        let guarded = self.focus.guard_on_map();
        let has_focus = self.windows.layout.focused() == Some(id);
        if !shown {
            // It opened on a workspace that was left before it mapped: it is the most
            // recent window there, and needs attention in the dock.
            if let Some(layout) = self.windows.layout.layout_of_mut(id) {
                layout.focus(id);
            }
            self.window_list.attention.insert(id);
            record!(self, "map_unfocused", "window" => id, "reason" => "hidden workspace");
        } else if guarded && !has_focus {
            record!(self, "map_unfocused", "window" => id, "reason" => "typing");
            tracing::debug!(window = id.0, "mapped unfocused: keyboard input just now");
        } else {
            self.windows.layout.focus(id);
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
        let layout = &self.windows.layout;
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
            self.windows.layout.rect_of(id),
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
        let decoration = self.windows.layout.decoration(id);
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
            .layout
            .set_floating_rect(id, Rect::new(x, y, actual.w, actual.h))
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
        if self.motion.enabled() && self.windows.layout.is_on_active(id) {
            let now = self.motion.clock_now();
            self.ghosts.get_mut().close(id, now);
            self.request_redraw();
        }
        if let Some(layout) = self.windows.layout.layout_of_mut(id) {
            layout.close(id);
        }
        self.arrange();
    }

    /// Sets the output size (logical pixels) and re-arranges.
    pub fn set_layout_area(&mut self, size: Size<i32, Logical>) {
        let surfaces = self.windows.layer_surfaces.clone();
        self.set_output_and_layers(size, surfaces);
        // Layer surfaces are placed on the new size; those whose size changed get a
        // configure (a portrait output gives the dock a new width though no commit of
        // its own asks for one).
        self.update_layers();
        // The lock surface covers the output.
        self.lock_output_changed(size);
    }

    /// Sets the output's layer surfaces and re-arranges.
    pub fn set_layer_surfaces(&mut self, surfaces: Vec<LayerSurface>) {
        let size = (self.windows.output.w, self.windows.output.h).into();
        self.set_output_and_layers(size, surfaces);
    }

    /// The output size and its layer surfaces together, as one layout update and one
    /// configure batch: a panel change in the same frame as an output resize gives one
    /// result. A real change of the output or the usable area also re-constrains or
    /// dismisses popups.
    pub fn set_output_and_layers(&mut self, size: Size<i32, Logical>, surfaces: Vec<LayerSurface>) {
        let output = Rect::new(0, 0, size.w, size.h);
        let arrangement = layers::arrange(output, &surfaces);
        for id in &arrangement.ignored {
            if !self.windows.arrangement.ignored.contains(id) {
                tracing::warn!(
                    layer_surface = id.0,
                    "exclusive zone ignored: it would reserve more than half the output \
                     or leave less than 640x360"
                );
            }
        }
        let layout = &self.windows.layout;
        let changed = layout.output() != output || layout.area() != arrangement.usable;
        record_context!(self, "output size");
        self.windows.layout.set_geometry(output, arrangement.usable);
        self.windows.output = output;
        self.windows.layer_surfaces = surfaces;
        self.windows.arrangement = arrangement;
        self.arrange();
        if changed {
            self.reconstrain_popups(true);
        }
    }

    /// Applies the layout: configures every window whose size or state changed (one
    /// batch), moves mapped windows into place and updates keyboard focus.
    pub fn arrange(&mut self) {
        // The dynamic rule (layout/workspaces.rs): one empty workspace at the end, no
        // other empty one but the shown one.
        self.windows.layout.normalize();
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
            let suspended = !self.windows.layout.is_on_active(id);
            let Some(presentation) = self
                .windows
                .layout
                .layout_of(id)
                .and_then(|l| l.presentation(id))
            else {
                continue;
            };
            let want = Sent {
                presentation,
                resizing: self.windows.resizing(id).is_some(),
                activated: active == Some(id),
                suspended,
            };
            let managed = self.windows.by_id_mut(id).expect("listed");
            let reply = std::mem::take(&mut managed.reply_due);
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
                let (server_side, integrated) = (managed.server_side, managed.integrated);
                toplevel.with_pending_state(|state| {
                    state.size = presentation.size.map(Into::into);
                    // Every client that negotiates gets server-side decorations, except
                    // a first-party app that draws its own top row (client_side; sash-wm
                    // still draws its outline); the mode goes out with the size in the
                    // same configure.
                    state.decoration_mode = server_side.then_some(if integrated {
                        DecorationMode::ClientSide
                    } else {
                        DecorationMode::ServerSide
                    });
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
        let backdrop = self.windows.layout.fullscreen_backdrop();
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
        if let Some(rect) = self.windows.layout.shown_rect(id) {
            let rect = self.windows.layout.decoration(id).inner(rect);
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
        let focused = focused.or_else(|| {
            if locked {
                return None;
            }
            self.windows
                .layout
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
        if self.windows.layout.focus(id) {
            self.arrange();
        }
    }

    /// The mapped window at a global position, counting its popups: floating windows
    /// above tiled ones.
    /// None where a layer surface above the windows is.
    pub fn window_at(&self, location: Point<f64, Logical>) -> Option<WindowId> {
        if self.layer_above(location).is_some() {
            return None;
        }
        self.hit(location).map(|(id, _)| id)
    }

    /// The surface at a global position and the global position of its origin:
    /// layer surfaces above the windows, the windows, then layer surfaces below.
    pub fn surface_at(&self, location: Point<f64, Logical>) -> Option<SurfaceHit> {
        if let Some((_, surface)) = self.layer_above(location) {
            return Some(surface);
        }
        match self.hit(location) {
            Some((_, surface)) => surface,
            None => self.layer_below(location).map(|(_, surface)| surface),
        }
    }

    /// The surface a drag and drop targets at a global position: the surface there,
    /// or, in a gap or on a window's own decorations (its border on a screen edge,
    /// owner M18a), that window, at the nearest point of its surface (owner, after
    /// M15b step 1: a drop never lands on nothing because of a gap).
    pub fn drop_target_at(&self, location: Point<f64, Logical>) -> Option<SurfaceHit> {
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
        if let Some((id, _)) = self.layer_above(location) {
            return Some(id);
        }
        match self.hit(location) {
            Some(_) => None,
            None => self.layer_below(location).map(|(id, _)| id),
        }
    }

    /// What is at a global position, top first: a window's popups (anywhere, drawn
    /// directly above it; those of tiled windows above every tiled window), then the
    /// window itself (tiled windows only inside their tile). Returns the window and
    /// the surface under the point with its origin.
    pub fn hit(&self, location: Point<f64, Logical>) -> Option<(WindowId, Option<SurfaceHit>)> {
        // X11 menus and tooltips (override-redirect) are above every window.
        if let Some(hit) = self.unmanaged_hit(location) {
            return Some(hit);
        }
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
        let layout = &self.windows.layout;
        visible.decoration.hit(
            visible.outer,
            layout.resize_zones(visible.id),
            layout.output(),
            x,
            y,
        )
    }

    /// The decoration under a global position, if the topmost thing there is one
    /// (popups and windows above it win).
    pub fn decoration_at(&self, location: Point<f64, Logical>) -> Option<(WindowId, Part)> {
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

    /// Mapped windows in drawing order, bottom first (see `MonitorLayout::stacking`).
    pub fn visible_windows(&self) -> Vec<Visible<'_>> {
        self.windows
            .layout
            .stacking()
            .into_iter()
            .filter_map(|(id, outer, layer)| {
                let managed = self.windows.by_id(id).filter(|m| m.mapped)?;
                let decoration = self.windows.layout.decoration(id);
                let rect = decoration.inner(outer);
                Some(Visible {
                    id,
                    window: &managed.window,
                    rect,
                    outer,
                    decoration,
                    position: buffer_position(&managed.window, rect),
                    layer,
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
        match kind {
            DragKind::Move => {
                // A tile dragged away is tiled again where it is released, whatever
                // the default mode (owner, 2026-12-16; it only decides how new
                // windows start).
                let layout = &mut self.windows.layout;
                if layout.float_in_place(id) {
                    // It floats from its visible rectangle: that is its rectangle now.
                    retile = layout.rect_of(id).map(|origin| Retile {
                        origin,
                        float: false,
                    });
                }
            }
            DragKind::Resize(edges) => {
                if self.windows.layout.mode(id) == Some(Mode::Tiled) {
                    match self.windows.layout.begin_tiled_resize(id, edges) {
                        Some(resize) => tiled = Some(resize),
                        None => return false,
                    }
                }
            }
        }
        self.windows.layout.focus(id);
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
        let Windows { layout, drag, .. } = &mut self.windows;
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
        let (px, py) = (now.x.floor() as i32, now.y.floor() as i32);
        let grabbed = (
            drag.pressed_at.x.floor() as i32,
            drag.pressed_at.y.floor() as i32,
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
                drag.zone = (!no_zones)
                    // Triggers at the true output edge; the zone's rectangle is in
                    // the usable area.
                    .then(|| layout.zones().at(layout.output(), px, py).map(|z| z.id))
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

    /// Where the drag's pointer is, for the drop rule: None over a layer surface above
    /// the windows (the focused tile is used, as for a new window).
    fn drop_point(&self, drag: &Drag) -> Option<(i32, i32)> {
        let at = drag.last.map_or(drag.pressed_at, |(at, _)| at);
        self.layer_above(at)
            .is_none()
            .then(|| (at.x.floor() as i32, at.y.floor() as i32))
    }

    /// The preview while dragging: the snap zone's rectangle (floating windows), else,
    /// for a dragged tile that will be tiled on release (owner, M19c; always, owner
    /// 2026-12-19), the visible rectangle it will get. Nothing with "float at release"
    /// (mod+F during the drag).
    fn drag_preview(&self) -> Option<crate::layout::gaps::Gapped> {
        let drag = self.windows.drag.as_ref()?;
        let layout = &self.windows.layout;
        if let Some(zone) = drag.zone {
            return layout.zone_gapped(zone);
        }
        let retile = drag.retile.filter(|r| !r.float)?;
        // Old replays: Shift held floated a dragged tile.
        let free = !drag.keeps_tile(layout) && drag.last.is_some_and(|(_, free)| free);
        if free || !matches!(drag.kind, DragKind::Move) {
            return None;
        }
        layout.drop_preview(drag.window, self.drop_point(drag), retile.origin)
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
        self.windows.layout.set_lifted(drag.window, false);
        let retiled = match (drag.kind, drag.zone, drag.retile) {
            (DragKind::Move, Some(zone), _) => {
                self.windows.layout.snap(drag.window, zone);
                false
            }
            (DragKind::Move, None, Some(retile))
                if !retile.float
                    && (drag.keeps_tile(&self.windows.layout) || !self.shift_held()) =>
            {
                let at = self.drop_point(&drag);
                self.windows
                    .layout
                    .drop_tile(drag.window, at, retile.origin)
            }
            _ => false,
        };
        if matches!(drag.kind, DragKind::Move) && drag.last.is_some() && !retiled {
            self.windows.layout.note_moved(drag.window);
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
    fn dragged_tile(&self) -> Option<WindowId> {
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
    /// app; un-maximize and fullscreen requests are unchanged. A first-party app that
    /// draws its own top row (`Managed::integrated`) asks only from its own maximize
    /// button, so its request is the bar's button (owner, 2026-12-14).
    pub fn client_state_request(&mut self, surface: &WlSurface, request: StateRequest) {
        if let Some(id) = self.windows.by_surface(surface).map(|m| m.id) {
            self.window_state_request(id, request);
        }
    }

    /// `client_state_request` for window `id` (an X11 window asks by its X id).
    pub fn window_state_request(&mut self, id: WindowId, request: StateRequest) {
        let Some((mapped, integrated)) = self.windows.by_id(id).map(|m| (m.mapped, m.integrated))
        else {
            return;
        };
        record_context!(self, format!("client request {request:?}"));
        // A dragged tile stays a tile (owner, 2026-12-19): it is tiled again at the
        // release, so it neither maximizes nor goes fullscreen meanwhile.
        let dragged_tile = self.dragged_tile() == Some(id);
        // Its own workspace's layout (a hidden window may ask too).
        let Some(layout) = self.windows.layout.layout_of_mut(id) else {
            return;
        };
        match request {
            StateRequest::Maximize(true) | StateRequest::Fullscreen(true) if dragged_tile => {
                tracing::debug!(window = id.0, "a dragged tile's state request: ignored");
            }
            StateRequest::Maximize(true)
                if !mapped
                    || (!integrated && layout.mode(id) == Some(crate::layout::Mode::Tiled)) =>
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
        let layout = &self.windows.layout;
        let rect = layout.rect_of(id)?;
        let (x, y) = (location.x.floor() as i32, location.y.floor() as i32);
        Some(if layout.mode(id) == Some(Mode::Tiled) {
            quadrant_corner(rect, x, y)
        } else {
            resize_zone(rect, x, y)
        })
    }

    /// Runs a keybind action.
    pub fn run_action(&mut self, action: Action) {
        let start = Instant::now();
        record_context!(self, format!("keybind {action:?}"));
        let focused = self.windows.layout.focused();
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
        ) && let Some(id) = focused
        {
            self.dismiss_popups(id);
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
                    | Action::SnapQuarter(_)
                    | Action::Minimize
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
            Action::Media(key) => self.send_media_key(key),
            Action::MoveTile(direction) => {
                if self.windows.layout.move_focused_tile(direction) {
                    self.arrange();
                }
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
            Action::StartSystemMonitor => self.start_system_monitor(),
            // Its menus stay open: they are part of the picture.
            Action::Screenshot(kind) => self.want_screenshot(0, kind),
            Action::FocusDesktop => {
                self.focus_desktop();
            }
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
                // A tiled window moves focus, maximized or not (owner, after L2); a
                // floating one snaps.
                if layout.mode(id) == Some(Mode::Tiled) {
                    if let Some(next) = layout.neighbour(id, direction) {
                        self.focus_window(next);
                    }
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

    /// The terminal from the fixed program list (programs.rs): unprivileged, a clean
    /// environment, WAYLAND_DISPLAY only.
    #[cfg(not(test))]
    fn spawn_terminal(&mut self) {
        let Some(path) = crate::programs::find(crate::programs::Program::Terminal) else {
            tracing::warn!("no terminal installed (or not root-owned)");
            return;
        };
        let mut command = Command::new(path);
        crate::trust::clean_environment(&mut command);
        crate::trust::new_session(&mut command);
        if let Some(display) = self.xwayland.display_name() {
            command.env("DISPLAY", display);
        }
        let spawned = command
            .env("WAYLAND_DISPLAY", &self.keybinds.display_name)
            .spawn();
        tracing::info!("recovery terminal started from its keybind");
        match spawned {
            // Reap the child when it exits so it does not linger as a zombie.
            Ok(mut child) => {
                // Its first window may take focus although keys were typed just
                // before (the typing guard's exemption).
                self.focus.note_spawn();
                drop(std::thread::spawn(move || child.wait()));
            }
            Err(err) => tracing::warn!(%err, "could not start the terminal"),
        }
    }

    /// Tests start no foot: the display it would connect to is recorded.
    #[cfg(test)]
    fn spawn_terminal(&mut self) {
        self.terminals_spawned
            .borrow_mut()
            .push(self.keybinds.display_name.clone());
        self.focus.note_spawn();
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
