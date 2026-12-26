// SPDX-License-Identifier: Apache-2.0

//! The terminal keybind (owner, 2026-12-26; docs/plan.md, "Terminal"): it opens Sash's own
//! Terminal, and another terminal (foot, unprivileged) whenever ours cannot be had: it is
//! not installed or not root's, as many run as allowed, it fails, or it shows no window in
//! time. sash-wm does all of this itself, so it works while the shell is dead.

use std::time::Duration;

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{layout::WindowId, state::Sash, trust::App};

/// How long a Terminal has to show its window before another terminal is started as well
/// (PROPOSAL).
pub const SHOW_WITHIN: Duration = Duration::from_secs(5);

/// A Terminal the keybind started.
#[derive(Clone, Copy, Debug)]
pub struct Started {
    pid: u32,
    /// Its window showed: only a failure still calls for the other terminal.
    shown: bool,
}

#[cfg(test)]
impl Started {
    /// Tests: as if it were the process `pid`.
    pub fn become_for_tests(&mut self, pid: u32) {
        self.pid = pid;
    }
}

/// How many of the keybind's Terminals are remembered.
const REMEMBERED: usize = crate::trust::MAX_INSTANCES;

impl Sash {
    /// The keybind: a Terminal, else the other one.
    pub fn spawn_terminal(&mut self) {
        let Some(pid) = self.start_app(App::Terminal, true) else {
            self.spawn_backup_terminal();
            return;
        };
        let started = &mut self.trust.terminals;
        if started.len() >= REMEMBERED {
            started.remove(0);
        }
        started.push(Started { pid, shown: false });
        let timer = Timer::from_duration(SHOW_WITHIN);
        let armed = self.loop_handle.insert_source(timer, move |_, _, server| {
            server.state.terminal_late(pid);
            TimeoutAction::Drop
        });
        if let Err(err) = armed {
            tracing::warn!(%err, "cannot wait for the Terminal's window");
        }
    }

    /// A window showed: if it is a Terminal's, that one started well.
    pub fn terminal_mapped(&mut self, id: WindowId) {
        if self.trust.terminals.iter().all(|t| t.shown) {
            return;
        }
        let pid = self.client_of_window(id).and_then(|c| {
            Some(
                c.get_data::<crate::clients::ClientState>()?
                    .privileged
                    .as_ref()?
                    .pid,
            )
        });
        for t in &mut self.trust.terminals {
            t.shown |= Some(t.pid) == pid;
        }
    }

    /// `SHOW_WITHIN` after the Terminal `pid` was started.
    pub fn terminal_late(&mut self, pid: u32) {
        let started = &mut self.trust.terminals;
        if let Some(at) = started.iter().position(|t| t.pid == pid && !t.shown) {
            started.remove(at);
            tracing::warn!(
                pid,
                "the Terminal shows no window; starting another terminal"
            );
            self.spawn_backup_terminal();
        }
    }

    /// A privileged program ended. A Terminal of the keybind that failed, or never showed a
    /// window, is replaced by the other terminal.
    pub fn terminal_ended(&mut self, pid: u32, success: bool) {
        let started = &mut self.trust.terminals;
        let Some(at) = started.iter().position(|t| t.pid == pid) else {
            return;
        };
        let was = started.remove(at);
        if !success || !was.shown {
            tracing::warn!(
                pid,
                success,
                "the Terminal failed; starting another terminal"
            );
            self.spawn_backup_terminal();
        }
    }

    /// foot, from the fixed program list (programs.rs): unprivileged, a clean environment,
    /// WAYLAND_DISPLAY only.
    #[cfg(not(test))]
    fn spawn_backup_terminal(&mut self) {
        let Some(path) = crate::programs::find(crate::programs::Program::BackupTerminal) else {
            tracing::warn!("no other terminal installed (or not root-owned)");
            return;
        };
        let mut command = std::process::Command::new(path);
        crate::trust::clean_environment(&mut command);
        if let Some(display) = self.xwayland.display_name() {
            command.env("DISPLAY", display);
        }
        command.env("WAYLAND_DISPLAY", &self.keybinds.display_name);
        tracing::info!("another terminal started from the terminal keybind");
        let apart = self.apps_apart();
        let started = crate::launch::start(command, Vec::new(), apart, |result| {
            if let Err(err) = result {
                tracing::warn!(%err, "could not start the terminal");
            }
        });
        match started {
            Ok(pid) => {
                if apart.is_some() {
                    self.place_app(pid);
                }
                // Its first window may take focus although keys were typed just before
                // (the typing guard's exemption).
                self.focus.note_spawn();
            }
            Err(err) => tracing::warn!(%err, "could not start the terminal"),
        }
    }

    /// Tests start no foot: the display it would connect to is recorded.
    #[cfg(test)]
    fn spawn_backup_terminal(&mut self) {
        self.terminals_spawned
            .borrow_mut()
            .push(self.keybinds.display_name.clone());
        self.focus.note_spawn();
    }
}
