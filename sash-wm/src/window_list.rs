// SPDX-License-Identifier: Apache-2.0

//! The shell's view of the windows (owner, 2026-12-02; docs/plan.md, "Usable desktop",
//! decisions 3, 4 and 7):
//!
//! - ext-foreign-toplevel-list-v1 through Smithay: a handle per mapped window with its
//!   title and app id. Both are untrusted client text: forwarded to the shell, never
//!   logged or recorded.
//! - sash_shell_v1 (protocols/sash-shell-v1.xml): the state the dock shows (focused,
//!   minimized, needs attention, fullscreen, maximized), the actions it takes
//!   (activate, close, minimize, start Settings, end the session), the launcher's
//!   dismiss-on-outside-press grab and the launcher keybind.
//!
//! Both globals are visible only to the shell's privileged connection
//! (`trust::shell_only`).

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use smithay::{
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        backend::ClientId, protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point},
    wayland::{
        compositor,
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        shell::xdg::XdgToplevelSurfaceData,
    },
};

use crate::{
    layout::{Rect, WindowId},
    sash_protocols::shell::{
        sash_dismiss_grab_v1::{self, SashDismissGrabV1},
        sash_shell_v1::{self, SashShellV1, State},
    },
    state::Sash,
};

/// Titles sent to the shell are cut to this many bytes (sash-text's client text cap).
const TITLE_BYTES: usize = 1024;
/// App ids sent to the shell are cut to this many bytes.
const APP_ID_BYTES: usize = 256;
/// Dismiss grabs at most (one launcher; a few for safety).
const GRABS: usize = 4;
/// Title and app id updates sent to the shell per second and window, at most, like the
/// bars' shapings (titles.rs): the rest are coalesced and the last one always arrives
/// (a timer brings it in), so a title spammer cannot fill the shell's event buffer
/// (optimisation pass, 2026-12-20).
pub(crate) const STRINGS_PER_SECOND: u32 = 20;
const STRINGS_INTERVAL: Duration = Duration::from_millis(1000 / STRINGS_PER_SECOND as u64);
/// The version of sash_shell_v1 sash-wm offers.
const VERSION: u32 = 30;
/// The first version with workspaces (events, requests and the workspace switcher).
pub(crate) const WORKSPACES_SINCE: u32 = 16;

/// One listed window.
struct Listed {
    handle: ForeignToplevelHandle,
    /// The state last sent to the shells.
    sent: Option<State>,
    /// The workspace index last sent to the shells (version 16).
    sent_workspace: Option<u32>,
    /// When a title or app id change was last sent (the rate limit).
    strings_sent: Option<Instant>,
    /// A timer will send the waiting title or app id.
    strings_timer: bool,
}

/// A dismiss grab: the surface it guards.
struct Grab {
    resource: SashDismissGrabV1,
    surface: WlSurface,
}

pub struct WindowList {
    list: ForeignToplevelListState,
    listed: HashMap<WindowId, Listed>,
    /// Bound sash_shell_v1 objects.
    shells: Vec<SashShellV1>,
    /// The shell holding Keep awake (set_keep_awake), until it says off or goes.
    keep_awake: Option<SashShellV1>,
    /// Windows that asked for attention (activation refused) since their last focus.
    pub attention: HashSet<WindowId>,
    grabs: Vec<Grab>,
    /// Layer surfaces the shell put a dismiss grab on: the launcher, which sash-wm
    /// animates (motion, owner 2026-12-10). Only the privileged shell can set one.
    launchers: Vec<WlSurface>,
    /// Windows whose title or app id changed since the last refresh.
    dirty: HashSet<WindowId>,
    /// Each window's dock tile as the shell reported it (set_icon_rect): a layer
    /// surface of the shell and a rectangle in its local coordinates.
    icons: HashMap<WindowId, (WlSurface, Rect)>,
    /// The layout last sent: the default mode (owner, 2026-12-19).
    sent_layout: Option<crate::layout::Mode>,
    /// The workspaces' count and the shown one, as last sent (version 16).
    sent_workspaces: Option<(u32, u32)>,
}

impl WindowList {
    pub fn new(display: &DisplayHandle) -> Self {
        display.create_global::<Sash, SashShellV1, ()>(VERSION, ());
        Self {
            list: ForeignToplevelListState::new_with_filter::<Sash>(
                display,
                crate::trust::shell_only,
            ),
            listed: HashMap::new(),
            shells: Vec::new(),
            keep_awake: None,
            attention: HashSet::new(),
            grabs: Vec::new(),
            launchers: Vec::new(),
            dirty: HashSet::new(),
            icons: HashMap::new(),
            sent_layout: None,
            sent_workspaces: None,
        }
    }

