// SPDX-License-Identifier: Apache-2.0

//! What the DRM backend does when the session pauses (VT switch away) or resumes, as
//! an ordered list of steps the backend carries out. On pause: stop rendering, give up
//! input, then the DRM device. On resume: take the DRM device back, reset its state
//! (another compositor may have changed it), take input back, redraw everything.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    StopRendering,
    SuspendInput,
    PauseDrm,
    /// The device is let go with nothing put back: what is on it stays.
    LeaveDrm,
    ActivateDrm,
    ResetDrmState,
    ResumeInput,
    RedrawAll,
}

#[derive(Debug, Default)]
pub struct SessionTracker {
    paused: bool,
    /// The login is over (`login_over`).
    left: bool,
}

impl SessionTracker {
    /// The login screen only stays until the desktop shows (greeter.rs): the display is
    /// never touched again once the session paused, also when it comes back; only the
    /// input devices are followed, for the keys that switch the VT.
    pub fn login_over(&mut self) {
        self.left = true;
    }

    /// The display was let go after the login.
    pub fn is_left(&self) -> bool {
        self.left
    }

    /// Steps for a pause; none if already paused.
    pub fn pause(&mut self) -> Vec<Step> {
        if self.left {
            self.paused = true;
            return vec![Step::StopRendering, Step::SuspendInput, Step::LeaveDrm];
        }
        if std::mem::replace(&mut self.paused, true) {
            return Vec::new();
        }
        vec![Step::StopRendering, Step::SuspendInput, Step::PauseDrm]
    }

    /// Steps for a resume; none if not paused.
    pub fn resume(&mut self) -> Vec<Step> {
        if self.left {
            return vec![Step::ResumeInput];
        }
        if !std::mem::replace(&mut self.paused, false) {
            return Vec::new();
        }
        vec![
            Step::ActivateDrm,
            Step::ResetDrmState,
            Step::ResumeInput,
            Step::RedrawAll,
        ]
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_then_resume() {
        let mut session = SessionTracker::default();
        assert_eq!(
            session.pause(),
            [Step::StopRendering, Step::SuspendInput, Step::PauseDrm]
        );
        assert!(session.is_paused());
        assert_eq!(
            session.resume(),
            [
                Step::ActivateDrm,
                Step::ResetDrmState,
                Step::ResumeInput,
                Step::RedrawAll
            ]
        );
        assert!(!session.is_paused());
    }

    #[test]
    fn repeated_events_do_nothing() {
        let mut session = SessionTracker::default();
        assert!(session.resume().is_empty(), "resume while active");
        assert!(!session.pause().is_empty());
        assert!(session.pause().is_empty(), "pause while paused");
        assert!(!session.resume().is_empty());
        assert!(session.resume().is_empty());
    }

    #[test]
    fn after_the_login_the_display_is_never_touched_again() {
        let mut session = SessionTracker::default();
        session.login_over();
        for _ in 0..2 {
            let steps = session.pause();
            assert_eq!(
                steps,
                [Step::StopRendering, Step::SuspendInput, Step::LeaveDrm]
            );
            assert!(session.is_paused());
            assert_eq!(session.resume(), [Step::ResumeInput]);
            assert!(session.is_paused(), "the display is not taken back");
        }
    }

    #[test]
    fn the_device_is_released_last_and_taken_back_first() {
        let mut session = SessionTracker::default();
        assert_eq!(session.pause().last(), Some(&Step::PauseDrm));
        assert_eq!(session.resume().first(), Some(&Step::ActivateDrm));
    }
}
