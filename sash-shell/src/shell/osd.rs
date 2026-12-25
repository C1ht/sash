// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the volume and brightness indicator (crate::osd): a key asks
//! the system worker for the change and waits for the level it reads back; the
//! indicator then shows that level (never a guess). It leaves 1.5 s after the last
//! change; with quick settings open its own slider moves instead.

use std::time::{Duration, Instant};

use sash_ui::{
    Input, View,
    app::{Ctl, SurfaceId},
};

use super::Shell;
use crate::{
    osd::{self, Asked, Kind, Osd},
    popover,
    system::{
        Request as SystemRequest,
        audio::{Device, Level, STEP},
    },
};

/// The indicator's time is up (it leaves, or it has faded out).
pub(super) const OSD_TIMER: u64 = 13;

pub(super) struct OsdSurface {
    pub surface: SurfaceId,
    pub osd: Osd,
    /// When it leaves (STAY after the last change), and when it is gone (OUT later).
    leave_at: Duration,
    gone_at: Option<Duration>,
}

impl Shell {
    /// The indicator's timer tag (tests).
    pub const OSD_TIMER: u64 = OSD_TIMER;

    fn osd_now(&self) -> Duration {
        self.epoch.elapsed()
    }

    /// A volume or brightness key went to the worker: show what it reads back.
    pub(super) fn osd_wanted(&mut self, kind: Kind) {
        self.osd_wanted = Some(kind);
    }

    /// The worker read a level back: the indicator shows it if a key asked for it.
    pub(super) fn osd_replied(&mut self, audio: bool, brightness: bool, ctl: &mut Ctl) {
        let Some(kind) = self.osd_wanted else {
            return;
        };
        let level = match kind {
            Kind::Volume if audio => self.audio.0.map(|l| (l.percent, l.muted)),
            Kind::Brightness if brightness => self.brightness.map(|p| (p, false)),
            _ => return,
        };
        self.osd_wanted = None;
        // Quick settings open: its own slider moved (set_quick); none unavailable.
        let quick_open = self
            .popover
            .as_ref()
            .is_some_and(|p| p.kind == popover::Kind::QuickSettings);
        if let Some((percent, muted)) = level
            && !quick_open
            && self.lock.surface.is_none()
        {
            self.show_osd(kind, percent, muted, ctl);
        }
    }

    pub(super) fn show_osd(&mut self, kind: Kind, percent: u8, muted: bool, ctl: &mut Ctl) {
        let now = self.osd_now();
        let animate = self.animations();
        let coming = self.osd.is_none();
        if coming {
            let osd = Osd::new(self.theme, self.glass(), self.loader.clone(), kind);
            let surface = ctl.create_layer(osd::spec(self.dock().side, self.dock().zone()));
            let card = (osd::WIDTH as u32, osd::HEIGHT as u32);
            self.blur(Some(surface), card, osd::RADIUS as u32, ctl);
            self.osd = Some(OsdSurface {
                surface,
                osd,
                leave_at: now,
                gone_at: None,
            });
        }
        let Some(s) = &mut self.osd else {
            return;
        };
        s.osd.show(kind, percent, muted, coming, now, animate);
        s.leave_at = now + osd::STAY;
        let left = s.gone_at.take().is_some();
        let surface = s.surface;
        if left {
            // It was fading out, its shadow gone already.
            ctl.set_glass_shadow(surface, true);
        }
        // One timer: armed already, it finds the later `leave_at` and waits again (one
        // per key press before; optimisation pass, 2026-12-20).
        self.arm_osd_timer(osd::STAY, ctl);
        self.flush_osd(surface, ctl);
    }

    /// Arms the indicator's timer unless it is armed.
    fn arm_osd_timer(&mut self, after: Duration, ctl: &mut Ctl) {
        if !self.osd_timer_armed {
            self.osd_timer_armed = true;
            ctl.timer(OSD_TIMER, after);
        }
    }

    pub(super) fn osd_timer(&mut self, ctl: &mut Ctl) {
        self.osd_timer_armed = false;
        let now = self.osd_now();
        let animate = self.animations();
        let Some(s) = &mut self.osd else {
            return;
        };
        if let Some(gone) = s.gone_at {
            if now >= gone {
                self.close_osd(ctl);
            } else {
                self.arm_osd_timer(gone - now, ctl);
            }
            return;
        }
        if now < s.leave_at {
            // Changed since the timer was armed.
            let wait = s.leave_at - now;
            self.arm_osd_timer(wait, ctl);
            return;
        }
        s.osd.leave(now, animate);
        let out = if animate { osd::OUT } else { Duration::ZERO };
        s.gone_at = Some(now + out);
        let surface = s.surface;
        // The card fades within its surface; its shadow, drawn by sash-wm, goes first.
        ctl.set_glass_shadow(surface, false);
        self.arm_osd_timer(out, ctl);
        self.flush_osd(surface, ctl);
    }

    pub(super) fn close_osd(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.osd.take() {
            self.blurred.remove(&s.surface);
            ctl.destroy(s.surface);
        }
    }

    pub(super) fn osd_surface(&self) -> Option<SurfaceId> {
        self.osd.as_ref().map(|s| s.surface)
    }

    pub(super) fn osd_input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some(s) = &mut self.osd else {
            return;
        };
        let damage = View::input(&mut s.osd.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(s.surface, *rect);
        }
        let kind = s.osd.kind;
        let asked = s.osd.take_asked(STEP);
        if asked.is_empty() {
            return;
        }
        if kind == Kind::Brightness && self.lights_known() {
            for a in asked {
                match a {
                    Asked::Set(p) => self.set_active_light(p, ctl),
                    Asked::Step(by) => {
                        if let Some(p) = self.step_lights(by, ctl) {
                            self.show_light_osd(p, ctl);
                        }
                    }
                }
            }
            let now = self.osd_now();
            if let Some(s) = &mut self.osd
                && !s.osd.leaving()
            {
                s.leave_at = now + osd::STAY;
            }
            return;
        }
        let Some(system) = &self.system else {
            return;
        };
        for a in asked {
            match (kind, a) {
                (Kind::Volume, Asked::Set(p)) => {
                    system.send(SystemRequest::SetVolume(Device::Output, p));
                    system.send(SystemRequest::SetMute(Device::Output, false));
                    self.audio.0 = Some(Level {
                        percent: p,
                        muted: false,
                    });
                    self.level_set = Some(Instant::now());
                }
                (Kind::Volume, Asked::Step(by)) => {
                    system.send(SystemRequest::SetMute(Device::Output, false));
                    system.send(SystemRequest::StepVolume(Device::Output, by));
                    self.osd_wanted = Some(Kind::Volume);
                }
                (Kind::Brightness, Asked::Set(p)) => {
                    let p = p.max(crate::system::brightness::MIN_PERCENT);
                    system.send(SystemRequest::SetBrightness(p));
                    self.brightness = Some(p);
                    self.level_set = Some(Instant::now());
                }
                (Kind::Brightness, Asked::Step(by)) => {
                    system.send(SystemRequest::StepBrightness(by));
                    self.osd_wanted = Some(Kind::Brightness);
                }
            }
        }
        // A drag keeps it up as long as a key would.
        let now = self.osd_now();
        if let Some(s) = &mut self.osd
            && !s.osd.leaving()
        {
            s.leave_at = now + osd::STAY;
        }
    }

    fn flush_osd(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        if let Some(s) = &mut self.osd {
            let damage = s.osd.ui.take_damage();
            for rect in damage.rects() {
                ctl.damage(surface, *rect);
            }
        }
    }
}
