// SPDX-License-Identifier: Apache-2.0

//! The charts (docs/design.md, "SYSTEM MONITOR"): a line in the resource's hue over the
//! area under it fading to nothing, oldest at the left, now at the right; the history
//! cards add a line at the top and one at half height. Values are 0 to 1.

use std::collections::VecDeque;

use sash_ui::{Canvas, Rect, theme::color, tree::Painter};

/// How much of the past the charts show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Span {
    #[default]
    Minute,
    FiveMinutes,
    Hour,
}

impl Span {
    pub const ALL: [Self; 3] = [Self::Minute, Self::FiveMinutes, Self::Hour];

    pub fn name(self) -> &'static str {
        match self {
            Self::Minute => "1 min",
            Self::FiveMinutes => "5 min",
            Self::Hour => "1 hour",
        }
    }

    /// The left end of a chart.
    pub fn ago(self) -> &'static str {
        match self {
            Self::Minute => "60 seconds ago",
            Self::FiveMinutes => "5 minutes ago",
            Self::Hour => "1 hour ago",
        }
    }

    /// How many values fill a chart's width.
    pub fn points(self) -> usize {
        match self {
            Self::Minute => 60,
            Self::FiveMinutes => SECONDS,
            Self::Hour => HOUR,
        }
    }
}

/// What a history keeps: a value a second for five minutes, and the mean of every twelve
/// seconds for an hour. Four bytes each: 2400 bytes a history, never more, in memory only.
const SECONDS: usize = 300;
const HOUR: usize = 300;
const PER_HOUR_VALUE: usize = 3600 / HOUR;
/// Up to this many seconds without a reading are filled with the next one (what it says is
/// the mean since the last); a longer time shows as a gap.
const BRIDGED: usize = 5;

/// A history of readings, a second apart, oldest first. NaN: not read (the window was not
/// shown).
#[derive(Clone, Debug, Default)]
pub struct History {
    seconds: VecDeque<f32>,
    hour: VecDeque<f32>,
    /// The hour's value being made: the sum and number of its readings, its seconds.
    sum: f64,
    read: usize,
    passed: usize,
}

impl History {
    /// Adds a share, 0 to 1, `missed` seconds without a reading after the last.
    pub fn push_after(&mut self, missed: usize, value: f64) {
        self.skip(missed, value);
        self.push(value);
    }

    /// Adds a share, 0 to 1.
    pub fn push(&mut self, value: f64) {
        self.push_rate(if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        });
    }

    /// Adds a value of any size (bytes a second).
    pub fn push_rate(&mut self, value: f64) {
        self.put(if value.is_finite() {
            value.max(0.0) as f32
        } else {
            0.0
        });
    }

    /// `seconds` went by without a reading before the one that comes now, `value`.
    pub fn skip(&mut self, seconds: usize, value: f64) {
        let fill = if seconds <= BRIDGED { value } else { f64::NAN };
        // After an hour nothing older is left.
        for _ in 0..seconds.min(3600) {
            self.put(fill as f32);
        }
    }

    fn put(&mut self, v: f32) {
        if self.seconds.len() == SECONDS {
            self.seconds.pop_front();
        } else if self.seconds.is_empty() {
            self.seconds.reserve_exact(SECONDS);
            self.hour.reserve_exact(HOUR);
        }
        self.seconds.push_back(v);
        if v.is_finite() {
            self.sum += f64::from(v);
            self.read += 1;
        }
        self.passed += 1;
        if self.passed == PER_HOUR_VALUE {
            if self.hour.len() == HOUR {
                self.hour.pop_front();
            }
            self.hour.push_back(self.mean());
            (self.sum, self.read, self.passed) = (0.0, 0, 0);
        }
    }

    fn mean(&self) -> f32 {
        if self.read == 0 {
            return f32::NAN;
        }
        (self.sum / self.read as f64) as f32
    }

    /// The values of `span`, oldest first (a chart draws them at its right edge and grows
    /// left until they fill it).
    pub fn values(&self, span: Span) -> Vec<f32> {
        match span {
            Span::Hour => {
                let now = (self.passed > 0).then(|| self.mean());
                let all: Vec<f32> = self.hour.iter().copied().chain(now).collect();
                all[all.len().saturating_sub(HOUR)..].to_vec()
            }
            _ => {
                let from = self.seconds.len().saturating_sub(span.points());
                self.seconds.range(from..).copied().collect()
            }
        }
    }

    pub fn last(&self) -> f32 {
        let last = self.seconds.back().copied();
        last.filter(|v| v.is_finite()).unwrap_or(0.0)
    }
}

/// Rates as shares of the largest shown, at least 1 MB/s (a quiet machine draws a quiet
/// chart). Comes back with that largest.
pub fn shares(rates: [&History; 2], span: Span) -> ([Vec<f32>; 2], f64) {
    let mut values = rates.map(|h| h.values(span));
    let peak = values
        .iter()
        .flatten()
        .copied()
        .filter(|v| v.is_finite())
        .fold(1024.0 * 1024.0, f32::max);
    for v in values.iter_mut().flatten() {
        *v /= peak;
    }
    (values, f64::from(peak))
}

/// One line of a chart: its values and colours.
pub struct Series {
    pub values: Vec<f32>,
    pub line: sash_theme::Color,
    pub fill: sash_theme::Color,
}

/// A chart: its series (the first drawn last, on top), its line width (logical) and the
/// grid lines' colour (None: no grid).
pub struct Chart {
    pub series: Vec<Series>,
    pub span: Span,
    pub width: f32,
    pub grid: Option<sash_theme::Color>,
}

