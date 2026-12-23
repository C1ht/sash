// SPDX-License-Identifier: Apache-2.0

//! The file dialog (owner, 2026-12-17; docs/file-chooser-investigation.md, step C1).
//!
//! sash-shell serves the desktop portal's FileChooser; the dialog is Files started by
//! sash-wm in the file dialog role (`Role::FileChooser`: the settings to read and blur,
//! nothing else privileged). The shell asks with sash_shell_v1.start_file_chooser
//! (version 19), passing one end of a socket pair; sash-wm hands it to the dialog as an
//! inherited descriptor and closes its own copy. sash-wm never reads, writes or keeps
//! the socket and never turns it into a Wayland connection (docs/trust.md, "Received
//! descriptors"): it is only passed to a program from the fixed list. What crosses it
//! (titles, filters, paths) never reaches sash-wm.
//!
//! Window rules: a dialog-role window always floats (forced floating), centred over its
//! parent: the xdg parent the dialog set itself (an imported xdg-foreign handle), else
//! the X11 window the shell named, else none (centred on the output).
//!
//! The X11 parent (owner, 2026-12-18): sash-wm cannot tell which app an X11 window
//! belongs to (one Xwayland connection for all; an X11 window's pid is not trusted), so
//! the shell's `x11_parent` is kept only when that X11 window is the focused toplevel
//! when the request arrives: the window holding the keyboard, or, while the keyboard is
//! on no window (a layer surface such as the launcher has it), the window the layout
//! still has focused. Otherwise the dialog has no parent and opens centred. Starting a dialog
//! gives it no focus by itself: only the shell's activation token does (the shell asks
//! for one only when the asking app's window is focused).

use std::os::fd::{AsFd, AsRawFd, OwnedFd};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use smithay::reexports::wayland_server::Client;

use crate::{
    clients::ClientState,
    layout::WindowId,
    state::Sash,
    trust::{Role, clean_environment},
};

/// Dialogs running at most (the shell's own cap on waiting portal requests is the same).
pub const MAX_CHOOSERS: usize = 8;
/// The variable naming the inherited socket's descriptor number in the dialog.
pub const SOCKET_VARIABLE: &str = "SASH_FILE_CHOOSER_FD";
/// The argument that starts Files as the dialog.
pub const ARGUMENT: &str = "--file-chooser";

/// The dialogs' X11 parents, by the dialog's pid.
#[derive(Default)]
pub struct Choosers {
    parents: Vec<(u32, u32)>,
    /// Tests: the sockets a fake start would have handed on, kept open as received.
    #[cfg(test)]
    pub passed: Vec<OwnedFd>,
}

/// Whether `fd` is a socket (looked at with fstat only: never read).
pub(crate) fn is_socket(fd: impl AsFd) -> bool {
    nix::sys::stat::fstat(fd).is_ok_and(|st| {
        nix::sys::stat::SFlag::from_bits_truncate(st.st_mode) & nix::sys::stat::SFlag::S_IFMT
            == nix::sys::stat::SFlag::S_IFSOCK
    })
}

/// The pid of a privileged client of the dialog role.
fn chooser_pid(client: &Client) -> Option<u32> {
    let privileged = client.get_data::<ClientState>()?.privileged.as_ref()?;
    (privileged.role == Role::FileChooser).then_some(privileged.pid)
}

/// The owner's X11 parent rule as a decision: `xid` (non-zero) is kept only when it
/// names the focused toplevel, given as that window's X11 ids (its id and the id of
/// the frame it is mapped in) when it is an X11 window, None when the focused toplevel
/// is not an X11 window or there is none.
pub fn x11_parent_allowed(xid: u32, focused_x11: Option<(u32, Option<u32>)>) -> bool {
    xid != 0 && focused_x11.is_some_and(|(id, mapped)| id == xid || mapped == Some(xid))
}

/// Whether `client` is a file dialog.
pub fn is_chooser(client: &Client) -> bool {
    crate::trust::role_of(client) == Some(Role::FileChooser)
}

