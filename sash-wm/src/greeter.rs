// SPDX-License-Identifier: Apache-2.0

//! `sash-wm --greeter`: the login screen's compositor (owner, 2026-12-16; Sash's own
//! display manager, owner, 2026-12-23; docs/trust.md, "The login screen").
//!
//! The daemon sash-dm (root) starts `sash-wm --greeter --backend drm` as the login
//! screen's user, with one end of a socket pair open and its number in SASH_DM_FD. In
//! this mode sash-wm:
//!
//! - takes that descriptor before anything else runs (`take_daemon_socket`): checked,
//!   close-on-exec at once, the variable removed. sash-wm never reads or writes it;
//! - starts one program, /usr/bin/sash-greeter (the fixed list, programs.rs), with the
//!   greeter role and the descriptor, named by SASH_DM_FD again, on every start; no
//!   sash-shell, no Settings or other app, no recovery terminal, no autostart (SASH_LOGIN
//!   is never set);
//! - turns every keybind off except the VT switch (and quit in debug builds), and
//!   every mouse binding; the debug recorder records no key;
//! - reads and writes no settings file: the defaults are used, and what sash-greeter sets
//!   for the chosen user (`may_set`) lives in memory only. What it sets together is
//!   applied together, once;
//! - exits when sash-greeter exits with 0 (the daemon accepted the login and starts the
//!   session once this process is gone), leaving the display for that session
//!   (`Sash::hand_over_display`). Any other exit starts sash-greeter again after the
//!   shell's backoff; MAX_STARTS starts within WINDOW (shell_process.rs) and sash-wm
//!   exits with an error, so the console takes over instead of a blank screen with
//!   every key off;
//! - with SASH_DM_STAY=1 (sash-dm can start a session while the login screen is still in
//!   front) stays after that exit instead: its last picture is kept, and it starts
//!   nothing, serves no client and gives input to nobody (only the VT switch keys work).
//!   The daemon's socket is shut for sending before anything else: nobody here can say
//!   anything any more, whatever holds a copy. If the picture is still to fade
//!   (farewell.rs) sash-wm keeps it to hear when (whatever arrives means now), and closes
//!   it when that is done; else it closes it at once. It ends on sash-dm's SIGTERM, or
//!   after STAY by itself. sash-dm decides alone what happens meanwhile;
//! - exits, without an error and with the console restored, when the daemon's end
//!   closes: nobody could log in any more.

