// SPDX-License-Identifier: Apache-2.0

//! wlr-layer-shell (M13b step 3): panels, docks, launchers and overlays from
//! first-party clients. The global is privileged: only connections sash-wm created
//! see it (trust.rs).
//!
//! Smithay keeps the protocol objects, the double-buffered state and posts the
//! protocol's errors (invalid layer, size, anchor, keyboard interactivity, a role
//! already set, a wrong ack serial, a buffer before the first configure through
//! `ensure_configured`). sash-wm decides everything else here:
//! - placement and the usable area (`layout::layers`), applied to the windows in one
//!   update (`Sash::set_layer_surfaces`);
//! - mapping: a buffer commit after an acked configure maps a surface, a null buffer
//!   unmaps it (the next commit gets a new configure, as after creation);
//! - limits: beyond `PER_CLIENT`, `PER_OUTPUT` surfaces or a namespace longer than
//!   `NAMESPACE`, the surface is sent `closed` at once and ignored;
//! - keyboard: `none` never takes it; `on_demand` takes it on a click; `exclusive` on
//!   the top or overlay layer takes it while mapped (the top-most layer wins, then the
//!   newest), and window-targeting keybinds do nothing meanwhile; `exclusive` on the
//!   bottom or background layer behaves like `on_demand`;
//! - hit-testing and drawing order (`layout::layers::STACKING`): overlay above
//!   everything but the drag icon and cursor; top above windows but below a
//!   fullscreen window; bottom and background below windows; each layer's popups
//!   directly above it.

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::{PopupKind, PopupManager, WindowSurfaceType, utils::under_from_surface_tree},
    reexports::{
        wayland_protocols_wlr::layer_shell::v1::server::{
            zwlr_layer_shell_v1::ZwlrLayerShellV1,
            zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
        },
        wayland_server::{
            Resource,
            backend::ClientId,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point},
    wayland::{
        compositor,
        shell::{
            wlr_layer::{
                Anchor, ExclusiveZone, KeyboardInteractivity, Layer, LayerSurface as Handle,
                LayerSurfaceCachedState, WlrLayerShellGlobalData, WlrLayerShellHandler,
                WlrLayerShellState, WlrLayerSurfaceUserData,
            },
            xdg::PopupSurface,
        },
    },
};

use crate::{
    backend::drm::Picture,
    layout::{
        Edges, Rect,
        layers::{self, LayerId, LayerSurface, Level, Margins},
    },
    state::Sash,
};

/// Layer surfaces one client may have at once.
pub const PER_CLIENT: usize = 16;
/// Layer surfaces on one output at once.
pub const PER_OUTPUT: usize = 32;
/// The longest namespace accepted, in bytes.
pub const NAMESPACE: usize = 128;

/// How long the shell has to answer focus_dock.
const DOCK_ANSWERS_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// A layer surface hit by the pointer: its id, the surface under the point (the layer
/// surface, a subsurface or a popup) and that surface's global origin.
type LayerHit = (LayerId, (WlSurface, Point<f64, Logical>));

/// A layer surface sash-wm accepted.
pub struct LayerEntry {
    pub id: LayerId,
    pub handle: Handle,
    pub namespace: String,
    client: Option<ClientId>,
    /// When it was mapped (reservation and stacking order); None while unmapped.
    pub mapped: Option<u64>,
    /// The next commit without a buffer gets a configure (after creation and after an
    /// unmap).
    needs_configure: bool,
    /// Where it is placed (the configured size), in its monitor's coordinates.
    pub rect: Rect,
    /// The login screen's picture, drawn by the shell (arrival.rs): only a picture, drawn
    /// by `render::arrival_elements` alone.
    pub arrival: bool,
    /// The monitor it is on (monitors.rs): the output it named, else the active
    /// monitor when it was made (plan, section 3.3).
    pub monitor: crate::monitors::MonitorId,
}

#[derive(Default)]
pub struct Layers {
    pub entries: Vec<LayerEntry>,
    next_id: u64,
    next_map: u64,
    /// The surface an on_demand click gave the keyboard to.
    pub on_demand: Option<LayerId>,
    /// mod+T asked for this monitor's dock (`Sash::focus_dock`), and when.
    dock_wanted: Option<(crate::monitors::MonitorId, std::time::Instant)>,
    /// The mapped surfaces last given to each monitor's layout (to skip unchanged
    /// commits).
    applied: std::collections::BTreeMap<crate::monitors::MonitorId, Vec<LayerSurface>>,
}

