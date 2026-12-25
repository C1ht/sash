// SPDX-License-Identifier: Apache-2.0

//! sash-wm starts sash-shell and keeps it running (owner, after M16: a restart with a
//! backoff and a cap, and a recovery keybind; values proposed with E6, here).
//!
//! - Started from the fixed program list (programs.rs) with the shell's privileged
//!   connection and a clean environment.
//! - When its connection closes, it is started again after RESTART_DELAYS (0.5 s, 1 s,
//!   2 s, 4 s, then 4 s), unless it was started MAX_STARTS times within WINDOW: then
//!   sash-wm stops trying and logs it. The windows keep working; mod+Return still
//!   opens a terminal.
//! - mod+Shift+Return starts it again by hand and clears the count.
//! - Its first start in a session on the DRM backend (a login) has SASH_LOGIN=1 in its
//!   environment, so it starts the XDG autostart entries once (owner, 2026-12-13); a
//!   restart, a nested run and the tests never have it.

use std::{
    collections::VecDeque,
    process::Command,
    time::{Duration, Instant},
};

use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{
    programs::{self, Program},
    state::Sash,
    trust::{Role, clean_environment},
};

/// Waits before each restart, in order; the last repeats.
pub const RESTART_DELAYS: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// At most this many starts within WINDOW; beyond it sash-wm gives up until the
/// recovery keybind.
pub const MAX_STARTS: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(60);
/// Set to 1 for the shell's login start only.
pub const LOGIN_VARIABLE: &str = "SASH_LOGIN";
/// Set to 1 for the shell's login start when sash-dm hands the login screen over: the shell
/// draws the login screen's last picture once more, and it rises off the desktop (arrival.rs).
pub const ARRIVAL_VARIABLE: &str = "SASH_ARRIVAL";
/// Set to 1 on every start while sash-wm runs its own session (DRM): the shell then
/// registers the session's polkit agent. Never nested, where the session is another
/// desktop's (docs/polkit-investigation.md).
pub const OWN_SESSION_VARIABLE: &str = "SASH_OWN_SESSION";

#[derive(Default)]
pub struct ShellProcess {
    /// The shell's pid while it runs.
    pub pid: Option<u32>,
    /// When it was started, the most recent last (within WINDOW).
    starts: VecDeque<Instant>,
    /// A restart is scheduled.
    pending: bool,
    /// Too many starts: no more restarts until the keybind.
    pub gave_up: bool,
    /// The next start is the session's login start (main.rs: DRM only); taken by it.
    pub login: bool,
    /// sash-wm runs the session (main.rs: DRM only); kept for every start.
    pub own_session: bool,
    /// The session's log, for the shell's stderr (session_log.rs; main.rs: DRM only).
    pub log: Option<crate::session_log::Handle>,
}

impl ShellProcess {
    /// The delay before the next restart, or None when the cap is reached.
    pub fn next_delay(&mut self, now: Instant) -> Option<Duration> {
        while self
            .starts
            .front()
            .is_some_and(|t| now.duration_since(*t) > WINDOW)
        {
            self.starts.pop_front();
        }
        if self.starts.len() >= MAX_STARTS {
            return None;
        }
        let index = self
            .starts
            .len()
            .saturating_sub(1)
            .min(RESTART_DELAYS.len() - 1);
        Some(RESTART_DELAYS[index])
    }

    /// The delay before the next restart. While the session is locked the shell is the
    /// lock screen: no cap, the longest wait (owner, 2026-12-14).
    pub fn restart_delay(&mut self, now: Instant, locked: bool) -> Option<Duration> {
        self.next_delay(now)
            .or_else(|| locked.then_some(RESTART_DELAYS[RESTART_DELAYS.len() - 1]))
    }

    pub(crate) fn started(&mut self, pid: u32, now: Instant) {
        self.pid = Some(pid);
        self.starts.push_back(now);
        self.pending = false;
    }
}

