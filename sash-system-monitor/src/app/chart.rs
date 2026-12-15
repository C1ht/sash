// SPDX-License-Identifier: Apache-2.0

//! The charts (docs/design.md, "SYSTEM MONITOR"): a line in the resource's hue over the
//! area under it fading to nothing, oldest at the left, now at the right; the history
//! cards add a line at the top and one at half height. Values are 0 to 1.

use std::collections::VecDeque;

use sash_ui::{Canvas, Rect, theme::color, tree::Painter};

/// How many readings a history keeps (one a second: "60 seconds ago" to "Now").
pub const HISTORY: usize = 60;

/// A history of readings, 0 to 1, oldest first.
#[derive(Clone, Debug, Default)]
pub struct History(VecDeque<f32>);

impl History {
    pub fn push(&mut self, value: f64) {
        let v = if value.is_finite() {
            value.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    /// The readings, oldest first (a chart draws them at its right edge and grows left
    /// until it holds a minute).
    pub fn values(&self) -> Vec<f32> {
        self.0.iter().copied().collect()
    }

    pub fn last(&self) -> f32 {
        self.0.back().copied().unwrap_or(0.0)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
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
            // A minute of readings fills the width; fewer take the right part of it, one
            // step per reading.
            let n = s.values.len().min(HISTORY);
            let w =
                (area.w as f32 * n.saturating_sub(1) as f32 / (HISTORY - 1) as f32).round() as i32;
            let area = Rect::new(area.right() - w, area.y, w, area.h);
            canvas.area_chart(
                area,
                &s.values,
                color(s.line),
                self.width * scale,
                color(s.fill),
            );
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
    fn a_history_keeps_a_minute() {
        let mut h = History::default();
        h.push(0.5);
        h.push(2.0);
        h.push(f64::NAN);
        let v = h.values();
        assert_eq!(v, [0.5, 1.0, 0.0]);
        for i in 0..100 {
            h.push(i as f64 / 100.0);
        }
        assert_eq!(h.len(), HISTORY);
        assert_eq!(h.last(), 0.99);
    }
}
