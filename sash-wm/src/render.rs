// SPDX-License-Identifier: Apache-2.0

//! What to draw for an output. Tiled windows at their tile, clipped to it; maximized,
//! floating and fullscreen windows unclipped above them; each window's popups directly
//! above it, unclipped; the snap preview just below
//! the dragged window; an opaque backdrop behind a fixed-size fullscreen window.
//! Shared by all backends.

use smithay::{
    backend::allocator::Fourcc,
    backend::renderer::{
        element::{
            Id, Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            render_elements,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            utils::CropRenderElement,
        },
        gles::{GlesRenderer, element::PixelShaderElement},
        utils::CommitCounter,
    },
    input::pointer::CursorImageStatus,
    utils::{Physical, Point, Rectangle, Scale, Transform},
};

use std::cell::RefCell;

use crate::{
    layout::{Layer, Rect, gaps::Gapped, layers::Level},
    popups::popups_of,
    rounded::MaskedSurface,
    state::Sash,
    windows::Visible,
};

/// Background where no window is.
/// Background where no window is: the theme's page (until a wallpaper exists).
pub fn clear_color(state: &Sash) -> [f32; 4] {
    state.theme().page.rgba_f32()
}

/// The snap preview (owner, M18b): the accent at 12% with a 1 px edge at 60%.
const PREVIEW_FILL: u8 = 12;
const PREVIEW_EDGE: u8 = 60;
const PREVIEW_EDGE_PX: i32 = 1;
/// Behind a fixed-size fullscreen window: opaque black.
const BACKDROP: sash_theme::Color = sash_theme::BLACK;

render_elements! {
    pub OutputElement<=GlesRenderer>;
    /// A tiled window's surface: masked by its shape, clipped to its tile.
    Tiled=CropRenderElement<MaskedSurface>,
    /// A floating, maximized or fullscreen window's surface, masked by its shape.
    Masked=MaskedSurface,
    /// Popups, layer surfaces, the drag icon and client cursors: never masked.
    Window=WaylandSurfaceRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    /// Shape-clipped fills and the border ring (rounded.rs), and what is outside the
    /// edge of the shell's glass (glass_shadow.rs).
    Shader=PixelShaderElement,
    /// Glyphs and titles, pixel for pixel.
    Exact=Exact,
    /// A window's live preview in the window switcher (switcher.rs).
    Preview=crate::switcher::Preview,
    /// The blurred background under a glass surface (blur.rs).
    Blur=crate::blur::Slot,
}

/// A buffer drawn pixel for pixel at a physical rectangle (glyphs and titles, drawn at
/// the output scale): Smithay's memory element would size it from its logical size,
/// rounded apart from its position.
pub struct Exact {
    inner: MemoryRenderBufferRenderElement<GlesRenderer>,
    at: Rectangle<i32, Physical>,
}

impl Exact {
    /// `buffer` (scale 1, as many pixels as `at`) at `at`, at opacity `alpha`.
    pub fn new(
        renderer: &mut GlesRenderer,
        buffer: &MemoryRenderBuffer,
        at: Rectangle<i32, Physical>,
        alpha: f32,
    ) -> Option<Self> {
        let inner = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            at.loc.to_f64(),
            buffer,
            (alpha < 1.0).then_some(alpha),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()?;
        Some(Self { inner, at })
    }
}

impl smithay::backend::renderer::element::Element for Exact {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn location(&self, _scale: Scale<f64>) -> Point<i32, Physical> {
        self.at.loc
    }

    fn src(&self) -> Rectangle<f64, smithay::utils::Buffer> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.at
    }

    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> smithay::backend::renderer::utils::DamageSet<i32, Physical> {
        if commit == Some(self.current_commit()) {
            Default::default()
        } else {
            smithay::backend::renderer::utils::DamageSet::from_slice(&[Rectangle::from_size(
                self.at.size,
            )])
        }
    }

    fn alpha(&self) -> f32 {
        1.0
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl smithay::backend::renderer::element::RenderElement<GlesRenderer> for Exact {
    fn draw(
        &self,
        frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>,
        src: Rectangle<f64, smithay::utils::Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), smithay::backend::renderer::gles::GlesError> {
        self.inner.draw(frame, src, dst, damage, opaque_regions)
    }
}

/// Size of the built-in arrow cursor (drawn by the DRM backend for named shapes until
/// cursor themes exist).
const ARROW: (i32, i32) = (16, 24);

/// The built-in arrow: a black outline, white inside, hotspot at its tip (0, 0).
/// ARGB8888 pixels, generated rather than shipped as an image.
pub fn arrow_pixels() -> Vec<u8> {
    let (w, h) = ARROW;
    // Inside the arrow: a head that widens one pixel per row and tapers back from row
    // 10, and a stem going down and to the right from the head.
    let inside = |x: i32, y: i32| {
        let head = (0..16).contains(&y) && x >= 0 && x <= y.min(15 - (y - 10).max(0) * 2);
        let stem_start = 4 + (y - 11) / 2;
        let stem = (11..h).contains(&y) && (stem_start..stem_start + 3).contains(&x);
        head || stem
    };
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let edge = inside(x, y)
                && [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .any(|(dx, dy)| !inside(x + dx, y + dy));
            let [r, g, b, a] = match (inside(x, y), edge) {
                (true, true) => sash_theme::BLACK.rgba8(),
                (true, false) => sash_theme::WHITE.rgba8(),
                _ => [0; 4],
            };
            pixels.extend_from_slice(&[b, g, r, a]);
        }
    }
    pixels
}

/// The built-in arrow as a buffer the renderer can draw.
pub fn arrow_buffer() -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(
        &arrow_pixels(),
        Fourcc::Argb8888,
        ARROW,
        1,
        Transform::Normal,
        None,
    )
}

/// A named cursor shape at the pointer (DRM backend): the theme's image (the current
/// frame of an animation) at the pointer minus its hotspot, or the built-in arrow when
/// the theme has none.
///
/// At a scale (Scale S1) the theme was loaded for the cursor size times the scale; an
/// image of a larger nominal size is scaled down to it (the built-in arrow is scaled up
/// by the scale). The pointer is logical, the element is placed in physical pixels.
pub fn arrow_element(
    state: &Sash,
    renderer: &mut GlesRenderer,
    arrow: &MemoryRenderBuffer,
    scale: f64,
) -> Option<OutputElement> {
    if !matches!(state.cursor.image(), CursorImageStatus::Named(_)) {
        return None;
    }
    let location = state.seat.get_pointer()?.current_location() - state.draw_offset().to_f64();
    let themed = state.themed_cursor();
    // The buffer, its hotspot and size in buffer pixels, and how much it is scaled.
    let (buffer, hotspot, size, k) = match &themed {
        Some(image) => {
            let (index, _) = image.frame_at(state.cursor.shown_for());
            let frame = &image.frames[index];
            let k = f64::from(state.cursor_theme.size()) / f64::from(image.nominal.max(1));
            let size = (frame.width as i32, frame.height as i32);
            (&frame.buffer, frame.hotspot, size, k)
        }
        None => (arrow, (0, 0), ARROW, scale),
    };
    let at = (
        location.x * scale - f64::from(hotspot.0) * k,
        location.y * scale - f64::from(hotspot.1) * k,
    );
    // Smithay draws the element at its logical size times the output scale.
    let logical = (
        (f64::from(size.0) * k / scale).round() as i32,
        (f64::from(size.1) * k / scale).round() as i32,
    );
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        at,
        buffer,
        None,
        Some(Rectangle::from_size(
            (f64::from(size.0), f64::from(size.1)).into(),
        )),
        Some(logical.into()),
        Kind::Cursor,
    )
    .ok()
    .map(OutputElement::Memory)
}

/// A compositor-drawn rectangle of one colour. It keeps its id and commit counter from
/// frame to frame, so damage tracking sees an unchanged one as unchanged, and it is
/// drawn at its physical rectangle with each edge rounded on its own
/// (`layout::gaps::to_physical`; Smithay's `SolidColorBuffer` rounds the size apart
/// from the position, owner M18a).
pub struct Solid {
    id: Id,
    commit: CommitCounter,
    rect: Rect,
    color: [f32; 4],
}

