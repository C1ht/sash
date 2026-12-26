// SPDX-License-Identifier: Apache-2.0

//! The login screen's last fade (owner, 2026-12-25): after an accepted login it stays as it
//! is, field, avatar and all, until the desktop behind it is ready; then everything but the
//! clock and the picture fades out, and the desktop takes over at once.
//!
//! sash-greeter has to be gone long before that (greeter.rs), so sash-wm does it. Before
//! sash-greeter ends it draws the end once more, the lock screen's clock view, on a surface
//! of its own below its screen (NAMESPACE, the top layer: never seen while the screen is
//! over it). The textures of both are kept as each frame draws them, and mixed here.
//!
//! - It starts when sash-dm says so on the socket it has with the login screen, whose
//!   sending half was shut for good at the end of the login. sash-wm hangs up when the end
//!   is on the display: only then nobody waits for it any more.
//! - Only one display has it: the others show the clock already, and are not drawn again.
//! - Nothing is kept (another desktop, animations off, a sash-greeter that failed): the
//!   socket hangs up at the end of the login, and the picture stays as it is.
//! - sash-dm waits for a moment only (its `Limits::fade`), whatever happens here.

use std::{cell::RefCell, time::Instant};

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};

use crate::{
    ghosts::LauncherSnap,
    monitors::MonitorId,
    motion::{FADE, ease, progress},
    state::Sash,
};

/// sash-greeter's surface with the end of the fade, and its screen's.
pub const NAMESPACE: &str = "login-last";
const SCREEN: &str = "login";

struct Pictures {
    monitor: MonitorId,
    screen: LauncherSnap,
    clock: LauncherSnap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Not told to fade, or not to be drawn any more.
    #[default]
    Still,
    /// Told to; the first frame starts it.
    Told,
    Fading(Instant),
    /// The end was drawn; it is over once that shows.
    Drawn,
}

#[derive(Default)]
pub struct Farewell {
    pictures: Option<Pictures>,
    stage: Stage,
}

impl Farewell {
    pub fn keep(&mut self, monitor: MonitorId, screen: LauncherSnap, clock: LauncherSnap) {
        self.pictures = Some(Pictures {
            monitor,
            screen,
            clock,
        });
    }

    pub fn is_kept(&self) -> bool {
        self.pictures.is_some()
    }

    /// Told to fade; false: there is nothing to.
    fn tell(&mut self) -> bool {
        if self.pictures.is_some() && self.stage == Stage::Still {
            self.stage = Stage::Told;
        }
        self.stage != Stage::Still
    }

    pub fn is_told(&self) -> bool {
        self.stage != Stage::Still
    }

    /// Whether `monitor` is to be drawn.
    fn draws(&self, monitor: MonitorId) -> bool {
        self.stage != Stage::Still && self.pictures.as_ref().is_some_and(|p| p.monitor == monitor)
    }

    /// The screen, how much of it is left at `now`, and the clock view below it.
    pub fn at(&mut self, now: Instant) -> Option<(&LauncherSnap, f32, &LauncherSnap)> {
        let start = match self.stage {
            Stage::Still => return None,
            Stage::Told => {
                self.stage = Stage::Fading(now);
                now
            }
            Stage::Fading(start) => start,
            Stage::Drawn => now.checked_sub(FADE).unwrap_or(now),
        };
        let gone = progress(start, now, FADE);
        let left = if self.stage == Stage::Drawn || gone >= 1.0 {
            self.stage = Stage::Drawn;
            0.0
        } else {
            1.0 - ease(gone) as f32
        };
        let p = self.pictures.as_ref()?;
        Some((&p.screen, left, &p.clock))
    }
}

/// `Sash`'s, looked at while drawing.
pub type Cell = RefCell<Farewell>;

impl Sash {
    /// sash-greeter's screen and the end of its fade on the monitor being drawn, both
    /// drawn by it, while the login screen is to stay.
    pub fn farewell_surfaces(&self) -> Option<[(WlSurface, Point<i32, Logical>); 2]> {
        if !self.greeter.as_ref().is_some_and(|g| g.stays() && !g.done) || !self.motion.enabled() {
            return None;
        }
        let of = |name| self.greeters_surface(self.windows.id, name);
        Some([of(SCREEN)?, of(NAMESPACE)?])
    }

    /// Whether monitor `m` is drawn although the login is over: its picture fades.
    pub fn farewell_draws(&self, m: usize) -> bool {
        self.farewell.borrow().draws(self.windows.monitor(m).id)
    }

    /// sash-dm is about to bring the desktop to the front. False: nothing is to fade.
    pub fn say_farewell(&mut self) -> bool {
        let fades = self.farewell.get_mut().tell();
        if fades {
            tracing::info!("the login screen fades to its clock");
            self.request_redraw();
        }
        fades
    }

    /// A frame is on `monitor`'s display: the last one?
    pub fn farewell_flipped(&mut self, monitor: MonitorId) {
        let farewell = self.farewell.get_mut();
        if farewell.stage == Stage::Drawn && farewell.draws(monitor) {
            tracing::info!("the login screen has faded");
            self.end_farewell();
        }
    }

    /// Nothing fades (any longer): what is on the display stays, and sash-dm sees its
    /// socket hang up.
    pub fn end_farewell(&mut self) {
        *self.farewell.get_mut() = Farewell::default();
        self.hang_up_on_daemon();
    }
}