use std::{
    ffi::OsStr,
    net::Shutdown,
    os::{
        fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    process::Command,
    time::{Duration, Instant},
};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken,
    channel::{self, Channel, Event, Sender},
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use smithay::reexports::wayland_server::backend::DisconnectReason;

use crate::{
    display_mode::{PRIMARY_KEY, per_output_key},
    programs::{self, Program},
    sash_protocols::settings::sash_settings_v1::Refusal,
    shell_process::ShellProcess,
    state::Sash,
    trust::{Role, clean_environment},
};

/// A privileged program's exit: its pid and whether it exited with 0.
type Exit = (u32, bool);

/// The variable naming the inherited descriptor to the daemon: set by sash-dm for
/// sash-wm, and by sash-wm for sash-greeter only.
pub const DAEMON_FD: &str = "SASH_DM_FD";

/// How long sash-greeter has to end by itself once the daemon's end closed.
const DAEMON_GONE_WAIT: Duration = Duration::from_secs(2);

/// Set to 1 by sash-dm: the login screen stays after sash-greeter's exit with 0. Passed
/// on to sash-greeter, which then leaves its picture as it is.
pub const STAY_ENV: &str = "SASH_DM_STAY";

/// The longest the login screen stays once sash-greeter ended (PROPOSAL): more than
/// sash-dm's own deadlines together, so it only counts when sash-dm does not end it.
pub const STAY: Duration = Duration::from_secs(13);

/// The plain settings sash-greeter may set, the chosen user's (owner, 2026-12-22 and
/// 2026-12-23), each with the key it is applied through (`Sash::apply_setting` treats
/// the keys of a group alike, so one call does for all of them).
const KEYS: [(&str, &str); 14] = [
    ("keyboard.layout", "keyboard.layout"),
    ("keyboard.variant", "keyboard.layout"),
    ("keyboard.repeat_delay", "keyboard.repeat_delay"),
    ("keyboard.repeat_rate", "keyboard.repeat_delay"),
    ("cursor.size", "cursor.size"),
    ("pointer.speed", "pointer.speed"),
    ("pointer.acceleration", "pointer.speed"),
    ("pointer.natural_scrolling", "pointer.speed"),
    ("pointer.tap_to_click", "pointer.speed"),
    ("effects.animations", "effects.animations"),
    ("night_light", "night_light"),
    ("night_light.from", "night_light"),
    ("night_light.to", "night_light"),
    ("night_light.warmth", "night_light"),
];

/// The fields of `monitor.<connector>.` sash-greeter may set.
const DISPLAY_FIELDS: [&str; 3] = ["scale", "transform", "position"];

/// Whether sash-greeter may set `key` at all (settings.rs, `may_set`).
pub fn may_set(key: &str) -> bool {
    KEYS.iter().any(|(k, _)| *k == key)
        || key == PRIMARY_KEY
        || per_output_key(key).is_some_and(|(_, field)| DISPLAY_FIELDS.contains(&field))
}

/// main's first step, before any thread or other descriptor exists: the daemon's socket
/// named by SASH_DM_FD, if any. The variable is removed in every mode; outside greeter
/// mode the descriptor is ignored.
pub fn take_daemon_socket(greeter: bool) -> Result<Option<OwnedFd>, String> {
    let Some(value) = std::env::var_os(DAEMON_FD) else {
        return Ok(None);
    };
    // SAFETY: main calls this before it starts any thread.
    unsafe { std::env::remove_var(DAEMON_FD) };
    if !greeter {
        return Ok(None);
    }
    open_daemon_socket(&value).map(Some)
}

/// Whether SASH_DM_STAY asks the login screen to stay (main, before any thread). The
/// variable is removed in every mode, and counts in greeter mode only.
pub fn take_stay(greeter: bool) -> bool {
    let set = std::env::var_os(STAY_ENV).is_some_and(|v| v == "1");
    // SAFETY: main calls this before it starts any thread.
    unsafe { std::env::remove_var(STAY_ENV) };
    greeter && set
}

/// The descriptor `value` names: a plain number above 2 that is an open socket. It is
/// close-on-exec from here on, and owned by the caller.
fn open_daemon_socket(value: &OsStr) -> Result<OwnedFd, String> {
    let number = value
        .to_str()
        .filter(|v| v.len() <= 9 && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|n| *n > 2)
        .ok_or_else(|| format!("{DAEMON_FD} is not a descriptor's number"))?;
    // SAFETY: only looked at with fcntl and fstat, which answer EBADF for a number that
    // is not open.
    let fd = unsafe { BorrowedFd::borrow_raw(number) };
    if fcntl(fd, FcntlArg::F_GETFD).is_err() || !crate::file_chooser::is_socket(fd) {
        return Err(format!("{DAEMON_FD} does not name an open socket"));
    }
    fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))
        .map_err(|err| format!("{DAEMON_FD}: {err}"))?;
    // SAFETY: open (checked above), and inherited: nothing else in this process owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

/// Has the program `command` starts inherit `socket`, its number in SASH_DM_FD. Only the
/// child's copy loses close-on-exec (after the fork), so no other program can get it.
/// `socket` must stay open until the start.
fn pass_socket(command: &mut Command, socket: &OwnedFd) {
    use std::os::unix::process::CommandExt;
    let number = socket.as_raw_fd();
    command.env(DAEMON_FD, number.to_string());
    // SAFETY: fcntl is async-signal-safe and nothing here allocates; the descriptor is
    // open in the child, a copy of sash-wm's.
    unsafe {
        command.pre_exec(move || {
            let fd = BorrowedFd::borrow_raw(number);
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::empty()))?;
            Ok(())
        });
    }
}

#[derive(Default)]
pub struct Greeter {
    /// sash-greeter's pid while it runs.
    pub pid: Option<u32>,
    /// The backoff and the cap (the shell's values).
    backoff: ShellProcess,
    /// A restart is scheduled.
    pending: bool,
    /// sash-greeter exited with 0: a session starts; sash-wm is stopping, or stays.
    pub done: bool,
    /// sash-wm stays after that (SASH_DM_STAY).
    stays: bool,
    /// The login screen has been drawn (`keeps_picture`).
    shown: bool,
    /// The socket to the daemon, for every start of sash-greeter (None: a nested look at
    /// the login screen).
    socket: Option<OwnedFd>,
    /// The watch on its other end (`watch_daemon`), which holds a copy of it.
    watch: Option<RegistrationToken>,
    /// The daemon's end closed: sash-wm is stopping, sash-greeter is not started again.
    daemon_gone: bool,
    /// Settings asked for since the last event loop pass, applied together after it: at
    /// most one value per key.
    asked: Vec<(String, String)>,
    /// How often settings were applied (tests).
    #[cfg(test)]
    pub applied: u32,
    /// sash-wm was told to stop (tests).
    #[cfg(test)]
    pub stopped: bool,
}