impl Layers {
    pub(crate) fn by_surface(&self, surface: &WlSurface) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.handle.wl_surface() == surface)
    }

    pub fn by_id(&self, id: LayerId) -> Option<&LayerEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Mapped surfaces of `level` on monitor `monitor`, bottom to top.
    fn stacked(&self, level: Level, monitor: crate::monitors::MonitorId) -> Vec<&LayerEntry> {
        let pure: Vec<LayerSurface> = self
            .entries
            .iter()
            .filter(|e| e.monitor == monitor)
            .filter_map(pure_mapped)
            .collect();
        layers::stack(&pure, level)
            .into_iter()
            .filter_map(|id| self.by_id(id))
            .collect()
    }
}

/// Whether `entry` is the shell's dock: a mapped top-layer surface named "dock" of the
/// shell's own connection (another client's surface of that name never counts).
pub(crate) fn is_shell_dock(entry: &LayerEntry) -> bool {
    entry.namespace == "dock"
        && entry.mapped.is_some()
        && level(cached(&entry.handle).layer) == Level::Top
        && of_shell(entry)
}

/// Whether the shell's own connection made the surface.
fn of_shell(entry: &LayerEntry) -> bool {
    entry
        .handle
        .wl_surface()
        .client()
        .is_some_and(|c| crate::trust::role_of(&c) == Some(crate::trust::Role::Shell))
}

/// The committed protocol state of a layer surface.
fn cached(handle: &Handle) -> LayerSurfaceCachedState {
    compositor::with_states(handle.wl_surface(), |states| {
        *states
            .cached_state
            .get::<LayerSurfaceCachedState>()
            .current()
    })
}

fn level(layer: Layer) -> Level {
    match layer {
        Layer::Background => Level::Background,
        Layer::Bottom => Level::Bottom,
        Layer::Top => Level::Top,
        Layer::Overlay => Level::Overlay,
    }
}

/// The entry as the arranger sees it, mapped at `mapped`.
fn pure(entry: &LayerEntry, mapped: u64) -> LayerSurface {
    let state = cached(&entry.handle);
    LayerSurface {
        id: entry.id,
        level: level(state.layer),
        anchor: Edges {
            left: state.anchor.contains(Anchor::LEFT),
            right: state.anchor.contains(Anchor::RIGHT),
            top: state.anchor.contains(Anchor::TOP),
            bottom: state.anchor.contains(Anchor::BOTTOM),
        },
        margin: Margins {
            top: state.margin.top,
            right: state.margin.right,
            bottom: state.margin.bottom,
            left: state.margin.left,
        },
        size: (state.size.w.max(0) as u32, state.size.h.max(0) as u32),
        exclusive: match state.exclusive_zone {
            ExclusiveZone::Exclusive(zone) => i32::try_from(zone).unwrap_or(i32::MAX),
            ExclusiveZone::Neutral => 0,
            ExclusiveZone::DontCare => -1,
        },
        mapped,
    }
}

fn pure_mapped(entry: &LayerEntry) -> Option<LayerSurface> {
    entry.mapped.map(|serial| pure(entry, serial))
}

fn interactivity(entry: &LayerEntry) -> KeyboardInteractivity {
    if entry.arrival {
        return KeyboardInteractivity::None;
    }
    cached(&entry.handle).keyboard_interactivity
}

/// Whether a surface holds the keyboard by being exclusive (top or overlay only).
fn holds_exclusively(entry: &LayerEntry) -> bool {
    let state = cached(&entry.handle);
    entry.mapped.is_some()
        && state.keyboard_interactivity == KeyboardInteractivity::Exclusive
        && matches!(state.layer, Layer::Top | Layer::Overlay)
}

/// Where the client's buffer is drawn inside its rectangle: a buffer of another size
/// than configured is centered on an axis anchored to both edges or to neither, and
/// kept against the edge otherwise.
fn draw_origin(entry: &LayerEntry) -> Point<i32, Logical> {
    let r = entry.rect;
    let size = with_renderer_surface_state(entry.handle.wl_surface(), |s| s.surface_size())
        .flatten()
        .map_or((r.w, r.h), |s| (s.w, s.h));
    let anchor = cached(&entry.handle).anchor;
    let axis =
        |start: i32, room: i32, len: i32, at_start: bool, at_end: bool| match (at_start, at_end) {
            (true, false) => start,
            (false, true) => start + room - len,
            _ => start + (room - len) / 2,
        };
    (
        axis(
            r.x,
            r.w,
            size.0,
            anchor.contains(Anchor::LEFT),
            anchor.contains(Anchor::RIGHT),
        ),
        axis(
            r.y,
            r.h,
            size.1,
            anchor.contains(Anchor::TOP),
            anchor.contains(Anchor::BOTTOM),
        ),
    )
        .into()
}

