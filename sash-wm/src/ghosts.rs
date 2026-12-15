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

#[derive(Default)]
pub struct Ghosts {
    pub launcher: LauncherMotion,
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
}
