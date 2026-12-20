// SPDX-License-Identifier: Apache-2.0

//! The screen reader (owner, 2026-12-20, "Accessibility"; docs/accessibility-investigation.md,
//! step A2): starting Orca and the keys it asks for.
//!
//! - `accessibility.screen_reader` (settings.rs) on: sash-wm starts /usr/bin/orca from the
//!   fixed list (programs.rs), unprivileged like the recovery terminal: the clean
//!   environment, its own session, WAYLAND_DISPLAY only. Only while sash-wm runs the
//!   session (DRM) or in tests: a nested run never starts it (it would join the host's
//!   bus). Off: it is stopped by its own pidfd (SIGTERM, then SIGKILL after STOP_GRACE).
//!   If it exits while wanted it is started again after RESTART_DELAYS, at most MAX_STARTS
//!   times within WINDOW; then sash-wm gives up until the setting is turned on again or
//!   the keybind is pressed. Super+Alt+S (keybinds.rs) flips the setting, also while the
//!   session is locked.
//! - The shell is handed the process's pidfd (sash_shell_v1 version 23,
//!   `screen_reader_process`) and serves org.freedesktop.a11y.KeyboardMonitor on the
//!   session bus to that process only; it mirrors what Orca asked for with
//!   `set_screen_reader_keys` (`KeyMonitor` here). sash-wm decides per key, at once, what
//!   to hold back and sends the keys to the shell (`screen_reader_key`).
//! - Keys that type a character are never sent while the session is locked or a
//!   first-party password field has the keyboard (sash_settings_v1 `set_secure_input`).
//! - Nothing of this path is logged or recorded but counts (no keysym, no grab set).

use std::{
    collections::VecDeque,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::Command,
    time::{Duration, Instant},
};

use smithay::reexports::{
    calloop::{
        channel::{self, Channel, Event, Sender},
        timer::{TimeoutAction, Timer},
    },
    wayland_server::{Resource, backend::ClientId},
};

use crate::{
    programs::{self, Program},
    sash_protocols::shell::sash_shell_v1::SashShellV1,
    state::Sash,
};

/// Waits before each restart, in order; the last repeats (as the shell's, proposed).
pub const RESTART_DELAYS: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// At most this many starts within WINDOW; then sash-wm gives up until it is turned on
/// again.
pub const MAX_STARTS: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(60);
/// After SIGTERM, how long it may take to exit before SIGKILL.
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// The grab set's caps: held-back modifier keysyms and keystrokes.
pub const MAX_GRAB_MODIFIERS: usize = 16;
pub const MAX_GRAB_KEYSTROKES: usize = 256;
/// Key events sent to the shell at most, per second (sliding); beyond, dropped and counted.
pub const MAX_KEYS_PER_SECOND: usize = 200;
/// The first version of sash_shell_v1 with the screen reader.
pub const SHELL_VERSION: u32 = 23;
/// The read-only key saying whether /usr/bin/orca is there (settings.rs sends it).
pub const AVAILABLE_KEY: &str = "accessibility.screen_reader.available";

/// X modifier mask bits, as AT-SPI and the KeyEvent signal use them.
pub mod mask {
    pub const SHIFT: u32 = 1;
    pub const LOCK: u32 = 2;
    pub const CONTROL: u32 = 4;
    pub const MOD1: u32 = 8;
    pub const MOD2: u32 = 16;
    pub const MOD4: u32 = 64;
}

/// One key, as the key handler sees it.
#[derive(Clone, Copy)]
pub struct Key {
    /// The XKB keycode (evdev + 8).
    pub code: u32,
    /// The keysym at the current level.
    pub sym: u32,
    /// The keysym without Shift and the like (the keybind table's).
    pub raw_sym: u32,
    /// The X modifier mask.
    pub state: u32,
    /// The character the key types; 0: none.
    pub unichar: u32,
    pub released: bool,
    pub time_msec: u32,
}

impl Key {
    /// Whether it types something: a character that is not a control character (Tab,
    /// Enter, Backspace and Escape type nothing here).
    pub fn printable(&self) -> bool {
        char::from_u32(self.unichar).is_some_and(|c| !c.is_control())
    }
}

/// What to do with one key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// Not for anyone else: no keybind, no client.
    pub withhold: bool,
    /// Sent to the shell for the screen reader.
    pub send: bool,
}