impl WlrLayerShellHandler for Sash {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.protocols.layer_shell
    }

    fn new_layer_surface(
        &mut self,
        surface: Handle,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        // A second layer_surface for a wl_surface that has one.
        if self
            .layers
            .entries
            .iter()
            .any(|e| e.handle.wl_surface() == surface.wl_surface() && e.handle.alive())
        {
            surface.shell_surface().post_error(
                zwlr_layer_surface_v1::Error::InvalidSurfaceState,
                "the wl_surface already has a layer surface",
            );
            return;
        }
        let client = surface.wl_surface().client().map(|c| c.id());
        let of_client = self
            .layers
            .entries
            .iter()
            .filter(|e| e.client == client)
            .count();
        // The output it names, else the active monitor (plan, section 3.3); the login
        // screen's is the primary.
        let monitor = match &output {
            None if self.greeter_mode() => Some(self.windows.primary().id),
            None => Some(self.windows.active().id),
            Some(o) => self
                .windows
                .monitors()
                .iter()
                .find(|m| m.output.as_ref().is_some_and(|ours| ours.owns(o)))
                .map(|m| m.id),
        };
        let ours = monitor.is_some();
        let monitor = monitor.unwrap_or(self.windows.active().id);
        let on_monitor = self
            .layers
            .entries
            .iter()
            .filter(|e| e.monitor == monitor)
            .count();
        // The login screen's picture over the first desktop (arrival.rs).
        let arrival = namespace == crate::arrival::NAMESPACE
            && surface
                .wl_surface()
                .client()
                .is_some_and(|c| crate::trust::role_of(&c) == Some(crate::trust::Role::Shell));
        let late = arrival
            && (!self.arrival.get_mut().is_open()
                || !self.motion.enabled()
                || self.session_lock.active());
        let refusal = if namespace.len() > NAMESPACE {
            Some("namespace too long")
        } else if late {
            Some("no login is being handed over")
        } else if of_client >= PER_CLIENT {
            Some("too many layer surfaces for this client")
        } else if on_monitor >= PER_OUTPUT {
            Some("too many layer surfaces on the output")
        } else if !ours {
            Some("not on one of sash-wm's outputs")
        } else {
            None
        };
        if let Some(reason) = refusal {
            tracing::warn!(
                reason,
                namespace_bytes = namespace.len(),
                "layer surface refused (sent closed)"
            );
            record!(self, "layer_refused", "reason" => reason, "namespace_bytes" => namespace.len());
            surface.send_close();
            return;
        }
        self.layers.next_id += 1;
        let id = LayerId(self.layers.next_id);
        tracing::debug!(id = id.0, %namespace, ?layer, "new layer surface");
        record!(self, "layer_new", "layer" => id.0, "namespace" => namespace.clone(), "level" => format!("{:?}", level(layer)));
        self.layers.entries.push(LayerEntry {
            id,
            handle: surface,
            namespace,
            client,
            mapped: None,
            needs_configure: true,
            rect: Rect::default(),
            arrival,
            monitor,
        });
        // Its scale objects were made before it had a monitor (the active one's scale
        // was sent): now its own monitor's (multi-monitor M1.8b; only a change is sent).
        self.send_preferred_scale_to_all();
    }

    fn new_popup(&mut self, _parent: Handle, popup: PopupSurface) {
        // xdg_surface.get_popup came first, without a parent; now it has one.
        let positioner = popup.with_pending_state(|state| state.positioner);
        self.new_popup(popup, positioner);
    }

    fn layer_destroyed(&mut self, surface: Handle) {
        self.forget_layer(surface.wl_surface());
    }
}

impl Sash {
    /// A layer surface, or its wl_surface, was destroyed: unmapped and forgotten; its
    /// reservation is freed and the keyboard goes back by the focus rules.
    pub fn forget_layer(&mut self, surface: &WlSurface) {
        let Some(index) = self.layers.by_surface(surface) else {
            return;
        };
        let entry = self.layers.entries.remove(index);
        tracing::debug!(id = entry.id.0, "layer surface destroyed");
        record!(self, "layer_destroyed", "layer" => entry.id.0, "namespace" => entry.namespace.clone());
        if self.layers.on_demand == Some(entry.id) {
            self.layers.on_demand = None;
        }
        if entry.arrival && entry.mapped.is_none() {
            // The shell took it back undrawn: there is none.
            self.arrival.get_mut().stop_waiting();
        }
        self.update_layers();
        self.sync_keyboard_focus();
        self.request_redraw();
    }
}

