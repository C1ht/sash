// SPDX-License-Identifier: Apache-2.0

//! The desktop's first moments after the login screen (owner, 2026-12-25): the lock
//! screen's clock and picture, which the login screen ended on, rise off the top over the
//! live desktop, as at an unlock (ghosts::lock_lift: the same time and curve).
//!
//! No pixel comes from the login screen. The user's own shell draws the picture itself, on
//! one overlay surface per display named NAMESPACE, before the display is ours. It is a
//! picture and nothing else: never hit, never given the keyboard, never in a screenshot,
//! and no part of the session lock. The session is open and takes input all the while.
//!
//! - It is taken only at a login that sash-dm hands over (handover.rs), from the shell,
//!   until the first frame is on the display. A later surface of that name is closed.
//! - The first frame waits for it as for the wallpaper and the dock, within the same caps
//!   (backend/drm/startup.rs, waiting.rs). The shell takes back a surface it cannot draw.
//! - Its last picture is kept with the first frame and the shell's surfaces are closed: from
//!   then on nothing the shell does can leave it standing.
//! - It rises once every display shows it and the desktop under it is drawn, at the latest
//!   STAND after the first display did. A frame that comes late moves it by STEP at most:
//!   a slow frame is no jump. It is gone LIMIT after it was shown whatever happens.
//! - The session lock ends it at once. Animations off: there is none.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use crate::{ghosts::LauncherSnap, monitors::MonitorId, motion::LOCK_SLIDE, state::Sash};

/// The shell's surfaces for it.
pub const NAMESPACE: &str = "arrival";
/// The longest it stands still over a desktop that is not drawn yet (PROPOSAL).
pub const STAND: Duration = Duration::from_millis(377);
/// The most one frame moves it by (PROPOSAL).
pub const STEP: Duration = Duration::from_millis(34);
/// The longest it is on the display (PROPOSAL).
pub const LIMIT: Duration = Duration::from_millis(987);
/// The longest it is kept for a first page flip nobody reports (PROPOSAL; the flip
/// watchdog's time).
pub const UNSEEN: Duration = Duration::from_secs(2);
/// The display taken this long after READY: nobody has just seen the login screen, someone
/// went to another console first (PROPOSAL; what sash-dm gives the desktop to show).
pub const AWAY: Duration = Duration::from_secs(3);

/// When it stands, rises and is gone, apart from what is drawn.
#[derive(Debug)]
struct Rise {
    /// The first frame with it was drawn.
    drawn: Instant,
    /// It is on a display.
    shown: Option<Instant>,
    /// How far it has risen, and when that was last looked at.
    rising: Option<(Duration, Instant)>,
}

impl Rise {
    fn new(now: Instant) -> Self {
        Self {
            drawn: now,
            shown: None,
            rising: None,
        }
    }

    fn over(&self, now: Instant) -> bool {
        match self.shown {
            Some(shown) => now.saturating_duration_since(shown) >= LIMIT,
            None => now.saturating_duration_since(self.drawn) >= UNSEEN,
        }
    }

    /// How long it has been rising at `now`; None: it is gone. `ready`: every display
    /// shows it and the desktop is drawn.
    fn risen(&mut self, now: Instant, ready: bool) -> Option<Duration> {
        if self.over(now) {
            return None;
        }
        let Some(shown) = self.shown else {
            return Some(Duration::ZERO);
        };
        let Some((risen, last)) = self.rising.as_mut() else {
            let stood = now.saturating_duration_since(shown);
            if ready || stood >= STAND {
                let stood_ms = stood.as_millis() as u64;
                tracing::info!(stood_ms, ready, "the login screen's picture rises");
                self.rising = Some((Duration::ZERO, now));
            }
            return Some(Duration::ZERO);
        };
        *risen += now.saturating_duration_since(*last).min(STEP);
        *last = now.max(*last);
        (*risen < LOCK_SLIDE).then_some(*risen)
    }
}