impl Sash {
    /// Starts sash-shell if it is not running and installed.
    pub fn start_shell(&mut self) {
        if self.shell_process.pid.is_some() {
            return;
        }
        let Some(path) = programs::find(Program::Shell) else {
            tracing::warn!("sash-shell is not installed (or not root-owned): no dock");
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        // The shell's stderr goes where sash-wm logs (its stdout): a display manager
        // may send stderr elsewhere (ly sends it to the VT), and the shell's stall
        // watchdog and errors belong in the session log (stability fixes, 2026-12-17).
        // With the session's own log it goes through a pipe to both.
        let kept = self
            .shell_process
            .log
            .as_ref()
            .and_then(|log| log.child_stderr().ok());
        if let Some(log) = kept.or_else(|| {
            std::os::fd::AsFd::as_fd(&std::io::stdout())
                .try_clone_to_owned()
                .ok()
        }) {
            command.stderr(log);
        }
        for variable in self.login_variables() {
            command.env(variable, "1");
        }
        if self.shell_process.own_session {
            command.env(OWN_SESSION_VARIABLE, "1");
        }
        match self.spawn_privileged(command, Role::Shell) {
            Ok(pid) => self.shell_process.started(pid, Instant::now()),
            Err(err) => tracing::warn!(%err, "could not start sash-shell"),
        }
    }

    /// What the shell is told on this start: that it is the login's, and that it draws the
    /// login screen's picture once more.
    pub(crate) fn login_variables(&mut self) -> Vec<&'static str> {
        if !std::mem::take(&mut self.shell_process.login) {
            return Vec::new();
        }
        let mut out = vec![LOGIN_VARIABLE];
        if self.arrival.get_mut().is_open() {
            out.push(ARRIVAL_VARIABLE);
        }
        out
    }

    /// The shell's connection closed: start it again after the backoff, or give up.
    pub fn shell_closed(&mut self, pid: u32) {
        if self.shell_process.pid != Some(pid) {
            return;
        }
        self.shell_process.pid = None;
        // The next one is not told to draw it.
        self.arrival.get_mut().stop_waiting();
        self.brightness_shell_gone();
        if self.shell_process.pending || self.shell_process.gave_up {
            return;
        }
        let locked = self.session_lock.active();
        let Some(delay) = self.shell_process.restart_delay(Instant::now(), locked) else {
            self.shell_process.gave_up = true;
            tracing::error!(
                starts = MAX_STARTS,
                window_s = WINDOW.as_secs(),
                "sash-shell keeps exiting; not restarting it (mod+Shift+Return tries again)"
            );
            return;
        };
        tracing::warn!(
            delay_ms = delay.as_millis() as u64,
            "sash-shell exited; restarting it"
        );
        self.shell_process.pending = true;
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), |_, _, server| {
                    server.state.shell_process.pending = false;
                    server.state.start_shell();
                    TimeoutAction::Drop
                });
        if inserted.is_err() {
            self.shell_process.pending = false;
        }
    }

    /// mod+Shift+Return: start the shell again, clearing the count.
    pub fn restart_shell_by_hand(&mut self) {
        self.shell_process.gave_up = false;
        self.shell_process.starts.clear();
        tracing::info!("sash-shell started again by its keybind");
        self.start_shell();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_and_cap() {
        let mut p = ShellProcess::default();
        let t0 = Instant::now();
        let mut delays = Vec::new();
        for i in 0..MAX_STARTS {
            p.started(1, t0 + Duration::from_secs(i as u64));
            delays.push(p.next_delay(t0 + Duration::from_secs(i as u64)));
        }
        assert_eq!(
            delays,
            vec![
                Some(Duration::from_millis(500)),
                Some(Duration::from_secs(1)),
                Some(Duration::from_secs(2)),
                Some(Duration::from_secs(4)),
                None,
            ]
        );
        // A minute later the old starts no longer count.
        assert_eq!(
            p.next_delay(t0 + Duration::from_secs(4) + WINDOW + Duration::from_secs(1)),
            Some(Duration::from_millis(500))
        );
    }

    /// While locked the cap does not apply: the shell is the lock screen; the backoff
    /// stays at its longest, so a shell that crashes at once does not spin.
    #[test]
    fn no_cap_while_locked() {
        let mut p = ShellProcess::default();
        let t0 = Instant::now();
        for i in 0..MAX_STARTS * 3 {
            p.started(1, t0 + Duration::from_secs(i as u64));
        }
        let now = t0 + Duration::from_secs(MAX_STARTS as u64 * 3);
        assert_eq!(p.restart_delay(now, false), None);
        assert_eq!(p.restart_delay(now, true), Some(Duration::from_secs(4)));
    }
}