impl Solid {
    pub fn new(rect: Rect, color: [f32; 4]) -> Self {
        Self {
            id: Id::new(),
            commit: CommitCounter::default(),
            rect,
            color,
        }
    }

    pub fn update(&mut self, rect: Rect, color: [f32; 4]) {
        if (rect, color) != (self.rect, self.color) {
            (self.rect, self.color) = (rect, color);
            self.commit.increment();
        }
    }

    /// Drawn inside a window: placed by the window's frame.
    pub fn element_in(
        &self,
        frame: &crate::layout::gaps::Frame,
        alpha: f32,
    ) -> SolidColorRenderElement {
        self.element_at(frame.map(self.rect), alpha)
    }

    /// At a physical rectangle.
    pub fn element_at(
        &self,
        rect: Rectangle<i32, Physical>,
        alpha: f32,
    ) -> SolidColorRenderElement {
        let c = self.color;
        SolidColorRenderElement::new(
            self.id.clone(),
            rect,
            self.commit,
            // Straight to premultiplied.
            [
                c[0] * c[3] * alpha,
                c[1] * c[3] * alpha,
                c[2] * c[3] * alpha,
                c[3] * alpha,
            ],
            Kind::Unspecified,
        )
    }
}

/// What a cached preview element was made for.
type PreviewKey = ([i32; 4], [u32; 4], u64, i32);

/// Compositor-drawn rectangles, kept from frame to frame.
pub struct Overlay {
    preview: Option<Gapped>,
    /// The preview ended with its drag (motion.rs: gone at once, not faded).
    cut: bool,
    /// Without the shaders: the fill inside the edge, then the top, bottom, left and
    /// right edge strips.
    pieces: RefCell<[Solid; 5]>,
    /// With them: the rounded fill and the edge ring.
    shaders: RefCell<[Option<(PixelShaderElement, PreviewKey)>; 2]>,
    backdrop: Option<Solid>,
    /// The monitors (by index) the preview and the backdrop are drawn on
    /// (monitors.rs): the drag's monitor, the fullscreen window's monitor.
    pub preview_monitor: usize,
    pub backdrop_monitor: usize,
}

impl Overlay {
    pub fn new() -> Self {
        let piece = || Solid::new(Rect::default(), BACKDROP.rgba_f32());
        Self {
            preview: None,
            cut: false,
            pieces: RefCell::new([piece(), piece(), piece(), piece(), piece()]),
            shaders: RefCell::new([None, None]),
            backdrop: None,
            preview_monitor: 0,
            backdrop_monitor: 0,
        }
    }

    /// Shows the snap preview over what `zone` shows, or hides it.
    pub fn set_preview(&mut self, zone: Option<Gapped>) {
        self.preview = zone;
        if zone.is_some() {
            self.cut = false;
        }
    }

    /// The drag ended: the preview goes at once (the window glides into its place).
    pub fn end_preview(&mut self) {
        self.preview = None;
        self.cut = true;
    }

    /// What the preview shows (logical), and whether it ended with its drag.
    pub fn preview_target(&self) -> (Option<Rect>, bool) {
        (self.preview.map(|z| z.logical()), self.cut)
    }

    #[cfg(test)]
    pub fn preview(&self) -> Option<Rect> {
        self.preview.map(|z| z.logical())
    }

    /// Shows the opaque backdrop over `rect`, or hides it.
    pub fn set_backdrop(&mut self, rect: Option<Rect>) {
        let color = BACKDROP.rgba_f32();
        match (rect, &mut self.backdrop) {
            (None, backdrop) => *backdrop = None,
            (Some(r), Some(solid)) => solid.update(r, color),
            (Some(r), backdrop @ None) => *backdrop = Some(Solid::new(r, color)),
        }
    }

    /// The preview, front to back: the same rounded shape (`radius`) and gaps as the
    /// window it previews, its frame at this scale.
    fn preview_elements(
        &self,
        renderer: &mut GlesRenderer,
        px: crate::layout::gaps::Px,
        theme: &sash_theme::Theme,
        radius: i32,
        motion: &crate::motion::Motion,
    ) -> Vec<OutputElement> {
        let scale = Scale::from(px.scale);
        // Where and how opaque it is drawn: motion fades it in, slides it between zones
        // and fades it out (motion.rs); at rest, or with motion off, the zone's frame.
        let (frame, alpha) = if !motion.enabled() {
            let Some(zone) = self.preview else {
                return Vec::new();
            };
            (zone.frame(px), 1.0)
        } else {
            match (motion.preview(), self.preview) {
                (None, _) => return Vec::new(),
                (Some((rect, _, true)), Some(zone)) if zone.logical() == rect => {
                    (zone.frame(px), 1.0)
                }
                (Some((rect, alpha, _)), _) => (crate::layout::gaps::Frame::plain(rect, px), alpha),
            }
        };
        let mut fill = theme.accent.at(PREVIEW_FILL).rgba_f32();
        let mut edge = theme.accent.at(PREVIEW_EDGE).rgba_f32();
        fill[3] *= alpha;
        edge[3] *= alpha;
        if let Some(programs) = crate::rounded::programs(renderer) {
            let shape =
                crate::layout::shape::Shape::from_physical(frame.physical, radius, scale.x as f32);
            let paints = [
                (
                    crate::rounded::Paint::Ring {
                        width: PREVIEW_EDGE_PX as f32 * scale.x as f32,
                        edges: crate::layout::Edges::ALL,
                    },
                    edge,
                ),
                (crate::rounded::Paint::Fill, fill),
            ];
            let p = frame.physical;
            let mut shaders = self.shaders.borrow_mut();
            return paints
                .into_iter()
                .zip(shaders.iter_mut())
                .map(|((paint, color), cached)| {
                    let key = (
                        [p.loc.x, p.loc.y, p.size.w, p.size.h],
                        color.map(f32::to_bits),
                        scale.x.to_bits(),
                        radius,
                    );
                    let element = match cached.take() {
                        Some((element, was)) if was == key => element,
                        old => crate::rounded::shape_element(
                            &programs.shape,
                            old.map(|(e, _)| e),
                            frame.logical,
                            p,
                            &shape,
                            scale.x,
                            paint,
                            color,
                        ),
                    };
                    *cached = Some((element.clone(), key));
                    OutputElement::Shader(element)
                })
                .collect();
        }
        let r = frame.logical;
        let b = PREVIEW_EDGE_PX.min(r.w / 2).min(r.h / 2).max(0);
        let inner_h = (r.h - 2 * b).max(0);
        let rects = [
            (
                Rect::new(r.x + b, r.y + b, (r.w - 2 * b).max(0), inner_h),
                fill,
            ),
            (Rect::new(r.x, r.y, r.w, b), edge),
            (Rect::new(r.x, r.bottom() - b, r.w, b), edge),
            (Rect::new(r.x, r.y + b, b, inner_h), edge),
            (Rect::new(r.right() - b, r.y + b, b, inner_h), edge),
        ];
        let mut pieces = self.pieces.borrow_mut();
        pieces
            .iter_mut()
            .zip(rects)
            .map(|(piece, (rect, color))| {
                piece.update(rect, color);
                OutputElement::Solid(piece.element_in(&frame, 1.0))
            })
            .collect()
    }

    fn backdrop_element(&self, px: crate::layout::gaps::Px) -> Option<SolidColorRenderElement> {
        self.backdrop
            .as_ref()
            .map(|solid| solid.element_at(crate::layout::gaps::to_physical(solid.rect, px), 1.0))
    }
}

/// Where a window is drawn this frame. Still: the layout's frame and shape, the surface
/// at its own position, scale 1. Moving (motion.rs): the frame and shape of the drawn
/// rectangle, and the client's newest buffer scaled to the drawn client area (owner,
/// 2026-12-10, option A) about the drawn client area's corner.
struct Placed {
    outer: Rect,
    frame: Option<crate::layout::gaps::Frame>,
    shape: Option<crate::layout::shape::Shape>,
    surface_at: Point<i32, Physical>,
    scale_origin: Point<i32, Physical>,
    content_scale: Scale<f64>,
    clip: Rectangle<i32, Physical>,
    /// The parts of the client area (`clip`) the client's buffer does not reach: a
    /// still window whose client is behind its rectangle (a slow app during a resize).
    /// Empty while moving (option A scales the buffer to the drawn client area).
    uncovered: Vec<Rectangle<i32, Physical>>,
}