    /// The bound shells of at least `version`.
    pub(crate) fn shells_since(&self, version: u32) -> impl Iterator<Item = &SashShellV1> {
        self.shells.iter().filter(move |s| s.version() >= version)
    }

    /// Whether the window is in the foreign toplevel list (the shell knows it).
    pub(crate) fn is_listed(&self, id: WindowId) -> bool {
        self.listed.contains_key(&id)
    }

    /// The window's foreign toplevel identifier.
    pub(crate) fn identifier(&self, id: WindowId) -> Option<String> {
        self.listed.get(&id).map(|l| l.handle.identifier())
    }

    /// The window a foreign toplevel identifier names.
    pub(crate) fn window(&self, identifier: &str) -> Option<WindowId> {
        self.listed
            .iter()
            .find(|(_, l)| l.handle.identifier() == identifier)
            .map(|(id, _)| *id)
    }
}

/// set_icon_rect coordinates and sizes beyond this are refused (logical pixels).
const ICON_LIMIT: i32 = 1 << 16;

/// Cuts `text` to at most `max` bytes at a character boundary.
fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// A window's title and app id, cut to the limits. An X11 window's app id is the class
/// of its WM_CLASS (client text, like everything else here).
fn window_strings(window: &smithay::desktop::Window) -> (String, String) {
    if let Some(x11) = window.x11_surface() {
        return (
            cut(x11.title(), TITLE_BYTES),
            cut(x11.class(), APP_ID_BYTES),
        );
    }
    window
        .toplevel()
        .map(|t| strings_of(t.wl_surface()))
        .unwrap_or_default()
}

/// A toplevel's title and app id, cut to the limits.
fn strings_of(surface: &WlSurface) -> (String, String) {
    compositor::with_states(surface, |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .map(|d| {
                (
                    cut(d.title.clone().unwrap_or_default(), TITLE_BYTES),
                    cut(d.app_id.clone().unwrap_or_default(), APP_ID_BYTES),
                )
            })
            .unwrap_or_default()
    })
}

impl ForeignToplevelListHandler for Sash {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.window_list.list
    }
}

crate::limits::counted_global!(smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1: smithay::wayland::foreign_toplevel_list::ForeignToplevelListGlobalData => ForeignToplevelListState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1: ()] => ForeignToplevelListState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1: ForeignToplevelHandle] => ForeignToplevelListState);

impl Sash {
    /// A window mapped: it joins the list.
    pub fn list_window(&mut self, id: WindowId) {
        if self.window_list.listed.contains_key(&id) {
            return;
        }
        let Some((title, app_id)) = self.windows.by_id(id).map(|m| window_strings(&m.window))
        else {
            return;
        };
        let handle = self.window_list.list.new_toplevel::<Sash>(title, app_id);
        self.window_list.listed.insert(
            id,
            Listed {
                handle,
                sent: None,
                sent_workspace: None,
                strings_sent: None,
                strings_timer: false,
            },
        );
    }

    /// The app id the list has for window `id` (as the shell sees it).
    pub fn listed_app_id(&self, id: WindowId) -> Option<String> {
        Some(self.window_list.listed.get(&id)?.handle.app_id())
    }

    /// The title and app id the list has for window `id` (tests).
    #[cfg(test)]
    pub fn listed_strings(&self, id: WindowId) -> Option<(String, String)> {
        let listed = self.window_list.listed.get(&id)?;
        Some((listed.handle.title(), listed.handle.app_id()))
    }

    /// A window unmapped or was destroyed: it leaves the list.
    pub fn unlist_window(&mut self, id: WindowId) {
        self.shell_outputs_window_closed(id);
        if let Some(listed) = self.window_list.listed.remove(&id) {
            self.window_list.list.remove_toplevel(&listed.handle);
        }
        self.window_list.attention.remove(&id);
        self.window_list.dirty.remove(&id);
        self.window_list.icons.remove(&id);
        self.switcher_forget(id);
        self.menu_preview_forget(id);
        self.capture_window_gone(id);
    }

