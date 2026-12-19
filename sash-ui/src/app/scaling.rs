// SPDX-License-Identifier: Apache-2.0

//! The output's scale on every surface (Scale S2, docs/display-workspaces-investigation.md,
//! "2. Scale (fractional)").
//!
//! With wp_fractional_scale_manager_v1 and wp_viewporter both offered, each surface gets a
//! fractional-scale object (its preferred scale, in 120ths) and a viewport: its buffer is
//! drawn at the exact scale, round(logical x scale) on each axis (each edge rounded on its
//! own, halves up: `canvas::to_device`, what sash-wm draws a surface of that size at), and
//! the viewport's destination is the logical size, so the compositor never resamples
//! it. With either missing, the integer scale the compositor prefers
//! (wl_surface.preferred_buffer_scale, else the outputs the surface is on) is used with
//! wl_surface.set_buffer_scale.
//!
//! Everything the app sees stays logical (sizes, pointer positions, damage, popup
//! anchors, blur regions); only the canvas it draws into is in buffer pixels and carries
//! the scale. The runtime turns the app's damage into buffer pixels (`cover`).

use smithay_client_toolkit::reexports::{
    client::{Connection, Dispatch, QueueHandle, protocol::wl_surface},
    protocols::wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        viewporter::client::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::{self, WpViewporter},
        },
    },
};

use super::{App, Event, Inner, SurfaceId};
use crate::{canvas::to_device, geometry::Rect};

/// The preferred scale's denominator (wp_fractional_scale_v1: 120ths).
const DENOMINATOR: f64 = 120.0;
/// The largest scale taken from the compositor (sash-wm offers at most 2).
const MAX_SCALE: f64 = 8.0;

/// The buffer a surface of `logical` size has at `scale`: each edge rounded on its own,
/// halves up (`canvas::to_device`), so it is what the canvas draws and what sash-wm
/// draws a surface of that size at. At least 1 x 1.
pub fn buffer_size(logical: (u32, u32), scale: f64) -> (u32, u32) {
    let w = i32::try_from(logical.0).unwrap_or(i32::MAX);
    let h = i32::try_from(logical.1).unwrap_or(i32::MAX);
    let d = to_device(Rect::sized(w, h), scale as f32);
    (d.w.max(1) as u32, d.h.max(1) as u32)
}

/// The buffer pixels a logical rectangle touches at `scale`: its left and top edges
/// rounded down, its right and bottom ones up (a superset of what `to_device` draws
/// there, so nothing drawn for that rectangle is left out). The identity at scale 1.
pub fn cover(rect: Rect, scale: f64) -> Rect {
    if scale == 1.0 {
        return rect;
    }
    let lo = |v: i32| (f64::from(v) * scale).floor() as i32;
    let hi = |v: i32| (f64::from(v) * scale).ceil() as i32;
    let (x, y) = (lo(rect.x), lo(rect.y));
    Rect::new(x, y, hi(rect.right()) - x, hi(rect.bottom()) - y)
}

/// A scale from the compositor, kept to a sane range (else 1).
fn sane(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 && scale <= MAX_SCALE {
        scale
    } else {
        1.0
    }
}

/// The two globals, when both are offered.
pub(super) struct Globals {
    manager: WpFractionalScaleManagerV1,
    viewporter: WpViewporter,
}

impl Globals {
    pub fn bind<A: App>(
        globals: &smithay_client_toolkit::reexports::client::globals::GlobalList,
        qh: &QueueHandle<Inner<A>>,
    ) -> Option<Self> {
        let manager = globals
            .bind::<WpFractionalScaleManagerV1, _, _>(qh, 1..=1, ())
            .ok();
        let viewporter = globals.bind::<WpViewporter, _, _>(qh, 1..=1, ()).ok();
        match (manager, viewporter) {
            (Some(manager), Some(viewporter)) => Some(Self {
                manager,
                viewporter,
            }),
            // One without the other is no use: the integer scale.
            (manager, viewporter) => {
                if let Some(m) = manager {
                    m.destroy();
                }
                if let Some(v) = viewporter {
                    v.destroy();
                }
                None
            }
        }
    }

    /// A viewport on its own (the drag icon, whose scale is the app's).
    pub fn viewport<A: App>(
        &self,
        surface: &wl_surface::WlSurface,
        qh: &QueueHandle<Inner<A>>,
    ) -> WpViewport {
        self.viewporter.get_viewport(surface, qh, ())
    }
}

/// How one surface is scaled.
pub(super) struct Scaling {
    /// The fractional path's objects (None: the integer scale).
    fractional: Option<(WpFractionalScaleV1, WpViewport)>,
    /// The scale in use: the preferred fractional one, else the integer one.
    pub scale: f64,
    /// What was last set on the surface (the viewport's destination, or the integer
    /// buffer scale), so a commit repeats nothing.
    set_destination: Option<(u32, u32)>,
    set_buffer_scale: i32,
}