// What `delegate_layer_shell!` does, with binds counted (limits.rs).
crate::limits::counted_global!(ZwlrLayerShellV1: WlrLayerShellGlobalData => WlrLayerShellState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZwlrLayerShellV1: ()] => WlrLayerShellState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZwlrLayerSurfaceV1: WlrLayerSurfaceUserData] => WlrLayerShellState);

impl Sash {
    /// A commit on a layer surface's root. Returns false if `surface` is not one.
    pub fn layer_committed(&mut self, surface: &WlSurface) -> bool {
        let Some(index) = self.layers.by_surface(surface) else {
            // A refused layer surface: never configured, never drawn.
            return compositor::get_role(surface)
                == Some(smithay::wayland::shell::wlr_layer::LAYER_SURFACE_ROLE);
        };
        let has_buffer =
            with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
        let (id, needs_configure, mapped) = {
            let entry = &self.layers.entries[index];
            (entry.id, entry.needs_configure, entry.mapped)
        };
        if needs_configure && !has_buffer {
            // Placed while still waiting, so no other configure goes out first.
            self.update_layers();
            let entry = &mut self.layers.entries[index];
            entry.needs_configure = false;
            let (w, h) = (entry.rect.w, entry.rect.h);
            entry
                .handle
                .with_pending_state(|state| state.size = Some((w, h).into()));
            entry.handle.send_configure();
            record!(self, "layer_configure", "layer" => id.0, "w" => w, "h" => h);
            return true;
        }
        // A buffer before the first ack is the client's protocol error (Smithay).
        if has_buffer && !self.layers.entries[index].handle.ensure_configured() {
            return true;
        }
        match (has_buffer, mapped) {
            (true, None) => {
                self.layers.next_map += 1;
                if let Some(output) = self.layer_output(index) {
                    output.enter(surface);
                }
                let entry = &mut self.layers.entries[index];
                entry.mapped = Some(self.layers.next_map);
                record!(
                    self,
                    "layer_map",
                    "layer" => id.0,
                    "namespace" => entry.namespace.clone(),
                    "level" => format!("{:?}", level(cached(&entry.handle).layer)),
                    "w" => entry.rect.w,
                    "h" => entry.rect.h,
                    "zone" => pure(entry, 0).exclusive,
                );
                tracing::debug!(id = id.0, namespace = %entry.namespace, "layer surface mapped");
                self.update_layers();
                self.sync_keyboard_focus();
            }
            (false, Some(_)) => {
                if let Some(output) = self.layer_output(index) {
                    output.leave(surface);
                }
                let entry = &mut self.layers.entries[index];
                entry.mapped = None;
                entry.needs_configure = true;
                record!(self, "layer_unmap", "layer" => id.0);
                tracing::debug!(id = id.0, "layer surface unmapped");
                if self.layers.on_demand == Some(id) {
                    self.layers.on_demand = None;
                }
                self.update_layers();
                self.sync_keyboard_focus();
            }
            // A state change (size, anchors, zone, layer, keyboard mode) applies now.
            _ => {
                self.update_layers();
                // It gave the keyboard back.
                let none = |e: &LayerEntry| interactivity(e) == KeyboardInteractivity::None;
                if self.layers.on_demand == Some(id) && self.layers.by_id(id).is_some_and(none) {
                    self.layers.on_demand = None;
                }
                if !self.dock_takes_keyboard(id) {
                    self.sync_keyboard_focus();
                }
            }
        }
        // Only its own output draws again (M1.1).
        match self.layers.by_surface(surface) {
            Some(i) => self.request_redraw_on(self.layer_monitor(&self.layers.entries[i])),
            None => self.request_redraw(),
        }
        true
    }

    /// What the shell, or in greeter mode the login screen, has drawn: the start of a
    /// session on the hardware waits for it (backend/drm/startup.rs).
    pub fn shell_picture(&self) -> Picture {
        let greeter = self.greeter.as_ref();
        let pid = greeter.map_or(self.shell_process.pid, |g| g.pid);
        if pid.is_none() || self.session_lock.active() {
            return Picture::NotComing;
        }
        let entries = &self.layers.entries;
        let drawn = entries.iter().any(|e| {
            e.mapped.is_some()
                && (greeter.is_some() || cached(&e.handle).layer == Layer::Background)
        });
        if !drawn || entries.iter().any(|e| e.mapped.is_none()) || self.arrival_missing() {
            return Picture::Nothing;
        }
        Picture::Drawn
    }

    /// The shell's surface with the login screen's picture on `monitor`, once drawn
    /// (arrival.rs), and where it goes.
    pub fn arrival_surface(
        &self,
        monitor: crate::monitors::MonitorId,
    ) -> Option<(WlSurface, Point<i32, Logical>)> {
        self.layers
            .entries
            .iter()
            .find(|e| e.arrival && e.monitor == monitor && e.mapped.is_some())
            .map(|e| (e.handle.wl_surface().clone(), draw_origin(e)))
    }

