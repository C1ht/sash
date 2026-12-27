// SPDX-License-Identifier: Apache-2.0

//! Smooth scrolling (docs/design.md, "Scrolling"): what a wheel notch or a key scrolls
//! glides to its place. Where it is going (the target) changes at once; only what is
//! drawn follows, on the time the caller passes in.
//!
//! [`Glide`] is one offset that glides. [`crate::Ui`] keeps one for each of its scroll
//! containers and lists; a view that draws its own content (the Text Editor's text, a
//! terminal's lines) holds one itself:
//!
//! - a wheel event: `glide.wheel(dy, 0.0..=max, view, now)`; a key: `glide.to(..)`; a
//!   drag, a new document: `glide.jump(..)`;
//! - drawing: `glide.drawn(now, scale)`, always whole device pixels from the target, so
//!   lines keep their distance and are as sharp as at rest;
//! - each frame while `glide.running()`: `glide.advance(now)`, and draw again;
//! - a press: `glide.stop(now)`, so what is hit is what is seen.

use std::{cell::Cell, ops::RangeInclusive, time::Duration};

use crate::anim::{ANIMATION, ease};

/// The most a glide has left to go, in heights of the view: a jump from one end of a
/// long list to the other starts this near its place (PROPOSAL).
const MAX_VIEWS: f32 = 1.5;
/// Nearer its place than this a glide is over: under half a device pixel up to scale 2.
const NEAR: f32 = 0.2;
/// Steps kept apart; more are drawn as one.
const MAX_STEPS: usize = 32;

/// What the settings and the event being handled say.
#[derive(Clone, Copy)]
struct Feel {
    /// `pointer.smooth_scrolling`, `effects.animations`.
    smooth: bool,
    animations: bool,
    /// `pointer.scroll_speed`, percent.
    speed: u32,
    /// The scroll being handled is a finger's or a fine wheel's small step.
    fine: bool,
}

// Per thread, as the glass's transparency (theme.rs): an app runs on one thread, and
// tests side by side never see each other's. Off until a runtime starts, so a widget
// tree on its own (a test) scrolls at once unless it asks.
thread_local! {
    static FEEL: Cell<Feel> = const {
        Cell::new(Feel { smooth: false, animations: true, speed: 100, fine: false })
    };
}

fn change(f: impl FnOnce(&mut Feel)) {
    FEEL.with(|c| {
        let mut feel = c.get();
        f(&mut feel);
        c.set(feel);
    });
}

/// A setting arrived: the ones scrolling follows are taken, the rest ignored.
pub fn apply_setting(key: &str, value: &str) {
    match key {
        "pointer.smooth_scrolling" => change(|f| f.smooth = value != "off"),
        "effects.animations" => change(|f| f.animations = value != "off"),
        "pointer.scroll_speed" => {
            if let Some(v) = value.parse().ok().filter(|v| *v > 0) {
                change(|f| f.speed = v);
            }
        }
        _ => {}
    }
}

/// Turns smooth scrolling on or off for this thread (a runtime starting; tests).
pub fn set_smooth(on: bool) {
    change(|f| f.smooth = on);
}

/// Whether scrolling glides: the setting, and Animations.
pub fn smooth() -> bool {
    let feel = FEEL.with(Cell::get);
    feel.smooth && feel.animations
}

/// Whether things move at all: the setting Animations.
pub fn animations() -> bool {
    FEEL.with(Cell::get).animations
}

/// Says whether the scroll event handled next is a small step to follow directly (a
/// touchpad's, a fine wheel's) and not a wheel's whole notch.
pub fn set_fine(fine: bool) {
    change(|f| f.fine = fine);
}

/// Whether the scroll being handled is followed directly.
pub fn fine() -> bool {
    FEEL.with(Cell::get).fine
}