    /// Window `id`'s dock tile (logical, in the window's own monitor's coordinates), if
    /// the shell reported one and its surface is still a mapped layer surface. The shell
    /// reports a window's tile on the dock of the window's monitor (multi-monitor
    /// M1.8b); a tile on another monitor's dock is placed through global coordinates, so
    /// the window still travels towards where that dock is.
    pub fn icon_rect(&self, id: WindowId) -> Option<Rect> {
        let (surface, rect) = self.window_list.icons.get(&id)?;
        let entry = self
            .layers
            .entries
            .iter()
            .find(|e| e.handle.wl_surface() == surface)?;
        let mut tile = Rect::new(entry.rect.x + rect.x, entry.rect.y + rect.y, rect.w, rect.h);
        let monitors = self.windows.monitors();
        let dock_on = monitors.iter().position(|m| m.id == entry.monitor);
        if let (Some(own), Some(dock_on)) = (self.windows.monitor_of(id), dock_on)
            && own != dock_on
        {
            let (from, to) = (monitors[dock_on].origin, monitors[own].origin);
            tile.x += from.0 - to.0;
            tile.y += from.1 - to.1;
        }
        Some(tile)
    }

    /// Restores minimized window `id`: it grows back out of its dock tile (or from
    /// where its minimize had got to).
    pub fn restore_minimized(&mut self, id: WindowId) {
        let pointer = self.restore_pointer();
        self.restore_minimized_at(id, pointer);
    }

