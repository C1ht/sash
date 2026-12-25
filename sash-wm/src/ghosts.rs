// SPDX-License-Identifier: Apache-2.0

//! Closing windows (owner, 2026-12-10; docs/animation-investigation.md, step 2): a
//! window that closes fades out and shrinks to 95% over 144 ms. Its client has usually
//! destroyed its surface by the next frame, so every frame keeps, for each window drawn,
//! what is needed to draw it once more: its surfaces' GPU textures (shared handles to
//! textures that exist anyway, never read back, written anywhere or recorded), where
//! they were, and how its decorations looked. When a window leaves the layout its entry
//! becomes a ghost; ghosts are drawn by render.rs until their fade ends.
//!
//! Minimizing (step 5) uses the same ghosts: the window travels into its dock tile (the
//! rectangle the shell reported, `sash_shell_v1.set_icon_rect`), keeping its shape,
//! while it fades, over 233 ms (docs/design.md, "Motion"). Without a tile it fades
//! out like a closing window.
//!
//! The shell's dock sliding in and out (`dock.autohide`; owner, 2026-12-16) is here too
//! (`DockMotion`): the shell moves it at once by its margin, sash-wm draws it gliding
//! across its edge over 233 ms; its place along the edge never glides.
//!
//! The shell's menus and panels fading in are here too (`Opening`).
//!
//! Limits: at most `MAX_CLOSING` ghosts at once (the oldest goes first); a ghost made
//! with another GL context (a rebuilt renderer, an offscreen capture) is not drawn by
//! this one and simply runs out.

use std::{collections::HashMap, time::Instant};

use smithay::{
    backend::renderer::{
        ContextId,
        element::{Element, Id, surface::WaylandSurfaceRenderElement},
        gles::{GlesRenderer, GlesTexture},
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform},
};

use crate::{
    decorations::Look,
    layout::{Rect, WindowId, decor::Decoration},
    motion::{FADE, LOCK_SLIDE, TRAVEL, ease, lock_ease, progress},
    titles::Drawn,
};

/// Closing windows drawn at once, at most.
pub const MAX_CLOSING: usize = 8;

/// One surface of a window as last drawn.
pub struct GhostSurface {
    pub id: Id,
    pub texture: GlesTexture,
    /// Where it was drawn (before any motion scaling), in output pixels.
    pub geometry: Rectangle<i32, Physical>,
    pub src: Rectangle<f64, Buffer>,
    pub transform: Transform,
}

/// A window as last drawn.
pub struct Ghost {
    pub id: WindowId,
    /// The rectangle it was drawn at, and the layout's (the title was laid out for it).
    pub outer: Rect,
    pub title_outer: Rect,
    pub decoration: Decoration,
    pub look: Look,
    /// Drawn through the rounded shape.
    pub shaped: bool,
    pub title: Option<Drawn>,
    /// The client area's corner in output pixels and the scale the surfaces were drawn
    /// with about it (motion), so the textures can be placed again.
    pub corner: Point<i32, Physical>,
    pub content_scale: Scale<f64>,
    /// The output scale those pixels are at.
    pub scale: f64,
    pub surfaces: Vec<GhostSurface>,
    pub context: ContextId<GlesTexture>,
}

impl Ghost {
    /// The textures of `surfaces` (solid-colour surfaces have none and are left out).
    pub fn surfaces_of(
        surfaces: &[WaylandSurfaceRenderElement<GlesRenderer>],
        scale: Scale<f64>,
    ) -> Vec<GhostSurface> {
        use smithay::backend::renderer::element::surface::WaylandSurfaceTexture;
        surfaces
            .iter()
            .filter_map(|surface| match surface.texture() {
                WaylandSurfaceTexture::Texture(texture) => Some(GhostSurface {
                    id: surface.id().clone(),
                    texture: texture.clone(),
                    geometry: surface.geometry(scale),
                    src: surface.src(),
                    transform: surface.transform(),
                }),
                WaylandSurfaceTexture::SolidColor(_) => None,
            })
            .collect()
    }
}

/// The launcher as last drawn (its surfaces' textures; sash-wm animates it, the shell
/// draws it once).
pub struct LauncherSnap {
    pub surfaces: Vec<GhostSurface>,
    pub scale: f64,
    pub context: ContextId<GlesTexture>,
    /// The shape its glass's outer edge goes around (the launcher).
    pub edge: Option<crate::layout::shape::Shape>,
}