impl Greeter {
    pub fn stays(&self) -> bool {
        self.stays
    }
}

impl Sash {
    /// Whether sash-wm runs the login screen.
    pub fn greeter_mode(&self) -> bool {
        self.greeter.is_some()
    }

    /// Enters greeter mode (main.rs, before anything starts): the default settings,
    /// never saved, sash-greeter's exits told to the loop, and the daemon's end watched.
    /// `socket` is the one to the daemon (`take_daemon_socket`).
    pub fn enter_greeter_mode(&mut self, socket: Option<OwnedFd>) {
        // No settings file: nothing is read, and `save_settings` has no path.
        self.settings.path = None;
        self.settings.values = Default::default();
        self.apply_every_setting();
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
        let watch = socket.as_ref().and_then(|s| self.watch_daemon(s));
        self.greeter = Some(Greeter {
            socket,
            watch,
            ..Greeter::default()
        });
        tracing::info!("greeter mode: only sash-greeter starts");
    }

    /// The login screen stays after sash-greeter's exit with 0 (main.rs, SASH_DM_STAY).
    pub fn login_screen_stays(&mut self) {
        if let Some(greeter) = &mut self.greeter {
            greeter.stays = true;
        }
    }

    /// The login is over and sash-wm only stays: nothing is drawn, started or served any
    /// more, and no input reaches anything.
    pub fn login_is_over(&self) -> bool {
        self.greeter.as_ref().is_some_and(|g| g.done && g.stays)
    }

    /// Asked before every frame on the hardware: whether what is on the display is to be
    /// kept as it is instead. So it is once the login is over, unless it fades just then
    /// (farewell.rs; `farewell_draws` says where), and, in a login screen that
    /// will stay, while the surfaces it has shown are gone (sash-greeter is ending, or
    /// being started again).
    pub fn keeps_picture(&mut self) -> bool {
        let over = self.login_is_over();
        let there = self.layers.entries.iter().any(|e| e.mapped.is_some());
        let Some(greeter) = &mut self.greeter else {
            return false;
        };
        greeter.shown |= there;
        if over {
            return !self.farewell.get_mut().is_told();
        }
        greeter.stays && greeter.shown && !there
    }

    /// Watches for the daemon's end closing, and for nothing else: what crosses the
    /// socket is sash-greeter's.
    fn watch_daemon(&mut self, socket: &OwnedFd) -> Option<RegistrationToken> {
        let watched = socket.try_clone().map_err(|err| err.to_string());
        let inserted = watched.and_then(|copy| {
            // With no interest epoll still reports a hang-up.
            let source = Generic::new(copy, Interest::EMPTY, Mode::Level);
            self.loop_handle
                .insert_source(source, |_, _, server| {
                    server.state.daemon_gone();
                    Ok(PostAction::Remove)
                })
                .map_err(|err| err.to_string())
        });
        inserted
            .inspect_err(|err| tracing::warn!(err, "cannot watch the display manager's socket"))
            .ok()
    }

    /// The daemon's end closed: sash-greeter sees it too and ends; sash-wm stops with it,
    /// or by itself after DAEMON_GONE_WAIT.
    fn daemon_gone(&mut self) {
        let Some(greeter) = &mut self.greeter else {
            return;
        };
        if greeter.done || greeter.daemon_gone {
            return;
        }
        tracing::info!("the display manager closed its socket; stopping");
        greeter.daemon_gone = true;
        let waiting = greeter.pid.is_some()
            && self
                .loop_handle
                .insert_source(Timer::from_duration(DAEMON_GONE_WAIT), |_, _, server| {
                    server.state.stop_greeter_mode();
                    TimeoutAction::Drop
                })
                .is_ok();
        if !waiting {
            self.stop_greeter_mode();
        }
    }

