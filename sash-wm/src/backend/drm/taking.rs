// SPDX-License-Identifier: Apache-2.0

//! Taking the display behind the login screen, step by step, apart from the hardware
//! (mod.rs carries the steps out; the tests have a device of their own):
//!
//! - `prepare`: what everything is drawn with is made while the login screen is in front;
//!   a driver that refuses that gets asked again once we are in front.
//! - `take`: the heads, as planned while we waited. If that fails although the display is
//!   ours, the displays changed meanwhile (or the driver refuses the login screen's
//!   state): they are looked at once more and everything starts with the reset, once. If
//!   the display is not ours any more, we wait again.
//! - `FirstFlip`: a first frame that was refused, or whose flip does not come, gets the
//!   reset too, once; what fails after that is the renderer's recovery's (recovery.rs).
//! - `tell`: what the compositor's state learns once the display is ours.

use smithay::output::Output;

use super::takeover::Start;
use crate::{backend::recovery::Failure, output, state::Sash};

/// Makes what everything is drawn with. If that fails while we wait for the display,
/// `in_front` waits until it is ours and it is made then; we no longer wait after that.
pub fn prepare<T>(
    waits: &mut bool,
    mut make: impl FnMut() -> Result<T, String>,
    in_front: impl FnOnce() -> Result<(), String>,
) -> Result<T, String> {
    match make() {
        Err(err) if *waits => {
            tracing::warn!(
                err,
                "no rendering behind the login screen; waiting for the display"
            );
            *waits = false;
            in_front()?;
            make()
        }
        made => made,
    }
}

/// The device, as far as `take` needs it.
pub trait Device {
    type Heads;
    fn is_master(&self) -> bool;
    /// The heads as planned. On an error nothing is left of the attempt and the display
    /// stays as it is.
    fn try_heads(&mut self) -> Result<Self::Heads, String>;
    /// Looks at the displays again; the next attempt turns everything off first.
    fn plan_again(&mut self) -> Result<(), String>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Taken<H> {
    Ours(H),
    /// Another session has the display again.
    Lost,
}

/// `Err`: the display is ours and nothing can be shown on it.
pub fn take<D: Device>(device: &mut D) -> Result<Taken<D::Heads>, String> {
    let first = match device.try_heads() {
        Ok(heads) => return Ok(Taken::Ours(heads)),
        Err(err) => err,
    };
    let again = if device.is_master() {
        tracing::warn!(
            err = first,
            "the display could not be taken as planned; once more"
        );
        device.plan_again().and_then(|()| device.try_heads())
    } else {
        Err(first)
    };
    match again {
        Ok(heads) => Ok(Taken::Ours(heads)),
        Err(err) if device.is_master() => Err(err),
        Err(err) => {
            tracing::info!(err, "the display was lost again; waiting for it");
            Ok(Taken::Lost)
        }
    }
}

/// The first frame on a display that was taken over without a reset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FirstFlip {
    /// No frame has reached the display yet: the reset can still be done.
    taken_over: bool,
    /// It goes onto the login screen's picture: its flip has FIRST_FLIP to come.
    timed: bool,
}

impl FirstFlip {
    pub fn new(how: Start, behind_the_login: bool) -> Self {
        Self {
            taken_over: !matches!(how, Start::Reset(_)),
            timed: how == Start::Flip && behind_the_login,
        }
    }

    pub fn taken_over(self) -> bool {
        self.taken_over
    }

    /// Whether the first frame's flip is waited for with a timer.
    pub fn timed(self) -> bool {
        self.timed
    }

    pub fn flipped(&mut self) {
        self.taken_over = false;
    }

    pub fn paused(&mut self) {
        self.timed = false;
    }

    /// Whether the reset is still to be done; it is, from now on.
    pub fn use_up(&mut self) -> bool {
        std::mem::take(&mut self.taken_over)
    }
}

/// The heads, as far as a failed frame needs them.
pub trait Screen {
    fn first(&mut self) -> &mut FirstFlip;
    /// Every output off and everything from the start.
    fn reset(&mut self);
    /// Draws every head; what fails comes back as `failed`.
    fn draw(&mut self);
    /// The renderer's recovery.
    fn recover(&mut self, failure: Failure);
}