/// Whether an axis event is a wheel's whole notch (or several): `value120` as sash-wm
/// scaled it by the scroll speed, `steps` from an older compositor.
pub fn is_notch(value120: i32, steps: i32) -> bool {
    if value120 != 0 {
        let speed = i64::from(FEEL.with(Cell::get).speed);
        i64::from(value120.unsigned_abs()) * 100 >= 120 * speed
    } else {
        steps != 0
    }
}

#[derive(Clone, Copy, Debug)]
struct Step {
    by: f32,
    start: Duration,
}

impl Step {
    /// What of it is still to come at `now`.
    fn left(&self, now: Duration) -> f32 {
        let t = now.saturating_sub(self.start).as_secs_f32() / ANIMATION.as_secs_f32();
        self.by * (1.0 - ease(t))
    }

    fn done(&self, now: Duration) -> bool {
        now.saturating_sub(self.start) >= ANIMATION
    }
}

/// An offset on its way to its target (logical pixels). Every step added glides on its
/// own over [`ANIMATION`] and the steps add up: notches in quick succession go faster,
/// and it is always at rest that long after the last one, however many there were.
#[derive(Clone, Debug, Default)]
pub struct Glide {
    target: f32,
    steps: Vec<Step>,
}

impl Glide {
    /// At rest at `offset`.
    pub fn at(offset: f32) -> Self {
        Self {
            target: offset,
            steps: Vec::new(),
        }
    }

    /// Where it is going: what everything but the drawing counts with.
    pub fn target(&self) -> f32 {
        self.target
    }

    /// The target less where it is now (0 at rest, and with smooth scrolling off).
    pub fn left(&self, now: Duration) -> f32 {
        if !smooth() {
            return 0.0;
        }
        self.steps.iter().map(|s| s.left(now)).sum()
    }

    /// Where it is now.
    pub fn value(&self, now: Duration) -> f32 {
        self.target - self.left(now)
    }

    /// Where it is drawn at `now`: whole device pixels at `scale` from the target.
    pub fn drawn(&self, now: Duration, scale: f32) -> f32 {
        self.target - (self.left(now) * scale).round() / scale
    }

    /// Whether frames are still needed. A glide past its end, or with the setting turned
    /// off meanwhile, needs one more: `advance` ends it.
    pub fn running(&self) -> bool {
        !self.steps.is_empty()
    }

    /// Ends what is over at `now`.
    pub fn advance(&mut self, now: Duration) {
        self.steps.retain(|s| !s.done(now));
        if self.left(now).abs() < NEAR {
            self.steps.clear();
        }
    }

    /// A scroll event of `by` within `range`, in a view `view` high: a notch glides
    /// there, a small step (`fine`) is followed at once. Against the way it is going it
    /// turns at once, from where it is drawn. Returns whether the target changed.
    pub fn wheel(&mut self, by: f32, range: RangeInclusive<f32>, view: f32, now: Duration) -> bool {
        let before = self.target;
        let base = self.base(by, now);
        let to = (base + by).clamp(*range.start(), range.end().max(*range.start()));
        if fine() {
            if base != before {
                self.steps.clear();
            }
            self.target = to;
        } else {
            self.to(to, view, now);
        }
        self.target != before
    }

    /// What a scroll of `by` counts from: the target, or, turning, the whole pixel it is
    /// drawn at.
    pub fn base(&self, by: f32, now: Duration) -> f32 {
        if self.left(now) * by < 0.0 {
            self.value(now).round()
        } else {
            self.target
        }
    }

    /// Glides to `to` (a key, a widget brought into view); at once with smooth scrolling
    /// off.
    pub fn to(&mut self, to: f32, view: f32, now: Duration) {
        if to == self.target {
            return;
        }
        if !smooth() {
            self.jump(to);
            return;
        }
        self.advance(now);
        let left = self.left(now);
        let need = to - self.value(now);
        let add = to - self.target;
        self.target = to;
        let most = (view * MAX_VIEWS).max(1.0);
        if left * add < 0.0 || need.abs() > most || self.steps.len() >= MAX_STEPS {
            // Turned, too far, or too many steps: one step from here.
            self.steps.clear();
            self.steps.push(Step {
                by: need.clamp(-most, most),
                start: now,
            });
        } else {
            self.steps.push(Step {
                by: add,
                start: now,
            });
        }
    }

