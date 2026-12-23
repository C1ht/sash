// SPDX-License-Identifier: Apache-2.0

//! A squarified treemap (Bruls, Huizing and van Wijk's method, written from its idea):
//! boxes whose areas match their sizes, as near to square as they come, the biggest
//! first at the top left. Plain numbers in and out; nothing of the app or of files.

/// A rectangle of the map, before it is placed on whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// On whole pixels: each edge rounded on its own, so neighbours still meet.
    pub fn rounded(self) -> (i32, i32, i32, i32) {
        let (l, t) = (self.x.round() as i32, self.y.round() as i32);
        let (r, b) = (
            (self.x + self.w).round() as i32,
            (self.y + self.h).round() as i32,
        );
        (l, t, r - l, b - t)
    }
}

/// The worst side ratio of a strip `side` long holding areas from `min` to `max` that
/// add up to `sum`.
fn worst(sum: f64, min: f64, max: f64, side: f64) -> f64 {
    let (s2, l2) = (sum * sum, side * side);
    (l2 * max / s2).max(s2 / (l2 * min))
}

/// Places `sizes` (biggest first, as the caller sorted them) in `area`: one rectangle
/// each, in the same order, covering it together. A size of 0 gets an empty rectangle.
pub fn squarify(sizes: &[u64], area: Area) -> Vec<Area> {
    let total: f64 = sizes.iter().map(|&s| s as f64).sum();
    let mut out = vec![Area::new(area.x, area.y, 0.0, 0.0); sizes.len()];
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    let scale = area.w * area.h / total;
    let areas: Vec<f64> = sizes.iter().map(|&s| s as f64 * scale).collect();
    let count = sizes.iter().rposition(|&s| s > 0).map_or(0, |i| i + 1);
    let mut left = area;
    let mut from = 0;
    while from < count {
        // The strip goes along the shorter side and takes boxes while that makes them
        // squarer.
        let side = left.w.min(left.h);
        let (mut sum, mut min, mut max) = (areas[from], areas[from], areas[from]);
        let mut to = from + 1;
        while to < count {
            let a = areas[to];
            if a <= 0.0 {
                to += 1;
                continue;
            }
            let next = (sum + a, min.min(a), max.max(a));
            if side <= 0.0 || worst(next.0, next.1, next.2, side) > worst(sum, min, max, side) {
                break;
            }
            (sum, min, max) = next;
            to += 1;
        }
        let last = to == count;
        let upright = left.w >= left.h;
        // The last strip takes all that is left (no gap from rounding).
        let thick = if last {
            left.w.max(left.h)
        } else {
            (sum / side).min(left.w.max(left.h))
        };
        let mut at = 0.0;
        let end = (from..to).rev().find(|&i| areas[i] > 0.0);
        for i in from..to {
            let long = if Some(i) == end {
                side - at
            } else {
                areas[i] / sum * side
            }
            .max(0.0);
            if areas[i] > 0.0 {
                out[i] = if upright {
                    Area::new(left.x, left.y + at, thick, long)
                } else {
                    Area::new(left.x + at, left.y, long, thick)
                };
                at += long;
            }
        }
        if upright {
            left.x += thick;
            left.w -= thick;
        } else {
            left.y += thick;
            left.h -= thick;
        }
        from = to;
    }
    out
}

