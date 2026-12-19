// SPDX-License-Identifier: Apache-2.0

//! Workspaces in the compositor (owner, 2026-12-16; step W1): switching, sending a
//! window to another workspace, and what a hidden workspace's windows get. The model is
//! layout/workspaces.rs; `Windows::layout` is the shown workspace.
//!
//! Hidden windows (on a workspace that is not shown) are not drawn, not hit and not in
//! the space, so they get no frame callbacks and no presentation feedback; they do not
//! hold idle inhibition; their popups close when their workspace hides; their configure
//! keeps its size and gains the xdg `suspended` state (xdg-shell 6; Smithay leaves it
//! out for older clients). They stay in the window list (the dock still lists them).
//!
//! A switch is a logical change and draws at once (no switch animation is designed);
//! it is not pointer motion, so sloppy focus waits for real motion (M19a). Focus goes
//! to the shown workspace's most recently focused window.

use smithay::input::pointer::AxisFrame;

use crate::{keybinds, layout::WindowId, state::Sash};

/// One notch of a scroll wheel, in v120 units.
const NOTCH_V120: i32 = 120;

impl Sash {
    /// Whether a window is drawn: mapped, on the shown workspace and not minimized.
    pub fn is_shown(&self, id: WindowId) -> bool {
        self.windows.by_id(id).is_some_and(|m| m.mapped)
            && self.windows.is_shown(id)
            && !self
                .windows
                .layout_of(id)
                .is_some_and(|l| l.is_minimized(id))
    }

    /// Super+n (0 is workspace 1; past the end, the empty one at the end), on the
    /// active monitor (multi-monitor M1.4: each monitor has its own workspaces).
    pub fn switch_workspace(&mut self, index: usize) {
        self.switch_workspace_on(self.windows.active_monitor(), index);
    }

    /// Switches monitor `m` to workspace `index`. The keyboard goes with it: the
    /// monitor's shown workspace's most recent window gets focus.
    pub fn switch_workspace_on(&mut self, m: usize, index: usize) {
        if m >= self.windows.monitors().len() {
            return;
        }
        let layout = &self.windows.monitor(m).layout;
        let to = layout.target(index);
        if to == layout.active() || self.windows.drag.is_some() {
            return;
        }
        record_context!(self, "workspace switch");
        self.leave_workspace(m);
        let layout = &mut self.windows.monitor_mut(m).layout;
        let from = layout.active();
        layout.switch(to);
        let to = layout.active();
        #[cfg_attr(not(feature = "debug-record"), expect(unused_variables))]
        let count = layout.count();
        tracing::debug!(from, to, monitor = m, "workspace switch");
        record!(
            self,
            "workspace_switch",
            "from" => from as u64,
            "to" => to as u64,
            "count" => count as u64,
        );
        if self.windows.monitors().len() > 1 {
            self.windows.set_focus_monitor(m);
        }
        self.workspace_shown();
    }

    /// Super+Shift+n: sends the focused window (with its dialogs) to workspace n; the
    /// shown workspace stays.
    pub fn move_focused_to_workspace(&mut self, index: usize) {
        if let Some(id) = self.windows.focused() {
            self.move_window_to_workspace(id, index);
        }
    }

    /// Sends window `id` (with its dialogs) to workspace `index` (past the end: the
    /// empty one at the end), from any workspace; the shown workspace stays. The keys
    /// for the focused window, the shell's window menu (sash_shell_v1 version 16) for
    /// any listed one. Nothing during a drag.
    pub fn move_window_to_workspace(&mut self, id: WindowId, index: usize) {
        if self.windows.drag.is_some() {
            return;
        }
        // Its own monitor's workspaces (multi-monitor M1.4).
        let Some(m) = self.windows.monitor_of(id) else {
            return;
        };
        let to = self.windows.monitor(m).layout.target(index);
        if self.windows.workspace_of(id).is_none_or(|from| from == to) {
            return;
        }
        record_context!(self, "window to workspace");
        let before: Vec<WindowId> = self.windows.monitor(m).layout.windows().collect();
        if !self.windows.monitor_mut(m).layout.move_window(id, to) {
            return;
        }
        // Its popups (and its dialogs' popups) close when it left the shown workspace.
        for w in before {
            if !self.windows.is_shown(w) {
                self.dismiss_popups(w);
            }
        }
        let to = self.windows.workspace_of(id).unwrap_or(to);
        tracing::debug!(to, "window sent to another workspace");
        record!(
            self,
            "window_workspace",
            "window" => id,
            "to" => to as u64,
            "count" => self.windows.monitor(m).layout.count() as u64,
        );
        self.arrange();
        self.refresh_window_list();
    }