/// The launcher opening and closing (owner, 2026-12-10; docs/design.md, "Motion"): it
/// fades in, grows from 95% and rises 13 px from the dock's side over 144 ms; it fades
/// out and sinks 13 px over 89 ms from its last frame.
#[derive(Default)]
pub struct LauncherMotion {
    /// When it was first drawn (its opening).
    pub opened: Option<Instant>,
    /// Drawn in the last frame, and in the frame being drawn.
    pub drawn_last: bool,
    pub drawn_now: bool,
    pub last: Option<LauncherSnap>,
    pub closing: Option<(LauncherSnap, Instant)>,
}

/// The lock screen arriving and leaving (owner, 2026-12-14): asked for, the session
/// stays drawn (it gets no input and no frame callbacks) until the lock surface has its
/// first picture, at most `LOCK_WAIT`; then the lock surface drops down over it from the
/// top in `LOCK_SLIDE`, on a strong ease-out curve. `locked` is sent only after a frame
/// where it covers everything. On unlock the session is unlocked at once and the lock
/// screen's last picture rises off the top the same way.
#[derive(Default)]
pub struct LockMotion {
    /// When the lock was asked for (the wait for its first picture is capped).
    pub asked: Option<Instant>,
    /// When the lock surface was first drawn (the drop starts).
    pub dropping: Option<Instant>,
    /// The lock surface as last drawn at rest (for its leaving).
    pub last: Option<LauncherSnap>,
    /// Unlocked: the last picture rising off the top since then.
    pub leaving: Option<(LauncherSnap, Instant)>,
}

/// How long the session stays drawn while the lock surface has no picture yet; then
/// the screen shows only the lock (as with animations off).
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Where the lock screen is drawn, as a part of the output's height above its place
/// (0: in place; 1: just above the top).
pub fn lock_lift(start: Instant, now: Instant, arriving: bool) -> f64 {
    let t = lock_ease(progress(start, now, LOCK_SLIDE));
    if arriving { 1.0 - t } else { t }
}

/// A window leaving the screen: closing, or minimizing into its dock tile.
pub struct Leaving {
    pub ghost: Ghost,
    pub start: Instant,
    /// Minimizing: the tile it travels into when it started (the tile's latest
    /// rectangle is used while it moves).
    pub into: Option<Rect>,
}

impl Leaving {
    pub fn duration(&self) -> std::time::Duration {
        if self.into.is_some() { TRAVEL } else { FADE }
    }

    /// How far it is (0 to 1, not eased).
    pub fn progress(&self, now: Instant) -> f64 {
        progress(self.start, now, self.duration())
    }

    /// Where a minimizing window is drawn at `now`, travelling into `tile`.
    pub fn outer_at(&self, now: Instant, tile: Rect) -> Rect {
        travel(
            self.ghost.outer,
            fit_into(self.ghost.outer, tile),
            ease(self.progress(now)),
        )
    }
}

/// `rect` scaled down to fit inside `tile`, centred in it, keeping its proportions (a
/// window minimizes into its tile without being squashed).
pub fn fit_into(rect: Rect, tile: Rect) -> Rect {
    let k = (f64::from(tile.w) / f64::from(rect.w.max(1)))
        .min(f64::from(tile.h) / f64::from(rect.h.max(1)));
    let w = ((f64::from(rect.w) * k).round() as i32).max(1);
    let h = ((f64::from(rect.h) * k).round() as i32).max(1);
    Rect::new(tile.x + (tile.w - w) / 2, tile.y + (tile.h - h) / 2, w, h)
}

/// The rectangle `t` (0 to 1) of the way from `from` to `to`, edge by edge.
pub fn travel(from: Rect, to: Rect, t: f64) -> Rect {
    let lerp = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * t).round() as i32;
    let (x0, y0) = (lerp(from.x, to.x), lerp(from.y, to.y));
    let (x1, y1) = (
        lerp(from.right(), to.right()),
        lerp(from.bottom(), to.bottom()),
    );
    Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
}

/// The dock gliding across its edge (`dock.autohide` hiding and showing it, or a new
/// icon size): where it is drawn follows its place on the axis across its edge over
/// TRAVEL, on the design's curve; along the edge it is always at its place. Only the
/// drawing moves: hit-testing and the usable area use its place at once.
#[derive(Default)]
pub struct DockMotion {
    /// What it was last drawn as: a key of its surface and the output's size (a new
    /// surface, edge or output size starts at its place: no glide across the screen),
    /// the axis across its edge (a bottom dock: y), and its place then (logical).
    key: Option<(u64, bool)>,
    target: Option<(i32, i32)>,
    /// Where the glide started (the axis across the edge) and when.
    from: f64,
    start: Option<Instant>,
}