impl Placed {
    fn of(state: &Sash, visible: &Visible<'_>, scale: f64) -> Self {
        let layout = &state.windows.layout;
        let px = state.px(scale);
        // A window of another monitor reaching onto this one is drawn from its own
        // layout's look, at its rectangle here (monitors.rs).
        let own = state.windows.layout_of(visible.id).unwrap_or(layout);
        let shaped = own.shape(visible.id, px).is_some();
        // Motion is tracked in global coordinates.
        let offset = state.draw_offset();
        let drawn = state
            .motion
            .drawn(visible.id)
            .map(|r| Rect::new(r.x - offset.x, r.y - offset.y, r.w, r.h))
            .or(visible.foreign.then_some(visible.outer));
        let Some(drawn) = drawn else {
            let frame = layout.frame(visible.id, px);
            let surface_at = frame.map_or_else(
                || px.point(visible.position),
                |f| f.point(visible.position.x, visible.position.y),
            );
            let clip = frame.map_or_else(
                || crate::layout::gaps::to_physical(visible.rect, px),
                |f| f.map(visible.rect),
            );
            // The client's buffer fills the frame's client rectangle (Scale S1): at a
            // fractional scale Smithay draws it round(w x scale) wide, which can be a
            // pixel or two off the frame's (each edge rounded on its own, and edges in
            // the output's far half placed from its far edge); it is stretched or shrunk
            // by those pixels, about the client area's corner. Only when the client is at
            // the size it was given (a buffer still at an old size is drawn as it is,
            // clipped); exactly 1 at scale 1 and 2.
            let content_scale = fill_scale(visible, surface_at, clip, scale);
            let uncovered = if visible.layer == Layer::Fullscreen || frame.is_none() {
                Vec::new()
            } else {
                uncovered_of(visible, surface_at, clip, scale)
            };
            return Self {
                outer: visible.outer,
                frame,
                shape: layout.shape(visible.id, px),
                surface_at,
                scale_origin: clip.loc,
                content_scale,
                clip,
                uncovered,
            };
        };
        let frame = crate::layout::gaps::Frame::plain(drawn, px);
        let shape = shaped
            .then(|| {
                crate::layout::shape::Shape::from_physical(
                    frame.physical,
                    own.radius(),
                    scale as f32,
                )
            })
            .filter(|shape| !shape.is_square());
        // The client area drawn, and the client's own size (its newest buffer).
        let inner = visible.decoration.inner(drawn);
        let client = visible.window.geometry().size;
        let (cw, ch) = (client.w.max(1) as f64, client.h.max(1) as f64);
        let content_scale = Scale::from((inner.w as f64 / cw, inner.h as f64 / ch));
        // The surface's origin lies `rect - position` before the client area's corner.
        let corner = frame.map(inner).loc;
        let offset = Point::<i32, smithay::utils::Logical>::from((
            visible.rect.x - visible.position.x,
            visible.rect.y - visible.position.y,
        ))
        .to_physical_precise_round(scale);
        Self {
            outer: drawn,
            frame: Some(frame),
            shape,
            surface_at: corner - offset,
            scale_origin: corner,
            content_scale,
            clip: frame.map(inner),
            uncovered: Vec::new(),
        }
    }
}

/// Where a still window's client buffer leaves its client area `clip` uncovered: a
/// client still at an old, smaller size (M3: its last buffer is drawn at the new
/// rectangle's origin, clipped). Nothing when the client is at its rectangle's size
/// (its buffer is then stretched to the frame by `fill_scale`) or larger.
fn uncovered_of(
    visible: &Visible<'_>,
    surface_at: Point<i32, Physical>,
    clip: Rectangle<i32, Physical>,
    scale: f64,
) -> Vec<Rectangle<i32, Physical>> {
    let geometry = visible.window.geometry();
    if geometry.size.w >= visible.rect.w && geometry.size.h >= visible.rect.h {
        return Vec::new();
    }
    // The client area's far edges where Smithay draws them (as `fill_scale`).
    let offset = geometry.loc.to_f64().to_physical(scale);
    let far = |at: i32, start: f64, len: i32| {
        (f64::from(at) + start + f64::from(len.max(0)) * scale).round() as i32
    };
    uncovered_strips(
        clip,
        far(surface_at.x, offset.x, geometry.size.w),
        far(surface_at.y, offset.y, geometry.size.h),
    )
}

/// A client area as drawn (physical) and the parts of it its buffer leaves uncovered.
#[cfg(test)]
pub type Uncovered = (Rectangle<i32, Physical>, Vec<Rectangle<i32, Physical>>);

/// Window `id`'s client area as drawn (physical) and the parts of it its buffer leaves
/// uncovered, at `scale` (tests: what `session_elements` fills with the backing).
#[cfg(test)]
pub fn uncovered_for_tests(
    state: &Sash,
    id: crate::layout::WindowId,
    scale: f64,
) -> Option<Uncovered> {
    let visible = state.visible_windows().into_iter().find(|v| v.id == id)?;
    let placed = Placed::of(state, &visible, scale);
    Some((placed.clip, placed.uncovered))
}

/// The parts of `clip` right of `right` and below `bottom` (the buffer's far edges): a
/// strip down the right side (the full height) and one along the bottom (up to the
/// right strip), each only when it is not empty.
pub fn uncovered_strips(
    clip: Rectangle<i32, Physical>,
    right: i32,
    bottom: i32,
) -> Vec<Rectangle<i32, Physical>> {
    let (x0, y0) = (clip.loc.x, clip.loc.y);
    let (x1, y1) = (x0 + clip.size.w, y0 + clip.size.h);
    let right = right.clamp(x0, x1);
    let bottom = bottom.clamp(y0, y1);
    let mut out = Vec::new();
    if right < x1 && y1 > y0 {
        out.push(Rectangle::new(
            (right, y0).into(),
            (x1 - right, y1 - y0).into(),
        ));
    }
    if bottom < y1 && right > x0 {
        out.push(Rectangle::new(
            (x0, bottom).into(),
            (right - x0, y1 - bottom).into(),
        ));
    }
    out
}

/// The most a client's drawn size may differ from its frame's client rectangle and
/// still be stretched to it: half a pixel from Smithay's rounding of the size, half from
/// the near edge's, and up to one more for an edge placed from the output's far edge.
const FILL_SLACK: i32 = 2;

/// How much a still window's client surface is scaled so its client area (Smithay's
/// round(w x scale) from `surface_at`) fills `clip`, the frame's client rectangle: by at
/// most FILL_SLACK pixels on each axis, and only when the client's own geometry is the size of
/// its rectangle (else 1: a buffer at an old size stays as it is, clipped).
fn fill_scale(
    visible: &Visible<'_>,
    surface_at: Point<i32, Physical>,
    clip: Rectangle<i32, Physical>,
    scale: f64,
) -> Scale<f64> {
    let geometry = visible.window.geometry();
    if geometry.size.w != visible.rect.w || geometry.size.h != visible.rect.h {
        return Scale::from(1.0);
    }
    // Where Smithay puts the client area's far edges (its own rounding of the size).
    let offset = geometry.loc.to_f64().to_physical(scale);
    let drawn = |at: i32, start: f64, len: i32| {
        let far = (f64::from(at) + start + f64::from(len) * scale).round() as i32;
        let near = (f64::from(at) + start).round() as i32;
        far - near
    };
    let w = drawn(surface_at.x, offset.x, geometry.size.w);
    let h = drawn(surface_at.y, offset.y, geometry.size.h);
    let axis = |drawn: i32, want: i32| {
        if drawn > 0 && drawn != want && (drawn - want).abs() <= FILL_SLACK {
            f64::from(want) / f64::from(drawn)
        } else {
            1.0
        }
    };
    Scale::from((axis(w, clip.size.w), axis(h, clip.size.h)))
}