    /// mod+scroll wheel (a pointer row of the keybind table): one workspace per notch,
    /// down for the next, up for the one before. Returns true if the scroll was the
    /// binding's (then no client gets it). Smooth scrolling (a touchpad, no notches) is
    /// not the binding and reaches the client as before.
    pub fn workspace_scroll(&mut self, frame: &AxisFrame) -> bool {
        let Some(steps) = frame.v120.map(|(_, vertical)| vertical) else {
            return false;
        };
        let Some(mods) = self.seat.get_keyboard().map(|k| k.modifier_state()) else {
            return false;
        };
        if self.session_lock.active()
            || keybinds::lookup_scroll(self.keybinds.modifier, &mods)
                != Some(keybinds::Action::WorkspaceScroll)
        {
            return false;
        }
        // Window bindings do nothing while an exclusive layer surface (the launcher)
        // holds the keyboard; the scroll is still the binding's.
        if self.exclusive_layer().is_some() {
            return true;
        }
        self.windows.scroll_v120 += steps;
        let notches = self.windows.scroll_v120 / NOTCH_V120;
        self.windows.scroll_v120 %= NOTCH_V120;
        if notches != 0 {
            record!(self, "workspace_scroll", "notches" => i64::from(notches));
            self.scroll_workspaces(notches);
        }
        true
    }

    /// `notches` workspaces on (negative: back), stopping at the first and at the empty
    /// one at the end.
    pub fn scroll_workspaces(&mut self, notches: i32) {
        let active = self.windows.active().layout.active() as i64;
        let to = (active + i64::from(notches)).max(0) as usize;
        self.switch_workspace(to);
    }

    /// Which key holds a workspace switcher opened now: Super if it is held (Super+Tab,
    /// or the stand-in on a real session), else Alt (the stand-in nested).
    pub fn workspace_switcher_hold(&self) -> crate::workspace_switcher::Hold {
        let logo = self
            .seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().logo);
        if logo {
            crate::workspace_switcher::Hold::Logo
        } else {
            crate::workspace_switcher::Hold::Alt
        }
    }

    /// Shows the workspace a window is on (a dock click, or a second start of a
    /// one-window app: the user asked for that window). Nothing if it is shown.
    pub fn show_workspace_of(&mut self, id: WindowId) {
        if let Some(m) = self.windows.monitor_of(id)
            && let Some(index) = self.windows.workspace_of(id)
            && index != self.windows.monitor(m).layout.active()
        {
            self.switch_workspace_on(m, index);
        }
    }

    /// Before a switch: the monitor's shown windows' popups close, a window switcher
    /// in use ends.
    fn leave_workspace(&mut self, m: usize) {
        self.switcher_cancel();
        let shown: Vec<WindowId> = self.windows.monitor(m).layout.windows().collect();
        for id in shown {
            self.dismiss_popups(id);
        }
    }

    /// After a switch: the new workspace's windows are configured and placed (the old
    /// ones leave the space and are suspended), focus goes to its most recent window,
    /// and the shell hears the new state.
    fn workspace_shown(&mut self) {
        // Drawn at once: windows appearing are not opening.
        self.motion.next_jumps();
        self.arrange();
        self.refresh_window_list();
        self.request_redraw();
    }
}