#[derive(Default)]
pub struct Arrival {
    /// A login handed over by sash-dm whose first frame is not on the display yet: the
    /// shell's surfaces are taken.
    open: bool,
    /// The first frame waits for them.
    awaited: bool,
    /// READY was said to sash-dm.
    ready: Option<Instant>,
    /// Each display's picture as the first frame drew it, and whether it shows there.
    pictures: Vec<(MonitorId, LauncherSnap, bool)>,
    rise: Option<Rise>,
}

impl Arrival {
    /// main.rs: sash-dm handed a login over.
    pub fn expect(&mut self) {
        self.open = true;
        self.awaited = true;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The first frame waits for it no longer (what is there is still shown).
    pub fn stop_waiting(&mut self) {
        self.awaited = false;
    }

    /// READY goes to sash-dm: the pictures are there, or not waited for again.
    pub fn ready(&mut self, now: Instant) {
        self.awaited = false;
        self.ready = Some(now);
    }

    /// The display is taken: too late for a picture of the login screen?
    pub fn is_late(&self, now: Instant) -> bool {
        let since = |ready| now.saturating_duration_since(ready);
        self.ready.is_some_and(|ready| since(ready) > AWAY)
    }

    pub fn is_awaited(&self) -> bool {
        self.open && self.awaited
    }

    pub fn is_shown(&self) -> bool {
        self.rise.is_some()
    }

    /// Whether it stands or rises at `now`: what would hold a frame up waits. Never for
    /// longer than it may be there, whether or not frames come.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.rise.as_ref().is_some_and(|rise| !rise.over(now))
    }

    /// `monitor`'s picture, if it was kept.
    pub fn has(&self, monitor: MonitorId) -> bool {
        self.pictures.iter().any(|(m, ..)| *m == monitor)
    }

    pub fn keep(&mut self, monitor: MonitorId, picture: LauncherSnap, now: Instant) {
        if self.open && !self.has(monitor) {
            self.pictures.push((monitor, picture, false));
            self.rise.get_or_insert_with(|| Rise::new(now));
        }
    }

    /// How long it has been rising at `now`; None: it is gone, and so are its pictures.
    pub fn risen(&mut self, now: Instant, desktop_drawn: bool) -> Option<Duration> {
        let everywhere = self.pictures.iter().all(|(.., shown)| *shown);
        let risen = self.rise.as_mut()?.risen(now, desktop_drawn && everywhere);
        if risen.is_none() {
            let shown = self.rise.take().and_then(|rise| rise.shown);
            let shown_ms = shown.map(|s| now.saturating_duration_since(s).as_millis() as u64);
            tracing::info!(shown_ms, "the login screen's picture is gone");
            self.pictures.clear();
        }
        risen
    }

    pub fn picture(&self, monitor: MonitorId) -> Option<&LauncherSnap> {
        self.pictures
            .iter()
            .find(|(m, ..)| *m == monitor)
            .map(|(_, picture, _)| picture)
    }
}

impl Sash {
    /// A frame is on `monitor`'s display. The first one ends the shell's part: its
    /// surfaces are closed, and no other is taken.
    pub fn arrival_flipped(&mut self, monitor: MonitorId) {
        let now = self.motion.clock_now();
        let arrival = self.arrival.get_mut();
        for (_, _, shown) in arrival.pictures.iter_mut().filter(|(m, ..)| *m == monitor) {
            *shown = true;
        }
        if let Some(rise) = &mut arrival.rise
            && arrival.pictures.iter().any(|(.., shown)| *shown)
        {
            rise.shown.get_or_insert(now);
        }
        if std::mem::take(&mut arrival.open) {
            tracing::info!(
                displays = arrival.pictures.len(),
                "the login screen's picture shows"
            );
            self.close_arrival_surfaces();
        }
        if self.arrival.get_mut().is_shown() {
            self.request_redraw();
        }
    }

    /// There is no picture (any longer): the desktop just shows.
    pub fn end_arrival(&mut self) {
        let was = std::mem::take(&mut self.arrival);
        if was.borrow().open {
            self.close_arrival_surfaces();
        }
        if was.borrow().is_shown() {
            self.request_redraw();
        }
    }

    fn close_arrival_surfaces(&mut self) {
        for entry in self.layers.entries.iter().filter(|e| e.arrival) {
            entry.handle.send_close();
        }
    }

