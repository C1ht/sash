// SPDX-License-Identifier: Apache-2.0

//! Two hints about a window's parent (owner, 2026-12-16), both open to every client:
//!
//! - xdg_wm_dialog_v1 (version 1): a dialog may say it is modal. A modal dialog with a
//!   parent keeps keyboard focus from that parent while it is shown (mapped and not
//!   minimized): whatever would focus the parent (a click, the pointer, a key, the
//!   switcher, the dock) focuses and raises the dialog instead. Only a focus *change*
//!   to the parent is redirected: a dialog the typing guard mapped unfocused stays so
//!   while the parent keeps focus (the guard wins), until focus leaves the parent and
//!   comes back. It floats and centres over the parent by the forced-floating rule,
//!   as every dialog does.
//! - zxdg_exporter_v2 / zxdg_importer_v2 (xdg-foreign, version 1 each): a window
//!   exported by one client can be named as the parent of another client's window
//!   (portals' file choosers). An imported parent is a parent like set_parent's: the
//!   window floats and centres over it. A handle is a random string that leaks
//!   nothing; only who it is handed to can import it.

use smithay::{
    reexports::{
        wayland_protocols::xdg::{
            dialog::v1::server::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
            foreign::zv2::server::{
                zxdg_exported_v2::ZxdgExportedV2, zxdg_exporter_v2::ZxdgExporterV2,
                zxdg_imported_v2::ZxdgImportedV2, zxdg_importer_v2::ZxdgImporterV2,
            },
        },
        wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor,
        shell::xdg::{
            ToplevelSurface, XdgToplevelSurfaceData,
            dialog::{XdgDialogHandler, XdgDialogState},
        },
        xdg_foreign::{
            XdgExportedUserData, XdgForeignHandler, XdgForeignState, XdgImportedUserData,
        },
    },
};

use crate::{layout::WindowId, state::Sash};

/// How deep a chain of modal dialogs is followed (a dialog of a dialog...).
const MODAL_DEPTH: usize = 8;

/// xdg-foreign's state (it owns the exported handles), and the focused window the
/// modal rule last saw.
pub struct XdgHints {
    foreign: XdgForeignState,
    last_focus: Option<WindowId>,
}

/// Creates the dialog and xdg-foreign globals.
pub fn advertise(display: &DisplayHandle) -> XdgHints {
    XdgDialogState::new::<Sash>(display);
    XdgHints {
        foreign: XdgForeignState::new::<Sash>(display),
        last_focus: None,
    }
}

/// Whether the toplevel said it is modal (xdg_dialog_v1.set_modal).
fn is_modal(surface: &WlSurface) -> bool {
    compositor::with_states(surface, |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .is_some_and(|data| data.lock().is_ok_and(|role| role.modal))
    })
}

impl Sash {
    /// The modal dialog shown for `parent` (the newest), if any.
    fn modal_dialog_of(&self, parent: WindowId) -> Option<WindowId> {
        let parent_id = parent;
        let parent = self
            .windows
            .by_id(parent)?
            .window
            .toplevel()?
            .wl_surface()
            .clone();
        let layout = &self.windows.layout;
        self.windows
            .all()
            .filter(|m| m.mapped && layout.contains(m.id) && !layout.is_minimized(m.id))
            .filter(|m| {
                m.window.toplevel().is_some_and(|t| {
                    // A file dialog's X11 parent (file_chooser.rs) counts as its parent.
                    let x11_child = || {
                        t.wl_surface()
                            .client()
                            .is_some_and(|c| self.file_chooser_x11_parent(&c) == Some(parent_id))
                    };
                    (t.parent().as_ref() == Some(&parent) || x11_child())
                        && is_modal(t.wl_surface())
                })
            })
            .last()
            .map(|m| m.id)
    }

    /// When focus moved to a window that has a modal dialog shown, the dialog takes
    /// focus (and is raised); called before keyboard focus is given out.
    pub fn keep_focus_on_modal_dialogs(&mut self) {
        let focused = self.windows.layout.focused();
        if std::mem::replace(&mut self.xdg_hints.last_focus, focused) == focused {
            return;
        }
        let Some(mut target) = focused else {
            return;
        };
        let start = target;
        for _ in 0..MODAL_DEPTH {
            match self.modal_dialog_of(target) {
                Some(dialog) if dialog != start => target = dialog,
                _ => break,
            }
        }
        if target == start {
            return;
        }
        record!(self, "modal_focus", "from" => start, "to" => target);
        let fullscreen = self.windows.layout.fullscreen();
        self.windows.layout.focus(target);
        self.xdg_hints.last_focus = Some(target);
        if self.windows.layout.fullscreen() != fullscreen {
            // Focus ended a fullscreen window: that needs configures (arrange gives
            // keyboard focus out again, to the dialog now).
            self.arrange();
        } else {
            self.request_redraw();
        }
    }
}

/// The modal hint is read when focus changes (`is_modal`); nothing to do when it is
/// set.
impl XdgDialogHandler for Sash {}

impl XdgForeignHandler for Sash {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.xdg_hints.foreign
    }
}

// What `delegate_xdg_dialog!` and `delegate_xdg_foreign!` do, with binds counted
// (limits.rs).
crate::limits::counted_global!(XdgWmDialogV1: () => XdgDialogState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [XdgWmDialogV1: ()] => XdgDialogState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [XdgDialogV1: ToplevelSurface] => XdgDialogState);
crate::limits::counted_global!(ZxdgExporterV2: () => XdgForeignState);
crate::limits::counted_global!(ZxdgImporterV2: () => XdgForeignState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZxdgExporterV2: ()] => XdgForeignState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZxdgImporterV2: ()] => XdgForeignState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZxdgExportedV2: XdgExportedUserData] => XdgForeignState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [ZxdgImportedV2: XdgImportedUserData] => XdgForeignState);