    /// As `restore_minimized`; a tile goes to the tile at `pointer`, else its own leaf.
    pub fn restore_minimized_at(&mut self, id: WindowId, pointer: Option<(i32, i32)>) {
        let tile = self.icon_rect(id);
        let now = self.motion.clock_now();
        let from = self.ghosts.borrow_mut().restore(id, now, tile).or(tile);
        if let Some(from) = from {
            self.motion.restore_from(id, from);
        }
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.restore(id, pointer);
        }
    }

    /// The title or app id of a window changed: sent with the next refresh.
    pub fn window_strings_changed(&mut self, surface: &WlSurface) {
        if let Some(id) = self.windows.by_surface(surface).map(|m| m.id)
            && self.window_list.listed.contains_key(&id)
        {
            self.window_list.dirty.insert(id);
        }
    }

    /// What the shell is told about a window.
    fn shell_state(&self, id: WindowId) -> State {
        // Its own workspace's state (a window on a hidden workspace too).
        let Some(layout) = self.windows.layout_of(id) else {
            return State::empty();
        };
        let mut state = State::empty();
        // While the dock has the keyboard (mod+T) the window that gets it back is still the
        // one in front.
        let front = if self.dock_has_keyboard() {
            self.windows.focused()
        } else {
            self.activated_window()
        };
        if front == Some(id) {
            state |= State::Focused;
        }
        if layout.is_minimized(id) {
            state |= State::Minimized;
        }
        if self.window_list.attention.contains(&id) {
            state |= State::Attention;
        }
        if layout.fullscreen() == Some(id) {
            state |= State::Fullscreen;
        }
        if layout.is_maximized(id) {
            state |= State::Maximized;
        }
        state
    }

    /// Brings window `id`'s waiting title or app id to the shells after `wait`.
    fn arm_strings_timer(&mut self, id: WindowId, wait: Duration) {
        use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
        let armed =
            self.loop_handle
                .insert_source(Timer::from_duration(wait), move |_, _, server| {
                    let state = &mut server.state;
                    if let Some(listed) = state.window_list.listed.get_mut(&id) {
                        listed.strings_timer = false;
                        state.window_list.dirty.insert(id);
                        state.refresh_window_list();
                    }
                    TimeoutAction::Drop
                });
        if armed.is_err()
            && let Some(listed) = self.window_list.listed.get_mut(&id)
        {
            // No timer: the next refresh sends it.
            listed.strings_timer = false;
            listed.strings_sent = None;
            self.window_list.dirty.insert(id);
        }
    }

    /// Sends what changed to the shells: titles and app ids, then states. Called after
    /// every layout or focus change (`sync_keyboard_focus`).
    pub fn refresh_window_list(&mut self) {
        // A focused window no longer needs attention.
        if let Some(focused) = self.activated_window() {
            self.window_list.attention.remove(&focused);
        }
        let now = Instant::now();
        for id in std::mem::take(&mut self.window_list.dirty) {
            let Some(listed) = self.window_list.listed.get_mut(&id) else {
                continue;
            };
            // At most STRINGS_PER_SECOND updates a second: a newer change waits for the
            // timer, which sends the strings as they are then (the last one wins).
            let wait = listed
                .strings_sent
                .map(|at| (at + STRINGS_INTERVAL).saturating_duration_since(now))
                .unwrap_or(Duration::ZERO);
            if !wait.is_zero() {
                if !listed.strings_timer {
                    listed.strings_timer = true;
                    self.arm_strings_timer(id, wait);
                }
                continue;
            }
            let Some((title, app_id)) = self.windows.by_id(id).map(|m| window_strings(&m.window))
            else {
                continue;
            };
            if let Some(listed) = self.window_list.listed.get_mut(&id) {
                let handle = &listed.handle;
                let changed = handle.title() != title || handle.app_id() != app_id;
                if changed {
                    handle.send_title(&title);
                    handle.send_app_id(&app_id);
                    handle.send_done();
                    listed.strings_sent = Some(now);
                }
            }
        }
        // Quick settings' Layout switch shows the shown workspace's mode (owner,
        // 2026-12-19): sent when it changes, a workspace switch included. The
        // sash_shell_v1 events are the primary monitor's (version 22).
        let layout = self.windows.primary().layout.default_mode();
        if self.window_list.sent_layout != Some(layout) {
            self.window_list.sent_layout = Some(layout);
            for shell in self.window_list.shells.iter().filter(|s| s.version() >= 7) {
                shell.layout(shell_layout(layout));
            }
        }
        // The workspaces before the windows' places in them (version 16).
        let workspaces = self.shell_workspaces();
        if self.window_list.sent_workspaces != Some(workspaces) {
            self.window_list.sent_workspaces = Some(workspaces);
            for shell in self.window_list.shells_since(WORKSPACES_SINCE) {
                shell.workspaces(workspaces.0, workspaces.1);
            }
            self.workspace_switcher_changed();
        }
        let ids: Vec<WindowId> = self.window_list.listed.keys().copied().collect();
        for id in ids {
            let state = self.shell_state(id);
            let workspace = self.windows.workspace_of(id).map(|w| w as u32);
            let listed = self.window_list.listed.get_mut(&id).expect("listed");
            if let Some(workspace) = workspace
                && listed.sent_workspace != Some(workspace)
            {
                listed.sent_workspace = Some(workspace);
                let identifier = listed.handle.identifier();
                for shell in self
                    .window_list
                    .shells
                    .iter()
                    .filter(|s| s.version() >= WORKSPACES_SINCE)
                {
                    shell.window_workspace(identifier.clone(), workspace);
                }
            }
            let listed = self.window_list.listed.get_mut(&id).expect("listed");
            if listed.sent == Some(state) {
                continue;
            }
            listed.sent = Some(state);
            let identifier = listed.handle.identifier();
            for shell in &self.window_list.shells {
                shell.window_state(identifier.clone(), state);
            }
        }
        // Each monitor's own objects (version 22).
        self.refresh_shell_outputs();
    }

    /// The workspaces' count and the shown one's index, as the shell is told.
    fn shell_workspaces(&self) -> (u32, u32) {
        let primary = &self.windows.primary().layout;
        (primary.count() as u32, primary.active() as u32)
    }

    /// The dismiss grab objects sash-wm holds (tests: none outlive their launcher).
    #[cfg(test)]
    pub fn grab_count(&self) -> usize {
        self.window_list.grabs.len()
    }

    /// A pointer press at `location`: true if a dismiss grab took it (the press is not
    /// delivered; the grab's owner was told).
    pub fn dismiss_grab_press(&mut self, location: Point<f64, Logical>) -> bool {
        self.window_list
            .grabs
            .retain(|g| g.resource.is_alive() && g.surface.is_alive());
        if self.window_list.grabs.is_empty() {
            return false;
        }
        // A press on a grabbed surface or one of its popups is the launcher's own.
        let on_grabbed = self
            .layer_above(location)
            .and_then(|(id, _)| self.layers.by_id(id))
            .is_some_and(|entry| {
                self.window_list
                    .grabs
                    .iter()
                    .any(|g| entry.handle.wl_surface() == &g.surface)
            });
        // A press inside a grabbed popup chain (the launcher's menu) is its own.
        let in_popup = self
            .surface_at(location)
            .is_some_and(|(surface, _)| self.popups.in_grab_chain(&surface));
        // A press on the shell's dock goes through and keeps the grab (owner,
        // 2026-12-20): the shell closes the launcher and does what the press does there.
        if on_grabbed || in_popup || self.shell_dock_at(location) {
            return false;
        }
        let shown = self.layer_roots();
        let mut took = false;
        for grab in std::mem::take(&mut self.window_list.grabs) {
            if shown.contains(&grab.surface) {
                grab.resource.dismissed();
                took = true;
            }
        }
        took
    }

    /// Whether `surface` is the launcher (a layer surface the shell put a dismiss grab
    /// on): sash-wm animates it opening and closing.
    pub fn is_launcher(&self, surface: &WlSurface) -> bool {
        self.window_list.launchers.contains(surface)
    }

    /// A pointer button press is about to reach `surface`: when it is one of the
    /// shell's own, the shell is told the modifier keys held (sash_shell_v1 version
    /// 13; its surfaces never take the keyboard, so wl_keyboard does not tell it).
    pub fn send_press_modifiers(&self, surface: &WlSurface, shift: bool, ctrl: bool, alt: bool) {
        let Some(client) = surface.client() else {
            return;
        };
        if crate::trust::role_of(&client) != Some(crate::trust::Role::Shell) {
            return;
        }
        let mut mods = sash_shell_v1::Modifiers::empty();
        mods.set(sash_shell_v1::Modifiers::Shift, shift);
        mods.set(sash_shell_v1::Modifiers::Ctrl, ctrl);
        mods.set(sash_shell_v1::Modifiers::Alt, alt);
        for shell in self.window_list.shells_since(13) {
            if shell.client().is_some_and(|c| c.id() == client.id()) {
                shell.press_modifiers(mods);
            }
        }
    }

    /// The launcher keybind: tells the shells to open or close the launcher.
    pub fn toggle_launcher(&mut self, serial: u32) {
        for shell in &self.window_list.shells {
            shell.toggle_launcher(serial);
        }
    }

    /// The lock keybind: tells the shells to lock the session.
    pub fn ask_shell_to_lock(&mut self) {
        let mut timing = self.session_lock.timing.get();
        timing.key = Some(std::time::Instant::now());
        self.session_lock.timing.set(timing);
        if !self.send_lock_to_shells() {
            tracing::warn!("lock keybind: no shell to lock the session");
        }
    }

    /// sash_shell_v1's `lock` to every shell that knows it (the keybind, and the idle
    /// clock's `power.lock`). False if there was none.
    pub fn send_lock_to_shells(&mut self) -> bool {
        let mut told = false;
        for shell in self.window_list.shells.iter().filter(|s| s.version() >= 5) {
            shell.lock();
            told = true;
        }
        told
    }

    /// sash_shell_v1's `sleep` (version 12) to every shell that knows it (the idle
    /// clock's `power.sleep`).
    pub fn ask_shell_to_sleep(&mut self) {
        let mut told = false;
        for shell in self.window_list.shells.iter().filter(|s| s.version() >= 12) {
            shell.sleep();
            told = true;
        }
        if !told {
            tracing::warn!("idle sleep: no shell to suspend the computer");
        }
    }

    /// A media or level key: to the shell (version 6), which changes the level or tells
    /// the player. Nothing happens without one.
    pub fn send_media_key(&mut self, key: crate::keybinds::MediaKey) {
        use crate::keybinds::MediaKey as K;
        use sash_shell_v1::MediaKey as P;
        let sent = match key {
            K::VolumeUp => P::VolumeUp,
            K::VolumeDown => P::VolumeDown,
            K::Mute => P::Mute,
            K::MicMute => P::MicMute,
            K::PlayPause => P::PlayPause,
            K::Next => P::Next,
            K::Previous => P::Previous,
            K::BrightnessUp => P::BrightnessUp,
            K::BrightnessDown => P::BrightnessDown,
        };
        let mut told = false;
        for shell in self.window_list.shells.iter().filter(|s| s.version() >= 6) {
            shell.media_key(sent);
            told = true;
        }
        if !told {
            tracing::debug!(?key, "media key: no shell to take it");
        }
    }

    /// sash_shell_v1.activate: restore, focus and raise; a window on another workspace
    /// shows its workspace first (a dock click is the user's choice).
    fn shell_activate(&mut self, id: WindowId) {
        self.show_workspace_of(id);
        if self.windows.layout.is_minimized(id) {
            self.restore_minimized(id);
        }
        self.focus_window(id);
        self.arrange();
    }

    /// Where a restored tile goes: the pointer's tile, if the pointer moved and is not
    /// over a layer surface above the windows (from the dock: its own slot).
    pub fn restore_pointer(&self) -> Option<(i32, i32)> {
        self.seat
            .get_pointer()
            .filter(|_| self.pointer_has_moved)
            .map(|p| p.current_location())
            .filter(|at| self.layer_above(*at).is_none())
            .map(|at| (at.x.floor() as i32, at.y.floor() as i32))
    }

    /// Minimizes a window (the shell, the bar's button, the keybind).
    pub fn minimize_window(&mut self, id: WindowId) {
        self.dismiss_popups(id);
        let shown = self.windows.is_shown(id);
        if self
            .windows
            .layout_of_mut(id)
            .is_some_and(|l| l.minimize(id))
        {
            // It travels into its dock tile from how it was last drawn (docs/design.md,
            // "Motion": 233 ms); the layout has already changed. Not from a hidden
            // workspace (it was not drawn).
            if self.motion.enabled() && shown {
                let now = self.motion.clock_now();
                let tile = self.icon_rect(id);
                self.ghosts.borrow_mut().minimize(id, now, tile);
            }
            self.arrange();
            self.request_redraw();
        }
    }
}