    /// The surface sash-greeter named `namespace` on `monitor`, once drawn (farewell.rs),
    /// and where it goes.
    pub fn greeters_surface(
        &self,
        monitor: crate::monitors::MonitorId,
        namespace: &str,
    ) -> Option<(WlSurface, Point<i32, Logical>)> {
        self.layers
            .entries
            .iter()
            .find(|e| e.namespace == namespace && e.monitor == monitor && e.mapped.is_some())
            .map(|e| (e.handle.wl_surface().clone(), draw_origin(e)))
    }

    /// Places every layer surface again, gives each monitor's usable area to its layout
    /// when its mapped surfaces changed, and configures the surfaces whose size changed.
    pub fn update_layers(&mut self) {
        self.layers.entries.retain(|e| e.handle.alive());
        // A surface on a monitor that is gone is sent `closed` (the protocol allows it).
        let ids: Vec<crate::monitors::MonitorId> =
            self.windows.monitors().iter().map(|m| m.id).collect();
        self.layers.entries.retain(|e| {
            let keep = ids.contains(&e.monitor);
            if !keep {
                e.handle.send_close();
            }
            keep
        });
        for (m, monitor) in ids.iter().copied().enumerate() {
            let output = self.windows.monitor(m).layout.output();
            let mapped: Vec<LayerSurface> = self
                .layers
                .entries
                .iter()
                .filter(|e| e.monitor == monitor)
                .filter_map(pure_mapped)
                .collect();
            if self.layers.applied.get(&monitor) != Some(&mapped) {
                self.layers.applied.insert(monitor, mapped.clone());
                self.set_monitor_layer_surfaces(m, mapped.clone());
            }
            // Unmapped surfaces waiting for a configure are placed as if mapped after all
            // others: their own reservation does not move anything until they map.
            let mut all = mapped;
            let mut serial = self.layers.next_map;
            for entry in self
                .layers
                .entries
                .iter()
                .filter(|e| e.monitor == monitor && e.mapped.is_none())
            {
                serial += 1;
                all.push(pure(entry, serial));
            }
            let arrangement = layers::arrange(output, &all);
            for entry in self
                .layers
                .entries
                .iter_mut()
                .filter(|e| e.monitor == monitor)
            {
                let Some(rect) = arrangement.rect_of(entry.id) else {
                    continue;
                };
                let resized = (rect.w, rect.h) != (entry.rect.w, entry.rect.h);
                entry.rect = rect;
                if resized && !entry.needs_configure {
                    entry
                        .handle
                        .with_pending_state(|state| state.size = Some((rect.w, rect.h).into()));
                    entry.handle.send_pending_configure();
                    record!(self, "layer_configure", "layer" => entry.id.0, "w" => rect.w, "h" => rect.h);
                }
            }
        }
        self.layers.applied.retain(|id, _| ids.contains(id));
    }

    /// The index of the monitor a layer surface is on (the primary if it is gone).
    pub(crate) fn layer_monitor(&self, entry: &LayerEntry) -> usize {
        self.windows
            .monitors()
            .iter()
            .position(|m| m.id == entry.monitor)
            .unwrap_or(0)
    }

    /// The output of the monitor layer surface `index` is on.
    fn layer_output(&self, index: usize) -> Option<smithay::output::Output> {
        let m = self.layer_monitor(&self.layers.entries[index]);
        self.windows.monitor(m).output.clone()
    }

    /// The monitor a layer surface (by its root wl_surface) is on.
    pub fn layer_surface_monitor(&self, root: &WlSurface) -> Option<usize> {
        let entry = &self.layers.entries[self.layers.by_surface(root)?];
        Some(self.layer_monitor(entry))
    }

    /// The mapped layer surface holding the keyboard exclusively: top-most layer
    /// first, then the newest.
    pub fn exclusive_layer(&self) -> Option<LayerId> {
        self.layers
            .entries
            .iter()
            .filter(|e| holds_exclusively(e))
            .max_by_key(|e| (level(cached(&e.handle).layer), e.mapped))
            .map(|e| e.id)
    }

    /// The layer surface that should have the keyboard, if any: the exclusive one,
    /// else the one an on_demand click chose.
    pub fn layer_keyboard_target(&self) -> Option<WlSurface> {
        let id = self.exclusive_layer().or(self.layers.on_demand)?;
        let entry = self.layers.by_id(id)?;
        (entry.mapped.is_some() && interactivity(entry) != KeyboardInteractivity::None)
            .then(|| entry.handle.wl_surface().clone())
    }