/// What the verified screen reader asked for (the shell's mirror), and the per-key state.
#[derive(Default)]
pub struct KeyMonitor {
    pub watch: bool,
    pub grab_all: bool,
    modifiers: Vec<u32>,
    keystrokes: Vec<(u32, u32)>,
    /// Keys whose press was held back: their release is held back too.
    withheld: Vec<u32>,
    /// Held-back modifier keys down now (keycodes): every other key is held back.
    modifiers_down: Vec<u32>,
    /// The last press of a held-back modifier: its keysym and time (a second press
    /// within the repeat delay passes).
    last_modifier: Option<(u32, u32)>,
    /// When the last keys were sent (ms), for the rate cap.
    sent: VecDeque<u32>,
    /// Keys not sent for the rate cap (counted only).
    pub dropped: u64,
}

impl KeyMonitor {
    /// Whether anything is asked for.
    pub fn active(&self) -> bool {
        self.watch || self.grab_all || !self.modifiers.is_empty() || !self.keystrokes.is_empty()
    }

    /// The shell's mirror (`set_screen_reader_keys`): the arrays as sent, capped.
    pub fn set(&mut self, watch: bool, grab_all: bool, modifiers: &[u8], keystrokes: &[u8]) {
        self.watch = watch;
        self.grab_all = grab_all;
        self.modifiers = words(modifiers)
            .map(|w| w.take(MAX_GRAB_MODIFIERS).collect())
            .unwrap_or_default();
        self.keystrokes = words(keystrokes)
            .filter(|w| w.len().is_multiple_of(2))
            .map(|w| {
                let all: Vec<u32> = w.collect();
                all.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|[k, m]| (*k, *m))
                    .take(MAX_GRAB_KEYSTROKES)
                    .collect()
            })
            .unwrap_or_default();
        if self.modifiers.is_empty() {
            self.modifiers_down.clear();
            self.last_modifier = None;
        }
    }

    /// Forgets what was asked for (the screen reader or the shell went). Keys held back
    /// now keep their release held back.
    pub fn clear(&mut self) {
        self.watch = false;
        self.grab_all = false;
        self.modifiers.clear();
        self.keystrokes.clear();
        self.modifiers_down.clear();
        self.last_modifier = None;
    }

    #[cfg(test)]
    pub fn grab_counts(&self) -> (usize, usize) {
        (self.modifiers.len(), self.keystrokes.len())
    }

    /// Decides one key. `secure`: locked, or a first-party password field has the
    /// keyboard: keys that type are neither sent nor matched (held back only while a
    /// held-back modifier is down). `may_withhold`: false for the keys that come first
    /// (the VT switch, quit, the recovery keys, the screen reader's toggle).
    pub fn decide(
        &mut self,
        key: &Key,
        secure: bool,
        may_withhold: bool,
        repeat_ms: u32,
    ) -> Decision {
        let quiet = secure && key.printable();
        if key.released {
            if let Some(i) = self.modifiers_down.iter().position(|c| *c == key.code) {
                self.modifiers_down.swap_remove(i);
            }
            let withhold = match self.withheld.iter().position(|c| *c == key.code) {
                Some(i) => {
                    self.withheld.swap_remove(i);
                    true
                }
                None => false,
            };
            let send = self.active() && !quiet && self.rate_ok(key.time_msec);
            return Decision { withhold, send };
        }
        if !self.active() {
            return Decision::default();
        }
        let is_modifier =
            self.modifiers.contains(&key.sym) || self.modifiers.contains(&key.raw_sym);
        let mut withhold = if is_modifier {
            let again = self.last_modifier.is_some_and(|(sym, at)| {
                sym == key.sym && key.time_msec.wrapping_sub(at) <= repeat_ms
            });
            if again {
                // Pressed twice: the second press is the key's own (Caps Lock, Insert).
                self.last_modifier = None;
                false
            } else {
                self.last_modifier = Some((key.sym, key.time_msec));
                true
            }
        } else {
            self.last_modifier = None;
            let lone_mask = key.state & !(mask::LOCK | mask::MOD2);
            let stroke = self.keystrokes.iter().any(|(sym, mods)| {
                (*sym == key.sym || *sym == key.raw_sym)
                    && (*mods & !(mask::LOCK | mask::MOD2)) == lone_mask
            });
            if quiet {
                // A typed character while secure: only kept from the field while the
                // screen reader's modifier is down (a command was meant).
                !self.modifiers_down.is_empty()
            } else {
                self.grab_all || !self.modifiers_down.is_empty() || stroke
            }
        };
        if !may_withhold {
            withhold = false;
        }
        if withhold {
            self.withheld.push(key.code);
            if is_modifier {
                self.modifiers_down.push(key.code);
            }
        }
        let send = !quiet && self.rate_ok(key.time_msec);
        Decision { withhold, send }
    }

    /// The rate cap: true when one more key may be sent now.
    fn rate_ok(&mut self, now: u32) -> bool {
        while self
            .sent
            .front()
            .is_some_and(|t| now.wrapping_sub(*t) >= 1000)
        {
            self.sent.pop_front();
        }
        if self.sent.len() >= MAX_KEYS_PER_SECOND {
            self.dropped += 1;
            return false;
        }
        self.sent.push_back(now);
        true
    }
}

