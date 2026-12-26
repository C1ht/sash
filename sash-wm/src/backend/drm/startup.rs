// SPDX-License-Identifier: Apache-2.0

//! The order of the first moments (owner, 2026-12-23: a shorter way from the login
//! screen to the desktop), apart from the hardware:
//!
//! 1. The first frame. Taking the display over as it was found (takeover.rs), it waits
//!    until the shell (or the login screen) has drawn, at most HOLD: what was on the
//!    display stays meanwhile, and the desktop appears in one step instead of an empty
//!    colour first. After a reset it is drawn at once: the display is off anyway, and the
//!    monitor needs its time to come back.
//! 2. The input devices, which take a third of a second to open and hold the event loop
//!    meanwhile: once a frame with the shell's picture is out and the login screen's has
//!    risen off it (arrival.rs), at the latest HOLD after the start. They wait for the session while it is paused. The login screen's are
//!    opened before it is served at all: a password typed as soon as its field shows must
//!    not lose its first letters.
//!
//! While the first frame waits nothing is presented: no client gets a frame callback, no
//! lock is confirmed, and no flip is waited for.

use std::time::Duration;

/// The longest the first frame waits for the shell, and the input devices for the
/// desktop (PROPOSAL; the lock screen's first picture has the same time).
pub const HOLD: Duration = Duration::from_millis(500);

/// What the shell (in greeter mode the login screen) has drawn so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// It does not run, or the session is locked: nothing to wait for.
    NotComing,
    Nothing,
    /// The background and everything else it has made. At login the shell's background
    /// waits for the chosen wallpaper itself.
    Drawn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Input {
    Closed,
    /// Being opened, or open.
    Asked,
}

#[derive(Debug)]
pub struct Startup {
    /// When the event loop was about to run.
    since: Duration,
    holding: bool,
    /// A frame was given to the display.
    drawn: bool,
    input: Input,
    /// Steps already logged.
    flipped: bool,
    shell_drew: bool,
}

impl Startup {
    pub fn new(now: Duration, hold: bool) -> Self {
        Self {
            since: now,
            holding: hold,
            drawn: false,
            input: Input::Closed,
            flipped: false,
            shell_drew: false,
        }
    }

    fn over(&self, now: Duration) -> bool {
        now >= self.since + HOLD
    }

    /// Whether a frame may be drawn. Once it may, it always may.
    pub fn may_draw(&mut self, picture: Picture, now: Duration) -> bool {
        if self.holding && (picture != Picture::Nothing || self.over(now)) {
            self.holding = false;
        }
        !self.holding
    }

    /// The session paused: the display is another program's meanwhile.
    pub fn stop_holding(&mut self) {
        self.holding = false;
    }

    pub fn is_holding(&self) -> bool {
        self.holding
    }

    /// Something of the start is still to come (its steps need looking after).
    pub fn is_running(&self) -> bool {
        self.holding || !self.shell_drew || self.input == Input::Closed
    }

    /// A frame was given to the display; true the first time.
    pub fn drew(&mut self) -> bool {
        !std::mem::replace(&mut self.drawn, true)
    }

    /// A frame is on the display; true the first time.
    pub fn flipped(&mut self) -> bool {
        !std::mem::replace(&mut self.flipped, true)
    }

    /// True the first time the shell has drawn.
    pub fn shell_drew(&mut self, picture: Picture) -> bool {
        picture == Picture::Drawn && !std::mem::replace(&mut self.shell_drew, true)
    }

    /// Whether the input devices are to be opened now; true once (until `input_later`).
    pub fn open_input(&mut self, picture: Picture, paused: bool, now: Duration) -> bool {
        let shown = self.drawn && picture != Picture::Nothing;
        if self.input == Input::Asked || paused || !(shown || self.over(now)) {
            return false;
        }
        self.input = Input::Asked;
        true
    }

    /// The input devices are opened now, before anything is shown.
    pub fn input_first(&mut self) {
        self.input = Input::Asked;
    }

    /// The wait for the first picture counts from now: until now nobody was served.
    pub fn wait_from(&mut self, now: Duration) {
        self.since = now;
    }