/// The parts of `strips` below the bar `bar`.
fn below(
    strips: &[Rectangle<i32, Physical>],
    bar: Rectangle<i32, Physical>,
) -> Vec<Rectangle<i32, Physical>> {
    let top = bar.loc.y + bar.size.h;
    strips
        .iter()
        .filter_map(|s| {
            let y = s.loc.y.max(top);
            let h = s.loc.y + s.size.h - y;
            (h > 0).then(|| Rectangle::new((s.loc.x, y).into(), (s.size.w, h).into()))
        })
        .collect()
}

/// The bar's tone behind the row of an app that fills its bar (decorations.rs,
/// `row_tone`), drawn below its surfaces, which are scaled by `content` down the window.
#[allow(clippy::too_many_arguments)]
fn row_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    id: crate::layout::WindowId,
    outer: Rect,
    decoration: crate::layout::decor::Decoration,
    frame: &crate::layout::gaps::Frame,
    shape: Option<crate::layout::shape::Shape>,
    look: &crate::decorations::Look,
    content: f64,
    fade: f32,
    scale: f64,
) -> Vec<OutputElement> {
    // A row drawn a pixel or two stretched to its frame (`fill_scale`) is the bar's height.
    let bar = f64::from(crate::layout::decor::BAR);
    let height = if (content - 1.0).abs() * bar < 1.0 {
        bar
    } else {
        (bar * content).ceil()
    };
    let strips: Vec<_> = crate::decorations::row_tone(outer, decoration, height as i32)
        .into_iter()
        .map(|r| frame.map(r))
        .collect();
    crate::decorations::backing_elements(
        state,
        renderer,
        id,
        outer,
        &strips,
        crate::decorations::ROW_KEY,
        shape,
        crate::decorations::bar_tone(state.theme(), look),
        fade,
        scale,
    )
}

/// Closing windows (ghosts.rs), newest on top: each fades out (ease-in) and shrinks to
/// 95% about its centre over 144 ms, its last frame and decorations drawn by the same
/// code as a live window. Ghosts of another GL context are skipped.
fn ghost_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    use crate::motion::{GROW_FROM, ease, ease_in, scaled_about_centre};
    use smithay::backend::renderer::{Texture, element::texture::TextureRenderElement};
    let now = state.motion.frame_time();
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    let ghosts = state.ghosts.borrow();
    let mut out = Vec::new();
    for leaving in ghosts.closing().collect::<Vec<_>>().into_iter().rev() {
        let ghost = &leaving.ghost;
        if ghost.context != context {
            continue;
        }
        let t = leaving.progress(now);
        if t >= 1.0 {
            continue;
        }
        let fade = (1.0 - ease_in(t)) as f32;
        let outer = match leaving.into {
            // Minimizing: into the tile where the dock has it now (it may have moved
            // since: a minimized window gets a tile of its own).
            Some(into) => leaving.outer_at(now, state.icon_rect(ghost.id).unwrap_or(into)),
            None => scaled_about_centre(ghost.outer, 1.0 - (1.0 - GROW_FROM) * ease(t)),
        };
        let frame = crate::layout::gaps::Frame::plain(outer, state.px(scale.x));
        let shape = ghost
            .shaped
            .then(|| {
                crate::layout::shape::Shape::from_physical(
                    frame.physical,
                    state.windows.layout.radius(),
                    scale.x as f32,
                )
            })
            .filter(|shape| !shape.is_square());
        let title = ghost.title.as_ref().and_then(|drawn| {
            crate::titles::place_title(drawn, ghost.title_outer, outer, ghost.decoration, &frame)
                .map(|at| (drawn, at))
        });
        out.extend(crate::decorations::decoration_elements(
            state,
            renderer,
            &crate::decorations::Drawing {
                id: ghost.id,
                outer,
                decoration: ghost.decoration,
                frame,
                shape,
                look: ghost.look,
                title,
                old_title: None,
                fade,
            },
            scale,
        ));
        let mask =
            shape.and_then(|shape| crate::rounded::programs(renderer).map(|p| (p.mask, shape)));
        // The surfaces were drawn unscaled from `ghost.corner` and scaled about it by
        // `content_scale`; now about the shrunk client area's corner, by as much more as
        // the client area shrank.
        let old_inner = ghost.decoration.inner(ghost.outer);
        let inner = ghost.decoration.inner(outer);
        let clip = frame.map(inner);
        let corner = clip.loc;
        let content_scale = Scale::from((
            ghost.content_scale.x * inner.w as f64 / old_inner.w.max(1) as f64,
            ghost.content_scale.y * inner.h as f64 / old_inner.h.max(1) as f64,
        ));
        // Its pixels were at `ghost.scale` (a capture may draw at another scale).
        let factor = scale.x / ghost.scale;
        for surface in &ghost.surfaces {
            let offset = (surface.geometry.loc - ghost.corner)
                .to_f64()
                .upscale(factor);
            let at = corner.to_f64() + offset;
            let texture_size = surface.texture.size().to_f64();
            let src = surface
                .src
                .to_logical(1.0, surface.transform, &texture_size);
            let size = surface
                .geometry
                .size
                .to_f64()
                .to_logical(ghost.scale)
                .to_i32_round();
            let element = TextureRenderElement::from_static_texture(
                surface.id.clone(),
                context.clone(),
                at,
                surface.texture.clone(),
                1,
                surface.transform,
                Some(fade),
                Some(src),
                Some(size),
                None,
                Kind::Unspecified,
            );
            let masked = MaskedSurface::scaled(element, corner, content_scale, mask.clone())
                .with_texture_size(texture_size);
            out.extend(
                CropRenderElement::from_element(masked, scale, clip).map(OutputElement::Tiled),
            );
        }
        if ghost.decoration.row {
            out.extend(row_elements(
                state,
                renderer,
                ghost.id,
                outer,
                ghost.decoration,
                &frame,
                shape,
                &ghost.look,
                content_scale.y,
                fade,
                scale.x,
            ));
        }
    }
    out
}

/// The cursor surface sash-wm draws, if the cursor is one: on top of everything.
/// Not part of `output_elements`, so offscreen captures show no cursor.
pub fn cursor_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: f64,
) -> Vec<OutputElement> {
    let Some((surface, origin)) = state.cursor_surface() else {
        return Vec::new();
    };
    // While the session lock is active only the locker's own cursor image is drawn.
    if state.session_lock.active()
        && !state.lock_keyboard_target().is_some_and(|lock| {
            use smithay::reexports::wayland_server::Resource;
            lock.id().same_client_as(&surface.id())
        })
    {
        return Vec::new();
    }
    let scale = Scale::from(scale);
    let origin = origin - state.draw_offset();
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            &surface,
            state.px(scale.x).point(origin),
            scale,
            1.0,
            Kind::Cursor,
        );
    surfaces.into_iter().map(OutputElement::Window).collect()
}

/// Render elements of the layer surfaces of `level` and their popups, top first.
fn layer_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    level: Level,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    // The shell's dock lifted over a fullscreen window is drawn there instead
    // (`session_elements`; owner, 2026-12-20).
    if level == Level::Top && state.dock_lifted(state.windows.current()) {
        return layer_elements_where(state, renderer, level, scale, &|e| {
            !crate::layer_shell::is_shell_dock(e)
        });
    }
    layer_elements_where(state, renderer, level, scale, &|_| true)
}

