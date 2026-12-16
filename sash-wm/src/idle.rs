// SPDX-License-Identifier: Apache-2.0

//! The idle clock and power (owner, 2026-12-16, "Power"; docs/display-manager-
//! investigation.md, part 2): sash-wm counts the time since the last input itself.
//!
//! - `power.screen_off` elapses: the output turns off (the backend's `set_screen`: DRM
//!   turns the CRTC off). The next input turns it on again and reaches nothing: no
//!   client, no keybind. Nested there is nothing to turn off: the state is kept only
//!   and the next input is delivered.
//! - `power.lock` elapses: the shells get sash_shell_v1's `lock` (as mod+L).
//! - `power.sleep` elapses: the shells get `sleep` (version 12); the shell locks, then
//!   runs `systemctl suspend`. Not nested: the computer is the host's.
//!
//! While the session is switched to another VT the clock is held (the user's input goes
//! elsewhere); coming back counts as input.
//!
//! Every input counts: keys (presses and releases), pointer motion, buttons, scrolling,
//! touch, gestures and tablets. The debug synthetic socket feeds the same handlers, so
//! it counts too (debug builds only). While the session is locked the screen-off and
//! sleep times still run; the lock is not sent again.
//!
//! zwp_idle_inhibit_manager_v1 is open to every client: an inhibitor on a surface of a
//! window that is shown (mapped, not minimized, the session not locked) stops all three
//! times. When the last such inhibitor goes (or its window is hidden), the clock starts
//! again from that moment, so a film that ends does not blank the screen at once.
//! ext-idle-notify is deliberately not offered (it tells any app when the user is
//! away; nothing Sash ships needs it).
//!
//! One calloop timer, armed for the earliest time still to come; input only moves the
//! start of the clock, and a timer that fires early (input came since) re-arms itself.
//! Tests run on a fake clock that moves only by `advance`.

use std::time::{Duration, Instant};

use smithay::{
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::get_parent,
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
    },
};

use crate::state::Sash;

/// Turns the output off (true) or on again (false): set by the DRM backend, which owns
/// a real display (and the harness, which stands in for it). It also tells the session
/// lock whether anything is shown (`set_output_dark`). Returns whether the screen is
/// off now (false: turning it off failed, it stays on).
pub type ScreenPower = Box<dyn FnMut(&mut Sash, bool) -> bool>;

/// What is due when the clock is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    ScreenOff,
    Lock,
    Sleep,
}

/// The three times, from the settings (None: never).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub screen_off: Option<Duration>,
    pub lock: Option<Duration>,
    pub sleep: Option<Duration>,
}

impl Times {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        let minutes = |m: Option<u32>| m.map(|m| Duration::from_secs(u64::from(m) * 60));
        Self {
            screen_off: minutes(s.power_screen_off),
            lock: minutes(s.power_lock),
            sleep: minutes(s.power_sleep),
        }
    }
}

pub struct Idle {
    /// The clock's zero.
    started: Instant,
    /// Tests: the clock, moved only by `advance`.
    #[cfg(test)]
    fake: Duration,
    /// The last input (or the end of an inhibition), on the clock.
    last: Duration,
    /// What fired since the last input.
    screen_off_sent: bool,
    lock_sent: bool,
    sleep_sent: bool,
    /// The screen is off (DRM), or would be (nested: only the state is kept).
    screen_off: bool,
    /// The session is switched away (DRM: another VT): sash-wm sees none of the user's
    /// input, so the clock is held; coming back counts as input.
    away: bool,
    /// Surfaces with an idle inhibitor (one entry per inhibitor; dead ones are skipped).
    inhibitors: Vec<WlSurface>,
    /// A shown window's inhibitor (or Keep awake) holds the clock.
    inhibited: bool,
    /// Quick settings' Keep awake (sash_shell_v1 set_keep_awake), until the shell goes.
    pub keep_awake: bool,
    timer: Option<RegistrationToken>,
    /// The backend's switch for the output (DRM); None nested and in tests.
    pub set_screen: Option<ScreenPower>,
    /// Keeps the global's id.
    manager: Option<IdleInhibitManagerState>,
}