    /// A press on a layer surface: on_demand (and exclusive on bottom or background)
    /// surfaces take the keyboard.
    pub fn layer_clicked(&mut self, id: LayerId) {
        let Some(entry) = self.layers.by_id(id) else {
            return;
        };
        if interactivity(entry) != KeyboardInteractivity::None && !holds_exclusively(entry) {
            let _namespace = entry.namespace.clone();
            self.layers.on_demand = Some(id);
            record!(self, "layer_focus", "layer" => id.0, "namespace" => _namespace);
            self.sync_keyboard_focus();
        }
    }

    /// mod+D (owner, 2026-12-15; show_desktop.rs): the desktop takes the keyboard, as a click on it
    /// would. The desktop is the shell's mapped background-layer surface named
    /// "wallpaper" that takes the keyboard (the shell asks for on_demand only while
    /// `desktop.icons` is on); another client's surface of that name never counts.
    /// Returns whether it took the keyboard.
    pub fn focus_desktop(&mut self) -> bool {
        if !self.settings.values.desktop_icons {
            return false;
        }
        let found = self.layers.entries.iter().find(|e| {
            e.namespace == "wallpaper"
                && e.mapped.is_some()
                && level(cached(&e.handle).layer) == Level::Background
                && interactivity(e) != KeyboardInteractivity::None
                && e.handle
                    .wl_surface()
                    .client()
                    .is_some_and(|c| crate::trust::role_of(&c) == Some(crate::trust::Role::Shell))
        });
        let Some(id) = found.map(|e| e.id) else {
            return false;
        };
        self.layer_clicked(id);
        self.layers.on_demand == Some(id)
    }

    /// Whether nothing but the shell's own launcher, panels and menus holds the keyboard
    /// exclusively (nothing at all counts too): those the shell put a dismiss grab on, so
    /// a press outside closes them as well. A question (a password, a consent, logging
    /// out, the screenshot tool, a reply being typed) has none and never gives way, also
    /// when a panel is above it.
    pub fn exclusive_gives_way(&self) -> bool {
        self.layers
            .entries
            .iter()
            .filter(|e| holds_exclusively(e))
            .all(|e| of_shell(e) && self.is_launcher(e.handle.wl_surface()))
    }

    /// mod+T (owner, 2026-12-23): asks the shell to let the dock of the active monitor take
    /// the keyboard (sash_shell_v1.focus_dock); the shell closes its launcher, panel or
    /// menu first. A dock never takes it otherwise, so a click on it leaves it with the
    /// window.
    pub fn focus_dock(&mut self) {
        if self.session_lock.active() || self.greeter_mode() || !self.exclusive_gives_way() {
            return;
        }
        let m = self.windows.active_monitor();
        let Some(shell) = self.window_list.shells_since(27).next().cloned() else {
            tracing::debug!("no dock for the keyboard: the shell is not running or too old");
            return;
        };
        self.layers.dock_wanted = Some((self.windows.monitor(m).id, std::time::Instant::now()));
        shell.focus_dock(m as u32 + 1);
    }

    /// Whether one of the shell's docks has the keyboard (mod+T).
    pub fn dock_has_keyboard(&self) -> bool {
        !self.session_lock.active()
            && self.exclusive_layer().is_none()
            && self.layers.on_demand.is_some_and(|id| {
                self.layers.by_id(id).is_some_and(|e| {
                    is_shell_dock(e) && interactivity(e) != KeyboardInteractivity::None
                })
            })
    }

    /// The shell's dock `id` committed: whether it was asked for the keyboard and has it
    /// now.
    fn dock_takes_keyboard(&mut self, id: LayerId) -> bool {
        let Some((monitor, asked)) = self.layers.dock_wanted else {
            return false;
        };
        let wanted = self.layers.by_id(id).is_some_and(|e| {
            e.monitor == monitor
                && is_shell_dock(e)
                && interactivity(e) == KeyboardInteractivity::OnDemand
        });
        if !wanted {
            return false;
        }
        self.layers.dock_wanted = None;
        // A question that came up meanwhile keeps the keyboard, now and when it closes.
        if asked.elapsed() > DOCK_ANSWERS_WITHIN
            || self.session_lock.active()
            || self.exclusive_layer().is_some()
        {
            return false;
        }
        self.layer_clicked(id);
        true
    }