    /// The session paused before they were opened: asked again after the resume.
    pub fn input_later(&mut self) {
        self.input = Input::Closed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_secs(5);

    fn at(ms: u64) -> Duration {
        T + Duration::from_millis(ms)
    }

    #[test]
    fn the_first_frame_waits_for_the_shell_and_then_never_again() {
        let mut s = Startup::new(T, true);
        assert!(!s.may_draw(Picture::Nothing, at(0)));
        assert!(!s.may_draw(Picture::Nothing, at(499)));
        assert!(s.is_holding());
        assert!(s.may_draw(Picture::Drawn, at(200)));
        assert!(s.may_draw(Picture::Nothing, at(201)), "the shell went");
    }

    #[test]
    fn the_wait_is_bounded_and_ends_when_nothing_comes() {
        let mut s = Startup::new(T, true);
        assert!(s.may_draw(Picture::Nothing, T + HOLD));
        let mut s = Startup::new(T, true);
        assert!(s.may_draw(Picture::NotComing, at(0)));
        let mut s = Startup::new(T, true);
        s.stop_holding();
        assert!(s.may_draw(Picture::Nothing, at(0)));
    }

    #[test]
    fn after_a_reset_nothing_waits() {
        assert!(Startup::new(T, false).may_draw(Picture::Nothing, T));
    }

    #[test]
    fn input_opens_after_the_desktop_is_shown_and_once() {
        let mut s = Startup::new(T, true);
        assert!(!s.open_input(Picture::Drawn, false, at(10)), "no frame yet");
        assert!(s.drew() && !s.drew());
        assert!(!s.open_input(Picture::Nothing, false, at(20)), "no picture");
        assert!(s.open_input(Picture::Drawn, false, at(30)));
        assert!(!s.open_input(Picture::Drawn, false, at(40)));
        assert!(!s.open_input(Picture::Drawn, false, at(900)));
    }

    /// Without any frame (the display gone, every frame failing) and without a shell the
    /// keys that switch the VT still come.
    #[test]
    fn input_opens_at_the_latest_after_the_hold() {
        let mut s = Startup::new(T, true);
        assert!(!s.open_input(Picture::Nothing, false, at(499)));
        assert!(s.open_input(Picture::Nothing, false, T + HOLD));
        let mut s = Startup::new(T, false);
        s.drew();
        assert!(s.open_input(Picture::NotComing, false, at(1)), "no shell");
    }

    #[test]
    fn a_paused_session_opens_input_after_the_resume() {
        let mut s = Startup::new(T, false);
        s.drew();
        assert!(!s.open_input(Picture::Drawn, true, at(600)));
        assert!(s.open_input(Picture::Drawn, false, at(700)));
        // Paused between the decision and the opening.
        s.input_later();
        assert!(!s.open_input(Picture::Drawn, true, at(701)));
        assert!(s.open_input(Picture::Drawn, false, at(900)));
    }

    /// The login screen: input is open before its first picture, and the time that took is
    /// not taken from the picture's.
    #[test]
    fn the_login_screens_input_comes_first() {
        let mut s = Startup::new(T, true);
        s.input_first();
        assert!(!s.open_input(Picture::Drawn, false, at(360)), "asked");
        s.wait_from(at(360));
        assert!(!s.may_draw(Picture::Nothing, at(600)));
        assert!(s.may_draw(Picture::Drawn, at(610)));
        // Paused meanwhile: opened after the resume.
        s.input_later();
        assert!(s.open_input(Picture::Nothing, false, at(900)));
    }

    #[test]
    fn steps_are_told_once() {
        let mut s = Startup::new(T, true);
        assert!(s.flipped() && !s.flipped());
        assert!(!s.shell_drew(Picture::Nothing) && !s.shell_drew(Picture::NotComing));
        assert!(s.shell_drew(Picture::Drawn) && !s.shell_drew(Picture::Drawn));
        assert!(s.is_running(), "no input yet");
        assert!(s.may_draw(Picture::Drawn, at(1)) && s.drew());
        assert!(s.open_input(Picture::Drawn, false, at(2)));
        assert!(!s.is_running());
    }
}