/// `layer_elements` for the surfaces `pick` takes.
fn layer_elements_where(
    state: &Sash,
    renderer: &mut GlesRenderer,
    level: Level,
    scale: Scale<f64>,
    pick: &dyn Fn(&crate::layer_shell::LayerEntry) -> bool,
) -> Vec<OutputElement> {
    let mut out = Vec::new();
    for (surface, origin) in state.layers_to_draw_where(level, pick) {
        let launcher =
            level == Level::Overlay && state.motion.enabled() && state.is_launcher(&surface);
        if launcher {
            out.extend(launcher_elements(state, renderer, &surface, origin, scale));
            continue;
        }
        // The shell's dock glides across its edge when it hides and shows.
        let dock = (level == Level::Top && state.motion.enabled())
            .then(|| state.shell_dock_axis(&surface))
            .flatten();
        let drawn = match dock {
            Some(across_y) => dock_origin(state, &surface, across_y, origin),
            None => origin.to_f64(),
        };
        // A menu or a panel of the shell fades in, moving away from the dock.
        let (drawn, alpha) = match opened(state, &surface) {
            Some(t) if t < 1.0 => {
                let (dx, dy) = towards_dock(state);
                let still = OPENING_MOVE * (1.0 - t);
                let at = Point::from((drawn.x + dx * still, drawn.y + dy * still));
                (at, t as f32)
            }
            _ => (drawn, 1.0),
        };
        let blur = crate::blur::Slot::for_surface(state, &surface, drawn, scale, alpha);
        let edge = crate::glass_shadow::element(state, renderer, &surface, drawn, scale, alpha);
        // The window switcher's previews go above the shell's panel.
        if level == Level::Overlay {
            out.extend(crate::switcher::preview_elements(
                state, renderer, &surface, origin, scale,
            ));
            out.extend(crate::workspace_switcher::preview_elements(
                state, renderer, &surface, origin, scale,
            ));
        }
        // At rest on the output's pinned edges (a dock's far edge lands on the screen's).
        let at = if drawn == origin.to_f64() {
            state.px(scale.x).point(origin)
        } else {
            drawn.to_physical_precise_round(scale)
        };
        let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                &surface,
                at,
                scale,
                alpha,
                Kind::Unspecified,
            );
        out.extend(surfaces.into_iter().map(OutputElement::Window));
        // The dock menu's window previews go under its surface (it leaves them clear).
        out.extend(crate::menu_previews::preview_elements(
            state,
            renderer,
            &surface,
            drawn.to_i32_round(),
            scale,
        ));
        // Above the blur, so no panel blurs its own shadow.
        out.extend(edge.map(OutputElement::Shader));
        out.extend(blur.map(OutputElement::Blur));
    }
    if level == Level::Overlay && state.motion.enabled() {
        out.extend(closing_launcher_elements(state, renderer, scale));
    }
    out
}

/// How far a menu or a panel moves while it opens (docs/design.md, "DOCK").
const OPENING_MOVE: f64 = 8.0;

/// How far `surface` has opened, if it is one of the shell's menus or panels (0 to 1);
/// None for anything else, and with Animations off.
fn opened(
    state: &Sash,
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
) -> Option<f64> {
    if !state.motion.enabled() || !state.opens_from_dock(surface) {
        return None;
    }
    let (t, started) = state
        .ghosts
        .borrow_mut()
        .opening
        .drawn(surface, state.motion.frame_time());
    if started {
        state.request_redraw();
    }
    Some(t)
}

/// Where the shell's dock is drawn (logical): its place `origin`, reached by a glide
/// across its edge (`across_y`: a bottom dock) over 233 ms when that place moved across
/// it (ghosts::DockMotion). A new dock surface or output size starts at its place.
fn dock_origin(
    state: &Sash,
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    across_y: bool,
    origin: Point<i32, smithay::utils::Logical>,
) -> Point<f64, smithay::utils::Logical> {
    use smithay::reexports::wayland_server::Resource;
    use std::hash::{Hash, Hasher};
    let now = state.motion.frame_time();
    let output = state.windows.layout.output();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    surface.id().hash(&mut hasher);
    // Each dock (one per monitor) glides on its own.
    let own = hasher.clone().finish();
    (output.w, output.h).hash(&mut hasher);
    let key = hasher.finish();
    let ((x, y), started) =
        state
            .ghosts
            .borrow_mut()
            .dock
            .drawn(own, key, across_y, (origin.x, origin.y), now);
    if started {
        // motion.rs did not know: the next frames are wanted.
        state.request_redraw();
    }
    Point::from((x, y))
}

/// One logical pixel towards the dock, as (x, y): the launcher rises from the dock's
/// side and sinks back into it.
fn towards_dock(state: &Sash) -> (f64, f64) {
    // The dock of the monitor drawn (each has its own side, M4.1).
    match state.dock_side(state.windows.current()) {
        crate::settings::DockPosition::Bottom => (0.0, 1.0),
        crate::settings::DockPosition::Left => (-1.0, 0.0),
        crate::settings::DockPosition::Right => (1.0, 0.0),
    }
}

/// How far the launcher rises and sinks (docs/design.md, "Motion": 13 px).
const LAUNCHER_RISE: f64 = 13.0;

/// The launcher, opening (owner, 2026-12-10): it fades in, grows from 95% about its
/// centre and rises 13 px from the dock's side over 144 ms; the shell drew it once.
fn launcher_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    origin: Point<i32, smithay::utils::Logical>,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    use crate::motion::{FADE, GROW_FROM, ease, progress};
    let now = state.motion.frame_time();
    let t = {
        let mut ghosts = state.ghosts.borrow_mut();
        let launcher = &mut ghosts.launcher;
        if !launcher.drawn_last && !launcher.drawn_now {
            // It opens: the next frames are wanted (motion.rs did not know yet).
            launcher.opened = Some(now);
            launcher.closing = None;
            launcher.last = None;
            state.request_redraw();
        }
        launcher.drawn_now = true;
        ease(progress(launcher.opened.unwrap_or(now), now, FADE))
    };
    let (dx, dy) = towards_dock(state);
    let lift = LAUNCHER_RISE * (1.0 - t) * scale.x;
    let at = state.px(scale.x).point(origin)
        + Point::from(((dx * lift).round() as i32, (dy * lift).round() as i32));
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            surface,
            at,
            scale,
            t as f32,
            Kind::Unspecified,
        );
    let edge =
        crate::glass_shadow::element(state, renderer, surface, origin.to_f64(), scale, t as f32)
            .map(OutputElement::Shader);
    // The glass under it fades in with it (it does not grow: 95% is close enough).
    let blur = crate::blur::Slot::for_surface(state, surface, origin.to_f64(), scale, t as f32)
        .map(OutputElement::Blur);
    if t >= 1.0 {
        // At rest: kept for its closing.
        state.ghosts.borrow_mut().launcher.last = Some(crate::ghosts::LauncherSnap {
            surfaces: crate::ghosts::Ghost::surfaces_of(&surfaces, scale),
            scale: scale.x,
            context: smithay::backend::renderer::Renderer::context_id(renderer),
            edge: crate::glass_shadow::shape_of(state, surface, origin.to_f64(), scale),
        });
        return surfaces
            .into_iter()
            .map(OutputElement::Window)
            .chain(edge)
            .chain(blur)
            .collect();
    }
    let Some(bounds) = surfaces
        .iter()
        .map(|s| smithay::backend::renderer::element::Element::geometry(s, scale))
        .reduce(|a, b| a.merge(b))
    else {
        return Vec::new();
    };
    let centre = bounds.loc + Point::from((bounds.size.w / 2, bounds.size.h / 2));
    let k = GROW_FROM + (1.0 - GROW_FROM) * t;
    surfaces
        .into_iter()
        .map(|s| OutputElement::Masked(MaskedSurface::scaled(s, centre, Scale::from(k), None)))
        .chain(edge)
        .chain(blur)
        .collect()
}

/// The launcher, closing (owner, 2026-12-10): its last frame fades out (ease-in) and
/// sinks 13 px into the dock's side over 89 ms.
fn closing_launcher_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    use crate::motion::{STEP, ease, ease_in, progress};
    let now = state.motion.frame_time();
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    let ghosts = state.ghosts.borrow();
    let Some((snap, start)) = ghosts.launcher.closing.as_ref() else {
        return Vec::new();
    };
    let t = progress(*start, now, STEP);
    if t >= 1.0 || snap.context != context || snap.scale != scale.x {
        return Vec::new();
    }
    let alpha = (1.0 - ease_in(t)) as f32;
    let (dx, dy) = towards_dock(state);
    let sink = LAUNCHER_RISE * ease(t) * scale.x;
    let offset =
        Point::<i32, Physical>::from(((dx * sink).round() as i32, (dy * sink).round() as i32));
    let mut out = snap_elements(snap, &context, offset, alpha);
    // The shadow under it goes with it.
    if let Some(mut shape) = snap.edge {
        shape.x += offset.x as f32;
        shape.y += offset.y as f32;
        let edge = crate::glass_shadow::for_shape(state, renderer, None, shape, scale, alpha);
        out.extend(edge.map(OutputElement::Shader));
    }
    out
}

