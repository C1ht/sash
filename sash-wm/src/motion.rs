// SPDX-License-Identifier: Apache-2.0

//! Window motion (owner, 2026-12-10; docs/animation-investigation.md, step 1): what is
//! drawn follows the layout over a short time; the layout itself never waits.
//!
//! Each frame, `update` compares every visible window's rectangle with the one it had
//! the frame before. A change starts a track from the rectangle drawn now (so a change
//! during a motion carries on from where the window is drawn) to the new one. Nothing
//! moves while a pointer drag runs, for a window entering or leaving fullscreen, for a
//! window seen for the first time, or when the output changes size: those jump, as
//! before. Rendering asks `drawn` for the rectangle to draw; hit-testing and configures
//! never look here.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::layout::{Rect, WindowId};

/// Things that travel: tiling changes, floating and tiled, snap, maximize, restore
/// (docs/design.md, "Motion": 233 ms).
pub const TRAVEL: Duration = Duration::from_millis(233);
/// Small direct feedback: a keyboard move or resize step (docs/design.md: 89 ms).
pub const STEP: Duration = Duration::from_millis(89);
/// Things that go away: a closing window (docs/design.md: 144 ms).
pub const FADE: Duration = Duration::from_millis(144);
/// An opening window grows from this fraction of its size, a closing one shrinks to it
/// (docs/design.md: 95%).
pub const GROW_FROM: f64 = 0.95;

/// The curve (docs/design.md): cubic-bezier(0.2, 0, 0, 1), an ease-out.
const CURVE: (f64, f64, f64, f64) = (0.2, 0.0, 0.0, 1.0);

/// The eased progress for linear progress `t` (0..=1) on the cubic Bézier through
/// (0, 0), (x1, y1), (x2, y2), (1, 1): x(s) = t is solved for s, then y(s) returned.
pub fn ease(t: f64) -> f64 {
    bezier_ease(CURVE, t)
}

/// The lock screen's slide (owner, 2026-12-15: "the speed has like a curve", then "it
/// doesn't feel responsive"): cubic-bezier(0.16, 1, 0.3, 1), a strong ease-out: it
/// moves at full speed on the first frame and slows clearly into place (PROPOSAL). An
/// ease-in-out felt late, its first third barely moving.
const LOCK_CURVE: (f64, f64, f64, f64) = (0.16, 1.0, 0.3, 1.0);

/// The lock screen dropping in and rising off: 233 ms, as everything that travels
/// (owner, 2026-12-15: 377 ms was too slow).
pub const LOCK_SLIDE: Duration = Duration::from_millis(233);

/// `t` on the lock screen's curve.
pub fn lock_ease(t: f64) -> f64 {
    bezier_ease(LOCK_CURVE, t)
}

/// `t` (0..=1) on the cubic Bézier through (0, 0), (x1, y1), (x2, y2), (1, 1).
fn bezier_ease(curve: (f64, f64, f64, f64), t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let (x1, y1, x2, y2) = curve;
    let bezier = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * p1 + 3.0 * r * s * s * p2 + s * s * s
    };
    let slope = |s: f64, p1: f64, p2: f64| {
        let r = 1.0 - s;
        3.0 * r * r * p1 + 6.0 * r * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
    };
    // Bisection keeps s inside [0, 1]; Newton steps make it exact quickly.
    let (mut lo, mut hi, mut s) = (0.0f64, 1.0f64, t);
    for _ in 0..24 {
        let x = bezier(s, x1, x2) - t;
        if x.abs() < 1e-9 {
            break;
        }
        if x > 0.0 {
            hi = s;
        } else {
            lo = s;
        }
        let d = slope(s, x1, x2);
        let next = s - x / d;
        s = if d.abs() > 1e-9 && next > lo && next < hi {
            next
        } else {
            (lo + hi) / 2.0
        };
    }
    bezier(s, y1, y2)
}

/// The mirror of `ease`: slow start, fast end (docs/design.md: closing fades use
/// ease-in on opacity).
pub fn ease_in(t: f64) -> f64 {
    1.0 - ease(1.0 - t)
}