/// An array of native-endian u32 words, or None when its length is not a multiple of 4.
fn words(bytes: &[u8]) -> Option<impl ExactSizeIterator<Item = u32> + '_> {
    bytes.len().is_multiple_of(4).then(|| {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_ne_bytes(*c))
    })
}

/// The running screen reader.
struct Running {
    pid: u32,
    pidfd: OwnedFd,
    /// Stopping (SIGTERM sent): its exit is not restarted.
    stopping: bool,
}

#[derive(Default)]
pub struct ScreenReader {
    running: Option<Running>,
    starts: VecDeque<Instant>,
    /// A restart is scheduled.
    pending: bool,
    /// Too many starts: none until it is turned on again.
    pub gave_up: bool,
    /// sash-wm may start it: it runs the session (main.rs: DRM), or a test.
    pub allowed: bool,
    /// Where the reaper thread tells an exit (its pid).
    exits: Option<Sender<u32>>,
    /// What the verified screen reader asked for, and the shell object that said so.
    pub keys: KeyMonitor,
    pub keys_from: Option<SashShellV1>,
    /// Clients whose password field has the keyboard (sash_settings_v1 set_secure_input).
    pub secure_clients: Vec<ClientId>,
    /// Tests: the program started instead of the fixed list's (a stand-in).
    #[cfg(test)]
    pub test_program: Option<(std::path::PathBuf, Vec<String>)>,
}

impl ScreenReader {
    /// The delay before the next start, or None when the cap is reached.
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

    /// The screen reader's pid while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.pid)
    }

    /// Its pidfd while it runs.
    pub fn pidfd(&self) -> Option<&OwnedFd> {
        self.running.as_ref().map(|r| &r.pidfd)
    }

    /// Whether the program can be started (installed, root-owned).
    pub fn available(&self) -> bool {
        #[cfg(test)]
        if self.test_program.is_some() {
            return true;
        }
        programs::find(Program::ScreenReader).is_some()
    }
}

/// pidfd_open(2) and pidfd_send_signal(2) (std has no stable pidfd; the syscall numbers
/// are the same on every architecture Linux unified them on: x86_64, aarch64, riscv64).
const SYS_PIDFD_SEND_SIGNAL: i64 = 424;
const SYS_PIDFD_OPEN: i64 = 434;
const SIGTERM: i64 = 15;
const SIGKILL: i64 = 9;

unsafe extern "C" {
    fn syscall(number: i64, ...) -> i64;
}

