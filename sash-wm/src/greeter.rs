// SPDX-License-Identifier: Apache-2.0

//! `sash-wm --greeter`: the login screen's compositor (owner, 2026-12-16;
//! docs/display-manager-investigation.md, part 1; docs/login-screen.md).
//!
//! greetd starts `sash-wm --greeter` as its own user on its terminal. In this mode
//! sash-wm:
//!
//! - starts one program, /usr/bin/sash-greeter (the fixed list, programs.rs), with the
//!   greeter role (layer-shell only) and greetd's socket (`GREETD_SOCK`) added to the
//!   clean environment; no sash-shell, no Settings or other app, no recovery terminal,
//!   no autostart (SASH_LOGIN is never set);
//! - turns every keybind off except the VT switch (and quit in debug builds), and
//!   every mouse binding; the debug recorder records no key;
//! - reads and writes no settings: the defaults are used and nothing is saved;
//! - exits when sash-greeter exits with 0 (it does after greetd accepted
//!   `start_session`: greetd starts the session once this process is gone). Any other
//!   exit starts sash-greeter again after the shell's backoff; MAX_STARTS starts
//!   within WINDOW (shell_process.rs) and sash-wm exits with an error, so the console
//!   (or greetd) takes over instead of a blank screen with every key off.

use std::{process::Command, time::Instant};

use smithay::reexports::calloop::{
    channel::{self, Channel, Event, Sender},
    timer::{TimeoutAction, Timer},
};

use crate::{
    programs::{self, Program},
    shell_process::ShellProcess,
    state::Sash,
    trust::{Role, clean_environment},
};

/// A privileged program's exit: its pid and whether it exited with 0.
type Exit = (u32, bool);

/// The variable greetd names its socket in; passed on to sash-greeter only.
pub const GREETD_SOCK: &str = "GREETD_SOCK";

#[derive(Default)]
pub struct Greeter {
    /// sash-greeter's pid while it runs.
    pub pid: Option<u32>,
    /// The backoff and the cap (the shell's values).
    backoff: ShellProcess,
    /// A restart is scheduled.
    pending: bool,
    /// sash-greeter exited with 0: a session starts; sash-wm is stopping.
    pub done: bool,
    /// greetd's socket path, from sash-wm's own environment.
    pub socket: Option<std::ffi::OsString>,
}

impl Sash {
    /// Whether sash-wm runs the login screen.
    pub fn greeter_mode(&self) -> bool {
        self.greeter.is_some()
    }

    /// Enters greeter mode (main.rs, before anything starts): the default settings,
    /// never saved, and sash-greeter's exits told to the loop. `socket` is greetd's
    /// (`GREETD_SOCK`).
    pub fn enter_greeter_mode(&mut self, socket: Option<std::ffi::OsString>) {
        // No settings file: nothing is read, and `save_settings` has no path.
        self.settings.path = None;
        self.settings.values = Default::default();
        for key in crate::settings::KEYS {
            self.apply_setting(key);
        }
        let (exited, events): (Sender<Exit>, Channel<Exit>) = channel::channel();
        let inserted = self.loop_handle.insert_source(events, |event, _, server| {
            if let Event::Msg((pid, success)) = event {
                server.state.greeter_exited(pid, success);
            }
        });
        if let Err(err) = inserted {
            tracing::warn!(%err, "cannot watch the greeter's exit");
        }
        self.trust.exited = Some(exited);
        self.greeter = Some(Greeter {
            socket,
            ..Greeter::default()
        });
        tracing::info!("greeter mode: only sash-greeter starts");
    }

    /// Starts sash-greeter if it is not running. Not installed: sash-wm stops with an
    /// error (nothing else could log anyone in).
    pub fn start_greeter(&mut self) {
        let Some(greeter) = &self.greeter else {
            return;
        };
        if greeter.pid.is_some() || greeter.done {
            return;
        }
        let socket = greeter.socket.clone();
        let Some(path) = programs::find(Program::Greeter) else {
            self.fatal = Some("sash-greeter is not installed (or not root-owned)".into());
            self.loop_signal.stop();
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        if let Some(socket) = socket {
            command.env(GREETD_SOCK, socket);
        }
        match self.spawn_privileged(command, Role::Greeter) {
            Ok(pid) => {
                if let Some(g) = &mut self.greeter {
                    g.pid = Some(pid);
                    g.pending = false;
                    g.backoff.started(pid, Instant::now());
                }
            }
            Err(err) => {
                tracing::error!(%err, "could not start sash-greeter");
                self.greeter_exited(0, false);
            }
        }
    }

    /// A privileged program exited (its pid, and whether with 0).
    pub fn greeter_exited(&mut self, pid: u32, success: bool) {
        let Some(greeter) = &mut self.greeter else {
            return;
        };
        if pid != 0 && greeter.pid != Some(pid) {
            return;
        }
        greeter.pid = None;
        if success {
            // greetd accepted start_session: it starts the session once sash-wm is gone.
            greeter.done = true;
            tracing::info!("sash-greeter finished; stopping for the session");
            self.loop_signal.stop();
            return;
        }
        if greeter.pending {
            return;
        }
        let Some(delay) = greeter.backoff.next_delay(Instant::now()) else {
            self.fatal = Some("sash-greeter keeps exiting".into());
            self.loop_signal.stop();
            return;
        };
        tracing::warn!(
            delay_ms = delay.as_millis() as u64,
            "sash-greeter exited; starting it again"
        );
        greeter.pending = true;
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), |_, _, server| {
                    if let Some(g) = &mut server.state.greeter {
                        g.pending = false;
                    }
                    server.state.start_greeter();
                    TimeoutAction::Drop
                });
        if inserted.is_err()
            && let Some(g) = &mut self.greeter
        {
            g.pending = false;
        }
    }
}

#[cfg(test)]
impl Greeter {
    pub fn note_started_for_tests(&mut self, pid: u32) {
        self.backoff.started(pid, Instant::now());
    }

    pub fn clear_pending_for_tests(&mut self) {
        self.pending = false;
    }
}