/// The locked scene: the lock surface, if it has a buffer, and nothing else.
fn locked_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    state.lock_scene_drawn();
    let Some((surface, origin)) = state.lock_surface_drawn() else {
        return Vec::new();
    };
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            &surface,
            state.px(scale.x).point(origin),
            scale,
            1.0,
            Kind::Unspecified,
        );
    // At rest: kept for its leaving when unlocked.
    if state.motion.enabled() {
        state.ghosts.borrow_mut().lock.last = Some(crate::ghosts::LauncherSnap {
            surfaces: crate::ghosts::Ghost::surfaces_of(&surfaces, scale),
            scale: scale.x,
            context: smithay::backend::renderer::Renderer::context_id(renderer),
            edge: None,
        });
    }
    surfaces.into_iter().map(OutputElement::Window).collect()
}

/// Render elements for monitor `m`'s output (monitors.rs), drawn in its own
/// coordinates: `output_elements` with that monitor viewed.
pub fn monitor_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    m: usize,
    scale: f64,
) -> Vec<OutputElement> {
    let _view = state.windows.view(m);
    output_elements(state, renderer, scale)
}

/// The cursor elements for monitor `m` (`cursor_elements` with it viewed).
pub fn monitor_cursor_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    m: usize,
    scale: f64,
) -> Vec<OutputElement> {
    let _view = state.windows.view(m);
    cursor_elements(state, renderer, scale)
}

/// Render elements for the output at the origin with the given scale, front to back
/// (the first element is drawn on top). Order (layout::layers::STACKING): drag icon,
/// overlay layer, a fullscreen window, top layer, the other windows (snap preview
/// among them), bottom layer, background layer; each layer's popups above it.
pub fn output_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: f64,
) -> Vec<OutputElement> {
    let scale = Scale::from(scale);
    // While the session lock is active (asked for or confirmed) nothing of the session
    // is drawn but under the arriving lock screen: only the lock surface, on the clear
    // colour (session_lock.rs; ghosts::LockMotion).
    if state.session_lock.active() {
        use crate::session_lock::Arrival;
        return match state.lock_arrival() {
            Arrival::Waiting => session_elements(state, renderer, scale, Shot::Live),
            Arrival::Dropping(lift) => {
                let mut out = lock_surface_elements(state, renderer, scale, lift);
                out.extend(session_elements(state, renderer, scale, Shot::Live));
                out
            }
            Arrival::InPlace => locked_elements(state, renderer, scale),
        };
    }
    if state.login_is_over() {
        return farewell_elements(state, renderer, scale);
    }
    keep_farewell(state, renderer, scale);
    let mut out = arrival_elements(state, renderer, scale);
    out.extend(leaving_lock_elements(state, renderer, scale));
    out.extend(session_elements(state, renderer, scale, Shot::Live));
    out
}

/// The output's height in physical pixels times `lift`, upwards.
fn lifted_by(state: &Sash, scale: Scale<f64>, lift: f64) -> Point<i32, Physical> {
    let h = f64::from(state.windows.layout.output().h) * scale.y;
    Point::from((0, -(h * lift).round() as i32))
}

/// The lock surface lifted by `lift` (dropping in).
fn lock_surface_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
    lift: f64,
) -> Vec<OutputElement> {
    let Some((surface, origin)) = state.lock_surface_drawn() else {
        return Vec::new();
    };
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            &surface,
            state.px(scale.x).point(origin) + lifted_by(state, scale, lift),
            scale,
            1.0,
            Kind::Unspecified,
        );
    surfaces.into_iter().map(OutputElement::Window).collect()
}

/// After unlock: the lock screen's last picture rising off the top.
fn leaving_lock_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    if !state.motion.enabled() {
        return Vec::new();
    }
    let now = state.motion.frame_time();
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    let ghosts = state.ghosts.borrow();
    let Some((snap, start)) = ghosts.lock.leaving.as_ref() else {
        return Vec::new();
    };
    let lift = crate::ghosts::lock_lift(*start, now, false);
    if lift >= 1.0 || snap.context != context || snap.scale != scale.x {
        return Vec::new();
    }
    state.request_redraw();
    snap_elements(snap, &context, lifted_by(state, scale, lift), 1.0)
}

/// Keeps what the login screen shows and what it fades to (farewell.rs), as this frame
/// finds them, once sash-greeter has drawn both.
fn keep_farewell(state: &Sash, renderer: &mut GlesRenderer, scale: Scale<f64>) {
    let Some(surfaces) = state.farewell_surfaces() else {
        return;
    };
    let [screen, clock] =
        surfaces.map(|(surface, origin)| snap_of(state, renderer, &surface, origin, scale));
    let mut farewell = state.farewell.borrow_mut();
    farewell.keep(state.windows.id, screen, clock);
}

/// The login is over: its last picture fading to the clock (farewell.rs), and nothing else,
/// the cursor neither. Nothing at all if it cannot be drawn: what is there stays.
fn farewell_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    let mut farewell = state.farewell.borrow_mut();
    let Some((screen, left, clock)) = farewell.at(state.motion.frame_time()) else {
        return Vec::new();
    };
    if [screen, clock]
        .iter()
        .any(|snap| snap.context != context || snap.scale != scale.x)
    {
        return Vec::new();
    }
    let still = Point::default();
    let mut out = Vec::new();
    if left > 0.0 {
        state.request_redraw();
        out = snap_elements(screen, &context, still, left);
    }
    out.extend(snap_elements(clock, &context, still, 1.0));
    out
}

/// A surface's picture (its subsurfaces' too), kept to be drawn again without it.
fn snap_of(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    origin: Point<i32, smithay::utils::Logical>,
    scale: Scale<f64>,
) -> crate::ghosts::LauncherSnap {
    let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
        render_elements_from_surface_tree(
            renderer,
            surface,
            state.px(scale.x).point(origin),
            scale,
            1.0,
            Kind::Unspecified,
        );
    crate::ghosts::LauncherSnap {
        surfaces: crate::ghosts::Ghost::surfaces_of(&surfaces, scale),
        scale: scale.x,
        context: smithay::backend::renderer::Renderer::context_id(renderer),
        edge: None,
    }
}

/// The login screen's picture over the first desktop (arrival.rs): kept as this display's
/// first frame finds it, then rising off the top as the lock screen does.
fn arrival_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    // (Looks at the arrival too: before it is borrowed.)
    let desktop_drawn = state.shell_picture() != crate::backend::drm::Picture::Nothing;
    let mut arrival = state.arrival.borrow_mut();
    if !state.motion.enabled() || !(arrival.is_open() || arrival.is_shown()) {
        return Vec::new();
    }
    let monitor = state.windows.id;
    let now = state.motion.frame_time();
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    if arrival.is_open()
        && !arrival.has(monitor)
        && let Some((surface, origin)) = state.arrival_surface(monitor)
    {
        let picture = snap_of(state, renderer, &surface, origin, scale);
        arrival.keep(monitor, picture, now);
    }
    let Some(risen) = arrival.risen(now, desktop_drawn) else {
        return Vec::new();
    };
    state.request_redraw();
    let lift = crate::ghosts::lock_lift(now.checked_sub(risen).unwrap_or(now), now, false);
    match arrival.picture(monitor) {
        // Made for another renderer or size: the desktop just shows.
        Some(snap) if snap.context == context && snap.scale == scale.x => {
            snap_elements(snap, &context, lifted_by(state, scale, lift), 1.0)
        }
        _ => Vec::new(),
    }
}

