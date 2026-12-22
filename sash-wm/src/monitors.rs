// SPDX-License-Identifier: Apache-2.0

//! More than one display (docs/multi-monitor-plan.md, step M1): the monitors, each with
//! its output, its place in the arrangement, its workspaces, its layer surfaces and
//! their arrangement.
//!
//! Coordinates (the plan's option A): every monitor's layout is in its own logical
//! coordinates, starting at (0, 0), so the layout maths, the gaps and the pinned edges
//! of Scale S1 are unchanged. The global logical space holds every output at its origin
//! in the arrangement; global coordinates are used only where something really crosses
//! monitors: the pointer, drags, the Space (wl_output enter and leave) and X11 root
//! coordinates.
//!
//! The arrangement (M1, fixed): left to right in the order the outputs were added, tops
//! aligned, no gaps or overlaps. The first is the primary.
//!
//! Three monitors matter to the rest of sash-wm:
//! - the focus monitor: the one holding the keyboard-focused window (or, after a move
//!   to a monitor with nothing on it, that monitor). `Windows` dereferences to it, so
//!   code written for one monitor (`windows.layout`) acts where the keyboard is.
//! - the active monitor (plan, section 2.2): the monitor of the last real input, where
//!   new windows, the launcher, the switchers and the workspace keys go.
//! - the primary: banners, the tray and the desktop items.
//!
//! A `view` overrides the dereference while one monitor is drawn or hit-tested, so the
//! drawing code (written for one output at the origin) draws that monitor in its own
//! coordinates.

use smithay::output::Output;

use crate::layout::{
    Direction, Mode, Rect, WindowId,
    layers::{self, LayerSurface},
    workspaces::Workspaces,
};

/// A monitor's identity for the session (stable while it exists; never reused).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MonitorId(pub u32);

/// One monitor.
pub struct Monitor {
    pub id: MonitorId,
    /// The output it shows; None only before the backend created one (startup).
    pub output: Option<Output>,
    /// Its top-left corner in the global logical space.
    pub origin: (i32, i32),
    /// Its workspaces; `layout` dereferences to the shown one.
    pub layout: Workspaces,
    /// Its output in its own logical coordinates: (0, 0, w, h).
    pub(crate) local: Rect,
    /// Its mapped layer surfaces (layer_shell.rs fills this).
    pub(crate) layer_surfaces: Vec<LayerSurface>,
    /// Their arrangement on the output.
    pub arrangement: layers::Arrangement,
    /// When its output last presented a frame (since startup; frame callbacks).
    pub presented_at: Option<std::time::Duration>,
    /// Where it goes in the arrangement (M3): monitors are kept in this order, left to
    /// right. The DRM backend gives the connector's id (the plan's connector order);
    /// other outputs are numbered as they come.
    pub order: u32,
    /// Its output shows nothing (DRM: the connector off for idleness, the session
    /// switched away; multi-monitor M2): a lock waits for the lit outputs only.
    pub dark: bool,
    /// Its wl_output global (removed with the monitor, M3).
    pub global: Option<smithay::reexports::wayland_server::backend::GlobalId>,
}

impl Monitor {
    pub fn new(id: MonitorId, layout: Workspaces) -> Self {
        Self {
            id,
            output: None,
            origin: (0, 0),
            layout,
            local: Rect::default(),
            layer_surfaces: Vec::new(),
            arrangement: layers::Arrangement::default(),
            presented_at: None,
            order: id.0,
            dark: false,
            global: None,
        }
    }

    /// Its output in global logical coordinates.
    pub fn global(&self) -> Rect {
        Rect::new(self.origin.0, self.origin.1, self.local.w, self.local.h)
    }

    /// A global point in this monitor's coordinates.
    pub fn to_local(&self, x: f64, y: f64) -> (f64, f64) {
        (x - f64::from(self.origin.0), y - f64::from(self.origin.1))
    }