/// How many of `sizes` (biggest first) get a box of their own when none may be
/// narrower than `least`; the rest belong in one box together (its size: their sum,
/// placed last). Returns that count and the rectangles (the joined one last, if any).
pub fn joined(sizes: &[u64], extra: u64, area: Area, least: f64) -> (usize, Vec<Area>) {
    let mut own = sizes.len();
    loop {
        let rest: u64 = sizes[own..].iter().sum::<u64>().saturating_add(extra);
        let mut list = sizes[..own].to_vec();
        if rest > 0 {
            list.push(rest);
        }
        let rects = squarify(&list, area);
        let small = rects[..own].iter().filter(|r| r.w.min(r.h) < least).count();
        if small == 0 || own == 0 {
            return (own, rects);
        }
        own -= small.min(own);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sorted() -> impl Strategy<Value = Vec<u64>> {
        proptest::collection::vec(0u64..4_000_000_000_000, 0..120).prop_map(|mut v| {
            v.sort_unstable_by(|a, b| b.cmp(a));
            v
        })
    }

    proptest! {
        /// The boxes cover the area, each one's area matches its size, none leaves the
        /// area and no two overlap.
        #[test]
        fn boxes_match_their_sizes(sizes in sorted(), w in 1.0f64..2000.0, h in 1.0f64..2000.0) {
            let area = Area::new(7.0, 11.0, w, h);
            let rects = squarify(&sizes, area);
            prop_assert_eq!(rects.len(), sizes.len());
            let total: f64 = sizes.iter().map(|&s| s as f64).sum();
            if total == 0.0 {
                return Ok(());
            }
            let close = 1e-6 * w * h + 1e-6;
            let covered: f64 = rects.iter().map(|r| r.w * r.h).sum();
            prop_assert!((covered - w * h).abs() < close, "covered {covered} of {}", w * h);
            for (s, r) in sizes.iter().zip(&rects) {
                let want = *s as f64 / total * w * h;
                prop_assert!((r.w * r.h - want).abs() < close, "{r:?} for {want}");
                prop_assert!(r.w >= 0.0 && r.h >= 0.0);
                if *s > 0 {
                    prop_assert!(r.x >= 7.0 - 1e-6 && r.y >= 11.0 - 1e-6);
                    prop_assert!(r.x + r.w <= 7.0 + w + 1e-6 && r.y + r.h <= 11.0 + h + 1e-6);
                }
            }
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let x = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                    let y = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                    prop_assert!(x.min(y) < 1e-6 || x.max(0.0) * y.max(0.0) < close, "{a:?} {b:?}");
                }
            }
        }

        /// On whole pixels nothing overlaps and nothing leaves the area.
        #[test]
        fn whole_pixels_never_overlap(sizes in sorted(), w in 1i32..1200, h in 1i32..700) {
            let rects: Vec<_> = squarify(&sizes, Area::new(0.0, 0.0, w.into(), h.into()))
                .into_iter().map(Area::rounded).collect();
            for (i, a) in rects.iter().enumerate() {
                if a.2 <= 0 || a.3 <= 0 { continue; }
                prop_assert!(a.0 >= 0 && a.1 >= 0 && a.0 + a.2 <= w && a.1 + a.3 <= h);
                for b in &rects[i + 1..] {
                    let x = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
                    let y = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
                    prop_assert!(x <= 0 || y <= 0, "{a:?} {b:?}");
                }
            }
        }

        /// No box of its own is under the least side, and the joined one makes up the rest.
        #[test]
        fn small_ones_are_joined(sizes in sorted(), w in 20.0f64..1200.0, h in 20.0f64..700.0) {
            let (own, rects) = joined(&sizes, 5, Area::new(0.0, 0.0, w, h), 8.0);
            prop_assert_eq!(rects.len(), own + 1);
            for r in &rects[..own] {
                prop_assert!(r.w.min(r.h) >= 8.0);
            }
        }
    }

    #[test]
    fn the_biggest_is_at_the_top_left() {
        let r = squarify(&[60, 30, 10], Area::new(0.0, 0.0, 200.0, 100.0));
        assert_eq!((r[0].x, r[0].y), (0.0, 0.0));
        assert!((r[0].w * r[0].h - 12_000.0).abs() < 1e-6);
        assert!(squarify(&[], Area::new(0.0, 0.0, 1.0, 1.0)).is_empty());
        assert_eq!(squarify(&[0, 0], Area::new(0.0, 0.0, 9.0, 9.0))[1].w, 0.0);
    }
}
