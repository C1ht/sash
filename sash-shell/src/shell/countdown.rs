// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the countdown before Restart, Shut down and Log out
//! (crate::countdown): its surface over the active monitor, blurred behind, and what it
//! ends in. Whatever ends it takes it away first, so it acts once.

use std::time::{Duration, Instant};

use sash_ui::{
    Input, Rect, Ui, View,
    app::{Ctl, SurfaceId},
};

use super::{Shell, lock::LockPhase};
use crate::countdown::{self, Answer, Countdown, Leave, Tick};

pub(super) const COUNTDOWN_TIMER: u64 = 0x4c45_4156;

impl Shell {
    /// Starts counting, in place of one that runs. Nothing while locked.
    pub(super) fn start_countdown(&mut self, leave: Leave, ctl: &mut Ctl) {
        if self.lock_phase() != LockPhase::Unlocked {
            return;
        }
        self.stop_log_out(ctl);
        self.stop_countdown(ctl);
        self.close_launcher(ctl);
        self.close_popover(ctl);
        self.close_menu(ctl);
        let surface = ctl.create_layer(countdown::spec());
        let countdown = Countdown::new(self.theme, leave, Instant::now());
        self.countdown = Some((surface, countdown));
        self.countdown_timer(ctl);
    }

    /// The whole screen behind it is blurred while glass is on.
    pub(super) fn countdown_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        let glass = self.glass();
        if let Some((surface, countdown)) = &mut self.countdown {
            View::configure(&mut countdown.ui, size);
            let all = Rect::sized(size.0 as i32, size.1 as i32);
            ctl.set_blur(*surface, glass.then_some((all, 0)));
        }
    }

    /// A second went by, or a timer of an earlier countdown came: the clock decides.
    pub(super) fn countdown_timer(&mut self, ctl: &mut Ctl) {
        let Some((surface, countdown)) = &mut self.countdown else {
            return;
        };
        match countdown.tick(Instant::now()) {
            Tick::Wait(after) => {
                let damage = countdown.ui.take_damage();
                for rect in damage.rects() {
                    ctl.damage(*surface, *rect);
                }
                ctl.timer(COUNTDOWN_TIMER, after);
            }
            Tick::Over => self.finish_countdown(ctl),
        }
    }

    pub(super) fn countdown_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some((surface, countdown)) = &mut self.countdown else {
            return;
        };
        for rect in View::input(&mut countdown.ui, input, now).rects() {
            ctl.damage(*surface, *rect);
        }
        match countdown.handle(Instant::now()) {
            Some(Answer::Cancel) => self.stop_countdown(ctl),
            Some(Answer::Now) => self.finish_countdown(ctl),
            None => {}
        }
    }

    fn finish_countdown(&mut self, ctl: &mut Ctl) {
        if let Some((surface, countdown)) = self.countdown.take() {
            ctl.destroy(surface);
            // (Log out asks the apps to close, and about those that stay.)
            self.power(countdown.leave().power(), ctl);
        }
    }

    /// Cancelled, or locked or put to sleep meanwhile.
    pub(super) fn stop_countdown(&mut self, ctl: &mut Ctl) {
        if let Some((surface, _)) = self.countdown.take() {
            ctl.destroy(surface);
        }
    }

    /// The compositor closed it: as Cancel, since nobody sees it count.
    pub(super) fn countdown_closed(&mut self, surface: SurfaceId) {
        if self.countdown_surface() == Some(surface) {
            self.countdown = None;
        }
    }

    /// Its surface while it counts (tests too).
    pub fn countdown_surface(&self) -> Option<SurfaceId> {
        self.countdown.as_ref().map(|(s, _)| *s)
    }

    pub(super) fn countdown_ui(&mut self, surface: SurfaceId) -> Option<&mut Ui> {
        let (ours, countdown) = self.countdown.as_mut()?;
        (*ours == surface).then_some(&mut countdown.ui)
    }
}
