// SPDX-License-Identifier: Apache-2.0

//! Animation: the drawn value of something moves toward its logical value over
//! [`ANIMATION_MS`]; the logical value itself changes at once (owner, M16: animation
//! never delays logical state). Time is passed in, so tests run on a fake clock.

use std::time::Duration;

use crate::{
    geometry::Rect,
    theme::{ANIMATION_MS, TRAVEL_MS},
};

pub const ANIMATION: Duration = Duration::from_millis(ANIMATION_MS);
/// Things that travel (docs/design.md, "Motion").
pub const TRAVEL: Duration = Duration::from_millis(TRAVEL_MS);

pub trait Lerp: Copy + PartialEq {
    fn lerp(a: Self, b: Self, t: f32) -> Self;
}

impl Lerp for f32 {
    fn lerp(a: f32, b: f32, t: f32) -> f32 {
        a + (b - a) * t
    }
}

/// An offset (logical pixels).
impl Lerp for (f32, f32) {
    fn lerp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
        (f32::lerp(a.0, b.0, t), f32::lerp(a.1, b.1, t))
    }
}

/// The edges of a box (logical pixels).
impl Lerp for (f32, f32, f32, f32) {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        (
            f32::lerp(a.0, b.0, t),
            f32::lerp(a.1, b.1, t),
            f32::lerp(a.2, b.2, t),
            f32::lerp(a.3, b.3, t),
        )
    }
}

impl Lerp for Rect {
    fn lerp(a: Rect, b: Rect, t: f32) -> Rect {
        let mix = |x: i32, y: i32| (x as f32 + (y - x) as f32 * t).round() as i32;
        Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h))
    }
}

/// The design's one curve (docs/design.md, "Motion"): ease-out,
/// cubic-bezier(0.2, 0, 0, 1).
pub fn ease(t: f32) -> f32 {
    bezier(t, (0.2, 0.0), (0.0, 1.0))
}

/// The lock screen's slide (docs/design.md, "Motion of the lock screen"):
/// cubic-bezier(0.16, 1, 0.3, 1). sash-wm slides the lock surface with it; the login
/// screen leaves with it.
pub fn lock_ease(t: f32) -> f32 {
    bezier(t, (0.16, 1.0), (0.3, 1.0))
}

/// The cubic Bézier through (0, 0), `p1`, `p2` and (1, 1) at linear progress `t`: the
/// curve's parameter is found by bisection on x, and its y returned.
fn bezier(t: f32, (x1, y1): (f32, f32), (x2, y2): (f32, f32)) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let point = |s: f32, a: f32, b: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (low + high) / 2.0;
        if point(mid, x1, x2) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    point((low + high) / 2.0, y1, y2)
}

/// A value on its way from `from` to `to`, started at `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween<T> {
    from: T,
    to: T,
    start: Duration,
    duration: Duration,
}

impl<T: Lerp> Tween<T> {
    /// Already at `value`.
    pub fn at(value: T) -> Self {
        Self {
            from: value,
            to: value,
            start: Duration::ZERO,
            duration: ANIMATION,
        }
    }

    /// The same, taking `duration` for its changes (default [`ANIMATION`]).
    pub fn lasting(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Where it is drawn at `now` (the design's curve, `ease`).
    pub fn value(&self, now: Duration) -> T {
        let t = self.progress(now);
        if t >= 1.0 {
            return self.to;
        }
        T::lerp(self.from, self.to, ease(t))
    }

    fn progress(&self, now: Duration) -> f32 {
        if self.from == self.to {
            return 1.0;
        }
        let elapsed = now.saturating_sub(self.start);
        (elapsed.as_secs_f32() / self.duration.as_secs_f32().max(f32::EPSILON)).min(1.0)
    }

    pub fn target(&self) -> T {
        self.to
    }

    pub fn running(&self, now: Duration) -> bool {
        self.progress(now) < 1.0
    }

    /// Heads for `to` from wherever it is drawn now (an interrupted animation starts
    /// from its current value, never from its old start).
    pub fn retarget(&mut self, to: T, now: Duration) {
        if to == self.to {
            return;
        }
        self.from = self.value(now);
        self.to = to;
        self.start = now;
    }

    /// [`Tween::retarget`], or at `to` at once while Animations is off.
    pub fn follow(&mut self, to: T, now: Duration) {
        if crate::scroll::animations() {
            self.retarget(to, now);
        } else {
            self.jump(to);
        }
    }

    /// Its end moved to `to`: on its way it goes on there, at rest it is there at once.
    pub fn aim(&mut self, to: T, now: Duration) {
        if self.running(now) {
            self.to = to;
        } else {
            self.jump(to);
        }
    }

    /// It sets out at `now`, whenever it was told to: the first frame that can show it.
    pub fn set_out(&mut self, now: Duration) {
        self.start = now;
    }

    /// At `to` at once, without animating.
    pub fn jump(&mut self, to: T) {
        *self = Self::at(to).lasting(self.duration);
    }
}

#[cfg(test)]
mod tests {
    use super::ease;

    #[test]
    fn the_curve_starts_and_ends_exactly_rises_and_never_overshoots() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-5);
        let mut last = 0.0;
        for i in 1..=100 {
            let y = ease(i as f32 / 100.0);
            assert!(y >= last && y <= 1.0 + 1e-5, "{i}: {y}");
            last = y;
        }
        // Ease-out: well past half way at half time.
        assert!(ease(0.5) > 0.8, "{}", ease(0.5));
    }
}