    /// A rectangle in this monitor's coordinates as a global one.
    pub fn to_global(&self, r: Rect) -> Rect {
        Rect::new(r.x + self.origin.0, r.y + self.origin.1, r.w, r.h)
    }
}

/// The default arrangement (plan, section 3.1): each output to the right of the one
/// before, tops aligned. `sizes` are logical sizes in arrangement order.
pub fn arrange_left_to_right(sizes: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut x = 0;
    sizes
        .iter()
        .map(|(w, _)| {
            let origin = (x, 0);
            x += w.max(&0);
            origin
        })
        .collect()
}

/// Whether two rectangles overlap (share any area).
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// Whether two rectangles touch along an edge of positive length (the pointer can
/// cross there); a shared corner alone does not count.
pub fn touching(a: Rect, b: Rect) -> bool {
    let vertical = (a.right() == b.x || b.right() == a.x)
        && spans_overlap((a.y, a.bottom()), (b.y, b.bottom()));
    let horizontal = (a.bottom() == b.y || b.bottom() == a.y)
        && spans_overlap((a.x, a.right()), (b.x, b.right()));
    vertical || horizontal
}

/// The arrangement the user chose (multi-monitor M4.1; docs/multi-monitor-plan.md,
/// sections 3.1 and 5): every monitor at its wanted origin when that keeps the
/// arrangement whole, else at the nearest place that does. `sizes` are the logical
/// sizes in arrangement order; `wanted[i]` monitor i's wanted origin (None: to the
/// right of what is placed, tops aligned, as the default arrangement); `order` the
/// order in which monitors keep their wanted place (a moved monitor comes last, so the
/// others stay and it adapts). The result has no overlaps, every monitor touches
/// another along an edge (one connected arrangement), and its top-left corner is
/// (0, 0) (X11's root starts there).
///
/// Placing: in `order`, a monitor takes its wanted place if it overlaps nothing placed
/// and touches something placed (the first one always); else it waits. When a pass
/// places nothing more, the first one waiting goes to the nearest place flush against
/// a placed monitor's side (sliding along it towards its wanted place) that overlaps
/// nothing; one always exists (right of the monitor reaching farthest right).
pub fn normalize_arrangement(
    sizes: &[(i32, i32)],
    wanted: &[Option<(i32, i32)>],
    order: &[usize],
) -> Vec<(i32, i32)> {
    let n = sizes.len();
    let size = |i: usize| (sizes[i].0.max(1), sizes[i].1.max(1));
    let mut placed: Vec<Option<Rect>> = vec![None; n];
    let mut waiting: Vec<usize> = order.iter().copied().filter(|i| *i < n).collect();
    // Monitors left out of `order` come after it, in arrangement order.
    for i in 0..n {
        if !waiting.contains(&i) {
            waiting.push(i);
        }
    }
    let rects =
        |placed: &[Option<Rect>]| -> Vec<Rect> { placed.iter().flatten().copied().collect() };
    let default_for = |placed: &[Option<Rect>]| -> (i32, i32) {
        let all = rects(placed);
        let x = all.iter().map(|r| r.right()).max().unwrap_or(0);
        let y = all.iter().map(|r| r.y).min().unwrap_or(0);
        (x, y)
    };
    while !waiting.is_empty() {
        let mut progress = false;
        let mut k = 0;
        while k < waiting.len() {
            let i = waiting[k];
            let (w, h) = size(i);
            let all = rects(&placed);
            let at = wanted
                .get(i)
                .copied()
                .flatten()
                .unwrap_or_else(|| default_for(&placed));
            let r = Rect::new(at.0, at.1, w, h);
            let fits = all.is_empty()
                || (!all.iter().any(|p| overlaps(*p, r)) && all.iter().any(|p| touching(*p, r)));
            if fits {
                placed[i] = Some(r);
                waiting.remove(k);
                progress = true;
            } else {
                k += 1;
            }
        }
        if progress || waiting.is_empty() {
            continue;
        }
        // Nobody could take their place: the first waiting one goes to the nearest
        // free place flush against a placed monitor.
        let i = waiting.remove(0);
        let (w, h) = size(i);
        let all = rects(&placed);
        let at = wanted
            .get(i)
            .copied()
            .flatten()
            .unwrap_or_else(|| default_for(&placed));
        placed[i] = Some(nearest_flush(&all, (w, h), at));
    }
    let all: Vec<Rect> = placed
        .into_iter()
        .map(|r| r.expect("every monitor placed"))
        .collect();
    let x0 = all.iter().map(|r| r.x).min().unwrap_or(0);
    let y0 = all.iter().map(|r| r.y).min().unwrap_or(0);
    all.iter().map(|r| (r.x - x0, r.y - y0)).collect()
}