fn shell_layout(mode: crate::layout::Mode) -> sash_shell_v1::Layout {
    match mode {
        crate::layout::Mode::Tiled => sash_shell_v1::Layout::Tiled,
        crate::layout::Mode::Floating => sash_shell_v1::Layout::Floating,
    }
}

impl GlobalDispatch<SashShellV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashShellV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let shell = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        // The workspaces, then every listed window's workspace and state, right away.
        if shell.version() >= WORKSPACES_SINCE {
            let (count, active) = state.shell_workspaces();
            shell.workspaces(count, active);
        }
        let ids: Vec<WindowId> = state.window_list.listed.keys().copied().collect();
        for id in ids {
            let s = state.shell_state(id);
            let identifier = state.window_list.listed[&id].handle.identifier();
            if shell.version() >= WORKSPACES_SINCE
                && let Some(workspace) = state.windows.workspace_of(id)
            {
                shell.window_workspace(identifier.clone(), workspace as u32);
            }
            shell.window_state(identifier, s);
        }
        if shell.version() >= 7 {
            let layout = state.windows.primary().layout.default_mode();
            shell.layout(shell_layout(layout));
        }
        // A shell started again while the session stays locked locks it again first.
        if state.session_lock.needs_locker() && shell.version() >= 5 {
            shell.lock();
        }
        // The live capture sessions (the recording indicator), right away.
        if shell.version() >= crate::image_capture::SHELL_VERSION {
            shell.capture_sessions(state.image_capture.live() as u32);
        }
        // The running screen reader's pidfd (version 23); at login it waits for this.
        state.screen_reader_shell_bound(&shell);
        state.window_list.shells.push(shell);
        state.sync_screen_reader();
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::shell_only(&client)
    }
}