/// A kept picture's surfaces moved by `offset`, at `alpha`.
fn snap_elements(
    snap: &crate::ghosts::LauncherSnap,
    context: &smithay::backend::renderer::ContextId<smithay::backend::renderer::gles::GlesTexture>,
    offset: Point<i32, Physical>,
    alpha: f32,
) -> Vec<OutputElement> {
    use smithay::backend::renderer::{Texture, element::texture::TextureRenderElement};
    snap.surfaces
        .iter()
        .map(|surface| {
            let texture_size = surface.texture.size().to_f64();
            let src = surface
                .src
                .to_logical(1.0, surface.transform, &texture_size);
            let size = surface
                .geometry
                .size
                .to_f64()
                .to_logical(snap.scale)
                .to_i32_round();
            let element = TextureRenderElement::from_static_texture(
                surface.id.clone(),
                context.clone(),
                (surface.geometry.loc + offset).to_f64(),
                surface.texture.clone(),
                1,
                surface.transform,
                Some(alpha),
                Some(src),
                Some(size),
                None,
                Kind::Unspecified,
            );
            OutputElement::Masked(MaskedSurface::scaled(
                element,
                surface.geometry.loc,
                Scale::from(1.0),
                None,
            ))
        })
        .collect()
}

/// What `session_elements` draws: a frame for the screen, or a screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    /// The frame on screen (keeps what motion and ghosts need for the next frame).
    Live,
    /// A screenshot of the session as shown: nothing kept for later frames.
    Screen,
    /// A screenshot of one window alone (its surfaces, frame and popups).
    Window(crate::layout::WindowId),
}

/// A screenshot's elements (screenshot.rs): the session only, never the lock surface or
/// the lock screen's leaving picture; nothing at all while the session lock is active.
pub fn shot_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: f64,
    shot: Shot,
) -> Vec<OutputElement> {
    if state.session_lock.active() || shot == Shot::Live {
        return Vec::new();
    }
    session_elements(state, renderer, Scale::from(scale), shot)
}