impl DockMotion {
    /// Where to draw the dock whose place is `to` (logical) at `now`, gliding across
    /// its edge (`across_y`: a bottom dock) when that place moved; and whether a glide
    /// started (another frame is wanted). `key` names its surface and the output's size.
    pub fn drawn(
        &mut self,
        key: u64,
        across_y: bool,
        to: (i32, i32),
        now: Instant,
    ) -> ((f64, f64), bool) {
        let across = |p: (i32, i32)| f64::from(if across_y { p.1 } else { p.0 });
        let at = |x: f64| {
            if across_y {
                (f64::from(to.0), x)
            } else {
                (x, f64::from(to.1))
            }
        };
        let Some(target) = self.target.filter(|_| self.key == Some((key, across_y))) else {
            // First drawn, another surface (another edge) or output size: at its place.
            self.key = Some((key, across_y));
            self.target = Some(to);
            self.start = None;
            return (at(across(to)), false);
        };
        let mut started = false;
        if across(to) != across(target) {
            // Interruptible: the new glide starts where it is drawn now.
            self.from = self.across_at(across(target), now);
            self.start = Some(now);
            started = true;
        }
        self.target = Some(to);
        (at(self.across_at(across(to), now)), started)
    }

    /// The drawn position across the edge at `now`, gliding to `to`.
    fn across_at(&self, to: f64, now: Instant) -> f64 {
        match self.start {
            Some(start) => {
                let t = ease(progress(start, now, TRAVEL));
                self.from + (to - self.from) * t
            }
            None => to,
        }
    }

    /// Whether it still glides at `now`.
    pub fn active(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|start| progress(start, now, TRAVEL) < 1.0)
    }
}

/// Every dock's glide (multi-monitor M1.8b: the shell has a dock on each monitor), by
/// a key of its surface; at most DOCKS are kept (the oldest goes first).
#[derive(Default)]
pub struct DockMotions {
    docks: Vec<(u64, DockMotion)>,
}

/// Docks whose glide is kept (more than any arrangement has monitors).
const DOCKS: usize = 16;

impl DockMotions {
    /// `DockMotion::drawn` for the dock whose surface is `surface` (a key of it).
    pub fn drawn(
        &mut self,
        surface: u64,
        key: u64,
        across_y: bool,
        to: (i32, i32),
        now: Instant,
    ) -> ((f64, f64), bool) {
        let at = match self.docks.iter().position(|(s, _)| *s == surface) {
            Some(at) => at,
            None => {
                if self.docks.len() >= DOCKS {
                    self.docks.remove(0);
                }
                self.docks.push((surface, DockMotion::default()));
                self.docks.len() - 1
            }
        };
        self.docks[at].1.drawn(key, across_y, to, now)
    }

    /// Whether any dock still glides at `now`.
    pub fn active(&self, now: Instant) -> bool {
        self.docks.iter().any(|(_, d)| d.active(now))
    }
}

/// The shell's menus and panels opening (docs/design.md, "DOCK"): they fade in and move
/// away from the dock over OPENING.
#[derive(Default)]
pub struct Opening {
    seen: Vec<(WlSurface, Instant)>,
}

/// How long a menu or a panel takes to open.
const OPENING: std::time::Duration = std::time::Duration::from_millis(120);

impl Opening {
    /// How far `surface` has opened at `now` (0 to 1, eased), and whether it starts now
    /// (more frames are wanted).
    pub fn drawn(&mut self, surface: &WlSurface, now: Instant) -> (f64, bool) {
        self.seen.retain(|(s, _)| s.is_alive());
        if let Some((_, start)) = self.seen.iter().find(|(s, _)| s == surface) {
            return (ease(progress(*start, now, OPENING)), false);
        }
        self.seen.push((surface.clone(), now));
        (0.0, true)
    }

    fn active(&self, now: Instant) -> bool {
        self.seen
            .iter()
            .any(|(s, start)| s.is_alive() && progress(*start, now, OPENING) < 1.0)
    }
}

#[derive(Default)]
pub struct Ghosts {
    pub opening: Opening,
    pub launcher: LauncherMotion,
    pub dock: DockMotions,
    pub lock: LockMotion,
    /// Every window drawn in the last frame.
    last: HashMap<WindowId, Ghost>,
    /// Kept in the frame being drawn.
    kept: Vec<WindowId>,
    /// Closing and minimizing windows, oldest first.
    closing: Vec<Leaving>,
    /// Focus cross-fades: each window's title as it was drawn before focus moved.
    titles: HashMap<WindowId, Drawn>,
}