/// A pidfd for `pid` (our own child, not reaped yet: the pid cannot be reused).
fn pidfd_open(pid: u32) -> std::io::Result<OwnedFd> {
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let fd = unsafe { syscall(SYS_PIDFD_OPEN, i64::from(pid), 0i64) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a new descriptor this process owns from here on.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

/// Sends `signal` to the process `pidfd` names (never another that took its pid).
fn pidfd_signal(pidfd: &OwnedFd, signal: i64) -> bool {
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

impl Sash {
    /// Listens for the screen reader's exits (once, at startup).
    pub fn watch_screen_reader(&mut self) {
        let (exits, events): (Sender<u32>, Channel<u32>) = channel::channel();
        let inserted = self.loop_handle.insert_source(events, |event, _, server| {
            if let Event::Msg(pid) = event {
                server.state.screen_reader_exited(pid);
            }
        });
        match inserted {
            Ok(_) => self.screen_reader.exits = Some(exits),
            Err(err) => tracing::warn!(%err, "cannot watch the screen reader"),
        }
    }

    /// Whether the screen reader should run now.
    fn screen_reader_wanted(&self) -> bool {
        self.settings.values.screen_reader && self.screen_reader.allowed && !self.greeter_mode()
    }

    /// Starts or stops the screen reader as the setting says (the setting changed, the
    /// session started, the shell bound).
    pub fn sync_screen_reader(&mut self) {
        if self.screen_reader_wanted() {
            if self.screen_reader.running.is_none() && !self.screen_reader.pending {
                self.screen_reader.gave_up = false;
                self.screen_reader.starts.clear();
                // At login the shell is started first: the screen reader comes once it
                // bound (it serves the screen reader's keys), unless it is not running.
                let shell_coming = self.shell_process.pid.is_some()
                    && self.window_list.shells_since(1).next().is_none();
                if !shell_coming {
                    self.start_screen_reader();
                }
            }
        } else if let Some(running) = self.screen_reader.running.as_mut()
            && !running.stopping
        {
            running.stopping = true;
            let pid = running.pid;
            pidfd_signal(&running.pidfd, SIGTERM);
            tracing::info!(pid, "screen reader turned off; stopping it");
            record!(self, "screen_reader", "event" => "stop");
            let inserted = self.loop_handle.insert_source(
                Timer::from_duration(STOP_GRACE),
                move |_, _, server| {
                    if let Some(r) = server.state.screen_reader.running.as_ref()
                        && r.pid == pid
                        && r.stopping
                    {
                        tracing::warn!(pid, "the screen reader did not stop; killing it");
                        pidfd_signal(&r.pidfd, SIGKILL);
                    }
                    TimeoutAction::Drop
                },
            );
            if inserted.is_err()
                && let Some(r) = self.screen_reader.running.as_ref()
            {
                pidfd_signal(&r.pidfd, SIGKILL);
            }
        }
    }

    /// Starts the screen reader from the fixed list (tests: the stand-in).
    fn start_screen_reader(&mut self) {
        if self.screen_reader.running.is_some() {
            return;
        }
        let mut command = {
            #[cfg(test)]
            {
                match &self.screen_reader.test_program {
                    Some((path, args)) => {
                        let mut c = Command::new(path);
                        c.args(args);
                        Some(c)
                    }
                    None => programs::find(Program::ScreenReader).map(Command::new),
                }
            }
            #[cfg(not(test))]
            {
                programs::find(Program::ScreenReader).map(Command::new)
            }
        };
        let Some(command) = command.as_mut() else {
            tracing::warn!(
                "the screen reader (/usr/bin/orca) is not installed (or not root-owned)"
            );
            return;
        };
        crate::trust::clean_environment(command);
        crate::trust::new_session(command);
        if let Some(display) = self.xwayland.display_name() {
            command.env("DISPLAY", display);
        }
        command.env("WAYLAND_DISPLAY", &self.keybinds.display_name);
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::warn!(%err, "could not start the screen reader");
                return;
            }
        };
        let pid = child.id();
        let pidfd = match pidfd_open(pid) {
            Ok(fd) => fd,
            Err(err) => {
                // Without a pidfd the shell could not tell it from another process.
                tracing::warn!(%err, pid, "no pidfd for the screen reader; stopping it");
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        };
        let exits = self.screen_reader.exits.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            if let Some(exits) = exits {
                let _ = exits.send(pid);
            }
        });
        self.screen_reader.starts.push_back(Instant::now());
        tracing::info!(pid, "screen reader started");
        record!(self, "screen_reader", "event" => "start", "pid" => pid);
        self.screen_reader.running = Some(Running {
            pid,
            pidfd,
            stopping: false,
        });
        self.screen_reader.keys.clear();
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            if let Some(fd) = self.screen_reader.pidfd() {
                shell.screen_reader_process(std::os::fd::AsFd::as_fd(fd));
            }
        }
    }

    /// Its process exited: restart it after the backoff while wanted, or give up.
    pub fn screen_reader_exited(&mut self, pid: u32) {
        if self.screen_reader.pid() != Some(pid) {
            return;
        }
        let stopping = self
            .screen_reader
            .running
            .take()
            .is_some_and(|r| r.stopping);
        self.screen_reader.keys.clear();
        self.screen_reader.keys_from = None;
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            shell.screen_reader_ended();
        }
        record!(self, "screen_reader", "event" => "exit", "pid" => pid);
        if stopping {
            tracing::info!(pid, "screen reader stopped");
        }
        // Turned on again while it was stopping, or it ended by itself while wanted.
        if !self.screen_reader_wanted() || self.screen_reader.pending || self.screen_reader.gave_up
        {
            return;
        }
        if stopping {
            self.screen_reader.starts.clear();
            self.start_screen_reader();
            return;
        }
        let Some(delay) = self.screen_reader.next_delay(Instant::now()) else {
            self.screen_reader.gave_up = true;
            tracing::error!(
                starts = MAX_STARTS,
                window_s = WINDOW.as_secs(),
                "the screen reader keeps exiting; not restarting it (turn it on again, or Super+Alt+S twice)"
            );
            return;
        };
        tracing::warn!(
            pid,
            delay_ms = delay.as_millis() as u64,
            "the screen reader exited; restarting it"
        );
        self.screen_reader.pending = true;
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), |_, _, server| {
                    server.state.screen_reader.pending = false;
                    if server.state.screen_reader_wanted() {
                        server.state.start_screen_reader();
                    }
                    TimeoutAction::Drop
                });
        if inserted.is_err() {
            self.screen_reader.pending = false;
        }
    }

    /// Super+Alt+S: flips the setting as Settings would (kept, applied, sent).
    pub fn toggle_screen_reader(&mut self) {
        let on = !self.settings.values.screen_reader;
        self.settings.values.screen_reader = on;
        tracing::info!(
            key = "accessibility.screen_reader",
            on,
            "setting changed by its keybind"
        );
        self.apply_setting("accessibility.screen_reader");
        self.save_settings();
        let value = self
            .settings
            .values
            .get("accessibility.screen_reader")
            .unwrap_or_default();
        self.broadcast_settings(&[
            ("accessibility.screen_reader".into(), value),
            (
                AVAILABLE_KEY.into(),
                available_text(self.screen_reader.available()).into(),
            ),
        ]);
    }

    /// A shell bound sash_shell_v1: it learns the running screen reader; at login the
    /// screen reader waits for it.
    pub fn screen_reader_shell_bound(&mut self, shell: &SashShellV1) {
        if shell.version() < SHELL_VERSION {
            return;
        }
        if let Some(fd) = self.screen_reader.pidfd() {
            shell.screen_reader_process(std::os::fd::AsFd::as_fd(fd));
        }
    }

    /// The shell's object went: what it mirrored goes too.
    pub fn screen_reader_shell_gone(&mut self, shell: &SashShellV1) {
        if self.screen_reader.keys_from.as_ref() == Some(shell) {
            self.screen_reader.keys_from = None;
            self.screen_reader.keys.clear();
        }
    }

    /// sash_shell_v1.set_screen_reader_keys.
    pub fn set_screen_reader_keys(
        &mut self,
        shell: &SashShellV1,
        watch: u32,
        grab_all: u32,
        modifiers: &[u8],
        keystrokes: &[u8],
    ) {
        if self.screen_reader.running.is_none() {
            // Nothing runs that could have asked.
            self.screen_reader.keys.clear();
            return;
        }
        self.screen_reader
            .keys
            .set(watch != 0, grab_all != 0, modifiers, keystrokes);
        self.screen_reader.keys_from = self.screen_reader.keys.active().then(|| shell.clone());
        let (m, k) = (modifiers.len() / 4, keystrokes.len() / 8);
        tracing::debug!(
            watch = watch != 0,
            grab_all = grab_all != 0,
            modifiers = m.min(MAX_GRAB_MODIFIERS),
            keystrokes = k.min(MAX_GRAB_KEYSTROKES),
            "screen reader keys"
        );
    }

    /// sash_settings_v1.set_secure_input from `client`.
    pub fn set_secure_input(&mut self, client: ClientId, on: bool) {
        self.screen_reader.secure_clients.retain(|c| *c != client);
        if on {
            self.screen_reader.secure_clients.push(client);
        }
    }

    /// Whether keys that type are kept from the screen reader now: locked, or the
    /// keyboard is on a client whose password field has it.
    pub fn secure_input(
        &self,
        focus: Option<&smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,
    ) -> bool {
        self.session_lock.active()
            || focus
                .and_then(|s| s.client())
                .is_some_and(|c| self.screen_reader.secure_clients.contains(&c.id()))
    }

    /// One key through the screen reader's path: sent to the shell when asked for; true
    /// when it is held back from everyone else.
    pub fn screen_reader_key(&mut self, key: &Key, secure: bool, may_withhold: bool) -> bool {
        let repeat = self.settings.values.repeat_delay;
        let decision = self
            .screen_reader
            .keys
            .decide(key, secure, may_withhold, repeat);
        if decision.send
            && let Some(shell) = self.screen_reader.keys_from.as_ref()
            && shell.version() >= SHELL_VERSION
        {
            shell.screen_reader_key(
                u32::from(key.released),
                key.state,
                key.sym,
                key.unichar,
                key.code,
            );
        }
        decision.withhold
    }
}