/// The free place for a `size` monitor nearest to `at` that is flush against one of
/// `placed`'s sides with a shared edge of positive length and overlaps none of them.
fn nearest_flush(placed: &[Rect], (w, h): (i32, i32), at: (i32, i32)) -> Rect {
    let mut candidates = Vec::new();
    for p in placed {
        // Along a vertical side: y slides from just touching at the bottom to just
        // touching at the top, towards the wanted y; also aligned tops and bottoms.
        let ys = [at.1.clamp(p.y - h + 1, p.bottom() - 1), p.y, p.bottom() - h];
        let xs = [at.0.clamp(p.x - w + 1, p.right() - 1), p.x, p.right() - w];
        for y in ys {
            candidates.push(Rect::new(p.right(), y, w, h));
            candidates.push(Rect::new(p.x - w, y, w, h));
        }
        for x in xs {
            candidates.push(Rect::new(x, p.bottom(), w, h));
            candidates.push(Rect::new(x, p.y - h, w, h));
        }
    }
    let distance = |r: &Rect| {
        let (dx, dy) = (i64::from(r.x - at.0), i64::from(r.y - at.1));
        dx * dx + dy * dy
    };
    candidates
        .into_iter()
        .filter(|r| {
            !placed.iter().any(|p| overlaps(*p, *r)) && placed.iter().any(|p| touching(*p, *r))
        })
        .min_by_key(distance)
        .unwrap_or_else(|| {
            // Right of the monitor reaching farthest right, tops aligned: nothing can
            // be there.
            let far = placed
                .iter()
                .max_by_key(|r| r.right())
                .copied()
                .unwrap_or_default();
            Rect::new(far.right(), far.y, w, h)
        })
}

/// An origin as the state file and Settings write it: "x,y" (logical pixels; each at
/// most POSITION_LIMIT away from 0).
pub fn parse_position(text: &str) -> Option<(i32, i32)> {
    let (x, y) = text.split_once(',')?;
    let number = |s: &str| -> Option<i32> {
        let digits = s.strip_prefix('-').unwrap_or(s);
        if digits.is_empty() || digits.len() > 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: i32 = s.parse().ok()?;
        (v.abs() <= POSITION_LIMIT).then_some(v)
    };
    Some((number(x)?, number(y)?))
}

/// "x,y".
pub fn position_text((x, y): (i32, i32)) -> String {
    format!("{x},{y}")
}

/// The farthest an origin may be from 0 on each axis (16 displays of 16384 px; the
/// dmabuf limit).
pub const POSITION_LIMIT: i32 = 16 * 16384;

/// The edges of `rect` (one monitor, global) that no other monitor touches, as
/// segments: for each side, the parts with no neighbour beyond it. `others` are the
/// other monitors' global rectangles. Used for snap triggers (outer edges only) and
/// for the dock's position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OuterEdges {
    /// Ranges along the edge (global coordinates) that are outer, per side.
    pub left: Vec<(i32, i32)>,
    pub right: Vec<(i32, i32)>,
    pub top: Vec<(i32, i32)>,
    pub bottom: Vec<(i32, i32)>,
}