/// Everything of the session, front to back (see `output_elements`); with
/// `Shot::Window`, that window alone.
fn session_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    scale: Scale<f64>,
    shot: Shot,
) -> Vec<OutputElement> {
    let live = shot == Shot::Live;
    let only = match shot {
        Shot::Window(id) => Some(id),
        Shot::Live | Shot::Screen => None,
    };
    let dragged = state.dragged_window().filter(|_| only.is_none());
    let mut elements = Vec::new();
    // A drag-and-drop icon is above everything: windows, popups and overlays.
    if only.is_none()
        && let Some((icon, origin)) = state.drag_icon()
    {
        let origin = origin - state.draw_offset();
        let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            render_elements_from_surface_tree(
                renderer,
                &icon,
                state.px(scale.x).point(origin),
                scale,
                1.0,
                Kind::Unspecified,
            );
        elements.extend(surfaces.into_iter().map(OutputElement::Window));
    }
    if only.is_none() {
        elements.extend(layer_elements(state, renderer, Level::Overlay, scale));
        // While the launcher is open over a fullscreen window, the shell's dock (and its
        // blur) is drawn above that window, below the overlay layer (owner, 2026-12-20).
        if state.dock_lifted(state.windows.current()) {
            elements.extend(layer_elements_where(
                state,
                renderer,
                Level::Top,
                scale,
                &crate::layer_shell::is_shell_dock,
            ));
        }
    }
    // X11 menus and tooltips (override-redirect, xwayland.rs): above a fullscreen
    // window; else above the windows and below the top layer (spliced in below).
    let overlay_end = elements.len();
    // The top layer goes below a fullscreen window and above every other window (a
    // window shot has no layers: drawn as if done).
    let mut top_drawn = only.is_some();
    let mut windows_start = elements.len();
    let mut preview_drawn = false;
    let mut visible_windows = state.visible_windows();
    if let Some(id) = only {
        visible_windows.retain(|v| v.id == id);
    }
    // Each window as drawn is kept, so it can fade out if it closes (ghosts.rs); a
    // screenshot keeps nothing.
    // Closing windows are kept and drawn on the focus monitor only (M1: one record).
    let on_focus_monitor = state.windows.current() == state.windows.focus_monitor();
    let keep_ghosts = live && state.motion.enabled() && on_focus_monitor;
    if keep_ghosts {
        state.ghosts.borrow_mut().begin_frame();
    }
    if live {
        // Every monitor's drawn windows keep theirs (monitors are drawn in turn).
        let drawn: Vec<_> = (0..state.windows.monitors().len())
            .flat_map(|m| state.own_visible_windows(m))
            .map(|v| v.id)
            .collect();
        state.decorations.retain(&drawn);
    }
    let popup_elements = |renderer: &mut GlesRenderer, visible: &Visible<'_>| {
        let mut out = Vec::new();
        for (popup, origin) in popups_of(visible.window, visible.rect) {
            let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                render_elements_from_surface_tree(
                    renderer,
                    popup.wl_surface(),
                    state.px(scale.x).point(origin),
                    scale,
                    1.0,
                    Kind::Unspecified,
                );
            out.extend(surfaces.into_iter().map(OutputElement::Window));
        }
        out
    };
    // Popups go directly above their window, never clipped to its tile; tiled windows
    // have no order among themselves, so their popups go above all of them.
    let mut tiled_popups_drawn = false;
    for visible in visible_windows.iter().rev() {
        if !top_drawn && visible.layer != Layer::Fullscreen {
            top_drawn = true;
            elements.extend(layer_elements(state, renderer, Level::Top, scale));
            windows_start = elements.len();
        }
        if visible.layer != Layer::Tiled {
            elements.extend(popup_elements(renderer, visible));
        } else if !tiled_popups_drawn {
            tiled_popups_drawn = true;
            for tiled in visible_windows
                .iter()
                .rev()
                .filter(|v| v.layer == Layer::Tiled)
            {
                elements.extend(popup_elements(renderer, tiled));
            }
        }
        // Where the window is drawn: its own rectangle, or where motion has it on its
        // way there (motion.rs; owner, 2026-12-10). Hit-testing never looks here.
        let placed = Placed::of(state, visible, scale.x);
        // Below 1 while the window opens (motion.rs).
        let fade = state.motion.alpha(visible.id);
        // Windows with server-side decorations are drawn through their rounded shape
        // (M15b step 2), the toplevel and its subsurfaces alike.
        let mask = placed
            .shape
            .and_then(|shape| crate::rounded::programs(renderer).map(|p| (p.mask, shape)));
        let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
            match crate::xwayland::surface_of(visible.window) {
                Some(surface) => render_elements_from_surface_tree(
                    renderer,
                    &surface,
                    placed.surface_at,
                    scale,
                    fade,
                    Kind::Unspecified,
                ),
                None => Vec::new(),
            };
        // Bar and border above the client's surfaces (a client's shadow stays below).
        if let Some(frame) = placed.frame {
            let title = state.bar_title_in(
                visible.id,
                visible.outer,
                placed.outer,
                visible.decoration,
                &frame,
            );
            let look = crate::decorations::Look {
                focus: state.motion.focus(visible.id),
                ..state.decoration_look(visible.id, placed.shape.is_some())
            };
            // During a focus cross-fade the title as it was fades out under the new one.
            let old_title = state
                .motion
                .focus_progress(visible.id)
                .and_then(|t| Some((state.ghosts.borrow().old_title(visible.id)?.clone(), t)));
            let old_placed = old_title.as_ref().and_then(|(drawn, t)| {
                let at = crate::titles::place_title(
                    drawn,
                    visible.outer,
                    placed.outer,
                    visible.decoration,
                    &frame,
                )?;
                Some((drawn, at, *t))
            });
            elements.extend(crate::decorations::decoration_elements(
                state,
                renderer,
                &crate::decorations::Drawing {
                    id: visible.id,
                    outer: placed.outer,
                    decoration: visible.decoration,
                    frame,
                    shape: placed.shape,
                    look,
                    title: title.as_ref().map(|(drawn, at)| (drawn, *at)),
                    old_title: old_placed,
                    fade,
                },
                scale,
            ));
            if keep_ghosts && visible.layer != Layer::Fullscreen {
                state.ghosts.borrow_mut().keep(crate::ghosts::Ghost {
                    id: visible.id,
                    outer: placed.outer,
                    title_outer: visible.outer,
                    decoration: visible.decoration,
                    look,
                    shaped: placed.shape.is_some(),
                    title: title.map(|(drawn, _)| drawn),
                    corner: placed.scale_origin,
                    content_scale: placed.content_scale,
                    scale: scale.x,
                    surfaces: crate::ghosts::Ghost::surfaces_of(&surfaces, scale),
                    context: smithay::backend::renderer::Renderer::context_id(renderer),
                });
            }
        }
        let masked = |surface| {
            MaskedSurface::scaled(
                surface,
                placed.scale_origin,
                placed.content_scale,
                mask.clone(),
            )
        };
        // A glass window (Settings): the blur under its whole shape, bar included.
        let blur = placed.shape.and_then(|shape| {
            let surface = crate::xwayland::surface_of(visible.window)?;
            crate::blur::Slot::with_shape(state, &surface, shape, fade)
        });
        match visible.layer {
            Layer::Tiled => {
                elements.extend(
                    surfaces
                        .into_iter()
                        .map(masked)
                        .filter_map(|surface| {
                            CropRenderElement::from_element(surface, scale, placed.clip)
                        })
                        .map(OutputElement::Tiled),
                );
            }
            Layer::Maximized | Layer::Floating | Layer::Fullscreen => {
                elements.extend(surfaces.into_iter().map(masked).map(OutputElement::Masked));
            }
        }
        // Where a slow client's buffer does not reach yet, the window's own surface tone
        // (below its surfaces, so under the dim and the outline; owner, 2026-12-20).
        // The row of an app that fills its bar has the bar's tone instead.
        let uncovered = match (visible.decoration.bar_rect(placed.outer), placed.frame) {
            (Some(bar), Some(frame)) if visible.decoration.row => {
                below(&placed.uncovered, frame.map(bar))
            }
            _ => placed.uncovered.clone(),
        };
        if !uncovered.is_empty() {
            let look = state.decoration_look(visible.id, placed.shape.is_some());
            elements.extend(crate::decorations::backing_elements(
                state,
                renderer,
                visible.id,
                visible.rect,
                &uncovered,
                crate::decorations::BACKING_KEY,
                placed.shape,
                crate::decorations::backing_color(state.theme(), &look),
                fade,
                scale.x,
            ));
        }
        if let Some(frame) = placed.frame.filter(|_| visible.decoration.row) {
            let look = crate::decorations::Look {
                focus: state.motion.focus(visible.id),
                ..state.decoration_look(visible.id, placed.shape.is_some())
            };
            elements.extend(row_elements(
                state,
                renderer,
                visible.id,
                placed.outer,
                visible.decoration,
                &frame,
                placed.shape,
                &look,
                placed.content_scale.y,
                fade,
                scale.x,
            ));
        }
        elements.extend(blur.map(OutputElement::Blur));
        if visible.layer == Layer::Fullscreen
            && only.is_none()
            && state.overlay.backdrop_monitor == state.windows.current()
        {
            elements.extend(
                state
                    .overlay
                    .backdrop_element(state.px(scale.x))
                    .map(OutputElement::Solid),
            );
        }
        // The preview goes just below the dragged window, above everything else.
        if Some(visible.id) == dragged && state.overlay.preview_monitor == state.windows.current() {
            let theme = state.theme();
            let radius = state.windows.layout.radius();
            elements.extend(state.overlay.preview_elements(
                renderer,
                state.px(scale.x),
                theme,
                radius,
                &state.motion,
            ));
            preview_drawn = true;
        }
    }
    if !top_drawn {
        elements.extend(layer_elements(state, renderer, Level::Top, scale));
        windows_start = elements.len();
    }
    if keep_ghosts {
        state.ghosts.borrow_mut().end_frame();
    }
    if only.is_some() {
        // A picture of one window: the output's other blurs are kept.
        crate::blur::fill(state, renderer, &mut elements, scale, false);
        return elements;
    }
    // The launcher: drawn last frame and not now, it closes from its last frame.
    if keep_ghosts {
        let mut ghosts = state.ghosts.borrow_mut();
        let launcher = &mut ghosts.launcher;
        if launcher.drawn_last && !launcher.drawn_now {
            if let Some(snap) = launcher.last.take() {
                launcher.closing = Some((snap, state.motion.frame_time()));
                state.request_redraw();
            }
            launcher.opened = None;
        }
        launcher.drawn_last = launcher.drawn_now;
        launcher.drawn_now = false;
    }
    // Closing windows above the others (below the top layer and a fullscreen window).
    if on_focus_monitor {
        let ghosts = ghost_elements(state, renderer, scale);
        elements.splice(windows_start..windows_start, ghosts);
    }
    if !preview_drawn && state.overlay.preview_monitor == state.windows.current() {
        // Above the windows, below the top layer.
        let theme = state.theme();
        let radius = state.windows.layout.radius();
        let preview = state.overlay.preview_elements(
            renderer,
            state.px(scale.x),
            theme,
            radius,
            &state.motion,
        );
        elements.splice(windows_start..windows_start, preview);
    }
    let unmanaged: Vec<OutputElement> = state
        .unmanaged_surfaces()
        .into_iter()
        // A window shot holds only its window.
        .filter(|_| only.is_none())
        .flat_map(|(surface, origin)| {
            // X11 positions are global.
            let origin = origin - state.draw_offset();
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                &surface,
                state.px(scale.x).point(origin),
                scale,
                1.0,
                Kind::Unspecified,
            )
        })
        .map(OutputElement::Window)
        .collect();
    let at = if state.windows.layout.fullscreen().is_some() {
        overlay_end
    } else {
        windows_start
    };
    elements.splice(at..at, unmanaged);
    elements.extend(layer_elements(state, renderer, Level::Bottom, scale));
    elements.extend(layer_elements(state, renderer, Level::Background, scale));
    crate::blur::fill(state, renderer, &mut elements, scale, true);
    elements
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// A buffer short of its client area on both axes leaves a full-height strip on the
    /// right and a strip along the bottom up to it: together with the buffer exactly
    /// the client area, never overlapping.
    #[test]
    fn uncovered_strips_tile_the_rest_of_the_client_area() {
        let clip = r(10, 20, 300, 200);
        assert_eq!(
            uncovered_strips(clip, 110, 70),
            vec![r(110, 20, 200, 200), r(10, 70, 100, 150)]
        );
        // Short on one axis only.
        assert_eq!(uncovered_strips(clip, 400, 70), vec![r(10, 70, 300, 150)]);
        assert_eq!(uncovered_strips(clip, 110, 900), vec![r(110, 20, 200, 200)]);
        // Covered, or larger: nothing.
        assert_eq!(uncovered_strips(clip, 310, 220), vec![]);
        assert_eq!(uncovered_strips(clip, 900, 900), vec![]);
        // No buffer reaching in at all: the whole area, once.
        assert_eq!(uncovered_strips(clip, 0, 0), vec![clip]);
        // Every pixel of the area is the buffer's or exactly one strip's.
        for (right, bottom) in [(110, 70), (309, 219), (10, 20), (200, 500)] {
            let strips = uncovered_strips(clip, right, bottom);
            for y in clip.loc.y..clip.loc.y + clip.size.h {
                for x in clip.loc.x..clip.loc.x + clip.size.w {
                    let buffer = x < right && y < bottom;
                    let n = strips
                        .iter()
                        .filter(|s| s.contains(Point::from((x, y))))
                        .count();
                    assert_eq!(
                        n + usize::from(buffer),
                        1,
                        "({x}, {y}) at {right}, {bottom}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_arrow_has_an_outline_and_its_tip_at_the_origin() {
        let pixels = arrow_pixels();
        let (w, h) = ARROW;
        let at = |x: i32, y: i32| {
            let i = ((y * w + x) * 4) as usize;
            u32::from_le_bytes(pixels[i..i + 4].try_into().unwrap())
        };
        let mut picture = String::new();
        for y in 0..h {
            for x in 0..w {
                picture.push(match at(x, y) {
                    0xff00_0000 => '#',
                    0xffff_ffff => '.',
                    _ => ' ',
                });
            }
            picture.push('\n');
        }
        println!("{picture}");
        assert_eq!(at(0, 0), 0xff00_0000, "the tip is the hotspot");
        assert_eq!(at(w - 1, 0), 0, "transparent around it");
        assert!(
            pixels.chunks(4).any(|p| p == [0xff, 0xff, 0xff, 0xff]),
            "white inside"
        );
    }
}