/// `rect` scaled by `k` about its centre (edges rounded on their own).
pub fn scaled_about_centre(rect: Rect, k: f64) -> Rect {
    let (cx, cy) = (
        rect.x as f64 + rect.w as f64 / 2.0,
        rect.y as f64 + rect.h as f64 / 2.0,
    );
    let (w, h) = (rect.w as f64 * k, rect.h as f64 * k);
    to_rect([cx - w / 2.0, cy - h / 2.0, w, h])
}

/// Linear progress of something that started at `start` and takes `duration`.
pub fn progress(start: Instant, now: Instant, duration: Duration) -> f64 {
    (now.saturating_duration_since(start).as_secs_f64() / duration.as_secs_f64().max(1e-9)).min(1.0)
}

/// A rectangle in fractional logical pixels (x, y, w, h).
type RectF = [f64; 4];

fn to_f(r: Rect) -> RectF {
    [r.x as f64, r.y as f64, r.w as f64, r.h as f64]
}

/// Edges rounded on their own, so neighbours moving together keep their gap.
fn to_rect(r: RectF) -> Rect {
    let (x0, y0) = (r[0].round() as i32, r[1].round() as i32);
    let (x1, y1) = ((r[0] + r[2]).round() as i32, (r[1] + r[3]).round() as i32);
    Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
}

#[derive(Clone, Copy, Debug)]
struct Track {
    from: RectF,
    to: Rect,
    start: Instant,
    duration: Duration,
}

impl Track {
    fn at(&self, now: Instant) -> RectF {
        let t = now.saturating_duration_since(self.start).as_secs_f64()
            / self.duration.as_secs_f64().max(1e-9);
        let k = ease(t);
        let to = to_f(self.to);
        std::array::from_fn(|i| self.from[i] + (to[i] - self.from[i]) * k)
    }

    fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.duration
    }
}

/// A window as `update` sees it this frame.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub id: WindowId,
    /// The whole window (decorations included), as the layout has it.
    pub outer: Rect,
    /// Fullscreen: never animated.
    pub fullscreen: bool,
    /// Has keyboard focus (its decorations cross-fade when this changes).
    pub focused: bool,
}

/// A focus cross-fade: how focused a window is drawn, from `from` to `to` (0 or 1).
#[derive(Clone, Copy, Debug)]
struct FocusFade {
    from: f64,
    to: f64,
    start: Instant,
}

impl FocusFade {
    fn progress(&self, now: Instant) -> f64 {
        ease(progress(self.start, now, FADE))
    }

    fn at(&self, now: Instant) -> f64 {
        self.from + (self.to - self.from) * self.progress(now)
    }
}

/// The snap preview as drawn: it fades in, slides between zones and fades out
/// (docs/design.md: 89 ms).
#[derive(Clone, Copy, Debug)]
struct PreviewTrack {
    from: [f64; 4],
    to: Rect,
    alpha_from: f64,
    alpha_to: f64,
    start: Instant,
}

impl PreviewTrack {
    fn eased(&self, now: Instant) -> f64 {
        ease(progress(self.start, now, STEP))
    }

    fn rect(&self, now: Instant) -> [f64; 4] {
        let t = self.eased(now);
        let to = to_f(self.to);
        std::array::from_fn(|i| self.from[i] + (to[i] - self.from[i]) * t)
    }

    fn alpha(&self, now: Instant) -> f64 {
        self.alpha_from + (self.alpha_to - self.alpha_from) * self.eased(now)
    }

    fn done(&self, now: Instant) -> bool {
        progress(self.start, now, STEP) >= 1.0
    }
}

#[derive(Debug)]
pub struct Motion {
    enabled: bool,
    /// Where each visible window was last frame (and whether it was fullscreen).
    last: HashMap<WindowId, (Rect, bool)>,
    /// Which windows had focus last frame, and the focus cross-fades.
    last_focus: HashMap<WindowId, bool>,
    focus: HashMap<WindowId, FocusFade>,
    /// Focus cross-fades started by the last update (their old title is kept).
    focus_started: Vec<WindowId>,
    preview: Option<PreviewTrack>,
    tracks: HashMap<WindowId, Track>,
    /// Opening windows: when they started to fade in.
    fades: HashMap<WindowId, Instant>,
    /// Restored windows: where each grows from when it shows again (its dock tile, or
    /// where its minimize had got to), used by the next update.
    origins: HashMap<WindowId, Rect>,
    output: Option<Rect>,
    /// The time of the last update; rendering draws at this time.
    now: Instant,
    /// The duration for changes seen at the next update (a keyboard step).
    next: Option<Duration>,
    /// The next update jumps (a workspace switch: its windows are not opening).
    jump_next: bool,
    /// Tests: the clock, moved by hand.
    #[cfg(test)]
    fake: Option<Instant>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            enabled: true,
            last: HashMap::new(),
            tracks: HashMap::new(),
            fades: HashMap::new(),
            origins: HashMap::new(),
            last_focus: HashMap::new(),
            focus: HashMap::new(),
            focus_started: Vec::new(),
            preview: None,
            output: None,
            now: Instant::now(),
            next: None,
            jump_next: false,
            #[cfg(test)]
            fake: None,
        }
    }
}