impl OuterEdges {
    pub fn of(rect: Rect, others: &[Rect]) -> Self {
        let cut = |from: i32, to: i32, covered: Vec<(i32, i32)>| -> Vec<(i32, i32)> {
            let mut free = vec![(from, to)];
            for (a, b) in covered {
                free = free
                    .into_iter()
                    .flat_map(|(s, e)| {
                        let mut out = Vec::new();
                        if a >= e || b <= s {
                            out.push((s, e));
                        } else {
                            if a > s {
                                out.push((s, a));
                            }
                            if b < e {
                                out.push((b, e));
                            }
                        }
                        out
                    })
                    .collect();
            }
            free
        };
        let vertical = |touching: &dyn Fn(&Rect) -> bool| -> Vec<(i32, i32)> {
            others
                .iter()
                .filter(|o| touching(o))
                .map(|o| (o.y, o.bottom()))
                .collect()
        };
        let horizontal = |touching: &dyn Fn(&Rect) -> bool| -> Vec<(i32, i32)> {
            others
                .iter()
                .filter(|o| touching(o))
                .map(|o| (o.x, o.right()))
                .collect()
        };
        Self {
            left: cut(rect.y, rect.bottom(), vertical(&|o| o.right() == rect.x)),
            right: cut(rect.y, rect.bottom(), vertical(&|o| o.x == rect.right())),
            top: cut(rect.x, rect.right(), horizontal(&|o| o.bottom() == rect.y)),
            bottom: cut(rect.x, rect.right(), horizontal(&|o| o.y == rect.bottom())),
        }
    }

    #[cfg(test)]
    /// Whether every side is wholly outer (one monitor, or none touching).
    pub fn all_outer(&self, rect: Rect) -> bool {
        self.left == [(rect.y, rect.bottom())]
            && self.right == [(rect.y, rect.bottom())]
            && self.top == [(rect.x, rect.right())]
            && self.bottom == [(rect.x, rect.right())]
    }
}

fn on(ranges: &[(i32, i32)], v: i32) -> bool {
    ranges.iter().any(|(a, b)| (*a..*b).contains(&v))
}

impl OuterEdges {
    /// Whether the global point (x, y), at the left edge, is on an outer part.
    pub fn left_at(&self, y: i32) -> bool {
        on(&self.left, y)
    }
    pub fn right_at(&self, y: i32) -> bool {
        on(&self.right, y)
    }
    pub fn top_at(&self, x: i32) -> bool {
        on(&self.top, x)
    }
    pub fn bottom_at(&self, x: i32) -> bool {
        on(&self.bottom, x)
    }
}

/// Clamps a global point to the union of `rects` (half-open, as the pointer is kept:
/// at most w - 1): a point inside one stays; else it goes to the nearest point of the
/// nearest rectangle. With no rectangle, the point is kept.
pub fn clamp_to_union(rects: &[Rect], x: f64, y: f64) -> (f64, f64) {
    let mut best: Option<(f64, (f64, f64))> = None;
    for r in rects.iter().filter(|r| r.w > 0 && r.h > 0) {
        let cx = x.clamp(f64::from(r.x), f64::from(r.right() - 1));
        let cy = y.clamp(f64::from(r.y), f64::from(r.bottom() - 1));
        let d = (cx - x).powi(2) + (cy - y).powi(2);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, (cx, cy)));
        }
    }
    best.map_or((x, y), |(_, p)| p)
}

/// The index of the rectangle containing the global point, if any.
pub fn index_at(rects: &[Rect], x: f64, y: f64) -> Option<usize> {
    rects.iter().position(|r| {
        x >= f64::from(r.x)
            && x < f64::from(r.right())
            && y >= f64::from(r.y)
            && y < f64::from(r.bottom())
    })
}