    /// At `to` at once.
    pub fn jump(&mut self, to: f32) {
        self.target = to;
        self.steps.clear();
    }

    /// Stops where it is drawn, on a whole logical pixel (a press on it). Returns
    /// whether it was gliding.
    pub fn stop(&mut self, now: Duration) -> bool {
        if self.steps.is_empty() {
            return false;
        }
        let at = self.value(now).round();
        self.jump(at);
        true
    }
}

/// How a list being built again gets to its top row (`Ui::place_rows`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Go {
    /// It is there, or anywhere within half a row of it (a finger left it there); else
    /// at once.
    #[default]
    Keep,
    /// A key: it glides.
    Glide,
    /// Another list (a folder opened): at once.
    Jump,
    /// To this offset, not to a row: a key, and at once.
    GlideTo(i32),
    JumpTo(i32),
}

/// The rows of a list that builds only the ones that show (`Ui::place_rows`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Rows {
    /// Each row's top from the first one's, and the end of the last.
    tops: Vec<i32>,
    /// The last row that can be at the top.
    last: usize,
    /// The height the rows show in.
    view: i32,
    /// The rows built, from and to.
    pub(crate) built: (usize, usize),
    /// A finger's travel under one pixel, kept for the next step.
    pub(crate) part: f32,
}

impl Rows {
    /// `heights` of every row in order, `last` the last one that can be at the top.
    pub(crate) fn new(heights: impl Iterator<Item = i32>, last: usize, view: i32) -> Self {
        let mut at = 0i32;
        let mut tops = vec![0];
        for h in heights {
            at = at.saturating_add(h.max(0));
            tops.push(at);
        }
        let last = last.min(tops.len().saturating_sub(2));
        Self {
            tops,
            last,
            view: view.max(1),
            ..Self::default()
        }
    }

    /// The whole pixels of a scroll of `by`; the rest counts towards the next one the
    /// same way.
    pub(crate) fn whole_px(&mut self, by: f32) -> f32 {
        if self.part * by < 0.0 {
            self.part = 0.0;
        }
        let whole = (self.part + by).trunc();
        self.part += by - whole;
        whole
    }

    pub(crate) fn count(&self) -> usize {
        self.tops.len() - 1
    }

    pub(crate) fn view(&self) -> i32 {
        self.view
    }

    /// The offset with row `i` at the top (the last one that can be, at most).
    pub(crate) fn top_of(&self, i: usize) -> i32 {
        self.tops[i.min(self.last)]
    }

    pub(crate) fn max(&self) -> i32 {
        self.tops[self.last]
    }

    /// Where row `i` starts.
    pub(crate) fn start_of(&self, i: usize) -> i32 {
        self.tops[i.min(self.tops.len() - 1)]
    }

    /// The row nearest the top at offset `at`.
    pub(crate) fn nearest(&self, at: f32) -> usize {
        let tops = &self.tops[..=self.last];
        let next = tops.partition_point(|t| (*t as f32) <= at);
        if next == 0 {
            return 0;
        }
        match tops.get(next) {
            Some(t) if (*t as f32) - at < at - tops[next - 1] as f32 => next,
            _ => next - 1,
        }
    }

    /// The offset of a whole row at or past `want`, going `down` or up.
    pub(crate) fn whole(&self, want: i32, down: bool) -> i32 {
        let tops = &self.tops[..=self.last];
        let i = if down {
            tops.partition_point(|t| *t < want)
        } else {
            tops.partition_point(|t| *t <= want).saturating_sub(1)
        };
        self.top_of(i)
    }

