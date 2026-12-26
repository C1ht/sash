// SPDX-License-Identifier: Apache-2.0

//! The login screen's last picture (owner, 2026-12-25). When the login screen stays until
//! the desktop shows, and the desktop is Sash, it stays as it is after the right password,
//! field, avatar and all, until the desktop is ready; then everything but the lock screen's
//! clock and its picture fades out. This program has to be gone before the desktop even
//! starts, so sash-wm does the fading (its farewell.rs). What it fades to is drawn here,
//! before this program ends, on a surface below the screen that nobody sees yet: what the
//! other displays show already (`LockScreen::clock_view`), and what the user's own shell
//! draws once more over the desktop, to rise off it as at an unlock (shell/arrival.rs).
//!
//! The program ends once sash-wm has drawn a frame with it, at the latest LONGEST after the
//! start: a display that shows nothing holds up no login.

use std::time::Duration;

use sash_ui::{
    app::{Ctl, SurfaceId},
    panel::{Keyboard, Layer, PanelSpec},
};

use super::{Greeter, LEAVE_TIMER, displays::full_screen};
use crate::lockscreen::LockScreen;

/// The longest it takes (PROPOSAL).
pub(super) const LONGEST: Duration = Duration::from_millis(377);
/// The surface's name, which sash-wm knows it by.
const NAMESPACE: &str = "login-last";
/// sash-wm took the picture once it has shown this many frames since: the first may have
/// been on its way already.
const FRAMES: u8 = 2;

#[derive(Clone, Copy)]
pub(super) struct Last {
    pub surface: SurfaceId,
    /// It was drawn, and so many frames were shown since.
    shown: Option<u8>,
}

impl Last {
    pub fn drew(&mut self) {
        self.shown.get_or_insert(0);
    }

    /// A frame was shown (the first ones come before the picture); whether sash-wm has it.
    fn taken(&mut self) -> bool {
        self.shown.as_mut().is_some_and(|n| {
            *n += 1;
            *n > FRAMES
        })
    }
}

impl Greeter {
    /// Draws what the screen fades to, then ends. False: nothing fades (the login screen
    /// does not stay, another desktop comes, animations off, nothing shown).
    pub(super) fn draw_last(&mut self, ctl: &mut Ctl) -> bool {
        let sash = self
            .screen
            .as_ref()
            .and_then(LockScreen::chosen_session)
            .and_then(|i| self.sessions.get(i))
            .is_some_and(|s| s.id == super::data::SASH_SESSION);
        if !sash || !self.stays || !self.animations() || self.size.is_none() {
            return false;
        }
        let surface = ctl.create_layer(PanelSpec {
            layer: Layer::Top,
            ..full_screen(NAMESPACE, Keyboard::None, self.on)
        });
        self.last = Some(Last {
            surface,
            shown: None,
        });
        self.leaving = Some(ctl.now());
        ctl.timer(LEAVE_TIMER, LONGEST);
        true
    }

    /// The surface with what the screen fades to (tests).
    pub fn last_surface(&self) -> Option<SurfaceId> {
        self.last.map(|last| last.surface)
    }

    /// A frame of its surface was shown.
    pub(super) fn last_frame(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        let Some(last) = self.last.as_mut().filter(|l| l.surface == surface) else {
            return;
        };
        if last.taken() {
            ctl.quit();
        } else {
            // Asks for the next one.
            ctl.damage(surface, sash_ui::Rect::new(0, 0, 1, 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_before_the_picture_do_not_count() {
        let mut last = Last {
            surface: Ctl::detached().create_layer(full_screen("x", Keyboard::None, None)),
            shown: None,
        };
        assert!(!last.taken() && !last.taken() && !last.taken());
        last.drew();
        assert!(!last.taken());
        last.drew();
        assert!(!last.taken() && last.taken());
    }
}
