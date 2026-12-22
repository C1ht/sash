// SPDX-License-Identifier: Apache-2.0

//! Force quit (owner, 2026-12-22): the shell's `force_quit` request (sash_shell_v1
//! version 24) ends the app behind a window with SIGKILL, for apps that no longer
//! answer Close. Only the shell can ask, by a window's identifier; it never names a
//! process, and never while the session is locked.
//!
//! Which process: a Wayland app's is the one that connected, held by a pidfd taken when
//! it did, so a reused process id is never hit; one of Sash's own apps is the process
//! sash-wm started. An X11 app's comes from the X server (the XRes extension), never
//! from what the window says about itself, asked on a thread because a hanging X server
//! must not hold sash-wm. When there is no process to end (the one that connected is
//! gone and another holds the connection), a Wayland app's connection is cut instead.
//! Never sash-wm itself or the shell. Only process ids are logged.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use smithay::{
    reexports::wayland_server::{Client, Resource, backend::DisconnectReason},
    xwayland::X11Surface,
};

use crate::{clients::ClientState, layout::WindowId, state::Sash, trust::Role};

/// pidfd_open(2) and pidfd_send_signal(2) (std has no stable pidfd; the syscall numbers
/// are the same on every architecture Linux unified them on: x86_64, aarch64, riscv64).
const SYS_PIDFD_SEND_SIGNAL: i64 = 424;
const SYS_PIDFD_OPEN: i64 = 434;
pub const SIGTERM: i64 = 15;
pub const SIGKILL: i64 = 9;

unsafe extern "C" {
    fn syscall(number: i64, ...) -> i64;
}

/// A pidfd for `pid`. The caller knows the process still has that pid (our own child
/// not reaped yet, or one that just connected).
pub fn pidfd_open(pid: u32) -> std::io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let fd = unsafe { syscall(SYS_PIDFD_OPEN, i64::from(pid), 0i64) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a new descriptor this process owns from here on.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// Sends `signal` to the process `pidfd` names (never another that took its pid).
pub fn pidfd_signal(pidfd: &OwnedFd, signal: i64) -> bool {
    // SAFETY: the descriptor is open for the call; no siginfo, no flags.
    unsafe {
        syscall(
            SYS_PIDFD_SEND_SIGNAL,
            i64::from(pidfd.as_raw_fd()),
            signal,
            0i64,
            0i64,
        ) == 0
    }
}

/// A pidfd for the app that just connected as `pid`; None for sash-wm itself (the
/// tests' clients live in its process) and an unknown pid.
pub fn process_of(pid: i32) -> Option<OwnedFd> {
    let pid = u32::try_from(pid).ok().filter(|p| *p > 1)?;
    (pid != std::process::id())
        .then(|| pidfd_open(pid).ok())
        .flatten()
}

impl Sash {
    /// Ends the app that window `id` belongs to.
    pub fn force_quit(&mut self, id: WindowId) {
        if self.session_lock.active() {
            return;
        }
        let Some(window) = self.windows.by_id(id).map(|m| m.window.clone()) else {
            return;
        };
        if let Some(x11) = window.x11_surface() {
            return force_quit_x11(x11.clone());
        }
        let Some(client) = window.toplevel().and_then(|t| t.wl_surface().client()) else {
            return;
        };
        self.force_quit_client(&client);
    }

    fn force_quit_client(&mut self, client: &Client) {
        let Some(data) = client.get_data::<ClientState>() else {
            return;
        };
        let killed = match &data.privileged {
            Some(p) if p.role == Role::Shell => return,
            // Still ours and not reaped while it is listed as running.
            Some(p) if self.trust.running.iter().any(|(pid, _)| *pid == p.pid) => {
                process_of(p.pid as i32).is_some_and(|fd| pidfd_signal(&fd, SIGKILL))
            }
            Some(_) => false,
            None => data
                .process
                .get()
                .is_some_and(|fd| pidfd_signal(fd, SIGKILL)),
        };
        tracing::info!(who = %data.who(), killed, "force quit");
        if !killed {
            // Its windows go with the connection.
            self.display_handle
                .backend_handle()
                .kill_client(client.id(), DisconnectReason::ConnectionClosed);
        }
    }
}

fn force_quit_x11(window: X11Surface) {
    let started = std::thread::Builder::new()
        .name("force-quit".into())
        .spawn(move || {
            let pid = window.get_client_pid().unwrap_or(0);
            let killed = i32::try_from(pid)
                .ok()
                .and_then(process_of)
                .is_some_and(|fd| pidfd_signal(&fd, SIGKILL));
            tracing::info!(pid, killed, "force quit an X11 app");
        });
    if let Err(err) = started {
        tracing::warn!(%err, "no thread to force quit an X11 app");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_ended_by_its_pidfd_and_never_our_own() {
        use std::os::unix::process::ExitStatusExt;
        let mut child = std::process::Command::new("/usr/bin/sleep")
            .arg("60")
            .spawn()
            .expect("sleep");
        let fd = process_of(child.id() as i32).expect("a pidfd");
        assert!(pidfd_signal(&fd, SIGKILL));
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        // Reaped: the pidfd names nothing any more, whoever gets the pid.
        assert!(!pidfd_signal(&fd, SIGKILL));
        assert!(process_of(std::process::id() as i32).is_none());
        assert!(process_of(0).is_none());
        assert!(process_of(1).is_none());
        assert!(process_of(-1).is_none());
    }
}
