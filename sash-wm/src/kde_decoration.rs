// SPDX-License-Identifier: Apache-2.0

//! KDE's server-decoration protocol, `org_kde_kwin_server_decoration_manager` (owner,
//! 2026-12-17; docs/gtk-theme-investigation.md, question 2): the only server-decoration
//! protocol GTK 3 and GTK 4 know. Unprivileged and open to every client, like
//! xdg-decoration, version 1, default mode Server: a GTK window without a title bar of
//! its own asks for Server and gets Sash's bar, rounding, outline and dim.
//!
//! Unlike xdg-decoration, the client does not follow the mode sash-wm sends: GTK
//! creates the object for every window and asks for Client when the app set its own
//! title bar (a header bar), and draws that header bar whatever it is told. So a request
//! for Client (or None) is honoured as client-side decorations (no bar of ours; the
//! window still gets sash-wm's rounding and outline), and Server as server-side; the
//! mode sent back is always the one asked for. A window that creates the object and
//! asks nothing has the default, Server. Releasing the object makes the window
//! client-side again.
//!
//! The object may name a surface that is not a toplevel yet: its mode is kept here and
//! applied when the toplevel appears (`take_pending`).

use std::collections::HashMap;

use smithay::{
    reexports::{
        wayland_protocols_misc::server_decoration::server::{
            org_kde_kwin_server_decoration::{Mode, OrgKdeKwinServerDecoration},
            org_kde_kwin_server_decoration_manager::{
                Mode as DefaultMode, OrgKdeKwinServerDecorationManager,
            },
        },
        wayland_server::{
            DisplayHandle, Resource, WEnum, backend::ObjectId, delegate_dispatch,
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::shell::kde::decoration::{
        KdeDecorationHandler, KdeDecorationManagerGlobalData, KdeDecorationState,
    },
};

use crate::state::Sash;

/// The global and the modes of surfaces that are not toplevels yet.
pub struct KdeDecorations {
    state: KdeDecorationState,
    /// Server-side (true) or not, by wl_surface; at most one entry per live decoration
    /// object, removed when the toplevel appears or the object is released.
    pending: HashMap<ObjectId, bool>,
}

impl KdeDecorations {
    pub fn advertise(display: &DisplayHandle) -> Self {
        Self {
            state: KdeDecorationState::new::<Sash>(display, DefaultMode::Server),
            pending: HashMap::new(),
        }
    }
}

impl Sash {
    /// A toplevel was created for `surface`: the KDE mode it asked for before, if any
    /// (applied by the caller like a negotiated xdg-decoration).
    pub fn take_kde_pending(&mut self, surface: &WlSurface) -> Option<bool> {
        self.kde_decorations.pending.remove(&surface.id())
    }

    /// `surface` is gone: its pending mode with it.
    pub fn forget_kde_pending(&mut self, surface: &WlSurface) {
        self.kde_decorations.pending.remove(&surface.id());
    }

    /// The pending modes (tests).
    #[cfg(test)]
    pub fn kde_pending_count(&self) -> usize {
        self.kde_decorations.pending.len()
    }

    fn kde_mode(&mut self, surface: &WlSurface, server_side: bool, requested: &str) {
        let window = self.windows.by_surface(surface).map(|m| m.id);
        #[cfg(not(feature = "debug-record"))]
        let _ = requested;
        record!(
            self,
            "decoration_mode",
            "window" => window,
            "protocol" => "kde",
            "requested" => requested,
        );
        let toplevel = window.and_then(|id| {
            self.windows
                .by_id(id)
                .and_then(|m| m.window.toplevel().cloned())
        });
        match toplevel {
            Some(toplevel) => {
                self.kde_decorations.pending.remove(&surface.id());
                self.set_server_side(&toplevel, server_side, false);
            }
            None => {
                self.kde_decorations
                    .pending
                    .insert(surface.id(), server_side);
            }
        }
    }
}

impl KdeDecorationHandler for Sash {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.kde_decorations.state
    }

    /// The default mode until the client asks for one.
    fn new_decoration(&mut self, surface: &WlSurface, decoration: &OrgKdeKwinServerDecoration) {
        decoration.mode(Mode::Server);
        self.kde_mode(surface, true, "none");
    }

    /// Honoured as asked (see the module's notes), and the mode sent back.
    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<Mode>,
    ) {
        let (server_side, mode, requested) = match mode {
            WEnum::Value(Mode::Server) => (true, Mode::Server, "Server"),
            WEnum::Value(Mode::Client) => (false, Mode::Client, "Client"),
            WEnum::Value(Mode::None) => (false, Mode::None, "None"),
            // An unknown value: client-side, as for a mode Sash does not draw.
            _ => (false, Mode::Client, "unknown"),
        };
        decoration.mode(mode);
        self.kde_mode(surface, server_side, requested);
    }

    fn release(&mut self, _decoration: &OrgKdeKwinServerDecoration, surface: &WlSurface) {
        self.kde_mode(surface, false, "release");
        self.kde_decorations.pending.remove(&surface.id());
    }
}

crate::limits::counted_global!(OrgKdeKwinServerDecorationManager: KdeDecorationManagerGlobalData => KdeDecorationState);
delegate_dispatch!(Sash: [OrgKdeKwinServerDecorationManager: ()] => KdeDecorationState);
delegate_dispatch!(Sash: [OrgKdeKwinServerDecoration: WlSurface] => KdeDecorationState);