    /// How high the row at offset `at` is.
    pub(crate) fn height_at(&self, at: f32) -> i32 {
        let i = self
            .tops
            .partition_point(|t| (*t as f32) <= at)
            .clamp(1, (self.tops.len() - 1).max(1));
        match self.tops.get(i) {
            Some(t) => t - self.tops[i - 1],
            None => 0,
        }
    }

    /// The rows that show at all with the top between `from` and `to`.
    pub(crate) fn covering(&self, from: f32, to: f32) -> (usize, usize) {
        let count = self.tops.len() - 1;
        let (from, to) = (from.min(to), from.max(to) + self.view as f32);
        let first = self
            .tops
            .partition_point(|t| (*t as f32) <= from)
            .saturating_sub(1)
            .min(count);
        let end = self
            .tops
            .partition_point(|t| (*t as f32) < to)
            .clamp(first, count);
        (first, end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: f32 = 600.0;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn wheel(g: &mut Glide, by: f32, now: Duration) {
        g.wheel(by, 0.0..=10_000.0, VIEW, now);
    }

    #[test]
    fn a_notch_ends_where_a_jump_would_and_never_goes_past_it() {
        set_smooth(true);
        let mut g = Glide::at(100.0);
        wheel(&mut g, 55.0, ms(1000));
        assert_eq!((g.target(), g.value(ms(1000))), (155.0, 100.0));
        let mut last = 100.0;
        for t in 1000..=1144 {
            let v = g.value(ms(t));
            assert!((last..=155.0).contains(&v), "{t}: {v} after {last}");
            last = v;
        }
        assert_eq!(last, 155.0);
        assert!(g.running(), "one more frame ends it");
        g.advance(ms(1144));
        assert!(!g.running());
    }

    /// The same place at the same time, whatever the refresh rate.
    #[test]
    fn the_motion_does_not_depend_on_the_frames() {
        set_smooth(true);
        let at = |step: u64| {
            let mut g = Glide::at(0.0);
            wheel(&mut g, 55.0, ms(0));
            let mut t = 0;
            while t < 96 {
                t += step;
                g.advance(ms(t));
            }
            g.value(ms(96))
        };
        assert_eq!(at(4), at(16));
        assert_eq!(at(4), at(96));
    }

    #[test]
    fn quick_notches_add_up_go_faster_and_end_as_soon() {
        set_smooth(true);
        let mut g = Glide::at(0.0);
        for i in 0..10 {
            wheel(&mut g, 55.0, ms(i * 20));
        }
        assert_eq!(g.target(), 550.0);
        // Never further behind than what two notches at a time would be.
        assert!(g.left(ms(180)) < 3.0 * 55.0, "{}", g.left(ms(180)));
        let end = ms(180) + ANIMATION;
        assert_eq!(g.value(end), 550.0);
        g.advance(end);
        assert!(!g.running());
    }

    #[test]
    fn turning_goes_back_at_once_from_where_it_is_drawn() {
        set_smooth(true);
        let mut g = Glide::at(0.0);
        wheel(&mut g, 55.0, ms(0));
        wheel(&mut g, 55.0, ms(10));
        let drawn = g.value(ms(40));
        wheel(&mut g, -55.0, ms(40));
        assert_eq!(g.target(), (drawn.round() - 55.0).max(0.0));
        assert!((g.value(ms(40)) - drawn).abs() < 0.01, "it does not hop");
        let mut last = drawn;
        for t in 41..200 {
            let v = g.value(ms(t));
            assert!(v <= last + 0.001, "{t}: {v} after {last}");
            last = v;
        }
    }

    #[test]
    fn the_ends_hold() {
        set_smooth(true);
        let mut g = Glide::at(30.0);
        assert!(g.wheel(-55.0, 0.0..=40.0, VIEW, ms(0)));
        assert_eq!(g.target(), 0.0);
        assert!(!g.wheel(-55.0, 0.0..=40.0, VIEW, ms(1)));
        g.advance(ms(200));
        assert!(!g.running());
        assert!(!g.wheel(-55.0, 0.0..=40.0, VIEW, ms(300)));
        assert!(!g.running(), "nothing starts at the end");
    }

    #[test]
    fn a_far_jump_starts_near_its_place() {
        set_smooth(true);
        let mut g = Glide::at(0.0);
        g.to(1_000_000.0, VIEW, ms(0));
        assert_eq!(g.left(ms(0)), VIEW * MAX_VIEWS);
        assert_eq!(g.value(ANIMATION), 1_000_000.0);
    }

    #[test]
    fn fingers_are_followed_at_once_also_during_a_glide() {
        set_smooth(true);
        let mut g = Glide::at(0.0);
        set_fine(true);
        wheel(&mut g, 7.0, ms(0));
        assert_eq!((g.value(ms(0)), g.running()), (7.0, false));
        set_fine(false);
        wheel(&mut g, 55.0, ms(10));
        let before = g.value(ms(30));
        set_fine(true);
        wheel(&mut g, 7.0, ms(30));
        set_fine(false);
        assert!((g.value(ms(30)) - before - 7.0).abs() < 0.01);
    }

    #[test]
    fn off_everything_is_at_once_and_a_running_glide_ends() {
        set_smooth(false);
        let mut g = Glide::at(0.0);
        wheel(&mut g, 55.0, ms(0));
        assert_eq!((g.value(ms(0)), g.running()), (55.0, false));
        set_smooth(true);
        wheel(&mut g, 55.0, ms(10));
        assert!(g.value(ms(20)) < 110.0);
        for (key, off) in [
            ("pointer.smooth_scrolling", "off"),
            ("effects.animations", "off"),
        ] {
            apply_setting(key, off);
            assert_eq!(g.value(ms(20)), 110.0, "{key}");
            assert!(g.running(), "a frame to show it");
            apply_setting(key, "on");
        }
        apply_setting("effects.animations", "off");
        g.advance(ms(20));
        assert!(!g.running());
        apply_setting("effects.animations", "on");
    }

    #[test]
    fn drawn_offsets_are_whole_device_pixels_from_the_target() {
        set_smooth(true);
        for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0] {
            let mut g = Glide::at(3.0);
            wheel(&mut g, 55.0, ms(0));
            for t in 0..=144 {
                let d = (g.target() - g.drawn(ms(t), scale)) * scale;
                assert!((d - d.round()).abs() < 1e-3, "{scale} {t}: {d}");
            }
            assert_eq!(g.drawn(ANIMATION, scale), 58.0);
        }
    }

    #[test]
    fn a_whole_notch_is_told_from_small_steps_at_every_speed() {
        for speed in [50, 75, 100, 150, 200, 300] {
            apply_setting("pointer.scroll_speed", &speed.to_string());
            let sent = |v: i32| v * speed / 100;
            assert!(is_notch(sent(120), 0) && is_notch(sent(-240), 0), "{speed}");
            assert!(!is_notch(sent(60), 0) && !is_notch(sent(-16), 0), "{speed}");
        }
        apply_setting("pointer.scroll_speed", "100");
        assert!(is_notch(0, 1) && !is_notch(0, 0));
    }

    #[test]
    fn rows_know_what_shows() {
        let r = Rows::new([10, 30, 30, 30].into_iter(), 2, 60);
        assert_eq!((r.max(), r.top_of(9)), (40, 40));
        assert_eq!(r.covering(0.0, 0.0), (0, 3));
        assert_eq!(r.covering(10.0, 10.0), (1, 3));
        assert_eq!(r.covering(12.0, 40.0), (1, 4));
        assert_eq!((r.nearest(4.0), r.nearest(6.0), r.nearest(99.0)), (0, 1, 2));
        assert_eq!((r.height_at(0.0), r.height_at(15.0)), (10, 30));
        let none = Rows::new(std::iter::empty(), 0, 60);
        assert_eq!((none.max(), none.covering(0.0, 0.0)), (0, (0, 0)));
    }
}