    /// Ends the event loop.
    pub fn stop_greeter_mode(&mut self) {
        #[cfg(test)]
        if let Some(greeter) = &mut self.greeter {
            greeter.stopped = true;
        }
        self.loop_signal.stop();
    }

    /// Whether sash-wm leaves for the session about to start (main.rs, once the event
    /// loop ended): sash-greeter exited with 0 and nothing went wrong.
    pub fn hands_over(&self) -> bool {
        self.fatal.is_none() && self.greeter.as_ref().is_some_and(|g| g.done)
    }

    /// Starts sash-greeter if it is not running, with the default settings again (a
    /// restart: nobody is chosen yet). Not installed: sash-wm stops with an
    /// error (nothing else could log anyone in).
    pub fn start_greeter(&mut self) {
        let Some(greeter) = &self.greeter else {
            return;
        };
        if greeter.pid.is_some() || greeter.done || greeter.daemon_gone {
            return;
        }
        self.forget_greeter_settings();
        #[cfg(test)]
        if self.trust.fake_starts {
            let pid = self.trust.fake_start(Role::Greeter);
            self.greeter_started(Ok(pid));
            return;
        }
        let Some(path) = programs::find(Program::Greeter) else {
            self.fatal = Some("sash-greeter is not installed (or not root-owned)".into());
            self.stop_greeter_mode();
            return;
        };
        let mut command = Command::new(path);
        clean_environment(&mut command);
        self.spawn_greeter(command);
    }

    /// Starts `command` as sash-greeter: its role, and the daemon's socket. Separate so
    /// a test can start a stand-in program through the real path.
    pub(crate) fn spawn_greeter(&mut self, mut command: Command) {
        if let Some(socket) = self.greeter.as_ref().and_then(|g| g.socket.as_ref()) {
            pass_socket(&mut command, socket);
        }
        if self.greeter.as_ref().is_some_and(|g| g.stays) {
            command.env(STAY_ENV, "1");
        }
        let started = self.spawn_privileged(command, Role::Greeter);
        self.greeter_started(started);
    }

