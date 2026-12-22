// SPDX-License-Identifier: Apache-2.0

//! mod+D (owner, 2026-12-22): shows the desktop, and pressed again brings the windows
//! back. The first press minimizes every window on every monitor's shown workspace and
//! gives the desktop the keyboard (when `desktop.icons` is on). The next one restores
//! exactly those windows: tiles to their own leaves, floating windows to their
//! rectangles in the same stacking order, a fullscreen window fullscreen, and the
//! keyboard to the window that had it. A window opened or restored in between makes the
//! press show the desktop again. What was put away is remembered per window, so another
//! workspace's windows wait until that workspace shows.

use crate::{layout::WindowId, state::Sash};

/// A window mod+D put away.
#[derive(Debug, Clone, Copy)]
pub struct PutAway {
    id: WindowId,
    fullscreen: bool,
    /// It had the keyboard.
    focused: bool,
}

impl Sash {
    pub fn toggle_show_desktop(&mut self) {
        let mut shown = Vec::new();
        let focused = self.windows.focused();
        for monitor in self.windows.monitors() {
            let layout = &monitor.layout;
            let fullscreen = layout.fullscreen();
            // Bottom first, so restoring in this order gives the same stack.
            shown.extend(layout.stacking().into_iter().map(|(id, _, _)| PutAway {
                id,
                fullscreen: fullscreen == Some(id),
                focused: focused == Some(id),
            }));
        }
        if shown.is_empty() {
            if !self.bring_windows_back() {
                self.focus_desktop();
            }
            return;
        }
        // Only what this press puts away comes back on this workspace.
        let windows = &self.windows;
        self.put_away.retain(|p| !windows.is_shown(p.id));
        for window in &shown {
            self.minimize_window(window.id);
        }
        self.put_away.extend(shown);
        self.focus_desktop();
        self.refresh_window_list();
    }

    /// Restores what mod+D put away on the shown workspaces; false if there is nothing.
    fn bring_windows_back(&mut self) -> bool {
        let windows = &self.windows;
        let (back, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.put_away)
            .into_iter()
            // A window closed meanwhile is forgotten.
            .filter(|p| {
                windows
                    .layout_of(p.id)
                    .is_some_and(|l| l.is_minimized(p.id))
            })
            .partition(|p| windows.is_shown(p.id));
        self.put_away = kept;
        if back.is_empty() {
            return false;
        }
        for window in &back {
            // Each to its own place, wherever the pointer is.
            self.restore_minimized_at(window.id, None);
        }
        for window in back.iter().filter(|p| p.fullscreen) {
            if let Some(layout) = self.windows.layout_of_mut(window.id) {
                layout.set_fullscreen(window.id, true);
            }
        }
        // The keyboard: to the window that had it, else the topmost (never in place of
        // another monitor's: each layout keeps its own).
        if let Some(window) = back.iter().find(|p| p.focused).or(back.last()) {
            self.focus_window(window.id);
        }
        self.arrange();
        self.refresh_window_list();
        true
    }
}