pub fn available_text(available: bool) -> &'static str {
    if available { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u32, sym: u32, unichar: u32, state: u32, released: bool, time: u32) -> Key {
        Key {
            code,
            sym,
            raw_sym: sym,
            state,
            unichar,
            released,
            time_msec: time,
        }
    }

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_ne_bytes()).collect()
    }

    const INSERT: u32 = 0xff63;
    const H: u32 = 0x68;
    const TAB: u32 = 0xff09;

    #[test]
    fn backoff_and_cap() {
        let mut r = ScreenReader::default();
        let t0 = Instant::now();
        let mut delays = Vec::new();
        for i in 0..MAX_STARTS {
            r.starts.push_back(t0 + Duration::from_secs(i as u64));
            delays.push(r.next_delay(t0 + Duration::from_secs(i as u64)));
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
        assert_eq!(
            r.next_delay(t0 + Duration::from_secs(4) + WINDOW + Duration::from_secs(1)),
            Some(Duration::from_millis(500))
        );
    }

    #[test]
    fn nothing_without_a_request() {
        let mut m = KeyMonitor::default();
        let d = m.decide(&key(50, H, 'h' as u32, 0, false, 1), false, true, 600);
        assert_eq!(d, Decision::default());
    }

    #[test]
    fn watching_sends_and_keeps_nothing_back() {
        let mut m = KeyMonitor::default();
        m.set(true, false, &[], &[]);
        let d = m.decide(&key(50, H, 'h' as u32, 0, false, 1), false, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: false,
                send: true
            }
        );
        let d = m.decide(&key(50, H, 'h' as u32, 0, true, 2), false, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: false,
                send: true
            }
        );
    }

    #[test]
    fn a_modifier_alone_is_kept_and_twice_passes() {
        let mut m = KeyMonitor::default();
        m.set(true, false, &bytes(&[INSERT]), &[]);
        let ins = 118 + 8;
        assert!(
            m.decide(&key(ins, INSERT, 0, 0, false, 10), false, true, 600)
                .withhold
        );
        assert!(
            m.decide(&key(ins, INSERT, 0, 0, true, 20), false, true, 600)
                .withhold
        );
        // Again within the delay: the key's own press, and its release.
        assert!(
            !m.decide(&key(ins, INSERT, 0, 0, false, 300), false, true, 600)
                .withhold
        );
        assert!(
            !m.decide(&key(ins, INSERT, 0, 0, true, 310), false, true, 600)
                .withhold
        );
        // Later again: kept.
        assert!(
            m.decide(&key(ins, INSERT, 0, 0, false, 5000), false, true, 600)
                .withhold
        );
        // While it is down every other key is kept (Insert+H), the release too.
        assert!(
            m.decide(&key(43, H, 'h' as u32, 0, false, 5010), false, true, 600)
                .withhold
        );
        assert!(
            m.decide(&key(43, H, 'h' as u32, 0, true, 5020), false, true, 600)
                .withhold
        );
        assert!(
            m.decide(&key(ins, INSERT, 0, 0, true, 5030), false, true, 600)
                .withhold
        );
        // Up again: H is the app's.
        assert!(
            !m.decide(&key(43, H, 'h' as u32, 0, false, 5040), false, true, 600)
                .withhold
        );
        assert!(
            !m.decide(&key(43, H, 'h' as u32, 0, true, 5050), false, true, 600)
                .withhold
        );
    }

    #[test]
    fn keystrokes_match_their_mask_only() {
        let mut m = KeyMonitor::default();
        m.set(false, false, &[], &bytes(&[H, mask::CONTROL | mask::MOD1]));
        assert!(
            m.decide(
                &key(43, H, 'h' as u32, mask::CONTROL | mask::MOD1, false, 1),
                false,
                true,
                600
            )
            .withhold
        );
        // Caps Lock and Num Lock do not count.
        assert!(
            m.decide(
                &key(
                    43,
                    H,
                    'h' as u32,
                    mask::CONTROL | mask::MOD1 | mask::LOCK | mask::MOD2,
                    false,
                    2
                ),
                false,
                true,
                600
            )
            .withhold
        );
        assert!(
            !m.decide(
                &key(43, H, 'h' as u32, mask::CONTROL, false, 3),
                false,
                true,
                600
            )
            .withhold
        );
        assert!(
            !m.decide(&key(43, H, 'h' as u32, 0, false, 4), false, true, 600)
                .withhold
        );
    }

    #[test]
    fn secure_keeps_typed_characters_from_the_reader() {
        let mut m = KeyMonitor::default();
        m.set(true, true, &bytes(&[INSERT]), &[]);
        // A letter: neither sent nor kept from the field (grab_all does not apply).
        let d = m.decide(&key(43, H, 'h' as u32, 0, false, 1), true, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: false,
                send: false
            }
        );
        let d = m.decide(&key(43, H, 'h' as u32, 0, true, 2), true, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: false,
                send: false
            }
        );
        // Tab types nothing: sent, and grab_all keeps it.
        let d = m.decide(&key(23, TAB, '\t' as u32, 0, false, 3), true, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: true,
                send: true
            }
        );
        // With the modifier down a letter is dropped (a command meant), never sent.
        m.set(true, false, &bytes(&[INSERT]), &[]);
        assert!(
            m.decide(&key(126, INSERT, 0, 0, false, 5000), true, true, 600)
                .withhold
        );
        let d = m.decide(&key(43, H, 'h' as u32, 0, false, 5010), true, true, 600);
        assert_eq!(
            d,
            Decision {
                withhold: true,
                send: false
            }
        );
    }

    #[test]
    fn the_first_keys_are_never_kept() {
        let mut m = KeyMonitor::default();
        m.set(true, true, &[], &[]);
        let d = m.decide(
            &key(39, 0x73, 's' as u32, mask::MOD4 | mask::MOD1, false, 1),
            false,
            false,
            600,
        );
        assert_eq!(
            d,
            Decision {
                withhold: false,
                send: true
            }
        );
    }

    #[test]
    fn caps_and_bad_arrays() {
        let mut m = KeyMonitor::default();
        let many: Vec<u32> = (0..100).collect();
        m.set(
            false,
            false,
            &bytes(&many),
            &bytes(&(0..1000).collect::<Vec<u32>>()),
        );
        assert_eq!(m.grab_counts(), (MAX_GRAB_MODIFIERS, MAX_GRAB_KEYSTROKES));
        // Not a multiple of the item size: ignored whole.
        m.set(false, false, &[1, 2, 3], &bytes(&[1, 2, 3]));
        assert_eq!(m.grab_counts(), (0, 0));
        assert!(!m.active());
    }

    #[test]
    fn the_rate_cap_drops_and_counts() {
        let mut m = KeyMonitor::default();
        m.set(true, false, &[], &[]);
        let mut sent = 0;
        for i in 0..(MAX_KEYS_PER_SECOND as u32 + 50) {
            if m.decide(&key(43, H, 'h' as u32, 0, i % 2 == 1, i), false, true, 600)
                .send
            {
                sent += 1;
            }
        }
        assert_eq!(sent, MAX_KEYS_PER_SECOND);
        assert_eq!(m.dropped, 50);
        // A second later there is room again.
        assert!(
            m.decide(&key(43, H, 'h' as u32, 0, false, 2000), false, true, 600)
                .send
        );
    }
}