/// Whether two spans [a0, a1) and [b0, b1) overlap.
fn spans_overlap(a: (i32, i32), b: (i32, i32)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// The monitor `direction` from monitor `from` (plan, section 3.4): of the monitors
/// lying wholly that way and overlapping it on the other axis, the nearest; ties: the
/// one overlapping `span` (a global range on the other axis, the window's), then
/// arrangement order. None at an outer edge.
pub fn toward(
    rects: &[Rect],
    from: usize,
    direction: Direction,
    span: Option<(i32, i32)>,
) -> Option<usize> {
    let f = *rects.get(from)?;
    let horizontal = matches!(direction, Direction::Left | Direction::Right);
    let across = |r: &Rect| {
        if horizontal {
            (r.y, r.bottom())
        } else {
            (r.x, r.right())
        }
    };
    let own = across(&f);
    rects
        .iter()
        .enumerate()
        .filter(|(i, r)| *i != from && r.w > 0 && r.h > 0 && spans_overlap(across(r), own))
        .filter_map(|(i, r)| {
            let gap = match direction {
                Direction::Left => f.x - r.right(),
                Direction::Right => r.x - f.right(),
                Direction::Up => f.y - r.bottom(),
                Direction::Down => r.y - f.bottom(),
            };
            (gap >= 0).then_some((i, gap, span.is_some_and(|s| spans_overlap(across(r), s))))
        })
        .min_by_key(|(i, gap, hits)| (*gap, !*hits, *i))
        .map(|(i, ..)| i)
}

/// Where mod+arrow wraps to from monitor `from`'s outer edge `direction` (plan, section
/// 3.4: the wrap goes across the whole arrangement): the farthest monitor the other
/// way among those overlapping `from` on the other axis (`from` itself when it is
/// alone on that line).
pub fn wrap_to(rects: &[Rect], from: usize, direction: Direction) -> usize {
    let Some(f) = rects.get(from).copied() else {
        return from;
    };
    let horizontal = matches!(direction, Direction::Left | Direction::Right);
    let across = |r: &Rect| {
        if horizontal {
            (r.y, r.bottom())
        } else {
            (r.x, r.right())
        }
    };
    rects
        .iter()
        .enumerate()
        .filter(|(i, r)| *i == from || (r.w > 0 && r.h > 0 && spans_overlap(across(r), across(&f))))
        .min_by_key(|(i, r)| {
            let far = match direction {
                Direction::Right => r.x,
                Direction::Left => -r.right(),
                Direction::Down => r.y,
                Direction::Up => -r.bottom(),
            };
            (far, *i)
        })
        .map_or(from, |(i, _)| i)
}

/// The span of `r` on the axis across `direction` (y for left and right).
fn across(r: Rect, direction: Direction) -> (i32, i32) {
    if matches!(direction, Direction::Left | Direction::Right) {
        (r.y, r.bottom())
    } else {
        (r.x, r.right())
    }
}

/// Keys across monitors (plan, section 3.4; M1.4). With one monitor each of these is
/// today's rule exactly.
impl crate::state::Sash {
    /// mod+arrow from tile `id`: a tile touching it that way on its monitor; else, past
    /// the usable area's edge, the monitor that way (its tile touching the edge it is
    /// entered by, sharing the window's span if one does; the same tie-break); at an
    /// outer edge the wrap goes across the arrangement to the far monitor's far tiles.
    /// A monitor reached with no tile becomes the focus monitor with nothing focused.
    pub fn focus_tile_toward(&mut self, id: WindowId, direction: Direction) {
        let Some(m) = self.windows.monitor_of(id) else {
            return;
        };
        let layout = &self.windows.monitor(m).layout;
        if self.windows.monitors().len() == 1 {
            if let Some(next) = layout.neighbour(id, direction) {
                self.focus_window(next);
            }
            return;
        }
        if let Some(next) = layout.touching_tile(id, direction) {
            self.focus_window(next);
            return;
        }
        let Some(cell) = layout.rect_of(id) else {
            return;
        };
        let global = self.windows.monitor(m).to_global(cell);
        let span = across(global, direction);
        let rects = self.windows.monitor_rects();
        let target = toward(&rects, m, direction, Some(span))
            .unwrap_or_else(|| wrap_to(&rects, m, direction));
        if target == m {
            // Alone on that line: today's wrap within the monitor.
            if let Some(next) = layout.neighbour(id, direction) {
                self.focus_window(next);
            }
            return;
        }
        self.enter_monitor(target, direction, span);
    }

    /// Focus moves onto monitor `target`, entered moving `direction`: its tile on that
    /// edge sharing the global `span` (see `focus_tile_toward`), else the monitor alone.
    fn enter_monitor(&mut self, target: usize, direction: Direction, span: (i32, i32)) {
        let t = self.windows.monitor(target);
        let shift = across(t.global(), direction).0 - across(t.local, direction).0;
        let local = (span.0 - shift, span.1 - shift);
        match t.layout.entry_tile(direction, local) {
            Some(next) => self.focus_window(next),
            None => self.focus_monitor_only(target),
        }
    }

    /// Monitor `target` becomes the focus and active monitor: its shown workspace's
    /// most recently focused window gets the keyboard, or nothing does.
    fn focus_monitor_only(&mut self, target: usize) {
        match self.windows.monitor(target).layout.focused() {
            Some(next) => self.focus_window(next),
            None => {
                self.layer_focus_lost();
                self.windows.set_focus_monitor(target);
                self.make_monitor_active(target);
                self.arrange();
            }
        }
    }

    /// mod+Ctrl+arrows (plan, section 3.4, approved answer 8d): the monitor that way
    /// from the active monitor gets the keyboard: its most recently focused window on
    /// its shown workspace, else only the monitor becomes active. At an outer edge it
    /// wraps across the arrangement like mod+arrows (owner, 2026-12-19); with one
    /// monitor, or alone on that line, nothing happens.
    pub fn focus_monitor_toward(&mut self, direction: Direction) {
        let from = self.windows.active_monitor();
        let rects = self.windows.monitor_rects();
        let target = toward(&rects, from, direction, None)
            .unwrap_or_else(|| wrap_to(&rects, from, direction));
        if target != from {
            self.focus_monitor_only(target);
        }
    }

    /// mod+Shift+arrows past the monitor's edge (M1.4), after the layout's own move
    /// found nothing: a tile moves into the monitor that way at the point 1 px past
    /// its edge, by the insertion rule (an empty workspace is filled); a floating
    /// window moves to the monitor that way keeping its place relative to the usable
    /// area (a snapped or maximized window keeps its zone). Nothing at an outer edge,
    /// for a fullscreen or forced-floating window, or with one monitor. Returns whether
    /// it moved.
    pub fn move_focused_toward_monitor(&mut self, direction: Direction) -> bool {
        if self.windows.monitors().len() == 1 {
            return false;
        }
        let Some(id) = self.windows.focused() else {
            return false;
        };
        let Some(m) = self.windows.monitor_of(id) else {
            return false;
        };
        let layout = &self.windows.monitor(m).layout;
        if layout.fullscreen() == Some(id) || layout.is_forced(id) || layout.is_minimized(id) {
            return false;
        }
        let tiled = layout.mode(id) == Some(Mode::Tiled);
        let Some(rect) = layout.rect_of(id) else {
            return false;
        };
        let area = layout.area();
        let monitor = self.windows.monitor(m);
        let global = monitor.to_global(rect);
        let rects = self.windows.monitor_rects();
        if tiled {
            // Only from the usable area's edge (the layout moved it otherwise).
            let point = match direction {
                Direction::Left => (rect.x - 1, rect.y + rect.h / 2),
                Direction::Right => (rect.right(), rect.y + rect.h / 2),
                Direction::Up => (rect.x + rect.w / 2, rect.y - 1),
                Direction::Down => (rect.x + rect.w / 2, rect.bottom()),
            };
            if area.contains(point.0, point.1) {
                return false;
            }
            let Some(target) = toward(&rects, m, direction, Some(across(global, direction))) else {
                return false;
            };
            let (gx, gy) = (point.0 + monitor.origin.0, point.1 + monitor.origin.1);
            let t = self.windows.monitor(target);
            let a = t.layout.area();
            let local = (
                (gx - t.origin.0).clamp(a.x, a.right() - 1),
                (gy - t.origin.1).clamp(a.y, a.bottom() - 1),
            );
            self.windows.move_to_monitor(id, target, Some(local), false)
        } else {
            let Some(target) = toward(&rects, m, direction, Some(across(global, direction))) else {
                return false;
            };
            let a = self.windows.monitor(target).layout.area();
            let shift = (a.x - area.x, a.y - area.y);
            self.windows
                .move_to_monitor_by(id, target, None, false, shift)
        }
    }
}

/// Hotplug (multi-monitor M3, plan section 3.8).
impl crate::state::Sash {
    /// Monitor `m` went away (its output is gone): its workspaces move to the primary
    /// (windows.rs, `remove_monitor`), its layer surfaces are sent `closed`, its lock
    /// surface is dropped (a locked session stays locked), the output leaves the Space
    /// and every client is told its windows' new scale. Grabs that could reach it end
    /// first (a window drag, a drag and drop, the switchers). Returns its wl_output
    /// global for the caller to remove; None if it is the last monitor (never removed:
    /// the backend keeps it, dark).
    pub fn remove_monitor(
        &mut self,
        m: usize,
    ) -> Option<Option<smithay::reexports::wayland_server::backend::GlobalId>> {
        if self.windows.monitors().len() <= 1 || m >= self.windows.monitors().len() {
            return None;
        }
        let output = self.windows.monitor(m).output.clone()?;
        let connector = output.name();
        tracing::info!(
            connector,
            "monitor removed: its workspaces move to the primary"
        );
        record!(self, "monitor_removed", "connector" => connector.clone());
        if self.windows.drag.is_some()
            && let Some(pointer) = self.seat.get_pointer()
            && pointer.is_grabbed()
        {
            pointer.unset_grab(self, smithay::utils::SERIAL_COUNTER.next_serial(), 0);
        }
        self.windows.drag = None;
        self.cancel_drag("monitor removed");
        if self.switcher.is_open() {
            self.switcher_cancel();
        }
        self.workspace_switcher_cancel();
        self.close_emoji_picker();
        let id = self.windows.monitor(m).id;
        let removed = self.windows.remove_monitor(m, &connector)?;
        self.space.unmap_output(&output);
        self.lock_monitor_removed(m, id);
        self.map_outputs();
        // Its layer surfaces are sent `closed` (layer_shell.rs); the shell makes new
        // ones for the outputs left.
        self.update_layers();
        self.arrange();
        self.send_preferred_scale_to_all();
        self.keep_pointer_on_output();
        self.refresh_window_list();
        self.space.refresh();
        // Settings: the displays left, renumbered; nothing of the gone one on trial.
        self.monitor.forget(&connector);
        self.brightness_display_gone(&connector);
        self.send_outputs_changed();
        self.request_redraw();
        Some(removed.global)
    }

    /// Monitor `m` was added while running (not the first output at startup): if it
    /// is a connector that went away in this session, its workspaces come back
    /// (windows.rs, `return_workspaces`). A locked session shows only the clear colour
    /// there until its lock surface arrives (render.rs draws nothing of the session
    /// while locked).
    pub fn monitor_added(&mut self, m: usize) {
        self.lock_monitor_added(m);
        let Some(connector) = self.windows.monitor(m).output.as_ref().map(|o| o.name()) else {
            return;
        };
        tracing::info!(connector, "monitor added");
        record!(self, "monitor_added", "connector" => connector.clone());
        // Its kept scale and orientation (a real display), before its workspaces come
        // back on its logical size; its kept place, primary, default mode and dock side
        // (M4.1).
        self.apply_kept_monitor_on(m);
        self.apply_kept_arrangement_on(m);
        self.apply_brightness(&connector);
        if self.windows.rearrange_monitors() {
            self.arrangement_applied(false);
        }
        if self.windows.return_workspaces(m, &connector) {
            tracing::info!(connector, "its workspaces came back");
            self.arrange();
            self.send_preferred_scale_to_all();
        }
        self.refresh_window_list();
        self.send_outputs_changed();
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_that_way_and_the_wrap() {
        let rects = [
            Rect::new(0, 0, 800, 600),
            Rect::new(800, 0, 1000, 400),
            Rect::new(1800, 0, 800, 600),
        ];
        assert_eq!(toward(&rects, 0, Direction::Right, None), Some(1));
        assert_eq!(toward(&rects, 1, Direction::Right, None), Some(2));
        assert_eq!(toward(&rects, 1, Direction::Left, None), Some(0));
        assert_eq!(toward(&rects, 2, Direction::Right, None), None);
        assert_eq!(toward(&rects, 0, Direction::Up, None), None);
        assert_eq!(toward(&rects, 0, Direction::Down, None), None);
        assert_eq!(wrap_to(&rects, 2, Direction::Right), 0);
        assert_eq!(wrap_to(&rects, 0, Direction::Left), 2);
        // Alone on its column: itself.
        assert_eq!(wrap_to(&rects, 1, Direction::Down), 1);
        // A monitor stacked below one of two: up and down reach it.
        let stacked = [Rect::new(0, 0, 800, 600), Rect::new(0, 600, 800, 600)];
        assert_eq!(toward(&stacked, 0, Direction::Down, None), Some(1));
        assert_eq!(toward(&stacked, 0, Direction::Right, None), None);
    }

    #[test]
    fn left_to_right_with_tops_aligned() {
        assert_eq!(
            arrange_left_to_right(&[(800, 600), (1024, 768), (640, 480)]),
            vec![(0, 0), (800, 0), (1824, 0)]
        );
        assert_eq!(arrange_left_to_right(&[]), vec![]);
    }

    #[test]
    fn outer_edges_leave_out_shared_parts() {
        let a = Rect::new(0, 0, 800, 600);
        let b = Rect::new(800, 0, 1000, 900);
        let ea = OuterEdges::of(a, &[b]);
        assert!(ea.right.is_empty(), "a's right edge is all shared");
        assert_eq!(ea.left, vec![(0, 600)]);
        let eb = OuterEdges::of(b, &[a]);
        // b is taller: below a's bottom its left edge is outer.
        assert_eq!(eb.left, vec![(600, 900)]);
        assert!(eb.left_at(700) && !eb.left_at(300));
        assert_eq!(eb.right, vec![(0, 900)]);
        assert!(OuterEdges::of(a, &[]).all_outer(a));
        assert!(!ea.all_outer(a));
    }

    #[test]
    fn the_pointer_is_kept_in_the_union() {
        let rects = [Rect::new(0, 0, 800, 600), Rect::new(800, 0, 1000, 900)];
        // Inside: unchanged, on either monitor (at most w - 1, as one output was).
        assert_eq!(clamp_to_union(&rects, 799.0, 10.0), (799.0, 10.0));
        assert_eq!(clamp_to_union(&rects, 800.5, 10.0), (800.5, 10.0));
        assert_eq!(clamp_to_union(&rects, 900.0, 800.0), (900.0, 800.0));
        // Past the outer right edge: pinned.
        assert_eq!(clamp_to_union(&rects, 2000.0, 10.0), (1799.0, 10.0));
        // Below the short monitor: onto its bottom edge (nearest), not across.
        assert_eq!(clamp_to_union(&rects, 400.0, 700.0), (400.0, 599.0));
        // Left of everything.
        assert_eq!(clamp_to_union(&rects, -5.0, -5.0), (0.0, 0.0));
        assert_eq!(index_at(&rects, 850.0, 700.0), Some(1));
        assert_eq!(index_at(&rects, 400.0, 700.0), None);
    }
}