impl Default for Idle {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            #[cfg(test)]
            fake: Duration::ZERO,
            last: Duration::ZERO,
            screen_off_sent: false,
            lock_sent: false,
            sleep_sent: false,
            screen_off: false,
            away: false,
            inhibitors: Vec::new(),
            inhibited: false,
            keep_awake: false,
            timer: None,
            set_screen: None,
            manager: None,
        }
    }
}

impl Idle {
    /// Creates the zwp_idle_inhibit_manager_v1 global, open to every client.
    pub fn advertise(&mut self, display: &smithay::reexports::wayland_server::DisplayHandle) {
        self.manager = Some(IdleInhibitManagerState::new::<Sash>(display));
    }

    /// The clock now.
    pub fn now(&self) -> Duration {
        #[cfg(test)]
        {
            let _ = self.started;
            self.fake
        }
        #[cfg(not(test))]
        {
            self.started.elapsed()
        }
    }

    /// Tests: moves the clock on.
    #[cfg(test)]
    pub fn advance(&mut self, by: Duration) {
        self.fake += by;
    }

    /// Whether the output is off (idle).
    #[cfg(test)]
    pub fn screen_off(&self) -> bool {
        self.screen_off
    }

    /// Whether a shown window's inhibitor holds the clock.
    #[cfg(test)]
    pub fn inhibited(&self) -> bool {
        self.inhibited
    }

    /// An input at `now`: the clock starts again and every time may fire again.
    fn input(&mut self, now: Duration) {
        self.last = now;
        self.screen_off_sent = false;
        self.lock_sent = false;
        self.sleep_sent = false;
    }

    /// The clock is held (a shown window's inhibitor, or the session switched away).
    fn held(&self) -> bool {
        self.inhibited || self.away
    }

    /// What is due at `now` and has not fired since the last input. `locked`: the
    /// session is locked already (the lock is not sent; it counts as fired).
    pub fn due(&mut self, now: Duration, times: Times, locked: bool) -> Vec<Due> {
        let mut due = Vec::new();
        if self.held() {
            return due;
        }
        let idle = now.saturating_sub(self.last);
        if !self.screen_off_sent && times.screen_off.is_some_and(|t| idle >= t) {
            self.screen_off_sent = true;
            due.push(Due::ScreenOff);
        }
        if !self.lock_sent && times.lock.is_some_and(|t| idle >= t) {
            self.lock_sent = true;
            if !locked {
                due.push(Due::Lock);
            }
        }
        if !self.sleep_sent && times.sleep.is_some_and(|t| idle >= t) {
            self.sleep_sent = true;
            due.push(Due::Sleep);
        }
        due
    }

    /// The earliest time still to fire (None: nothing will, or the clock is held).
    pub fn next_deadline(&self, times: Times) -> Option<Duration> {
        if self.held() {
            return None;
        }
        [
            (!self.screen_off_sent)
                .then_some(times.screen_off)
                .flatten(),
            (!self.lock_sent).then_some(times.lock).flatten(),
            (!self.sleep_sent).then_some(times.sleep).flatten(),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|t| self.last + t)
    }
}

impl Sash {
    fn idle_times(&self) -> Times {
        Times::from_settings(&self.settings.values)
    }

    /// Every input from the backends (and the harness) comes here first. Returns true
    /// when this input turned a real screen back on: the caller keeps it from every
    /// client and keybind (a release whose press was delivered still goes out). Nested
    /// nothing went dark, so nothing is kept.
    pub fn idle_input(&mut self) -> bool {
        let now = self.idle.now();
        self.idle.input(now);
        let woke = std::mem::take(&mut self.idle.screen_off);
        if woke {
            tracing::info!("input: the screen turns on");
            record!(self, "idle", "event" => "screen_on");
            self.idle_screen(false);
            self.request_redraw();
        }
        if self.idle.timer.is_none() {
            self.idle_arm();
        }
        woke && self.idle.set_screen.is_some()
    }