impl Scaling {
    /// For a new surface (before its first commit, so the preferred scale arrives
    /// before its first configure).
    pub fn new<A: App>(
        globals: Option<&Globals>,
        surface: &wl_surface::WlSurface,
        id: SurfaceId,
        qh: &QueueHandle<Inner<A>>,
    ) -> Self {
        let fractional = globals.map(|g| {
            (
                g.manager.get_fractional_scale(surface, qh, id),
                g.viewporter.get_viewport(surface, qh, ()),
            )
        });
        Self {
            fractional,
            scale: 1.0,
            set_destination: None,
            set_buffer_scale: 1,
        }
    }

    /// Whether the scale comes from wp_fractional_scale_v1.
    pub fn is_fractional(&self) -> bool {
        self.fractional.is_some()
    }

    /// The buffer for `logical` at the scale in use.
    pub fn buffer(&self, logical: (u32, u32)) -> (u32, u32) {
        buffer_size(logical, self.scale)
    }

    /// Before a buffer of `logical` size is attached: the viewport's destination (the
    /// fractional path) or the integer buffer scale, when it changed.
    pub fn before_commit(&mut self, surface: &wl_surface::WlSurface, logical: (u32, u32)) {
        match &self.fractional {
            Some((_, viewport)) => {
                if self.set_destination != Some(logical) {
                    viewport.set_destination(logical.0.max(1) as i32, logical.1.max(1) as i32);
                    self.set_destination = Some(logical);
                }
            }
            None => {
                let whole = (self.scale.round() as i32).max(1);
                if whole != self.set_buffer_scale {
                    surface.set_buffer_scale(whole);
                    self.set_buffer_scale = whole;
                }
            }
        }
    }
}

impl Drop for Scaling {
    fn drop(&mut self) {
        if let Some((fractional, viewport)) = self.fractional.take() {
            viewport.destroy();
            fractional.destroy();
        }
    }
}

impl<A: App> Inner<A> {
    /// A new scale for a surface: drawn again whole at it (the app is told with
    /// `Event::Configured`, its logical size unchanged).
    pub(super) fn scale_changed(&mut self, id: SurfaceId, scale: f64) {
        let scale = sane(scale);
        let Some(s) = self.surfaces.get_mut(&id) else {
            return;
        };
        if s.scaling.scale == scale {
            return;
        }
        s.scaling.scale = scale;
        self.ctl.scales.insert(id, scale);
        let Some(size) = s.size else {
            // Not configured yet: its first buffer is drawn at it.
            return;
        };
        s.reset_buffers();
        self.tell(Event::Configured { surface: id, size });
        self.draw_if_due(id);
    }

    /// wl_surface.preferred_buffer_scale (or the outputs it is on): the integer path.
    pub(super) fn integer_scale_changed(&mut self, surface: &wl_surface::WlSurface, factor: i32) {
        let Some(id) = self.id_of(surface) else {
            return;
        };
        if self
            .surfaces
            .get(&id)
            .is_some_and(|s| !s.scaling.is_fractional())
        {
            self.scale_changed(id, f64::from(factor.max(1)));
        }
    }
}

impl<A: App> Dispatch<WpFractionalScaleV1, SurfaceId> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        id: &SurfaceId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            inner.scale_changed(*id, f64::from(scale) / DENOMINATOR);
        }
    }
}

impl<A: App> Dispatch<WpFractionalScaleManagerV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleManagerV1,
        _: wp_fractional_scale_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<WpViewporter, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &WpViewporter,
        _: wp_viewporter::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<WpViewport, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_round_each_edge_halves_up() {
        assert_eq!(buffer_size((800, 600), 1.0), (800, 600));
        assert_eq!(buffer_size((800, 600), 2.0), (1600, 1200));
        // 2926 x 1.75 = 5120.5: halves up, as sash-wm rounds.
        assert_eq!(buffer_size((2926, 823), 1.75), (5121, 1440));
        assert_eq!(buffer_size((343, 101), 1.75), (600, 177));
        assert_eq!(buffer_size((3413, 960), 1.5), (5120, 1440));
        assert_eq!(buffer_size((0, 0), 1.25), (1, 1));
    }

    #[test]
    fn cover_holds_every_pixel_drawn_for_a_rectangle() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for x in -3..20 {
                for w in 0..9 {
                    let r = Rect::new(x, x * 2 - 5, w, w + 1);
                    let drawn = to_device(r, scale as f32);
                    let c = cover(r, scale);
                    assert!(
                        c.x <= drawn.x
                            && c.y <= drawn.y
                            && c.right() >= drawn.right()
                            && c.bottom() >= drawn.bottom(),
                        "{r:?} at {scale}: {c:?} misses {drawn:?}"
                    );
                }
            }
        }
        let r = Rect::new(3, 4, 5, 6);
        assert_eq!(cover(r, 1.0), r);
        assert_eq!(cover(r, 2.0), Rect::new(6, 8, 10, 12));
    }
}
