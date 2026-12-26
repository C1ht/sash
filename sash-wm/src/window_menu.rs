// SPDX-License-Identifier: Apache-2.0

//! The window menu (owner, 2026-12-25; docs/design.md, "WINDOW BAR"): a right click on any
//! window's bar, or mod+W, asks the shell to show it (sash_shell_v1 version 29); the
//! shell's rows come back as requests naming the window. The shell only learns the window's
//! identifier, the place and what the rows can do now.

use smithay::{
    input::Seat,
    reexports::wayland_server::{Resource, protocol::wl_seat::WlSeat},
    utils::{Logical, Point, Serial},
    wayland::shell::xdg::ToplevelSurface,
};

use crate::{
    layout::WindowId, sash_protocols::shell::sash_shell_v1::WindowMenuState as State, state::Sash,
};

/// The version of sash_shell_v1 with the window menu.
const SHELL_VERSION: u32 = 29;

/// Two presses on the bar this close in time and place are a double click (the rest of
/// Sash's own: Files, the desktop).
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);
pub const DOUBLE_CLICK_SLOP: f64 = 5.0;

impl Sash {
    /// mod+W: the focused window's menu, under its bar's left end (its top left corner
    /// when it has no bar).
    pub fn window_menu_by_key(&mut self) {
        let Some(id) = self.windows.focused() else {
            return;
        };
        let Some(m) = self.windows.monitor_of(id) else {
            return;
        };
        let at = {
            let _view = self.windows.view(m);
            let Some(v) = self.visible_windows().into_iter().find(|v| v.id == id) else {
                return;
            };
            let bar = v.decoration.bar_rect(v.outer);
            let inner = v.decoration.inner(v.outer);
            (inner.x, bar.map_or(inner.y, |b| b.bottom()))
        };
        self.show_window_menu_at(id, m, at);
    }

    /// A right click at `location` on window `id`'s bar, or its app's request.
    pub fn window_menu_at_pointer(&mut self, id: WindowId, location: Point<f64, Logical>) {
        let Some(m) = (match self.windows.monitors().len() {
            1 => Some(0),
            _ => self.windows.monitor_at(location.x, location.y),
        }) else {
            return;
        };
        let (x, y) = self.windows.monitor(m).to_local(location.x, location.y);
        self.show_window_menu_at(id, m, (x.floor() as i32, y.floor() as i32));
    }

    /// An app that draws its own bar asks for the menu (xdg_toplevel.show_window_menu):
    /// only for the press it holds, on the window with the keyboard, at the pointer (not
    /// where the app says).
    pub(crate) fn client_window_menu(
        &mut self,
        surface: &ToplevelSurface,
        seat: &WlSeat,
        serial: Serial,
    ) {
        let Some(pointer) = Seat::<Sash>::from_resource(seat).and_then(|s| s.get_pointer()) else {
            return;
        };
        let pressed_on_it = pointer.has_grab(serial)
            && pointer.grab_start_data().is_some_and(|start| {
                start
                    .focus
                    .as_ref()
                    .is_some_and(|(focus, _)| focus.id().same_client_as(&surface.wl_surface().id()))
            });
        let id = self
            .windows
            .by_surface(surface.wl_surface())
            .filter(|m| m.mapped)
            .map(|m| m.id)
            .filter(|id| self.windows.focused() == Some(*id));
        if let (true, Some(id)) = (pressed_on_it, id) {
            self.window_menu_at_pointer(id, pointer.current_location());
        }
    }

    fn show_window_menu_at(&mut self, id: WindowId, monitor: usize, at: (i32, i32)) {
        if self.session_lock.active()
            || self.greeter_mode()
            || self.exclusive_layer().is_some()
            || self.clipboard.drag.is_some()
            || self.dragged_tile().is_some()
        {
            return;
        }
        let Some(shell) = self.window_list.shells_since(SHELL_VERSION).next().cloned() else {
            tracing::debug!("no window menu: the shell is not running or too old");
            return;
        };
        let (Some(identifier), Some(layout)) =
            (self.window_list.identifier(id), self.windows.layout_of(id))
        else {
            return;
        };
        let mut state = State::empty();
        state.set(State::Maximized, layout.is_maximized(id));
        state.set(
            State::CanMaximize,
            layout.can_maximize(id) && layout.fullscreen() != Some(id),
        );
        state.set(State::OnTop, layout.is_on_top(id));
        state.set(State::CanKeepOnTop, layout.can_be_on_top(id));
        shell.window_menu(identifier, monitor as u32 + 1, at.0, at.1, state);
        record!(self, "window_menu", "window" => id);
    }

    /// Maximizes a window, or restores it: the bar's button and a double click on it.
    pub fn toggle_maximized(&mut self, id: WindowId) {
        let on = self
            .windows
            .layout_of(id)
            .is_some_and(|l| !l.is_maximized(id));
        self.maximize_window(id, on);
    }

    /// The same, one way (the window menu).
    pub fn maximize_window(&mut self, id: WindowId, on: bool) {
        if self.session_lock.active() {
            return;
        }
        if let Some(layout) = self.windows.layout_of_mut(id)
            && layout.fullscreen() != Some(id)
            && layout.set_maximized(id, on)
        {
            self.arrange();
        }
    }

    /// Keeps a floating window above the others, or no longer (the window menu). For the
    /// session only: no setting, nothing stored.
    pub fn keep_window_on_top(&mut self, id: WindowId, on: bool) {
        if self.session_lock.active() {
            return;
        }
        if let Some(layout) = self.windows.layout_of_mut(id)
            && layout.set_on_top(id, on)
        {
            record!(self, "keep_on_top", "window" => id, "on" => on);
            self.arrange();
            self.request_redraw();
        }
    }
}