    /// If `surface` is the shell's dock (a mapped top-layer surface named "dock" of the
    /// shell's own connection; another client's surface of that name never counts):
    /// whether the axis across its edge is y (anchored to the top or bottom edge, not
    /// to a side). sash-wm draws it gliding when it moves across its edge (the hiding
    /// dock, `dock.autohide`).
    pub fn shell_dock_axis(&self, surface: &WlSurface) -> Option<bool> {
        let e = &self.layers.entries[self.layers.by_surface(surface)?];
        let state = cached(&e.handle);
        let dock = is_shell_dock(e);
        let side = state.anchor.contains(Anchor::LEFT) != state.anchor.contains(Anchor::RIGHT);
        dock.then_some(!side)
    }

    /// Whether `surface` is one of the shell's menus (a popup) or a panel that opens from
    /// its dock: it is drawn opening (render.rs).
    pub fn opens_from_dock(&self, surface: &WlSurface) -> bool {
        let shell = surface
            .client()
            .is_some_and(|c| crate::trust::role_of(&c) == Some(crate::trust::Role::Shell));
        shell
            && self.layers.by_surface(surface).is_none_or(|i| {
                matches!(
                    self.layers.entries[i].namespace.as_str(),
                    "popover" | "tray" | "dock-windows"
                )
            })
    }

    /// Whether the shell's dock on monitor `m` is lifted over its fullscreen window
    /// (owner, 2026-12-20): while the launcher (the shell's layer surface with a dismiss
    /// grab) is mapped on that monitor and a fullscreen window is shown there, the dock
    /// is drawn and hit above the fullscreen window, below the overlay layer. Nothing is
    /// laid out again, fullscreen is not ended; never while the session is locked.
    pub fn dock_lifted(&self, m: usize) -> bool {
        if self.session_lock.active() || m >= self.windows.monitors().len() {
            return false;
        }
        let monitor = self.windows.monitor(m);
        if monitor.layout.fullscreen().is_none() {
            return false;
        }
        self.layers.entries.iter().any(|e| {
            e.mapped.is_some() && e.monitor == monitor.id && self.is_launcher(e.handle.wl_surface())
        })
    }

    /// Whether the topmost layer surface at `location` (above the windows) is the
    /// shell's dock or one of its popups.
    pub fn shell_dock_at(&self, location: Point<f64, Logical>) -> bool {
        self.layer_above(location)
            .and_then(|(id, _)| self.layers.by_id(id))
            .is_some_and(is_shell_dock)
    }

    /// A window was focused (click or keybind): an on_demand surface loses the
    /// keyboard.
    pub fn layer_focus_lost(&mut self) {
        if self.layers.on_demand.take().is_some() {
            self.sync_keyboard_focus();
        }
    }

    /// The topmost layer surface (or its popup) at `location` on `levels`, tried in
    /// that order, and the surface hit with its origin (global for a global caller;
    /// `Sash::localize`).
    fn layer_hit(&self, location: Point<f64, Logical>, levels: &[Level]) -> Option<LayerHit> {
        self.layer_hit_where(location, levels, &|_| true)
    }

    /// `layer_hit` among the surfaces `pick` takes (their popups with them).
    fn layer_hit_where(
        &self,
        location: Point<f64, Logical>,
        levels: &[Level],
        pick: &dyn Fn(&LayerEntry) -> bool,
    ) -> Option<LayerHit> {
        let at = self.localize(location)?;
        let monitor = self.windows.monitor(at.monitor).id;
        let location = at.local;
        let shift = at.shift;
        for level in levels {
            let mut stacked = self.layers.stacked(*level, monitor);
            stacked.retain(|e| !e.arrival && pick(e));
            // Popups of a layer are above all its surfaces.
            for entry in stacked.iter().rev() {
                for (popup, origin) in layer_popups(entry) {
                    if let Some((surface, found)) = under_from_surface_tree(
                        popup.wl_surface(),
                        location,
                        origin,
                        WindowSurfaceType::ALL,
                    ) {
                        return Some((entry.id, (surface, found.to_f64() + shift)));
                    }
                }
            }
            for entry in stacked.iter().rev() {
                if let Some((surface, found)) = under_from_surface_tree(
                    entry.handle.wl_surface(),
                    location,
                    draw_origin(entry),
                    WindowSurfaceType::ALL,
                ) {
                    return Some((entry.id, (surface, found.to_f64() + shift)));
                }
            }
        }
        None
    }

    /// A layer surface above the windows at `location`: overlay, and top unless a
    /// fullscreen window covers that monitor.
    pub fn layer_above(&self, location: Point<f64, Logical>) -> Option<LayerHit> {
        let at = self.localize(location)?;
        let found = if self.windows.layout.fullscreen().is_some() {
            // The shell's dock, lifted over the fullscreen window while the launcher is
            // open there (owner, 2026-12-20), is under the overlay layer only.
            self.layer_hit(at.local, &[Level::Overlay]).or_else(|| {
                self.dock_lifted(at.monitor)
                    .then(|| self.layer_hit_where(at.local, &[Level::Top], &is_shell_dock))
                    .flatten()
            })
        } else {
            self.layer_hit(at.local, &[Level::Overlay, Level::Top])
        };
        found.map(|(id, (s, o))| (id, (s, o + at.shift)))
    }