impl Motion {
    /// The effect toggle (effects.animations). Turning it off ends every motion.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.tracks.clear();
            self.fades.clear();
            self.origins.clear();
            self.focus.clear();
            self.preview = None;
        }
    }

    /// Whether motion is on (the effects.animations toggle).
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The motion clock now (fake in tests).
    pub fn clock_now(&self) -> Instant {
        self.clock()
    }

    /// The time rendering draws at (the last update).
    pub fn frame_time(&self) -> Instant {
        self.now
    }

    /// The changes seen at the next update take `duration` (keyboard steps).
    pub fn next_takes(&mut self, duration: Duration) {
        self.next = Some(duration);
    }

    /// Everything seen at the next update jumps (a workspace switch).
    pub fn next_jumps(&mut self) {
        self.jump_next = true;
    }

    fn clock(&self) -> Instant {
        #[cfg(test)]
        if let Some(fake) = self.fake {
            return fake;
        }
        Instant::now()
    }

    /// Tests: a clock that moves only by `advance`.
    #[cfg(test)]
    pub fn freeze_clock(&mut self) {
        self.fake = Some(self.fake.unwrap_or_else(Instant::now));
    }

    /// Tests: moves the frozen clock on.
    #[cfg(test)]
    pub fn advance(&mut self, by: Duration) {
        let now = self.clock();
        self.fake = Some(now + by);
    }

    /// One frame: compares the visible windows with last frame's and starts, retargets
    /// or ends motions. `instant` (a pointer drag) makes every change jump. Returns
    /// whether something is still moving (another frame is wanted).
    pub fn update(&mut self, windows: &[Seen], output: Rect, instant: bool) -> bool {
        let now = self.clock();
        self.now = now;
        // The first frame (startup) and an output change: everything jumps.
        let first = self.output.is_none();
        let output_changed = self.output.replace(output).is_some_and(|o| o != output);
        let duration = self.next.take().unwrap_or(TRAVEL);
        let jump_next = std::mem::take(&mut self.jump_next);
        let jump = instant || first || output_changed || !self.enabled || jump_next;
        let mut last = HashMap::with_capacity(windows.len());
        let mut last_focus = HashMap::with_capacity(windows.len());
        self.focus_started.clear();
        for seen in windows {
            // Focus: a window that was seen gaining or losing it cross-fades from how
            // focused it is drawn now (docs/design.md: 144 ms).
            match self.last_focus.get(&seen.id) {
                Some(&was) if !jump && !seen.fullscreen && was != seen.focused => {
                    let from = self
                        .focus
                        .get(&seen.id)
                        .map_or(if was { 1.0 } else { 0.0 }, |fade| fade.at(now));
                    let to = if seen.focused { 1.0 } else { 0.0 };
                    self.focus.insert(
                        seen.id,
                        FocusFade {
                            from,
                            to,
                            start: now,
                        },
                    );
                    self.focus_started.push(seen.id);
                }
                Some(_) if !jump && !seen.fullscreen => {}
                _ => {
                    self.focus.remove(&seen.id);
                }
            }
            last_focus.insert(seen.id, seen.focused);
            let before = self.last.get(&seen.id).copied();
            match before {
                Some((rect, was_fullscreen))
                    if !jump && !was_fullscreen && !seen.fullscreen && rect != seen.outer =>
                {
                    let from = self
                        .tracks
                        .get(&seen.id)
                        .map_or(to_f(rect), |track| track.at(now));
                    self.tracks.insert(
                        seen.id,
                        Track {
                            from,
                            to: seen.outer,
                            start: now,
                            duration,
                        },
                    );
                }
                Some((rect, _)) if !jump && rect == seen.outer => {}
                // A window seen for the first time opens: it grows from 95% of its size
                // about its centre while it fades in (docs/design.md: 233 ms). A
                // restored window grows out of its dock tile instead (minimize, 233 ms).
                None if !jump && !seen.fullscreen => {
                    let from = self.origins.get(&seen.id).map_or_else(
                        || scaled_about_centre(seen.outer, GROW_FROM),
                        |o| crate::ghosts::fit_into(seen.outer, *o),
                    );
                    self.tracks.insert(
                        seen.id,
                        Track {
                            from: to_f(from),
                            to: seen.outer,
                            start: now,
                            duration: TRAVEL,
                        },
                    );
                    self.fades.insert(seen.id, now);
                }
                _ => {
                    self.tracks.remove(&seen.id);
                    self.fades.remove(&seen.id);
                }
            }
            last.insert(seen.id, (seen.outer, seen.fullscreen));
        }
        self.origins.clear();
        self.tracks
            .retain(|id, track| last.contains_key(id) && !track.done(now));
        self.fades
            .retain(|id, start| last.contains_key(id) && progress(*start, now, TRAVEL) < 1.0);
        self.focus
            .retain(|id, fade| last.contains_key(id) && progress(fade.start, now, FADE) < 1.0);
        self.last = last;
        self.last_focus = last_focus;
        !self.tracks.is_empty() || !self.fades.is_empty() || !self.focus.is_empty()
    }

    /// Window `id` is being restored: when it shows again it grows from `from` (its
    /// dock tile, or where its minimize had got to) rather than from 95%.
    pub fn restore_from(&mut self, id: WindowId, from: Rect) {
        if self.enabled {
            self.origins.insert(id, from);
        }
    }

    /// How focused to draw window `id` while focus moves (0 to 255), None when still.
    pub fn focus(&self, id: WindowId) -> Option<u8> {
        self.focus
            .get(&id)
            .map(|fade| (fade.at(self.now) * 255.0).round().clamp(0.0, 255.0) as u8)
    }

    /// How far window `id`'s focus cross-fade is (0 to 1, eased), None when still: the
    /// new title is drawn at this opacity over the old one.
    pub fn focus_progress(&self, id: WindowId) -> Option<f32> {
        self.focus
            .get(&id)
            .map(|fade| fade.progress(self.now) as f32)
    }

    /// The windows whose focus cross-fade the last update started.
    pub fn focus_started(&self) -> &[WindowId] {
        &self.focus_started
    }

    /// One frame of the snap preview: `target` is the rectangle it shows (None:
    /// hidden), `cut` that it ended with the drag (gone at once: the window glides
    /// there). Returns whether it still changes (another frame is wanted).
    pub fn update_preview(&mut self, target: Option<Rect>, cut: bool) -> bool {
        let now = self.now;
        if !self.enabled || cut {
            self.preview = None;
            return false;
        }
        let current = self.preview.map(|t| (t.rect(now), t.alpha(now)));
        match (target, self.preview) {
            (Some(to), None) => {
                self.preview = Some(PreviewTrack {
                    from: to_f(to),
                    to,
                    alpha_from: 0.0,
                    alpha_to: 1.0,
                    start: now,
                });
            }
            (Some(to), Some(track)) if track.to != to || track.alpha_to < 1.0 => {
                let (rect, alpha) = current.expect("a track");
                self.preview = Some(PreviewTrack {
                    from: rect,
                    to,
                    alpha_from: alpha,
                    alpha_to: 1.0,
                    start: now,
                });
            }
            (None, Some(track)) if track.alpha_to > 0.0 => {
                let (rect, alpha) = current.expect("a track");
                self.preview = Some(PreviewTrack {
                    from: rect,
                    to: to_rect(rect),
                    alpha_from: alpha,
                    alpha_to: 0.0,
                    start: now,
                });
            }
            _ => {}
        }
        if let Some(track) = self.preview
            && track.alpha_to == 0.0
            && track.done(now)
        {
            self.preview = None;
        }
        self.preview.is_some_and(|t| !t.done(now))
    }

    /// The snap preview as drawn: its rectangle, its opacity, and whether it rests
    /// (fully shown where its zone is: drawn by the zone's own frame).
    pub fn preview(&self) -> Option<(Rect, f32, bool)> {
        self.preview.map(|t| {
            let rest = t.done(self.now) && t.alpha_to == 1.0;
            (to_rect(t.rect(self.now)), t.alpha(self.now) as f32, rest)
        })
    }

    /// How opaque to draw window `id`: below 1 while it opens.
    pub fn alpha(&self, id: WindowId) -> f32 {
        self.fades
            .get(&id)
            .map_or(1.0, |start| ease(progress(*start, self.now, TRAVEL)) as f32)
    }

    /// The rectangle to draw window `id` at, if it is moving (else its own).
    pub fn drawn(&self, id: WindowId) -> Option<Rect> {
        self.tracks
            .get(&id)
            .map(|track| to_rect(track.at(self.now)))
            .filter(|drawn| Some(*drawn) != self.last.get(&id).map(|(r, _)| *r))
    }

    /// Whether anything is moving.
    #[cfg(test)]
    pub fn active(&self) -> bool {
        !self.tracks.is_empty() || !self.fades.is_empty() || !self.focus.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: Rect = Rect::new(0, 0, 1000, 800);

    /// The lock screen's curve: it moves at once (fastest at the start, much faster
    /// than the windows' ease-out), keeps slowing, and settles gently.
    #[test]
    fn the_lock_curve_starts_at_once_and_settles() {
        assert_eq!(lock_ease(0.0), 0.0);
        assert!((lock_ease(1.0) - 1.0).abs() < 1e-9);
        let speed = |f: fn(f64) -> f64, t: f64| (f(t + 0.01) - f(t)) / 0.01;
        assert!(speed(lock_ease, 0.0) > 3.0, "{}", speed(lock_ease, 0.0));
        assert!(speed(lock_ease, 0.0) > speed(ease, 0.0));
        // A third of the way in time it is most of the way there.
        assert!(lock_ease(1.0 / 3.0) > 0.75, "{}", lock_ease(1.0 / 3.0));
        for k in 0..98 {
            let t = f64::from(k) / 100.0;
            assert!(
                speed(lock_ease, t + 0.01) <= speed(lock_ease, t) + 1e-6,
                "slows at {t}"
            );
        }
        assert!(speed(lock_ease, 0.98) < 0.2);
    }

    fn seen(id: u64, outer: Rect) -> Seen {
        Seen {
            id: WindowId(id),
            outer,
            fullscreen: false,
            focused: false,
        }
    }

    fn motion() -> Motion {
        let mut m = Motion::default();
        m.freeze_clock();
        m
    }

    #[test]
    fn the_curve_starts_fast_ends_gently_and_stays_inside() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-9);
        assert_eq!(ease(-1.0), 0.0);
        assert!((ease(2.0) - 1.0).abs() < 1e-9);
        let mut last = 0.0;
        for i in 1..=100 {
            let v = ease(i as f64 / 100.0);
            assert!(v >= last, "monotonic at {i}");
            assert!(v <= 1.0 + 1e-9, "no overshoot at {i}");
            last = v;
        }
        // An ease-out: well ahead of linear early on.
        assert!(ease(0.25) > 0.5, "{}", ease(0.25));
        assert!(ease(0.5) > 0.8, "{}", ease(0.5));
    }

    #[test]
    fn a_change_moves_over_the_duration_then_stops() {
        let mut m = motion();
        let a = Rect::new(0, 0, 500, 800);
        let b = Rect::new(500, 0, 500, 800);
        assert!(
            !m.update(&[seen(1, a)], OUT, false),
            "first sight: no motion"
        );
        assert_eq!(m.drawn(WindowId(1)), None);
        assert!(m.update(&[seen(1, b)], OUT, false));
        assert_eq!(
            m.drawn(WindowId(1)),
            Some(a),
            "drawn where it was at the start"
        );
        m.advance(TRAVEL / 2);
        assert!(m.update(&[seen(1, b)], OUT, false));
        let mid = m.drawn(WindowId(1)).expect("moving");
        assert!(
            mid.x > 250 && mid.x < 500,
            "past halfway (ease-out): {mid:?}"
        );
        assert_eq!((mid.w, mid.y, mid.h), (500, 0, 800));
        m.advance(TRAVEL / 2);
        assert!(!m.update(&[seen(1, b)], OUT, false), "done: no more frames");
        assert_eq!(m.drawn(WindowId(1)), None);
        assert!(!m.active());
    }

    #[test]
    fn a_change_during_a_motion_starts_from_the_drawn_rectangle() {
        let mut m = motion();
        let a = Rect::new(0, 0, 500, 800);
        let b = Rect::new(500, 0, 500, 800);
        m.update(&[seen(1, a)], OUT, false);
        m.update(&[seen(1, b)], OUT, false);
        m.advance(TRAVEL / 4);
        m.update(&[seen(1, b)], OUT, false);
        let drawn = m.drawn(WindowId(1)).unwrap();
        // Back towards a: the new motion starts exactly where it is drawn.
        m.update(&[seen(1, a)], OUT, false);
        assert_eq!(m.drawn(WindowId(1)), Some(drawn));
        m.advance(TRAVEL);
        assert!(!m.update(&[seen(1, a)], OUT, false));
        assert_eq!(m.drawn(WindowId(1)), None);
    }

    #[test]
    fn drags_fullscreen_new_windows_output_changes_and_off_all_jump() {
        let a = Rect::new(0, 0, 500, 800);
        let b = Rect::new(500, 0, 500, 800);
        // A pointer drag.
        let mut m = motion();
        m.update(&[seen(1, a)], OUT, false);
        assert!(!m.update(&[seen(1, b)], OUT, true));
        assert_eq!(m.drawn(WindowId(1)), None);
        // A drag that starts during a motion ends it.
        m.update(&[seen(1, a)], OUT, false);
        assert!(m.active());
        m.update(&[seen(1, b)], OUT, true);
        assert!(!m.active());
        // Entering and leaving fullscreen.
        let mut m = motion();
        m.update(&[seen(1, a)], OUT, false);
        let full = Seen {
            fullscreen: true,
            ..seen(1, OUT)
        };
        assert!(!m.update(&[full], OUT, false));
        assert!(!m.update(&[seen(1, a)], OUT, false));
        // The output changing size.
        let mut m = motion();
        m.update(&[seen(1, a)], OUT, false);
        assert!(!m.update(&[seen(1, b)], Rect::new(0, 0, 1200, 800), false));
        // Turned off.
        let mut m = motion();
        m.update(&[seen(1, a)], OUT, false);
        m.update(&[seen(1, b)], OUT, false);
        m.set_enabled(false);
        assert!(!m.active());
        assert!(!m.update(&[seen(1, a)], OUT, false));
        // A window that went away and came back is new again: it opens.
        let mut m = motion();
        m.update(&[seen(1, a)], OUT, false);
        m.update(&[], OUT, false);
        assert!(m.update(&[seen(1, b)], OUT, false));
        assert!(m.alpha(WindowId(1)) < 0.01);
    }

    #[test]
    fn a_new_window_grows_from_95_percent_and_fades_in() {
        let mut m = motion();
        let a = Rect::new(0, 0, 1000, 800);
        m.update(&[], OUT, false); // startup
        assert!(m.update(&[seen(1, a)], OUT, false), "it opens");
        assert_eq!(m.drawn(WindowId(1)), Some(Rect::new(25, 20, 950, 760)));
        assert_eq!(m.alpha(WindowId(1)), 0.0);
        m.advance(TRAVEL / 2);
        m.update(&[seen(1, a)], OUT, false);
        let mid = m.drawn(WindowId(1)).unwrap();
        assert!(mid.w > 950 && mid.w < 1000, "{mid:?}");
        let alpha = m.alpha(WindowId(1));
        assert!(alpha > 0.5 && alpha < 1.0, "{alpha}");
        m.advance(TRAVEL / 2);
        assert!(
            !m.update(&[seen(1, a)], OUT, false),
            "opened: no more frames"
        );
        assert_eq!(m.drawn(WindowId(1)), None);
        assert_eq!(m.alpha(WindowId(1)), 1.0);
        // Windows there at startup, a fullscreen window, or motion off: no opening.
        let mut m = motion();
        assert!(!m.update(&[seen(1, a)], OUT, false), "startup");
        let full = Seen {
            fullscreen: true,
            ..seen(2, OUT)
        };
        assert!(!m.update(&[seen(1, a), full], OUT, false), "fullscreen");
        m.set_enabled(false);
        assert!(!m.update(&[seen(1, a), seen(3, a)], OUT, false), "off");
        assert_eq!(m.alpha(WindowId(3)), 1.0);
    }

    #[test]
    fn a_restored_window_grows_out_of_its_tile() {
        let mut m = motion();
        let w = Rect::new(100, 100, 400, 300);
        let tile = Rect::new(400, 700, 55, 41);
        assert!(!m.update(&[], OUT, false));
        m.restore_from(WindowId(1), tile);
        assert!(m.update(&[seen(1, w)], OUT, false));
        assert_eq!(m.drawn(WindowId(1)), Some(tile));
        assert_eq!(m.alpha(WindowId(1)), 0.0);
        m.advance(TRAVEL);
        assert!(!m.update(&[seen(1, w)], OUT, false));
        assert_eq!(m.drawn(WindowId(1)), None);
        // Used once: a later opening grows from 95% again.
        m.update(&[], OUT, false);
        m.update(&[seen(1, w)], OUT, false);
        assert_eq!(
            m.drawn(WindowId(1)),
            Some(scaled_about_centre(w, GROW_FROM))
        );
        // Off: nothing is kept.
        m.set_enabled(false);
        m.restore_from(WindowId(2), tile);
        assert!(m.origins.is_empty());
    }

    #[test]
    fn opening_and_moving_at_once_moves_from_the_drawn_rectangle() {
        // A window opens; half way, another window takes half its space: the grow and
        // the move combine, the fade carries on.
        let mut m = motion();
        m.update(&[], OUT, false);
        let whole = Rect::new(0, 0, 1000, 800);
        m.update(&[seen(1, whole)], OUT, false);
        m.advance(TRAVEL / 2);
        m.update(&[seen(1, whole)], OUT, false);
        let drawn = m.drawn(WindowId(1)).unwrap();
        let alpha = m.alpha(WindowId(1));
        let half = Rect::new(0, 0, 500, 800);
        m.update(
            &[seen(1, half), seen(2, Rect::new(500, 0, 500, 800))],
            OUT,
            false,
        );
        assert_eq!(m.drawn(WindowId(1)), Some(drawn), "from where it is drawn");
        assert_eq!(m.alpha(WindowId(1)), alpha, "the fade does not restart");
        assert!(m.alpha(WindowId(2)) < 0.01, "the new one opens");
    }

    #[test]
    fn focus_cross_fades_over_144_ms_and_reverses_from_where_it_is() {
        let mut m = motion();
        let (a, b) = (Rect::new(0, 0, 400, 600), Rect::new(400, 0, 400, 600));
        let at = |one: bool| {
            [
                Seen {
                    focused: one,
                    ..seen(1, a)
                },
                Seen {
                    focused: !one,
                    ..seen(2, b)
                },
            ]
        };
        m.update(&at(true), OUT, false);
        assert!(!m.update(&at(true), OUT, false), "still");
        assert_eq!((m.focus(WindowId(1)), m.focus(WindowId(2))), (None, None));
        // Focus moves to 2: both cross-fade.
        assert!(m.update(&at(false), OUT, false));
        assert_eq!(m.focus_started(), &[WindowId(1), WindowId(2)]);
        assert_eq!(m.focus(WindowId(1)), Some(255));
        assert_eq!(m.focus(WindowId(2)), Some(0));
        assert_eq!(m.focus_progress(WindowId(2)), Some(0.0));
        m.advance(FADE / 2);
        m.update(&at(false), OUT, false);
        let half = m.focus(WindowId(2)).unwrap();
        assert!(half > 128 && half < 255, "eased: {half}");
        assert!(m.focus_started().is_empty());
        // Back to 1 half way: from where it is drawn, not from the end.
        m.update(&at(true), OUT, false);
        assert_eq!(m.focus(WindowId(2)), Some(half));
        m.advance(FADE);
        assert!(!m.update(&at(true), OUT, false), "done");
        assert_eq!(m.focus(WindowId(1)), None);
        // A new window, fullscreen, or motion off: no cross-fade.
        m.set_enabled(false);
        assert!(!m.update(&at(false), OUT, false));
        assert_eq!(m.focus(WindowId(1)), None);
    }

    #[test]
    fn the_snap_preview_fades_in_slides_and_fades_out() {
        let mut m = motion();
        m.update(&[], OUT, false);
        let (left, right) = (Rect::new(0, 0, 500, 800), Rect::new(500, 0, 500, 800));
        assert!(!m.update_preview(None, false));
        assert_eq!(m.preview(), None);
        // Appears: in place, transparent, then opaque at rest after 89 ms.
        assert!(m.update_preview(Some(left), false));
        assert_eq!(m.preview(), Some((left, 0.0, false)));
        m.advance(STEP);
        m.update(&[], OUT, false);
        assert!(!m.update_preview(Some(left), false), "at rest");
        assert_eq!(m.preview(), Some((left, 1.0, true)));
        // Another zone: it slides there.
        assert!(m.update_preview(Some(right), false));
        m.advance(STEP / 2);
        m.update(&[], OUT, false);
        m.update_preview(Some(right), false);
        let (mid, alpha, rest) = m.preview().unwrap();
        assert!(mid.x > 0 && mid.x < 500, "{mid:?}");
        assert_eq!((alpha, rest), (1.0, false));
        // Out of every zone: it fades out where it is, then is gone.
        m.update_preview(None, false);
        let (at, _, _) = m.preview().unwrap();
        assert_eq!(at, mid);
        m.advance(STEP);
        m.update(&[], OUT, false);
        assert!(!m.update_preview(None, false));
        assert_eq!(m.preview(), None);
        // The drag ends over a zone: gone at once.
        m.update_preview(Some(left), false);
        assert!(!m.update_preview(None, true));
        assert_eq!(m.preview(), None);
    }

    #[test]
    fn closing_helpers() {
        assert_eq!(ease_in(0.0), 0.0);
        assert!((ease_in(1.0) - 1.0).abs() < 1e-9);
        assert!(ease_in(0.25) < 0.25, "slow start: {}", ease_in(0.25));
        assert_eq!(
            scaled_about_centre(Rect::new(100, 100, 400, 200), 0.95),
            Rect::new(110, 105, 380, 190)
        );
        let t0 = Instant::now();
        assert_eq!(progress(t0, t0, FADE), 0.0);
        assert_eq!(progress(t0, t0 + FADE * 2, FADE), 1.0);
    }

    #[test]
    fn a_keyboard_step_takes_the_short_duration() {
        let mut m = motion();
        let a = Rect::new(100, 100, 300, 200);
        let b = Rect::new(134, 100, 300, 200);
        m.update(&[seen(1, a)], OUT, false);
        m.next_takes(STEP);
        assert!(m.update(&[seen(1, b)], OUT, false));
        m.advance(STEP);
        assert!(!m.update(&[seen(1, b)], OUT, false), "done after 89 ms");
        // The next change is back to the normal duration.
        m.update(&[seen(1, a)], OUT, false);
        m.advance(STEP);
        assert!(m.update(&[seen(1, a)], OUT, false), "233 ms this time");
    }

    #[test]
    fn neighbours_moving_together_keep_their_shared_edge() {
        // Two tiles changing their split: at every instant the left one's right edge
        // is the right one's left edge (each edge rounded on its own).
        let mut m = motion();
        m.update(
            &[
                seen(1, Rect::new(0, 0, 500, 800)),
                seen(2, Rect::new(500, 0, 500, 800)),
            ],
            OUT,
            false,
        );
        let after = [
            seen(1, Rect::new(0, 0, 333, 800)),
            seen(2, Rect::new(333, 0, 667, 800)),
        ];
        m.update(&after, OUT, false);
        for _ in 0..30 {
            m.advance(Duration::from_millis(7));
            m.update(&after, OUT, false);
            let left = m.drawn(WindowId(1)).unwrap_or(after[0].outer);
            let right = m.drawn(WindowId(2)).unwrap_or(after[1].outer);
            assert_eq!(left.right(), right.x, "{left:?} {right:?}");
            assert_eq!(right.right(), 1000);
        }
    }
}