    /// The session was switched away (DRM: another VT; false) or is back (true). Away,
    /// the clock is held: the user's input goes elsewhere. Back counts as input; the
    /// backend turns a screen that was off on again itself.
    pub fn idle_session_active(&mut self, active: bool) {
        self.idle.away = !active;
        if active {
            let now = self.idle.now();
            self.idle.input(now);
            self.idle.screen_off = false;
        }
        self.idle_arm();
    }

    /// The backend could not turn the screen off after all (DRM: the deferred CRTC off
    /// failed): it is on, and stays on until the next idle period.
    pub fn idle_screen_stayed_on(&mut self) {
        self.idle.screen_off = false;
    }

    /// One of the power settings changed: the timer follows.
    pub fn idle_settings_changed(&mut self) {
        self.idle_arm();
    }

    /// Reads the clock: turns the screen off, sends lock and sleep when due, and arms
    /// the timer for what is still to come.
    pub fn idle_tick(&mut self) {
        self.idle_refresh();
        let now = self.idle.now();
        let times = self.idle_times();
        let locked = self.session_lock.active();
        for due in self.idle.due(now, times, locked) {
            match due {
                Due::ScreenOff => {
                    tracing::info!("idle: the screen turns off");
                    record!(self, "idle", "event" => "screen_off");
                    self.idle.screen_off = self.idle_screen(true);
                }
                Due::Lock => {
                    tracing::info!("idle: locking");
                    record!(self, "idle", "event" => "lock");
                    self.send_lock_to_shells();
                }
                // Nested, the computer is the host's: its own desktop decides when it
                // sleeps (sash-wm only sees the input that reaches its window).
                Due::Sleep if self.idle.set_screen.is_none() => {
                    tracing::info!("idle: sleep time passed; nested, the host decides");
                }
                Due::Sleep => {
                    tracing::info!("idle: asking the shell to sleep");
                    record!(self, "idle", "event" => "sleep");
                    self.ask_shell_to_sleep();
                }
            }
        }
        self.idle_arm();
    }

    /// Hands the screen's state to the backend; returns whether it is off now (nested,
    /// with no backend switch: as asked, the state only).
    fn idle_screen(&mut self, off: bool) -> bool {
        let Some(mut set) = self.idle.set_screen.take() else {
            return off;
        };
        let now_off = set(self, off);
        if self.idle.set_screen.is_none() {
            self.idle.set_screen = Some(set);
        }
        now_off
    }

    /// The timer, for the earliest time still to come (replacing an armed one).
    fn idle_arm(&mut self) {
        if let Some(token) = self.idle.timer.take() {
            self.loop_handle.remove(token);
        }
        let Some(at) = self.idle.next_deadline(self.idle_times()) else {
            return;
        };
        let wait = at.saturating_sub(self.idle.now());
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(wait), |_, _, server| {
                    server.state.idle.timer = None;
                    server.state.idle_tick();
                    TimeoutAction::Drop
                });
        match inserted {
            Ok(token) => self.idle.timer = Some(token),
            Err(err) => tracing::warn!(%err, "the idle timer could not be armed"),
        }
    }

    /// Whether a shown window holds an idle inhibitor; a change starts the clock again
    /// (an inhibition that ends counts as input) and re-arms the timer.
    pub fn idle_refresh(&mut self) {
        self.idle.inhibitors.retain(|s| s.is_alive());
        let held = !self.session_lock.active()
            && (self.idle.keep_awake
                || self
                    .idle
                    .inhibitors
                    .iter()
                    .any(|surface| self.shows_surface(surface)));
        if held != self.idle.inhibited {
            tracing::debug!(held, "idle inhibition changed");
            self.idle.inhibited = held;
            let now = self.idle.now();
            self.idle.input(now);
            self.idle_arm();
        }
    }

    /// Whether `surface` (or the window it belongs to) is shown: a mapped window that
    /// is not minimized.
    fn shows_surface(&self, surface: &WlSurface) -> bool {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.windows
            .by_surface(&root)
            .is_some_and(|m| m.mapped && !self.windows.layout.is_minimized(m.id))
    }
}

