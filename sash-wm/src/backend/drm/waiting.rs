// SPDX-License-Identifier: Apache-2.0

//! Starting while another session is in front: the login screen, which stays until our
//! first frame (handover.rs). Everything that needs no DRM master is done meanwhile (the
//! GPU, the outputs, the shell and its wallpaper); the input devices, the test commits and
//! the first frame come after the activation, in this order. What to do when, apart from the hardware:
//!
//! - READY is said once, when the shell has drawn, at the latest READY_WAIT after the
//!   event loop runs (sash-dm goes on by itself 3 s after the start);
//! - the session's activation can arrive a moment before logind has made us master
//!   (systemd sends the session's new state first, then resumes its devices), so the
//!   display is taken once we are: asked every ASK, for at most MASTER_WAIT, else sash-wm
//!   ends with an error;
//! - a pause meanwhile, or the display lost while it is being taken, and it waits again,
//!   for as long as it takes, with no timer running.

use std::time::Duration;

use super::startup::Picture;

/// The longest READY waits for the shell's picture (PROPOSAL).
pub const READY_WAIT: Duration = Duration::from_secs(1);
/// How often DRM master is asked for once the session is active (PROPOSAL).
pub const ASK: Duration = Duration::from_millis(4);
/// The longest it is asked for (PROPOSAL).
pub const MASTER_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The session is not in front: nothing until it is.
    Wait,
    /// In front, but not master yet: ask again after ASK.
    AskAgain,
    /// Take the display now.
    Take,
    /// In front for MASTER_WAIT and never master.
    GiveUp,
}

/// What the input devices need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Nothing,
    Open,
    Suspend,
    Resume,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Devices {
    #[default]
    Closed,
    Open,
    Suspended,
}

#[derive(Debug, Default)]
pub struct Turn {
    input: Devices,
    said_ready: bool,
    /// The session is in front, since then.
    active_since: Option<Duration>,
}

impl Turn {
    /// Whether to say READY now; true once. `late`: READY_WAIT is over.
    pub fn say_ready(&mut self, picture: Picture, late: bool) -> bool {
        (picture != Picture::Nothing || late) && !std::mem::replace(&mut self.said_ready, true)
    }

    /// The session came to the front; true if it was not there.
    pub fn activated(&mut self, now: Duration) -> bool {
        let new = self.active_since.is_none();
        self.active_since.get_or_insert(now);
        new
    }

    pub fn paused(&mut self) {
        self.active_since = None;
    }

    /// After every session event. In front, the input devices come first, before the
    /// display is even asked for: the terminal's own keyboard is off, so until then no
    /// key does anything. The login screen's picture stays that much longer.
    pub fn input(&mut self) -> Input {
        let (now, step) = match (self.active_since.is_some(), self.input) {
            (true, Devices::Closed) => (Devices::Open, Input::Open),
            (true, Devices::Suspended) => (Devices::Open, Input::Resume),
            (false, Devices::Open) => (Devices::Suspended, Input::Suspend),
            _ => return Input::Nothing,
        };
        self.input = now;
        step
    }

    pub fn next(&self, now: Duration, master: impl FnOnce() -> bool) -> Next {
        match self.active_since {
            None => Next::Wait,
            Some(_) if master() => Next::Take,
            Some(since) if now >= since + MASTER_WAIT => Next::GiveUp,
            Some(_) => Next::AskAgain,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(5_000 + ms)
    }

    #[test]
    fn ready_is_said_once_when_the_shell_has_drawn_or_late() {
        let mut turn = Turn::default();
        assert!(!turn.say_ready(Picture::Nothing, false));
        assert!(turn.say_ready(Picture::Drawn, false));
        assert!(!turn.say_ready(Picture::Drawn, false) && !turn.say_ready(Picture::Nothing, true));
        assert!(Turn::default().say_ready(Picture::Nothing, true), "late");
        assert!(Turn::default().say_ready(Picture::NotComing, false));
    }

    #[test]
    fn nothing_is_asked_while_the_session_is_away() {
        let turn = Turn::default();
        let next = turn.next(at(1_000_000), || panic!("the device is not asked"));
        assert_eq!(next, Next::Wait);
    }

    #[test]
    fn the_display_is_taken_once_master_and_given_up_in_the_end() {
        let mut turn = Turn::default();
        assert!(turn.activated(at(0)));
        assert_eq!(turn.next(at(0), || false), Next::AskAgain);
        assert_eq!(turn.next(at(2_999), || false), Next::AskAgain);
        assert_eq!(turn.next(at(8), || true), Next::Take);
        assert_eq!(turn.next(at(3_000), || true), Next::Take, "late is fine");
        assert_eq!(turn.next(at(3_000), || false), Next::GiveUp);
    }

    #[test]
    fn the_input_devices_follow_the_session_from_its_first_moment() {
        let mut turn = Turn::default();
        assert_eq!(turn.input(), Input::Nothing, "not behind the login screen");
        turn.activated(at(0));
        // Before the display is ours.
        assert_eq!(turn.next(at(0), || false), Next::AskAgain);
        assert_eq!(turn.input(), Input::Open);
        assert_eq!(turn.input(), Input::Nothing, "once");
        for _ in 0..2 {
            turn.paused();
            assert_eq!(turn.input(), Input::Suspend);
            assert_eq!(turn.input(), Input::Nothing);
            turn.activated(at(10));
            assert_eq!(turn.input(), Input::Resume);
        }
    }

    #[test]
    fn a_pause_meanwhile_starts_the_wait_again() {
        let mut turn = Turn::default();
        turn.activated(at(0));
        assert!(!turn.activated(at(500)), "told twice: the first counts");
        turn.paused();
        assert_eq!(turn.next(at(4_000), || true), Next::Wait);
        assert!(turn.activated(at(9_000)));
        assert_eq!(turn.next(at(9_100), || false), Next::AskAgain);
        assert_eq!(turn.next(at(12_000), || false), Next::GiveUp);
    }
}
