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
//! the X11 window the shell named, else none (centred on the output). Starting a dialog
//! gives it no focus by itself: only the shell's activation token does (the shell asks
//! for one only when the asking app's window is focused).

use std::os::fd::{AsRawFd, OwnedFd};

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
fn is_socket(fd: &OwnedFd) -> bool {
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