impl Ghosts {
    /// A frame starts drawing windows.
    pub fn begin_frame(&mut self) {
        self.kept.clear();
    }

    /// Window `ghost.id` as drawn in this frame.
    pub fn keep(&mut self, ghost: Ghost) {
        // Shown again (restored by any path): its minimize ghost goes.
        self.closing
            .retain(|l| l.into.is_none() || l.ghost.id != ghost.id);
        self.kept.push(ghost.id);
        self.last.insert(ghost.id, ghost);
    }

    /// The frame drew every window: entries of windows not drawn go.
    pub fn end_frame(&mut self) {
        let kept = &self.kept;
        self.last.retain(|id, _| kept.contains(id));
    }

    /// Window `id` left the layout at `now`: it closes from how it was last drawn, if it
    /// was drawn. The surfaces get new element ids (the window's own may be reused).
    pub fn close(&mut self, id: WindowId, now: Instant) {
        self.leave(id, now, None);
    }

    /// Window `id` was minimized at `now`: it travels into `tile` (its dock tile) from
    /// how it was last drawn; with no tile it fades out as if it closed.
    pub fn minimize(&mut self, id: WindowId, now: Instant, tile: Option<Rect>) {
        self.leave(id, now, tile);
    }

    fn leave(&mut self, id: WindowId, now: Instant, into: Option<Rect>) {
        let Some(mut ghost) = self.last.remove(&id) else {
            return;
        };
        for surface in &mut ghost.surfaces {
            surface.id = Id::new();
        }
        if self.closing.len() >= MAX_CLOSING {
            self.closing.remove(0);
        }
        self.closing.push(Leaving {
            ghost,
            start: now,
            into,
        });
    }

    /// Window `id` is restored at `now`: a minimize still under way ends, and where it
    /// was drawn (towards `tile`, the tile's latest rectangle) is returned, so the
    /// window grows back from there.
    pub fn restore(&mut self, id: WindowId, now: Instant, tile: Option<Rect>) -> Option<Rect> {
        let i = self
            .closing
            .iter()
            .position(|l| l.ghost.id == id && l.into.is_some())?;
        let leaving = self.closing.remove(i);
        let tile = tile.or(leaving.into)?;
        Some(leaving.outer_at(now, tile))
    }

    /// Drops ghosts whose motion has ended at `now`.
    pub fn retire(&mut self, now: Instant) {
        self.closing.retain(|l| l.progress(now) < 1.0);
        if self
            .lock
            .leaving
            .as_ref()
            .is_some_and(|(_, start)| progress(*start, now, LOCK_SLIDE) >= 1.0)
        {
            self.lock.leaving = None;
        }
        // The launcher's last picture, once it has faded (it held the GPU textures of
        // every launcher surface until the launcher opened again).
        if self
            .launcher
            .closing
            .as_ref()
            .is_some_and(|(_, start)| progress(*start, now, crate::motion::STEP) >= 1.0)
        {
            self.launcher.closing = None;
        }
    }

    /// The closing and minimizing windows, oldest first.
    pub fn closing(&self) -> impl Iterator<Item = &Leaving> {
        self.closing.iter()
    }

    /// Whether a closing window still fades, or the launcher opens or closes (another
    /// frame is wanted).
    pub fn active(&self, now: Instant) -> bool {
        let launcher = &self.launcher;
        let lock = &self.lock;
        lock.leaving
            .as_ref()
            .is_some_and(|(_, start)| progress(*start, now, LOCK_SLIDE) < 1.0)
            || lock
                .dropping
                .is_some_and(|start| progress(start, now, LOCK_SLIDE) < 1.0)
            || (lock.dropping.is_none()
                && lock
                    .asked
                    .is_some_and(|asked| now.saturating_duration_since(asked) < LOCK_WAIT))
            || self.closing.iter().any(|l| l.progress(now) < 1.0)
            || self.dock.active(now)
            || self.opening.active(now)
            || launcher
                .opened
                .is_some_and(|start| launcher.drawn_last && progress(start, now, FADE) < 1.0)
            || launcher
                .closing
                .as_ref()
                .is_some_and(|(_, start)| progress(*start, now, crate::motion::STEP) < 1.0)
    }

    /// Animations turned off: nothing is kept and nothing closes.
    pub fn clear(&mut self) {
        self.last.clear();
        self.closing.clear();
        self.titles.clear();
        self.launcher = LauncherMotion::default();
        self.dock = DockMotions::default();
        self.opening = Opening::default();
        self.lock = LockMotion::default();
    }

