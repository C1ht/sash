// SPDX-License-Identifier: Apache-2.0

//! xdg-activation-v1 (owner, 2026-12-02; docs/plan.md, "Usable desktop", decision 5).
//!
//! A token counts as user-started when the shell issued it (a launch from the dock or
//! the launcher) or when it came from the client that has keyboard focus, with an
//! input serial (a link opened from a terminal). Tokens are single use and expire
//! after TOKEN_LIFETIME. A valid activation focuses and raises the window (restoring
//! it if minimized); any other one marks the window as needing attention, which the
//! dock shows.
//!
//! A shell token also exempts the first window to map from the interim typing guard
//! (focus.rs), like a spawning keybind: apps that do not present their token still
//! take focus when they open.

use std::time::Duration;

use smithay::{
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    wayland::xdg_activation::{
        XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
    },
};

use crate::{state::Sash, trust::Role};

/// How long a token stays valid (the CLAUDE.md proposal: 34 s).
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(34);
/// Tokens kept at most; the oldest go first.
const TOKENS: usize = 64;

/// The monitor active when a token was made, kept in its user data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TokenMonitor(crate::monitors::MonitorId);

/// Why a token is valid, kept in its user data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Issued to the shell's connection.
    Shell,
    /// Issued to the focused client with an input serial.
    Focused,
}

impl XdgActivationHandler for Sash {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation
    }

    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        let role = data
            .client_id
            .as_ref()
            .and_then(|id| {
                self.display_handle
                    .backend_handle()
                    .get_client_data(id.clone())
                    .ok()
            })
            .and_then(|d| {
                d.downcast_ref::<crate::clients::ClientState>()
                    .and_then(|s| s.privileged.as_ref().map(|p| p.role))
            });
        let focused_client = self
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .and_then(|s| s.client().map(|c| c.id()));
        let origin = if role == Some(Role::Shell) {
            Some(Origin::Shell)
        } else if data.serial.is_some()
            && focused_client.is_some()
            && focused_client == data.client_id
        {
            Some(Origin::Focused)
        } else {
            None
        };
        if let Some(origin) = origin {
            data.user_data.insert_if_missing(|| origin);
        }
        // The monitor that was active when it was made: a window it starts opens there
        // (plan, section 3.3).
        let monitor = self.windows.active().id;
        data.user_data.insert_if_missing(|| TokenMonitor(monitor));
        if origin == Some(Origin::Shell) {
            // A launch: its first window may take focus although keys were typed.
            self.focus.note_spawn();
        }
        tracing::debug!(?origin, "activation token issued");
        // Old and surplus tokens go.
        self.activation
            .retain_tokens(|_, d| d.timestamp.elapsed() <= TOKEN_LIFETIME);
        let mut count = self.activation.tokens().count();
        while count >= TOKENS {
            let oldest = self
                .activation
                .tokens()
                .min_by_key(|(_, d)| d.timestamp)
                .map(|(t, _)| t.clone());
            match oldest {
                Some(t) => {
                    self.activation.remove_token(&t);
                    count -= 1;
                }
                None => break,
            }
        }
        true
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        // Single use.
        self.activation.remove_token(&token);
        let Some(id) = self.windows.by_surface(&surface).map(|m| m.id) else {
            return;
        };
        let valid = token_data.user_data.get::<Origin>().is_some()
            && token_data.timestamp.elapsed() <= TOKEN_LIFETIME;
        if valid && !self.windows.is_shown(id) {
            // On a hidden workspace: it needs attention; the workspace does not change
            // (owner, 2026-12-16).
            tracing::debug!(
                window = id.0,
                "activation on another workspace: needs attention"
            );
            self.window_list.attention.insert(id);
            self.refresh_window_list();
        } else if valid {
            tracing::debug!(window = id.0, "activation granted");
            // A window opened since the token was made goes to the token's monitor.
            let wanted = token_data
                .user_data
                .get::<TokenMonitor>()
                .and_then(|t| self.windows.monitors().iter().position(|m| m.id == t.0));
            let fresh = self
                .windows
                .by_id(id)
                .is_some_and(|m| m.opened_at >= token_data.timestamp);
            if let Some(to) = wanted
                && fresh
                && self.windows.monitor_of(id) != Some(to)
                && self.windows.move_to_monitor(id, to, None, false)
            {
                self.window_monitor_changed(id);
            }
            if self
                .windows
                .layout_of(id)
                .is_some_and(|l| l.is_minimized(id))
            {
                self.restore_minimized(id);
            }
            self.focus_window(id);
            self.arrange();
        } else {
            tracing::debug!(window = id.0, "activation refused: needs attention");
            self.window_list.attention.insert(id);
            self.refresh_window_list();
        }
    }
}

smithay::delegate_xdg_activation!(Sash);