/// A frame failed, or its flip never came.
pub fn failed(screen: &mut impl Screen, failure: Failure) {
    if screen.first().use_up() {
        tracing::warn!(
            ?failure,
            "the display could not be taken over as it was; turning it off and on"
        );
        screen.reset();
        // Not counted as a failure: this is where a start without a takeover begins.
        if failure != Failure::ContextLost {
            screen.draw();
            return;
        }
    }
    screen.recover(failure);
}

/// FIRST_FLIP is over. Nothing if the flip came, the reset was done or the session is
/// paused.
pub fn late(screen: &mut impl Screen, paused: bool) {
    if screen.first().taken_over() && !paused {
        tracing::warn!("the first page flip did not come");
        failed(screen, Failure::Watchdog);
    }
}

/// The display is ours: outputs nothing is shown on go, and the session is active. Called
/// while the backend is busy: nothing here may call back into it.
pub fn tell(state: &mut Sash, outputs: &[Output], lit: &[Output]) {
    for output in outputs {
        if !lit.contains(output) {
            output::remove(state, output);
        }
    }
    state.idle_session_active(true);
    match lit {
        [_] => state.set_output_dark(false),
        _ => {
            for output in lit {
                if let Some(m) = state.windows.monitor_of_output(output) {
                    state.set_monitor_dark(m, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device whose attempts end as told; DRM master goes with attempt `lost_at`.
    #[derive(Default)]
    struct Fake {
        attempts: Vec<Result<u8, &'static str>>,
        replan: Option<&'static str>,
        lost_at: Option<usize>,
        master: bool,
        calls: Vec<&'static str>,
    }

    impl Device for Fake {
        type Heads = u8;
        fn is_master(&self) -> bool {
            self.master
        }
        fn try_heads(&mut self) -> Result<u8, String> {
            self.calls.push("take");
            let n = self.calls.iter().filter(|c| **c == "take").count();
            if self.lost_at == Some(n) {
                self.master = false;
                return Err("permission denied".into());
            }
            self.attempts.remove(0).map_err(Into::into)
        }
        fn plan_again(&mut self) -> Result<(), String> {
            self.calls.push("plan");
            self.replan.map_or(Ok(()), |err| Err(err.into()))
        }
    }

    fn fake(attempts: &[Result<u8, &'static str>]) -> Fake {
        Fake {
            attempts: attempts.to_vec(),
            master: true,
            ..Fake::default()
        }
    }

    #[test]
    fn as_planned_is_taken_at_once() {
        let mut d = fake(&[Ok(1)]);
        assert_eq!(take(&mut d), Ok(Taken::Ours(1)));
        assert_eq!(d.calls, ["take"]);
    }

    #[test]
    fn a_display_changed_meanwhile_is_planned_again_once() {
        let mut d = fake(&[Err("no such connector"), Ok(2)]);
        assert_eq!(take(&mut d), Ok(Taken::Ours(2)));
        assert_eq!(d.calls, ["take", "plan", "take"]);
        let mut d = fake(&[Err("refused"), Err("refused again"), Ok(3)]);
        assert_eq!(take(&mut d), Err("refused again".into()));
        assert_eq!(d.calls, ["take", "plan", "take"], "once");
        let mut d = fake(&[Err("refused"), Ok(3)]);
        d.replan = Some("no connected display");
        assert_eq!(take(&mut d), Err("no connected display".into()));
        assert_eq!(d.calls, ["take", "plan"]);
    }

    #[test]
    fn master_lost_while_taking_waits_again() {
        let mut d = fake(&[Ok(1)]);
        d.lost_at = Some(1);
        assert_eq!(take(&mut d), Ok(Taken::Lost));
        assert_eq!(d.calls, ["take"], "nothing is tried on a display not ours");
        let mut d = fake(&[Err("refused"), Ok(1)]);
        d.lost_at = Some(2);
        assert_eq!(take(&mut d), Ok(Taken::Lost));
    }

    #[test]
    fn rendering_refused_behind_the_login_screen_is_made_in_front() {
        // Made at once: nobody waits for the display.
        let mut waits = true;
        let made = prepare(&mut waits, || Ok(1), || panic!("not needed"));
        assert_eq!((made, waits), (Ok(1), true));
        // Refused, and made once in front.
        let (in_front, tries) = (std::cell::Cell::new(false), std::cell::Cell::new(0));
        let make = || {
            tries.set(tries.get() + 1);
            in_front.get().then_some(2).ok_or("not now".to_owned())
        };
        let made = prepare(&mut waits, make, || {
            in_front.set(true);
            Ok(())
        });
        assert_eq!((made, waits, tries.get()), (Ok(2), false, 2));
        // Never made, never in front, or in front already: the error, and no loop.
        let mut waits = true;
        let never = || Err::<u8, _>("no".to_owned());
        assert!(prepare(&mut waits, never, || Ok(())).is_err());
        let mut waits = true;
        let made = prepare(&mut waits, never, || Err("told to end".into()));
        assert_eq!(made, Err("told to end".into()));
        let mut waits = false;
        assert!(prepare(&mut waits, never, || panic!("in front already")).is_err());
    }

    /// Heads that refuse the first `refuse` frames.
    struct Shown {
        first: FirstFlip,
        refuse: usize,
        calls: Vec<&'static str>,
    }

    impl Screen for Shown {
        fn first(&mut self) -> &mut FirstFlip {
            &mut self.first
        }
        fn reset(&mut self) {
            self.calls.push("reset");
        }
        fn draw(&mut self) {
            self.calls.push("draw");
            if self.refuse > 0 {
                self.refuse -= 1;
                failed(self, Failure::Frame);
            }
        }
        fn recover(&mut self, _: Failure) {
            self.calls.push("recover");
        }
    }

    fn shown(how: Start, refuse: usize) -> Shown {
        Shown {
            first: FirstFlip::new(how, true),
            refuse,
            calls: Vec::new(),
        }
    }

    #[test]
    fn a_refused_first_flip_resets_the_display_once() {
        for how in [Start::Flip, Start::Modeset] {
            let mut s = shown(how, 1);
            s.draw();
            assert_eq!(s.calls, ["draw", "reset", "draw"]);
            // Refused after the reset too: the recovery's, as at any time.
            let mut s = shown(how, 2);
            s.draw();
            assert_eq!(s.calls, ["draw", "reset", "draw", "recover"]);
        }
        let mut s = shown(Start::Reset("was off"), 1);
        s.draw();
        assert_eq!(s.calls, ["draw", "recover"], "it was reset already");
    }

    #[test]
    fn a_first_flip_that_never_comes_resets_the_display_once() {
        let mut s = shown(Start::Flip, 0);
        s.draw();
        assert!(s.first.timed());
        late(&mut s, false);
        assert_eq!(s.calls, ["draw", "reset", "draw"]);
        late(&mut s, false);
        assert_eq!(s.calls.len(), 3, "once");
        // It came, or the session went away.
        let mut s = shown(Start::Flip, 0);
        s.first.flipped();
        late(&mut s, false);
        let mut away = shown(Start::Flip, 0);
        late(&mut away, true);
        assert!(s.calls.is_empty() && away.calls.is_empty());
    }

    #[test]
    fn a_lost_context_resets_and_is_recovered() {
        let mut s = shown(Start::Flip, 0);
        failed(&mut s, Failure::ContextLost);
        assert_eq!(s.calls, ["reset", "recover"]);
    }

    #[test]
    fn only_a_flip_behind_the_login_screen_is_timed() {
        assert!(FirstFlip::new(Start::Flip, true).timed());
        assert!(!FirstFlip::new(Start::Flip, false).timed());
        assert!(!FirstFlip::new(Start::Modeset, true).timed());
        let mut first = FirstFlip::new(Start::Flip, true);
        first.paused();
        assert!(!first.timed() && first.taken_over());
    }
}