impl Painter for Chart {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let scale = canvas.scale();
        if let Some(grid) = self.grid {
            let line = (scale.round() as i32).max(1);
            let c = color(grid);
            canvas.fill(Rect::new(rect.x, rect.y, rect.w, line), c);
            canvas.fill(Rect::new(rect.x, rect.y + rect.h / 2, rect.w, line), c);
        }
        // Inset by half the line so its top is not cut off at 100%.
        let half = (self.width * scale / 2.0).ceil() as i32;
        let area = Rect::new(rect.x, rect.y + half, rect.w, (rect.h - half).max(1));
        for s in self.series.iter().rev() {
            // The whole span fills the width; fewer values take the right part of it. A
            // time that was not read is left empty.
            let n = s.values.len();
            let step = area.w as f32 / (self.span.points() - 1) as f32;
            let x = |i: usize| area.right() - ((n - 1 - i) as f32 * step).round() as i32;
            let mut from = 0;
            for run in s.values.split(|v| !v.is_finite()) {
                if run.len() > 1 {
                    let (left, right) = (x(from), x(from + run.len() - 1));
                    canvas.area_chart(
                        Rect::new(left, area.y, right - left, area.h),
                        run,
                        color(s.line),
                        self.width * scale,
                        color(s.fill),
                    );
                }
                from += run.len() + 1;
            }
        }
    }
}

/// A bar of parts side by side (memory: apps, system, cache, free), each its share of
/// the width, `gap` logical px between parts, rounded at `radius`.
pub struct PartsBar {
    pub parts: Vec<(f64, sash_theme::Color)>,
    pub gap: i32,
    pub radius: f32,
}

impl Painter for PartsBar {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let scale = canvas.scale();
        let total: f64 = self.parts.iter().map(|(v, _)| v.max(0.0)).sum();
        if total <= 0.0 || rect.w <= 0 {
            return;
        }
        let gap = (self.gap as f32 * scale).round() as i32;
        let shown: Vec<&(f64, sash_theme::Color)> =
            self.parts.iter().filter(|(v, _)| *v > 0.0).collect();
        let room = rect.w - gap * (shown.len() as i32 - 1).max(0);
        let mut x = rect.x;
        let mut used = 0.0;
        for (i, (v, c)) in shown.iter().enumerate() {
            used += v;
            let end = if i + 1 == shown.len() {
                rect.x + rect.w
            } else {
                rect.x + (room as f64 * used / total).round() as i32 + gap * i as i32
            };
            let w = (end - x).max(1);
            canvas.fill_rounded(
                Rect::new(x, rect.y, w, rect.h),
                (self.radius * scale).min(w as f32 / 2.0),
                color(*c),
            );
            x = end + gap;
        }
    }
}

/// A level bar: a track and the filled share (0 to 1).
pub struct Level {
    pub share: f64,
    pub track: sash_theme::Color,
    pub fill: sash_theme::Color,
    pub radius: f32,
}

impl Painter for Level {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let r = self.radius * canvas.scale();
        canvas.fill_rounded(rect, r, color(self.track));
        let share = if self.share.is_finite() {
            self.share.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let w = (rect.w as f64 * share).round() as i32;
        if w > 0 {
            canvas.fill_rounded(
                Rect::new(rect.x, rect.y, w, rect.h),
                r.min(w as f32 / 2.0),
                color(self.fill),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_is_bounded_and_the_hour_is_of_means() {
        let mut h = History::default();
        for i in 0..10_000 {
            h.push(f64::from(i % 12) / 11.0);
        }
        assert_eq!(h.values(Span::Minute).len(), 60);
        assert_eq!(h.values(Span::FiveMinutes).len(), 300);
        let hour = h.values(Span::Hour);
        assert_eq!(hour.len(), 300);
        assert!(hour[..299].iter().all(|v| (v - 0.5).abs() < 1e-5));
        assert!(h.seconds.len() + h.hour.len() <= 600, "2400 bytes");
        assert!((f64::from(h.last()) - f64::from(9999 % 12) / 11.0).abs() < 1e-6);
        h.push(f64::NAN);
        assert_eq!(h.last(), 0.0);
        h.push(7.0);
        assert_eq!(h.last(), 1.0);
    }

    #[test]
    fn a_short_pause_is_bridged_and_a_long_one_is_a_gap() {
        let mut h = History::default();
        h.push(0.2);
        h.skip(2, 0.6);
        h.push(0.6);
        assert_eq!(h.values(Span::Minute), [0.2, 0.6, 0.6, 0.6]);
        h.skip(30, 0.4);
        h.push(0.4);
        let v = h.values(Span::Minute);
        assert_eq!(v.len(), 35);
        assert!(v[4..34].iter().all(|v| v.is_nan()) && v[34] == 0.4);
        // Longer than an hour: nothing older is left, and it does not take longer.
        h.skip(usize::MAX, 0.4);
        assert!(h.values(Span::Hour).iter().all(|v| v.is_nan()));
        assert_eq!(h.last(), 0.0);
    }

    #[test]
    fn rates_share_the_largest_shown() {
        let (mut a, mut b) = (History::default(), History::default());
        a.push_rate(4.0 * 1024.0 * 1024.0);
        b.push_rate(1024.0 * 1024.0);
        let (v, peak) = shares([&a, &b], Span::Minute);
        assert_eq!((v[0][0], v[1][0], peak), (1.0, 0.25, 4.0 * 1024.0 * 1024.0));
        for _ in 0..60 {
            a.push_rate(0.0);
            b.push_rate(0.0);
        }
        assert_eq!(shares([&a, &b], Span::Minute).1, 1024.0 * 1024.0);
        assert_eq!(shares([&a, &b], Span::FiveMinutes).1, peak);
    }
}