    /// Whether the first frame still waits for a display's picture.
    pub fn arrival_missing(&self) -> bool {
        self.arrival.borrow().is_awaited()
            && self.motion.enabled()
            && self.windows.monitors().iter().any(|m| {
                !self
                    .layers
                    .entries
                    .iter()
                    .any(|e| e.arrival && e.monitor == m.id && e.mapped.is_some())
            })
    }
}

/// `Sash`'s, looked at while drawing.
pub type Cell = RefCell<Arrival>;

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(4);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The clock starts with the first frame that is seen, not the one drawn: a display
    /// that needs its time to come on loses nothing of the slide.
    #[test]
    fn it_stands_until_it_is_seen_and_then_rises_in_the_locks_time() {
        let t = Instant::now();
        let mut rise = Rise::new(t);
        assert_eq!(rise.risen(t + ms(700), true), Some(Duration::ZERO));
        rise.shown = Some(t + ms(700));
        let mut now = t + ms(701);
        assert_eq!(rise.risen(now, true), Some(Duration::ZERO));
        let start = now;
        let mut last = Duration::ZERO;
        while let Some(risen) = rise.risen(now, true) {
            assert!(risen >= last && risen - last <= FRAME);
            last = risen;
            now += FRAME;
        }
        let took = now - start;
        assert!(took >= LOCK_SLIDE && took <= LOCK_SLIDE + 2 * FRAME);
    }

    #[test]
    fn it_waits_for_the_desktop_but_not_for_long() {
        let t = Instant::now();
        let mut rise = Rise::new(t);
        rise.shown = Some(t);
        assert_eq!(rise.risen(t + STAND - ms(1), false), Some(Duration::ZERO));
        assert!(rise.rising.is_none());
        rise.risen(t + STAND, false);
        assert!(rise.rising.is_some());
        // Once it moves nothing holds it.
        assert_eq!(rise.risen(t + STAND + ms(8), false), Some(ms(8)));
    }

    #[test]
    fn a_late_frame_is_a_small_step() {
        let t = Instant::now();
        let mut rise = Rise::new(t);
        rise.shown = Some(t);
        rise.risen(t, true);
        assert_eq!(rise.risen(t + ms(300), true), Some(STEP));
        assert_eq!(rise.risen(t + ms(304), true), Some(STEP + ms(4)));
    }

    #[test]
    fn it_never_stays() {
        let t = Instant::now();
        // One frame every quarter of a second.
        let mut rise = Rise::new(t);
        rise.shown = Some(t);
        assert!(rise.risen(t, true).is_some());
        assert!(rise.risen(t + ms(500), true).is_some());
        assert_eq!(rise.risen(t + LIMIT, true), None);
        // No page flip is ever reported.
        let mut rise = Rise::new(t);
        assert!(rise.risen(t + UNSEEN - ms(1), true).is_some());
        assert_eq!(rise.risen(t + UNSEEN, true), None);
    }

    /// A picture that stands as long as it may still has twice the slide's time to go.
    #[test]
    fn the_limits_fit_together() {
        const { assert!(STAND.as_millis() + 2 * LOCK_SLIDE.as_millis() <= LIMIT.as_millis()) };
        const { assert!(STEP.as_millis() * 4 < LOCK_SLIDE.as_millis()) };
    }

    #[test]
    fn nothing_is_expected_unless_asked() {
        let mut arrival = Arrival::default();
        assert!(!arrival.is_open() && !arrival.is_awaited());
        assert_eq!(arrival.risen(Instant::now(), true), None);
        arrival.expect();
        assert!(arrival.is_open() && arrival.is_awaited());
        arrival.stop_waiting();
        assert!(arrival.is_open() && !arrival.is_awaited());
    }

    #[test]
    fn it_does_not_come_minutes_later() {
        let t = Instant::now();
        let mut arrival = Arrival::default();
        arrival.expect();
        assert!(!arrival.is_late(t + ms(60_000)), "it never waited");
        arrival.ready(t);
        assert!(!arrival.is_awaited() && !arrival.is_late(t + AWAY));
        assert!(arrival.is_late(t + AWAY + ms(1)));
    }
}