    /// A layer surface below the windows at `location` (none under a fullscreen
    /// window, which covers the output).
    pub fn layer_below(&self, location: Point<f64, Logical>) -> Option<LayerHit> {
        let at = self.localize(location)?;
        if self.windows.layout.fullscreen().is_some() {
            return None;
        }
        self.layer_hit(at.local, &[Level::Bottom, Level::Background])
            .map(|(id, (s, o))| (id, (s, o + at.shift)))
    }

    /// Mapped surfaces of `level` on the monitor being drawn (the view; else the focus
    /// monitor) to draw, top first, each with its popups first: (popups with their
    /// origins, the surface, its origin), in that monitor's coordinates.
    /// Only the surfaces `pick` takes (their popups with them).
    pub fn layers_to_draw_where(
        &self,
        level: Level,
        pick: &dyn Fn(&LayerEntry) -> bool,
    ) -> Vec<(WlSurface, Point<i32, Logical>)> {
        let monitor = self.windows.id;
        let mut stacked = self.layers.stacked(level, monitor);
        stacked.retain(|e| !e.arrival && pick(e));
        let mut out: Vec<(WlSurface, Point<i32, Logical>)> = Vec::new();
        for entry in stacked.iter().rev() {
            out.extend(
                layer_popups(entry)
                    .into_iter()
                    .map(|(p, o)| (p.wl_surface().clone(), o)),
            );
        }
        for entry in stacked.iter().rev() {
            out.push((entry.handle.wl_surface().clone(), draw_origin(entry)));
        }
        out
    }

    /// The monitor and the origin of a layer surface's buffer in that monitor's
    /// coordinates, if `root` is a mapped one (popup placement).
    pub fn layer_origin(&self, root: &WlSurface) -> Option<(usize, Point<i32, Logical>)> {
        let entry = &self.layers.entries[self.layers.by_surface(root)?];
        entry
            .mapped
            .map(|_| (self.layer_monitor(entry), draw_origin(entry)))
    }

    /// Whether `surface` is a layer surface, mapped or still before its first buffer,
    /// or a popup of one. The shell names its panels in sash_shell_v1 requests (where
    /// the previews go) as soon as they are configured, which is before their first
    /// buffer: refusing unmapped ones lost those requests (owner, 2026-12-18: the
    /// switchers showed only their glass on their first show).
    pub fn is_layer_or_its_popup(&self, surface: &WlSurface) -> bool {
        if self.layers.by_surface(surface).is_some() {
            return true;
        }
        self.popups
            .manager
            .find_popup(surface)
            .and_then(|p| smithay::desktop::find_popup_root_surface(&p).ok())
            .is_some_and(|root| self.layers.by_surface(&root).is_some())
    }

    #[cfg(test)]
    /// Every mapped layer surface and its popups (frame callbacks).
    pub fn layer_surfaces_shown(&self) -> Vec<WlSurface> {
        self.layer_surfaces_shown_on(None)
    }

    /// The mapped layer surfaces of monitor `m` with their popups (every monitor's with
    /// None).
    pub fn layer_surfaces_shown_on(&self, m: Option<usize>) -> Vec<WlSurface> {
        let mut out = Vec::new();
        for entry in self
            .layers
            .entries
            .iter()
            .filter(|e| e.mapped.is_some())
            .filter(|e| m.is_none_or(|m| self.layer_monitor(e) == m))
        {
            out.push(entry.handle.wl_surface().clone());
            out.extend(
                layer_popups(entry)
                    .into_iter()
                    .map(|(p, _)| p.wl_surface().clone()),
            );
        }
        out
    }

    /// The root surfaces of mapped layer surfaces (popup re-constraining).
    pub fn layer_roots(&self) -> Vec<WlSurface> {
        self.layers
            .entries
            .iter()
            .filter(|e| e.mapped.is_some())
            .map(|e| e.handle.wl_surface().clone())
            .collect()
    }
}

/// A layer surface's popups with the global origin of each popup's buffer, topmost
/// first.
fn layer_popups(entry: &LayerEntry) -> Vec<(PopupKind, Point<i32, Logical>)> {
    let origin = draw_origin(entry);
    PopupManager::popups_for_surface(entry.handle.wl_surface())
        .map(|(popup, offset)| (popup.clone(), origin + offset - popup.geometry().loc))
        .collect()
}