impl Dispatch<SashShellV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &SashShellV1,
        request: sash_shell_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use sash_shell_v1::Request;
        match request {
            Request::Destroy => {}
            Request::Activate { identifier } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.shell_activate(id);
                }
            }
            Request::Close { identifier } => {
                if let Some(window) = state
                    .window_list
                    .window(&identifier)
                    .and_then(|id| state.windows.by_id(id))
                    .map(|m| m.window.clone())
                {
                    state.request_close(&window);
                }
            }
            Request::Minimize { identifier } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.minimize_window(id);
                }
            }
            Request::SetIconRect {
                identifier,
                surface,
                x,
                y,
                width,
                height,
            } => {
                let Some(id) = state.window_list.window(&identifier) else {
                    return;
                };
                let ours = surface.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                let is_layer = state
                    .layers
                    .entries
                    .iter()
                    .any(|e| e.handle.wl_surface() == &surface);
                // Bounded, so it never overflows when placed on the output.
                let fits = |v: i32| (-ICON_LIMIT..=ICON_LIMIT).contains(&v);
                let valid = width > 0 && height > 0 && [x, y, width, height].into_iter().all(fits);
                if !ours || !is_layer || !valid {
                    state.window_list.icons.remove(&id);
                    return;
                }
                state
                    .window_list
                    .icons
                    .insert(id, (surface, Rect::new(x, y, width, height)));
            }
            Request::StartSettings => state.start_settings(),
            Request::StartFiles => state.start_files(),
            Request::StartSoftware => state.start_software(),
            Request::SetLayout { layout } => {
                use crate::layout::Mode;
                let mode = match layout.into_result() {
                    Ok(sash_shell_v1::Layout::Floating) => Mode::Floating,
                    Ok(sash_shell_v1::Layout::Tiled) => Mode::Tiled,
                    // An unknown value changes nothing.
                    _ => return,
                };
                // The primary monitor's shown workspace (version 22: the old requests
                // keep meaning the primary).
                state.shell_set_layout(0, mode);
            }
            Request::StartFileChooser { socket, x11_parent } => {
                state.start_file_chooser(socket, x11_parent)
            }
            Request::StartGallery => state.start_gallery(),
            Request::StartSystemMonitor => state.start_system_monitor(),
            Request::StartCalculator => state.start_calculator(),
            Request::StartCalendar => state.start_calendar(),
            Request::PlaceApps { how } => {
                state.trust.placed_by = (how != 0).then(|| resource.clone());
                state.trust.placed_slowly = how == 2;
            }
            Request::StartNew { app } => {
                use crate::trust::App;
                let app = match app.into_result() {
                    Ok(sash_shell_v1::App::Settings) => App::Settings,
                    Ok(sash_shell_v1::App::Files) => App::Files,
                    Ok(sash_shell_v1::App::Software) => App::Software,
                    Ok(sash_shell_v1::App::TextEditor) => App::TextEditor,
                    Ok(sash_shell_v1::App::Gallery) => App::Gallery,
                    Ok(sash_shell_v1::App::SystemMonitor) => App::SystemMonitor,
                    Ok(sash_shell_v1::App::Calculator) => App::Calculator,
                    Ok(sash_shell_v1::App::Calendar) => App::Calendar,
                    Ok(sash_shell_v1::App::Terminal) => App::Terminal,
                    // An unknown value starts nothing.
                    _ => return,
                };
                state.start_app(app, true);
            }
            Request::TakeScreenshot { id, kind } => {
                // 0 is the keys' id: ignored.
                if id != 0 {
                    match kind.into_result() {
                        Ok(kind) => {
                            state.want_screenshot(id, crate::screenshot::Kind::from_wire(kind))
                        }
                        Err(_) => state.screenshot_failed(id),
                    }
                }
            }
            Request::TakeWindowScreenshot { id, identifier } => {
                // 0 is the keys' id: ignored (want_window_screenshot).
                state.want_window_screenshot(id, &identifier);
            }
            Request::SetScreenshotSelection { source } => {
                let ours = source.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                if ours {
                    state.shell_set_selection(source, &["image/png"]);
                } else {
                    tracing::debug!(
                        "set_screenshot_selection with another client's source ignored"
                    );
                }
            }
            Request::SetKeepAwake { on } => {
                state.window_list.keep_awake = (on != 0).then(|| resource.clone());
                state.idle.keep_awake = on != 0;
                state.idle_refresh();
            }
            Request::SetSwitcherPreviews {
                surface,
                rectangles,
            } => {
                // Only on the shell's own layer surface (also before its first buffer:
                // the shell reports them when configured, before it draws).
                let ours = surface.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                if ours && state.layers.by_surface(&surface).is_some() {
                    state.set_switcher_previews(surface, &rectangles);
                }
            }
            Request::SwitcherPoint { index } => state.switcher_point(index),
            Request::ActivateWorkspace { index } => {
                // Bounded: past the last is the empty one at the end. The primary
                // monitor's (version 22).
                state.switch_workspace_on(0, index.min(u32::from(u16::MAX)) as usize);
            }
            Request::MoveToWorkspace { identifier, index } => {
                // A workspace of the primary monitor (version 22).
                if let Some(id) = state.window_list.window(&identifier) {
                    let index = index.min(u32::from(u16::MAX)) as usize;
                    state.move_window_to_monitor_workspace(id, 0, index);
                }
            }
            Request::GetOutput { id, output } => {
                let object = data_init.init(id, ());
                state.new_shell_output(object, &output);
            }
            Request::SetWorkspacePreviews {
                surface,
                rectangles,
            } => {
                // As the window switcher's: also before the panel's first buffer.
                let ours = surface.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                if ours && state.layers.by_surface(&surface).is_some() {
                    state.set_workspace_previews(surface, &rectangles);
                }
            }
            Request::WorkspaceSwitcherPoint { index } => state.workspace_switcher_point(index),
            Request::WorkspaceSwitcherChoose { index } => {
                state.workspace_switcher_choose(index);
            }
            Request::SwitcherChoose { index } => state.switcher_choose(index),
            Request::SetMenuPreview {
                surface,
                identifier,
                x,
                y,
                width,
                height,
            } => {
                // Only on the shell's own layer surface or one of its popups (a layer
                // surface also before its first buffer, as for the switchers).
                let ours = surface.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                let Some(id) = state.window_list.window(&identifier) else {
                    return;
                };
                if !ours || !state.is_layer_or_its_popup(&surface) {
                    return;
                }
                if let Some(at) = state.set_menu_preview(surface, id, (x, y, width, height)) {
                    resource.menu_preview_placed(identifier, at.x, at.y, at.w, at.h);
                }
            }
            Request::ClearMenuPreviews => state.clear_menu_previews(),
            Request::ShowDesktop => {
                if !state.session_lock.active() && state.dragged_tile().is_none() {
                    state.toggle_show_desktop();
                }
            }
            Request::SetScreenReaderKeys {
                watch,
                grab_all,
                modifiers,
                keystrokes,
            } => state.set_screen_reader_keys(resource, watch, grab_all, &modifiers, &keystrokes),
            Request::ShowAppWindows { identifier } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.show_app_windows(id);
                }
            }
            Request::SetMaximized {
                identifier,
                maximized,
            } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.maximize_window(id, maximized != 0);
                }
            }
            Request::SetOnTop { identifier, on_top } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.keep_window_on_top(id, on_top != 0);
                }
            }
            Request::ForceQuit { identifier } => {
                if let Some(id) = state.window_list.window(&identifier) {
                    state.force_quit(id);
                }
            }
            Request::EmojiPickerPick { text, keep_open } => {
                state.emoji_pick(&text, keep_open != 0);
            }
            Request::EmojiPickerClose => state.close_emoji_picker(),
            Request::SetTextSelection { source } => {
                let ours = source.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                if ours && state.emoji_copies() {
                    state.shell_set_selection(
                        source,
                        &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"],
                    );
                } else {
                    tracing::debug!("set_text_selection ignored: not the open picker's own copy");
                }
            }
            Request::ExitSession => {
                tracing::info!("the shell ended the session");
                state.loop_signal.stop();
                #[cfg(test)]
                {
                    state.session_ended = true;
                }
            }
            Request::GetDismissGrab { id, surface } => {
                let grab = data_init.init(id, ());
                let ours = surface.client().map(|c| c.id()) == resource.client().map(|c| c.id());
                let is_layer = state.layer_roots().contains(&surface)
                    || state
                        .layers
                        .entries
                        .iter()
                        .any(|e| e.handle.wl_surface() == &surface);
                if !ours || !is_layer {
                    resource.post_error(
                        sash_shell_v1::Error::NotALayerSurface,
                        "get_dismiss_grab needs a layer surface of this client",
                    );
                    return;
                }
                // Grabs whose surface or object is gone do not count (a launcher
                // opened and closed from the keyboard leaves no press to prune them).
                state
                    .window_list
                    .grabs
                    .retain(|g| g.resource.is_alive() && g.surface.is_alive());
                if state.window_list.grabs.len() >= GRABS {
                    tracing::warn!(limit = GRABS, "dismiss grab refused: too many");
                    grab.dismissed();
                    return;
                }
                state.window_list.launchers.retain(|s| s.is_alive());
                if !state.window_list.launchers.contains(&surface) {
                    state.window_list.launchers.push(surface.clone());
                }
                state.window_list.grabs.push(Grab {
                    resource: grab,
                    surface,
                });
            }
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &SashShellV1, _: &()) {
        state.window_list.shells.retain(|s| s != resource);
        // What it mirrored for the screen reader goes with it.
        state.screen_reader_shell_gone(resource);
        if state.trust.placed_by.as_ref() == Some(resource) {
            state.trust.placed_by = None;
        }
        state.emoji_shell_gone();
        // The shell's menu went with it.
        state.clear_menu_previews();
        if state.window_list.keep_awake.as_ref() == Some(resource) {
            state.window_list.keep_awake = None;
            state.idle.keep_awake = false;
            state.idle_refresh();
        }
    }
}

impl Dispatch<SashDismissGrabV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &SashDismissGrabV1,
        request: sash_dismiss_grab_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            sash_dismiss_grab_v1::Request::Destroy => {
                state.window_list.grabs.retain(|g| &g.resource != resource);
            }
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &SashDismissGrabV1, _: &()) {
        state.window_list.grabs.retain(|g| &g.resource != resource);
    }
}