impl Sash {
    /// sash_shell_v1.start_file_chooser: starts a file dialog with `socket` inherited,
    /// or drops the socket (the shell then sees its end). `x11_parent` 0 is none.
    pub fn start_file_chooser(&mut self, socket: OwnedFd, x11_parent: u32) {
        if !is_socket(&socket) {
            tracing::debug!("file dialog not started: not a socket");
            return;
        }
        if self.session_lock.active() {
            tracing::debug!("file dialog not started: the session is locked");
            return;
        }
        if self.trust.instances(Role::FileChooser) >= MAX_CHOOSERS {
            tracing::warn!(cap = MAX_CHOOSERS, "file dialog not started: too many open");
            return;
        }
        let x11_parent = if x11_parent_allowed(x11_parent, self.focused_x11_ids()) {
            x11_parent
        } else {
            if x11_parent != 0 {
                tracing::debug!("file dialog: the X11 parent is not focused, none used");
            }
            0
        };
        #[cfg(test)]
        if self.trust.fake_starts {
            let pid = self.trust.fake_start(Role::FileChooser);
            if x11_parent != 0 {
                self.file_chooser.parents.push((pid, x11_parent));
            }
            self.file_chooser.passed.push(socket);
            return;
        }
        let Some(path) = crate::programs::find(crate::programs::Program::Files) else {
            tracing::warn!("file dialog not started: Files is not installed (or not root-owned)");
            return;
        };
        let mut command = std::process::Command::new(path);
        clean_environment(&mut command);
        command.arg(ARGUMENT);
        self.spawn_file_chooser(command, socket, x11_parent);
    }

    /// Starts `command` in the dialog role with `socket` inherited (its number in
    /// SOCKET_VARIABLE), then closes sash-wm's copy. Separate so a test can start a
    /// stand-in program through the real path.
    pub(crate) fn spawn_file_chooser(
        &mut self,
        mut command: std::process::Command,
        socket: OwnedFd,
        x11_parent: u32,
    ) {
        // The child's copy must survive exec; sash-wm's is closed right after the spawn
        // (below), so no other child can inherit it.
        if let Err(err) = fcntl(&socket, FcntlArg::F_SETFD(FdFlag::empty())) {
            tracing::warn!(%err, "file dialog not started");
            return;
        }
        command.env(SOCKET_VARIABLE, socket.as_raw_fd().to_string());
        let started = self.spawn_privileged(command, Role::FileChooser);
        drop(socket);
        match started {
            Ok(pid) if x11_parent != 0 => self.file_chooser.parents.push((pid, x11_parent)),
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "file dialog not started"),
        }
    }

    /// The focused toplevel's X11 ids (its window, and the frame it is mapped in), when
    /// it is an X11 window: the window with the keyboard, else (the keyboard on a layer
    /// surface, or nowhere) the layout's focused window.
    fn focused_x11_ids(&self) -> Option<(u32, Option<u32>)> {
        let by_keyboard = self
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .and_then(|surface| self.windows.by_surface(&surface).map(|m| m.id));
        let id = by_keyboard.or_else(|| self.windows.focused())?;
        let managed = self.windows.all().find(|m| m.id == id)?;
        let x11 = managed.window.x11_surface()?;
        Some((x11.window_id(), x11.mapped_window_id()))
    }

    /// A dialog's connection closed: its X11 parent is forgotten.
    pub fn file_chooser_closed(&mut self, pid: u32) {
        self.file_chooser.parents.retain(|(p, _)| *p != pid);
    }

    /// The X11 parent of a dialog's window, while that X11 window is managed.
    pub fn file_chooser_x11_parent(&self, client: &Client) -> Option<WindowId> {
        let pid = chooser_pid(client)?;
        let xid = self
            .file_chooser
            .parents
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, x)| *x)?;
        self.windows
            .all()
            .find(|m| {
                m.window
                    .x11_surface()
                    .is_some_and(|s| s.window_id() == xid || s.mapped_window_id() == Some(xid))
            })
            .map(|m| m.id)
    }

    /// Tests: every X11 parent kept for a running dialog, oldest first.
    #[cfg(test)]
    pub fn file_chooser_parents_for_tests(&self) -> Vec<u32> {
        self.file_chooser.parents.iter().map(|(_, x)| *x).collect()
    }

    /// Tests: what a fake start recorded as the X11 parent of the dialog `pid`.
    #[cfg(test)]
    pub fn file_chooser_parent_for_tests(&self, pid: u32) -> Option<u32> {
        self.file_chooser
            .parents
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, x)| *x)
    }
}

#[cfg(test)]
mod tests {
    use super::x11_parent_allowed;

    /// The owner's rule (2026-12-18): the X11 parent only when it is the focused
    /// toplevel (by its window or its frame), never 0, never for a Wayland window.
    #[test]
    fn the_x11_parent_needs_the_focused_x11_window() {
        assert!(x11_parent_allowed(0x1a0_0003, Some((0x1a0_0003, None))));
        assert!(x11_parent_allowed(0x40, Some((0x1a0_0003, Some(0x40)))));
        assert!(!x11_parent_allowed(
            0x1a0_0004,
            Some((0x1a0_0003, Some(0x40)))
        ));
        assert!(
            !x11_parent_allowed(0x1a0_0003, None),
            "a Wayland window or none"
        );
        assert!(!x11_parent_allowed(0, Some((0, Some(0)))), "0 is no parent");
    }
}