impl IdleInhibitHandler for Sash {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
        self.idle_refresh();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        if let Some(i) = self.idle.inhibitors.iter().position(|s| *s == surface) {
            self.idle.inhibitors.swap_remove(i);
        }
        self.idle_refresh();
    }
}

// What `delegate_idle_inhibit!` does, with binds counted (limits.rs).
crate::limits::counted_global!(smithay::reexports::wayland_protocols::wp::idle_inhibit::zv1::server::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1: () => smithay::wayland::idle_inhibit::IdleInhibitManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::idle_inhibit::zv1::server::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1: ()] => smithay::wayland::idle_inhibit::IdleInhibitManagerState);
smithay::reexports::wayland_server::delegate_dispatch!(Sash: [smithay::reexports::wayland_protocols::wp::idle_inhibit::zv1::server::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1: smithay::wayland::idle_inhibit::inhibitor::IdleInhibitorState] => smithay::wayland::idle_inhibit::IdleInhibitManagerState);

#[cfg(test)]
mod tests {
    use super::*;

    fn min(m: u64) -> Duration {
        Duration::from_secs(m * 60)
    }

    fn times() -> Times {
        Times {
            screen_off: Some(min(10)),
            lock: Some(min(5)),
            sleep: Some(min(15)),
        }
    }

    /// Each time fires once at its time; input starts every one again.
    #[test]
    fn each_fires_once_at_its_time() {
        let mut idle = Idle::default();
        assert_eq!(idle.next_deadline(times()), Some(min(5)));
        assert!(
            idle.due(min(5) - Duration::from_millis(1), times(), false)
                .is_empty()
        );
        assert_eq!(idle.due(min(5), times(), false), [Due::Lock]);
        assert!(idle.due(min(6), times(), false).is_empty(), "once");
        assert_eq!(idle.next_deadline(times()), Some(min(10)));
        assert_eq!(idle.due(min(10), times(), false), [Due::ScreenOff]);
        assert_eq!(idle.next_deadline(times()), Some(min(15)));
        assert_eq!(idle.due(min(20), times(), false), [Due::Sleep]);
        assert_eq!(idle.next_deadline(times()), None);
        idle.input(min(21));
        assert_eq!(idle.next_deadline(times()), Some(min(26)));
        // All due at once (a long gap): in the order screen, lock, sleep.
        assert_eq!(
            idle.due(min(60), times(), false),
            [Due::ScreenOff, Due::Lock, Due::Sleep]
        );
    }

    /// Never fires nothing; an already locked session gets no lock.
    #[test]
    fn never_and_locked() {
        let mut idle = Idle::default();
        let never = Times::default();
        assert_eq!(idle.next_deadline(never), None);
        assert!(idle.due(min(1000), never, false).is_empty());
        assert_eq!(
            idle.due(min(1000), times(), true),
            [Due::ScreenOff, Due::Sleep]
        );
    }

    /// While inhibited, or while the session is switched away, nothing fires and
    /// nothing is armed.
    #[test]
    fn inhibited_or_away_holds_everything() {
        for (inhibited, away) in [(true, false), (false, true), (true, true)] {
            let mut idle = Idle {
                inhibited,
                away,
                ..Idle::default()
            };
            assert_eq!(idle.next_deadline(times()), None);
            assert!(idle.due(min(1000), times(), false).is_empty());
        }
    }
}