    /// Window `id`'s focus moved: its title as last drawn fades out (if it had one).
    pub fn start_title_fade(&mut self, id: WindowId) {
        match self.last.get(&id).and_then(|g| g.title.clone()) {
            Some(title) => {
                self.titles.insert(id, title);
            }
            None => {
                self.titles.remove(&id);
            }
        }
    }

    /// Keeps the old titles of the windows whose focus still cross-fades.
    pub fn keep_title_fades(&mut self, fading: impl Fn(WindowId) -> bool) {
        self.titles.retain(|id, _| fading(*id));
    }

    /// Window `id`'s title from before its focus moved, while it cross-fades.
    pub fn old_title(&self, id: WindowId) -> Option<&Drawn> {
        self.titles.get(&id)
    }

    /// Tests: how many windows are kept, and how many are closing.
    #[cfg(all(test, debug_assertions))]
    pub fn counts(&self) -> (usize, usize) {
        (self.last.len(), self.closing.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_fits_into_its_tile_keeping_its_proportions() {
        let tile = Rect::new(100, 500, 55, 55);
        assert_eq!(
            fit_into(Rect::new(0, 0, 800, 400), tile),
            Rect::new(100, 513, 55, 28)
        );
        assert_eq!(
            fit_into(Rect::new(0, 0, 300, 600), tile),
            Rect::new(114, 500, 27, 55)
        );
        let from = Rect::new(0, 0, 200, 100);
        let to = Rect::new(100, 500, 20, 10);
        assert_eq!(travel(from, to, 0.0), from);
        assert_eq!(travel(from, to, 1.0), to);
        assert_eq!(travel(from, to, 0.5), Rect::new(50, 250, 110, 55));
    }

    /// The hiding dock (owner, 2026-12-16): drawn gliding across its edge over 233 ms
    /// on the design's curve, interruptible from where it is drawn; along the edge it
    /// is at its place at once; the first drawing, a new surface (the dock moved to
    /// another edge) or a new output size is at its place.
    #[test]
    fn the_dock_glides_across_its_edge_only() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
        let mut dock = DockMotion::default();
        // A bottom dock at y 490 (600 high output, 97 high, 13 up).
        assert_eq!(dock.drawn(1, true, (300, 490), t0), ((300.0, 490.0), false));
        assert!(!dock.active(t0));
        // Hidden: its place goes to 600 (off the edge); drawn gliding there.
        let (at, started) = dock.drawn(1, true, (300, 600), t0);
        assert!(started);
        assert_eq!(at, (300.0, 490.0), "starts where it was");
        let (mid, _) = dock.drawn(1, true, (300, 600), ms(116));
        assert!(
            mid.1 > 490.0 + 55.0 && mid.1 < 600.0,
            "ease-out: past half way"
        );
        assert!(dock.active(ms(116)));
        // Its width changes along the way (a new tile): along the edge, no glide.
        let (moved, started) = dock.drawn(1, true, (280, 600), ms(116));
        assert!(!started);
        assert_eq!(moved.0, 280.0);
        assert_eq!(moved.1, mid.1, "across: unchanged");
        // Shown again before the end: back from where it is drawn.
        let (back, started) = dock.drawn(1, true, (280, 490), ms(150));
        assert!(started);
        assert!(back.1 > 490.0 && back.1 < 600.0, "{back:?}");
        assert_eq!(
            dock.drawn(1, true, (280, 490), ms(150 + 233)).0,
            (280.0, 490.0)
        );
        assert!(!dock.active(ms(150 + 233)));
        // Another output size (key 2): at its place at once.
        assert_eq!(
            dock.drawn(2, true, (280, 890), ms(400)),
            ((280.0, 890.0), false)
        );
        // A left dock (a new surface, key 3) glides on x.
        assert_eq!(
            dock.drawn(3, false, (13, 200), ms(400)),
            ((13.0, 200.0), false)
        );
        let (left, started) = dock.drawn(3, false, (-97, 200), ms(400));
        assert!(started);
        assert_eq!(left, (13.0, 200.0));
        assert_eq!(dock.drawn(3, false, (-97, 200), ms(633)).0, (-97.0, 200.0));
        // Moved to the right edge (another surface, key 4): never across the screen.
        assert_eq!(
            dock.drawn(4, false, (690, 200), ms(700)),
            ((690.0, 200.0), false)
        );
        assert!(!dock.active(ms(700)));
    }
}