    fn greeter_started(&mut self, started: std::io::Result<u32>) {
        match started {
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
            // The daemon accepted the login and starts the session.
            greeter.done = true;
            if greeter.stays {
                self.stay();
                return;
            }
            tracing::info!("sash-greeter finished; stopping for the session");
            self.stop_greeter_mode();
            return;
        }
        // Its next one draws its own end.
        *self.farewell.get_mut() = Default::default();
        if greeter.daemon_gone {
            self.stop_greeter_mode();
            return;
        }
        if greeter.pending {
            return;
        }
        let Some(delay) = greeter.backoff.next_delay(Instant::now()) else {
            self.fatal = Some("sash-greeter keeps exiting".into());
            self.stop_greeter_mode();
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

/// The login screen stays until sash-dm ends it (owner, 2026-12-23).
impl Sash {
    /// sash-greeter exited with 0: the daemon's socket is shut for sending, for every copy
    /// there is (how sash-dm sees that nobody here can talk to it any more), every client
    /// goes and none is taken again, and STAY starts.
    fn stay(&mut self) {
        tracing::info!("sash-greeter finished; the login screen stays until it is ended");
        if let Some(greeter) = &mut self.greeter {
            greeter.asked.clear();
            if let Some(watch) = greeter.watch.take() {
                self.loop_handle.remove(watch);
            }
            let socket = greeter.socket.take().map(UnixStream::from);
            let shut = socket.filter(|s| s.shutdown(Shutdown::Write).is_ok());
            match shut.filter(|_| self.farewell.get_mut().is_kept()) {
                Some(socket) => self.hear_daemon(socket),
                None => self.end_farewell(),
            }
        }
        // After this pass of the event loop, so a connection accepted in it goes too.
        self.loop_handle.insert_idle(|server| {
            server.connections.limit = 0;
            let backend = server.display.handle().backend_handle();
            let mut clients = Vec::new();
            backend.with_all_clients(|id| clients.push(id));
            for id in clients {
                backend.kill_client(id.clone(), DisconnectReason::ConnectionClosed);
                // Its connection is closed now, not at some later client's request (there
                // is none any more).
                let _ = server
                    .display
                    .backend()
                    .dispatch_single_client(&mut server.state, id);
            }
        });
        let ends = self
            .loop_handle
            .insert_source(Timer::from_duration(STAY), |_, _, server| {
                tracing::warn!("nobody ended the login screen; stopping");
                server.state.stop_greeter_mode();
                TimeoutAction::Drop
            });
        if let Err(err) = ends {
            // Never without an end.
            tracing::warn!(%err, "no timer for the login screen's end; stopping now");
            self.stop_greeter_mode();
        }
    }
}

/// The word to fade (farewell.rs).
impl Sash {
    /// Waits for anything at all to come over `socket`, its end too; the source holds the
    /// only copy.
    fn hear_daemon(&mut self, socket: UnixStream) {
        let source = Generic::new(socket, Interest::READ, Mode::OneShot);
        let heard = self.loop_handle.insert_source(source, |_, _, server| {
            if server.state.say_farewell() {
                // Kept, not read and not looked at again: closing it says that it is done.
                return Ok(PostAction::Continue);
            }
            if let Some(greeter) = &mut server.state.greeter {
                greeter.watch = None;
            }
            Ok(PostAction::Remove)
        });
        match (heard, &mut self.greeter) {
            (Ok(token), Some(greeter)) => greeter.watch = Some(token),
            (heard, _) => {
                if let Err(err) = heard {
                    tracing::warn!(%err, "cannot wait for the display manager's word");
                }
                self.end_farewell();
            }
        }
    }

    /// Closes the last copy of the daemon's socket.
    pub fn hang_up_on_daemon(&mut self) {
        if let Some(watch) = self.greeter.as_mut().and_then(|g| g.watch.take()) {
            self.loop_handle.remove(watch);
        }
    }
}

/// The chosen user's settings (owner, 2026-12-23): in memory only, back to the defaults
/// when another user is chosen.
impl Sash {
    /// sash-greeter sets `key` (one `may_set` allows). Checked now as from Settings;
    /// applied after this event loop pass with everything else it sent, so several keys
    /// give one layout update. Only a connected real display's keys are taken. An empty
    /// `position` or `monitors.primary` is "none chosen", the default arrangement.
    pub fn greeter_set(&mut self, key: &str, value: &str) -> Result<(), Refusal> {
        if self.greeter.is_none() {
            return Err(Refusal::ReadOnly);
        }
        if key == PRIMARY_KEY {
            if !value.is_empty() && !self.is_real_display(value) {
                return Err(Refusal::InvalidValue);
            }
        } else if let Some((name, field)) = per_output_key(key) {
            if !self.is_real_display(name) {
                return Err(Refusal::UnknownKey);
            }
            let valid = match field {
                "scale" => crate::display_mode::parse_scale(value).is_some(),
                "transform" => crate::display_mode::parse_transform(value).is_some(),
                "position" => value.is_empty() || crate::monitors::parse_position(value).is_some(),
                _ => false,
            };
            if !valid {
                return Err(Refusal::InvalidValue);
            }
        } else {
            self.settings.values.clone().set(key, value)?;
        }
        let greeter = self.greeter.as_mut().expect("checked above");
        if greeter.asked.is_empty() {
            self.loop_handle
                .insert_idle(|server| server.state.apply_greeter_settings());
        }
        greeter.asked.retain(|(k, _)| k != key);
        greeter.asked.push((key.into(), value.into()));
        Ok(())
    }

    /// Whether `name` is a connected display of the DRM backend.
    fn is_real_display(&self, name: &str) -> bool {
        self.monitor.is_saved(name) && self.windows.index_named(name).is_some()
    }

    fn apply_greeter_settings(&mut self) {
        let Some(greeter) = &mut self.greeter else {
            return;
        };
        let asked = std::mem::take(&mut greeter.asked);
        if asked.is_empty() {
            return;
        }
        #[cfg(test)]
        {
            greeter.applied += 1;
        }
        let mut displays = false;
        for (key, value) in &asked {
            if key == PRIMARY_KEY {
                self.settings.values.monitors_primary = value.clone();
                displays = true;
            } else if let Some((name, field)) = per_output_key(key) {
                // Unplugged since it was asked for: nothing to do.
                if self.is_real_display(name)
                    && let Some(saved) = self.settings.values.monitor_output_mut(name)
                {
                    match field {
                        "scale" => saved.scale = value.clone(),
                        "transform" => saved.transform = value.clone(),
                        _ => saved.position = value.clone(),
                    }
                    displays = true;
                }
            } else {
                // Checked in `greeter_set`.
                let _ = self.settings.values.set(key, value);
            }
        }
        if displays {
            self.apply_kept_displays();
        }
        self.apply_greeter_groups(|key| asked.iter().any(|(k, _)| k == key));
        tracing::info!(keys = asked.len(), "the chosen user's settings applied");
        let pairs: Vec<(String, String)> = asked
            .into_iter()
            .map(|(key, _)| {
                let value = self.settings.values.get(&key);
                let value = value.unwrap_or_else(|| self.monitor_value(&key));
                (key, value)
            })
            .collect();
        self.broadcast_settings(&pairs);
    }

    /// Makes sash-wm follow the plain settings `changed` names, each group once.
    fn apply_greeter_groups(&mut self, changed: impl Fn(&str) -> bool) {
        let mut groups: Vec<&str> = Vec::new();
        for (key, group) in KEYS {
            if changed(key) && !groups.contains(&group) {
                groups.push(group);
            }
        }
        for group in groups {
            self.apply_setting(group);
        }
    }

    /// Back to the defaults (sash-greeter starts again).
    fn forget_greeter_settings(&mut self) {
        if let Some(greeter) = &mut self.greeter {
            greeter.asked.clear();
        }
        let defaults = crate::settings::Settings::default();
        if self.settings.values == defaults {
            return;
        }
        self.settings.values = defaults;
        self.apply_kept_displays();
        self.apply_greeter_groups(|_| true);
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

#[cfg(test)]
mod tests {
    use std::os::{
        fd::{AsRawFd, IntoRawFd},
        unix::net::UnixStream,
    };

    use super::*;

    /// SASH_DM_FD: a plain number above 2 that is an open socket; close-on-exec once
    /// taken. Anything else is refused and left alone.
    #[test]
    fn the_daemons_descriptor_is_checked() {
        let open = |value: &str| open_daemon_socket(OsStr::new(value));
        for bad in [
            "",
            "0",
            "1",
            "2",
            "-1",
            "+9",
            " 9",
            "9 ",
            "9x",
            "x",
            "99999999999",
        ] {
            assert!(open(bad).is_err(), "{bad:?}");
        }
        assert!(open("999999999").is_err(), "not open");
        let file = std::fs::File::open("/dev/null").expect("a file");
        assert!(open(&file.as_raw_fd().to_string()).is_err(), "not a socket");
        assert!(file.metadata().is_ok(), "a refused descriptor stays open");

        let (ours, _theirs) = UnixStream::pair().expect("a pair");
        fcntl(&ours, FcntlArg::F_SETFD(FdFlag::empty())).expect("inheritable");
        let number = ours.into_raw_fd();
        let taken = open(&number.to_string()).expect("taken");
        assert_eq!(taken.as_raw_fd(), number);
        let flags = fcntl(&taken, FcntlArg::F_GETFD).expect("flags");
        assert!(FdFlag::from_bits_retain(flags).contains(FdFlag::FD_CLOEXEC));
    }

    #[test]
    fn what_the_login_screen_may_set() {
        for key in [
            "keyboard.layout",
            "keyboard.variant",
            "keyboard.repeat_delay",
            "keyboard.repeat_rate",
            "cursor.size",
            "pointer.speed",
            "pointer.acceleration",
            "pointer.natural_scrolling",
            "pointer.tap_to_click",
            "effects.animations",
            "night_light",
            "night_light.from",
            "night_light.to",
            "night_light.warmth",
            "monitors.primary",
            "monitor.DP-1.scale",
            "monitor.DP-1.transform",
            "monitor.DP-1.position",
        ] {
            assert!(may_set(key), "{key}");
        }
        let allowed = crate::settings::KEYS.iter().filter(|k| may_set(k)).count();
        assert_eq!(allowed, KEYS.len(), "no other stored setting");
        for key in [
            "monitors",
            "monitor.trial",
            "monitor.identify",
            "monitor.scale",
            "monitor.DP-1.try",
            "monitor.DP-1.mode",
            "monitor.DP-1.default_mode",
            "monitor.DP-1.dock_position",
            "monitor.DP-1.brightness",
            "monitor.DP-1.brightness_via",
            "monitor.brightness_read",
            "monitor.D.P.scale",
            "notifications.dnd",
            "settings.page",
            "calendar.day",
            "dock.pin",
            "",
        ] {
            assert!(!may_set(key), "{key}");
        }
    }
}
