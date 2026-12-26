// SPDX-License-Identifier: Apache-2.0

//! Server-side decorations (M11b): the xdg-decoration protocol (every client that
//! negotiates is answered server_side), the pointer on the bar, buttons and resize zones,
//! and what is drawn for them (a first-party app may fill the bar: window_bar.rs). The geometry is in `layout::decor`.

use std::{cell::RefCell, collections::HashMap};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::memory::MemoryRenderBuffer,
            gles::{GlesRenderer, element::PixelShaderElement},
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus, GrabStartData},
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
            zxdg_toplevel_decoration_v1::{self, Mode as DecorationMode, ZxdgToplevelDecorationV1},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, backend::ClientId, delegate_dispatch,
        },
    },
    utils::{Logical, Physical, Point, Rectangle, Scale, Serial, Size, Transform},
    wayland::shell::xdg::{
        ToplevelSurface,
        decoration::{XdgDecorationHandler, XdgDecorationManagerGlobalData, XdgDecorationState},
    },
};

use sash_theme::{Color, Overlay, Theme};

use crate::{
    layout::{
        Edges, Rect, WindowId,
        decor::{BAR, BUTTONS, Button, Decoration, GLYPH, HOVER_RADIUS, HOVER_SQUARE, Part},
        gaps::Frame,
        shape::Shape,
    },
    render::OutputElement,
    seat::{BTN_LEFT, BTN_RIGHT},
    state::Sash,
    window_bar::BUTTONS_WIDTH,
    window_menu::{DOUBLE_CLICK, DOUBLE_CLICK_SLOP},
    windows::DragKind,
};

pub use crate::glyphs::Glyph;

/// How a window's decorations look this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub focused: bool,
    pub hover: Option<Button>,
    pub maximized: bool,
    /// Drawn through the rounded shape (the shaders compiled, the window has one).
    pub rounded: bool,
    /// The inactive dim over the client area (owner, M18b): unfocused, not fullscreen,
    /// the effect on.
    pub dim: bool,
    /// While focus moves (motion.rs, owner 2026-12-10): how focused the window is
    /// drawn, 0 (not) to 255 (focused); the bar tone, glyphs, outline and dim are mixed
    /// between the two looks. None: `focused` decides.
    pub focus: Option<u8>,
    /// A glass window (sash_blur_v1, the glass effect on): the bar is the glass tint
    /// over the blur, not the bar tone (docs/design.md, "PANELS": Settings), at this
    /// transparency (the setting).
    pub glass: Option<sash_theme::Transparency>,
    /// The bar's own colour, from the app that fills it (sash_window_bar_v1, set_tone).
    pub tone: Option<Color>,
    /// No bar in this tile: the app's row is content, dimmed like the rest (set_content).
    pub content: bool,
}

impl Look {
    /// How focused the window is drawn, 0 to 1.
    fn focus_amount(&self) -> f32 {
        self.focus
            .map_or(if self.focused { 1.0 } else { 0.0 }, |f| {
                f32::from(f) / 255.0
            })
    }
}

/// `a` at `t` = 0, `b` at `t` = 1, straight mixing in between (the two looks of a
/// window during a focus cross-fade; exact tokens at both ends).
fn mix(a: Color, b: Color, t: f32) -> Color {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let lerp = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u32;
    Color {
        rgb: (lerp(a.r(), b.r()) << 16) | (lerp(a.g(), b.g()) << 8) | lerp(a.b(), b.b()),
        alpha: lerp(a.alpha, b.alpha) as u8,
    }
}

/// One thing drawn for a window's decorations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    /// A fill placed by the window's frame: square windows, the outline's strips.
    Fill(Rect, Color),
    /// A fill clipped by the window's rounded shape (M15b step 2): the bar, the dim.
    ShapeFill(Rect, Color),
    /// A hovered button's square (HOVER_SQUARE, rounded by HOVER_RADIUS), centred in
    /// this button area.
    Square(Rect, Color),
    /// The outline as one ring along the rounded shape, on these edges: one physical
    /// pixel wide at every scale (`OUTLINE_PX`; Scale S1, owner default proposed).
    Ring(Edges, Color),
    /// Under the ring, the rest of the 1 logical px border band in the bar's tone, so
    /// nothing behind the window shows between a one-pixel outline and the client at
    /// scales where the band is wider than a pixel (drawn only there: at 1 and 1.25 the
    /// band is one pixel and the outline covers it).
    Band(Edges, Color),
    /// A strip of the outline of a square window on this side: its outermost physical
    /// pixel in the first colour, the rest of the strip (where it is wider than a pixel)
    /// in the second, the bar's tone (Scale S1, as `Ring` and `Band`).
    Outline(Rect, Outer, Color, Color),
    /// A glyph centred in this button area, in this ink.
    Glyph(Glyph, Rect, Color),
}

/// What is drawn for a window's decorations, bottom first: the dim over the client
/// area, the bar (reaching under the outline, so nothing shows through a 1.5 px outline
/// at fractional scales), each hovered button's square and every glyph, then the
/// outline on top (owner, M18b), on the bar tone. Focus shows by the bar's tone, the outline's alpha, the
/// glyphs' ink and the dim; never by a coloured outline.
pub fn pieces(theme: &Theme, outer: Rect, decoration: Decoration, look: Look) -> Vec<Piece> {
    let mut out = Vec::new();
    if decoration == Decoration::NONE {
        return out;
    }
    let fill = |rect: Rect, color: Color| {
        if look.rounded {
            Piece::ShapeFill(rect, color)
        } else {
            Piece::Fill(rect, color)
        }
    };
    let focus = look.focus_amount();
    if look.dim && focus < 1.0 {
        let mut inner = decoration.inner(outer);
        // The dim is never over the bar, also when that is the app's row.
        if decoration.row && !(look.content && !decoration.bar) {
            let top = BAR.min(inner.h);
            inner = Rect::new(inner.x, inner.y + top, inner.w, inner.h - top);
        }
        if inner.w > 0 && inner.h > 0 {
            out.push(fill(inner, mix(theme.dim, theme.dim.at(0), focus)));
        }
    }
    if let Some(bar) = decoration.bar_rect(outer).filter(|_| decoration.bar) {
        // Of a bar its app fills only the buttons' part lies over the app's surface; the
        // rest is behind it (`row_tone`).
        let right = if decoration.row {
            (bar.x + BUTTONS_WIDTH).min(outer.right())
        } else {
            outer.right()
        };
        let band = Rect::new(outer.x, outer.y, right - outer.x, bar.bottom() - outer.y);
        out.push(fill(band, bar_tone(theme, &look)));
        for button in BUTTONS {
            let Some(area) = decoration.button_rect(outer, button) else {
                continue;
            };
            let hovered = look.hover == Some(button);
            if hovered && area.w >= HOVER_SQUARE && area.h >= HOVER_SQUARE {
                let color = match button {
                    Button::Close => theme.close_hover,
                    Button::Maximize | Button::Minimize => {
                        ink_theme(theme, &look).overlay(Overlay::Strong)
                    }
                };
                out.push(Piece::Square(area, color));
            }
            if area.w >= GLYPH && area.h >= GLYPH {
                let glyph = match button {
                    Button::Close => Glyph::Close,
                    Button::Maximize if look.maximized => Glyph::Restore,
                    Button::Maximize => Glyph::Maximize,
                    Button::Minimize => Glyph::Minimize,
                };
                let inks = ink_theme(theme, &look);
                let ink = if hovered {
                    inks.hovered_glyph()
                } else {
                    mix(inks.bar_ink(false), inks.bar_ink(true), focus)
                };
                out.push(Piece::Glyph(glyph, area, ink));
            }
        }
    }
    let edges = decoration.border;
    // The outline is a translucent token drawn on the window's own frame: over the bar
    // tone, made opaque, so the 1 px frame beside the client never shows what is behind
    // the window (in the bar the pixel is the same either way).
    let opaque = |focused: bool| sash_theme::over(theme.outline(focused), theme.bar(focused));
    let outline = mix(opaque(false), opaque(true), focus);
    let under = bar_tone(theme, &look);
    if edges != Edges::NONE && look.rounded {
        out.push(Piece::Band(edges, under));
        out.push(Piece::Ring(edges, outline));
    } else if edges != Edges::NONE {
        let b = crate::layout::decor::BORDER;
        // Top and bottom strips run the full width; the sides fill between them.
        let top = if edges.top { b.min(outer.h) } else { 0 };
        let bottom = if edges.bottom { b.min(outer.h) } else { 0 };
        let side_h = (outer.h - top - bottom).max(0);
        let strips = [
            (
                edges.top,
                Outer::Top,
                Rect::new(outer.x, outer.y, outer.w, top),
            ),
            (
                edges.bottom,
                Outer::Bottom,
                Rect::new(outer.x, outer.bottom() - bottom, outer.w, bottom),
            ),
            (
                edges.left,
                Outer::Left,
                Rect::new(outer.x, outer.y + top, b.min(outer.w), side_h),
            ),
            (
                edges.right,
                Outer::Right,
                Rect::new(outer.right() - b, outer.y + top, b.min(outer.w), side_h),
            ),
        ];
        for (_, side, rect) in strips.into_iter().filter(|(on, ..)| *on) {
            out.push(Piece::Outline(rect, side, outline, under));
        }
    }
    out
}

/// The bar's tone: how focused the window is drawn, or the glass tint of a glass window.
pub fn bar_tone(theme: &Theme, look: &Look) -> Color {
    if let Some(tone) = look.tone {
        return tone;
    }
    match look.glass {
        Some(t) => t.tint(theme.glass),
        None => mix(theme.bar(false), theme.bar(true), look.focus_amount()),
    }
}

/// The theme whose glyphs are read on the bar: this one, or on a tone of the app's own the
/// dark one's light glyphs or the light one's dark ones, whichever stand out more.
pub fn ink_theme<'a>(theme: &'a Theme, look: &Look) -> &'a Theme {
    let Some(tone) = look.tone else {
        return theme;
    };
    let seen = |t: &Theme| sash_theme::contrast(t.text, tone.at(100));
    if seen(&Theme::DARK) >= seen(&Theme::LIGHT) {
        &Theme::DARK
    } else {
        &Theme::LIGHT
    }
}

/// Where the bar's tone goes behind the surface of an app that fills its bar: the row
/// without the buttons' part (that lies over the surface, `pieces`), so no pixel gets the
/// glass tint twice. `height` is how high the row is drawn (more than the bar while the
/// window grows from a smaller picture: motion).
pub fn row_tone(outer: Rect, decoration: Decoration, height: i32) -> Vec<Rect> {
    let Some(bar) = decoration.bar_rect(outer).filter(|_| decoration.row) else {
        return Vec::new();
    };
    // Up to the window's edges: the outline is drawn over it.
    let bottom = (bar.y + height.max(BAR)).min(outer.bottom());
    let left = if decoration.bar {
        (bar.x + BUTTONS_WIDTH).min(outer.right())
    } else {
        outer.x
    };
    let below = bar.bottom().min(bottom);
    [
        Rect::new(left, outer.y, outer.right() - left, bottom - outer.y),
        Rect::new(outer.x, below, left - outer.x, bottom - below),
    ]
    .into_iter()
    .filter(|r| r.w > 0 && r.h > 0)
    .collect()
}

/// The outline's width in physical pixels, at every scale (Scale S1).
pub const OUTLINE_PX: f32 = 1.0;

/// Which side of a square window an outline strip is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outer {
    Top,
    Bottom,
    Left,
    Right,
}

/// The outermost physical pixel of an outline strip drawn at `strip` on `side`
/// (`OUTLINE_PX` wide); the strip itself when it is no wider.
pub fn outer_pixel(strip: Rectangle<i32, Physical>, side: Outer) -> Rectangle<i32, Physical> {
    let (x, y, w, h) = (strip.loc.x, strip.loc.y, strip.size.w, strip.size.h);
    let (x, y, w, h) = match side {
        Outer::Top => (x, y, w, h.min(1)),
        Outer::Bottom => (x, y + (h - 1).max(0), w, h.min(1)),
        Outer::Left => (x, y, w.min(1), h),
        Outer::Right => (x + (w - 1).max(0), y, w.min(1), h),
    };
    Rectangle::new((x, y).into(), (w, h).into())
}

/// The fill cache key of the bar-tone part of an outline strip (beside the strip's own).
const UNDER_KEY: usize = 1 << 20;
/// The cache keys of the backing strips (`backing_elements`), beside the pieces' own.
pub const BACKING_KEY: usize = 1 << 21;
/// The same of the tone behind an app's row (`row_tone`).
pub const ROW_KEY: usize = 1 << 22;

/// What fills the part of a window's client area its buffer does not reach yet (a slow
/// client still at an old size during a resize, owner 2026-12-20): the window's own
/// surface tone, the theme's page (what Sash's apps fill their windows with), or the
/// glass tint of a glass window (as its bar). Never sampled from the client.
pub fn backing_color(theme: &Theme, look: &Look) -> Color {
    match look.glass {
        Some(t) => t.tint(theme.glass),
        None => theme.page,
    }
}

/// The backing strips of window `id` (physical rectangles inside its client area that
/// its buffer leaves uncovered), filled with `color` through its rounded `shape` (so
/// they stay inside the mask), at the window's opacity `fade`. Drawn below the client's
/// surfaces, so under the dim and the outline; kept from frame to frame like the
/// pieces (from `first_key` on) so damage tracking sees unchanged strips as unchanged. `area` is the client
/// area (logical) the strips lie in.
#[allow(clippy::too_many_arguments)]
pub fn backing_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    id: WindowId,
    area: Rect,
    strips: &[Rectangle<i32, Physical>],
    first_key: usize,
    shape: Option<Shape>,
    color: Color,
    fade: f32,
    scale: f64,
) -> Vec<OutputElement> {
    let programs = crate::rounded::programs(renderer);
    let decorations = &state.decorations;
    let mut out = Vec::with_capacity(strips.len());
    for (i, strip) in strips.iter().enumerate() {
        let index = first_key + i;
        match (shape, &programs) {
            (Some(shape), Some(programs)) => {
                let mut rgba = color.rgba_f32();
                rgba[3] *= fade;
                let paint = crate::rounded::Paint::Fill;
                let key = ShaderKey::new(area, *strip, paint, rgba, &shape, scale);
                let mut cache = decorations.shaders.borrow_mut();
                let element = match cache.remove(&(id, index)) {
                    Some((element, was)) if was == key => element,
                    cached => crate::rounded::shape_element(
                        &programs.shape,
                        cached.map(|(e, _)| e),
                        area,
                        *strip,
                        &shape,
                        scale,
                        paint,
                        rgba,
                    ),
                };
                cache.insert((id, index), (element.clone(), key));
                out.push(OutputElement::Shader(element));
            }
            _ => {
                // Keyed by the strip itself (drawn only by `element_at`), so a strip that
                // moves is a new commit.
                let key = Rect::new(strip.loc.x, strip.loc.y, strip.size.w, strip.size.h);
                let mut fills = decorations.fills.borrow_mut();
                let solid = fills
                    .entry((id, index))
                    .or_insert_with(|| Fill::new(key, color.rgba_f32()));
                solid.update(key, color.rgba_f32());
                out.push(OutputElement::Solid(solid.element_at(*strip, fade)));
            }
        }
    }
    out
}

/// Window `id`'s own part of the bar its app fills, in a small picture of the window (the
/// switchers, the dock's menu) that draws the app's surface, `size`, at `frame`, cut to `crop`
/// (physical pixels) and rounded by `shape`: the buttons' glyphs, which go over the
/// surface, and the bar's tone, which goes behind it. Nothing for any other window. The
/// buttons are never lit and there is no dim: it is a picture.
#[allow(clippy::too_many_arguments)]
pub fn preview_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    id: WindowId,
    size: Size<i32, Logical>,
    frame: Rectangle<i32, Physical>,
    crop: Rectangle<i32, Physical>,
    shape: &Shape,
    scale: f64,
) -> (Vec<OutputElement>, Option<OutputElement>) {
    let decoration = state.windows.decoration_of(id);
    let (w, h) = decoration.outer_size((size.w, size.h));
    let outer = Rect::new(0, 0, w, h);
    let inner = decoration.inner(outer);
    if !decoration.row || inner.w <= 0 || inner.h <= 0 {
        return (Vec::new(), None);
    }
    let theme = state.theme();
    let look = Look {
        hover: None,
        dim: false,
        focus: None,
        ..state.decoration_look(id, true)
    };
    let (kx, ky) = (
        f64::from(frame.size.w) / f64::from(inner.w),
        f64::from(frame.size.h) / f64::from(inner.h),
    );
    let place = |r: Rect| {
        let edge = |v: i32, k: f64| (f64::from(v) * k).round() as i32;
        let (x0, x1) = (edge(r.x - inner.x, kx), edge(r.right() - inner.x, kx));
        let (y0, y1) = (edge(r.y - inner.y, ky), edge(r.bottom() - inner.y, ky));
        Rectangle::<i32, Physical>::new(
            (frame.loc.x + x0, frame.loc.y + y0).into(),
            (x1 - x0, y1 - y0).into(),
        )
    };
    let glyph_scale = kx.min(ky);
    let size = crate::glyphs::size_px(glyph_scale);
    let mut above = Vec::new();
    for piece in pieces(theme, outer, decoration, look) {
        let Piece::Glyph(glyph, area, ink) = piece else {
            continue;
        };
        let at = centred_px(place(area), size);
        if size < LEAST_GLYPH || !crop.contains_rect(at) {
            continue;
        }
        let buffer = state.decorations.glyph(glyph, glyph_scale, ink);
        above.extend(
            crate::render::Exact::new(renderer, &buffer, at, 1.0).map(OutputElement::Exact),
        );
    }
    let bar = decoration
        .bar_rect(outer)
        .and_then(|bar| place(bar).intersection(crop));
    let (Some(bar), Some(programs)) = (bar, crate::rounded::programs(renderer)) else {
        return (above, None);
    };
    let low = |v: i32| (f64::from(v) / scale).floor() as i32;
    let high = |v: i32| (f64::from(v) / scale).ceil() as i32;
    let (x, y) = (low(bar.loc.x), low(bar.loc.y));
    let area = Rect::new(
        x,
        y,
        high(bar.loc.x + bar.size.w) - x,
        high(bar.loc.y + bar.size.h) - y,
    );
    let rgba = bar_tone(theme, &look).rgba_f32();
    let paint = crate::rounded::Paint::Fill;
    let key = ShaderKey::new(area, bar, paint, rgba, shape, scale);
    let mut cache = state.decorations.previews.borrow_mut();
    if cache.len() >= PREVIEW_TONES {
        cache.clear();
    }
    let element = match cache.remove(&id) {
        Some((element, was)) if was == key => element,
        cached => crate::rounded::shape_element(
            &programs.shape,
            cached.map(|(e, _)| e),
            area,
            bar,
            shape,
            scale,
            paint,
            rgba,
        ),
    };
    cache.insert(id, (element.clone(), key));
    (above, Some(OutputElement::Shader(element)))
}

/// How wide the border band (`BORDER` logical px) is in physical pixels at `scale`,
/// when it is wider than the outline (else None: the outline covers it).
pub fn band_px(scale: f64) -> Option<f32> {
    let band = crate::layout::gaps::physical_edge(crate::layout::decor::BORDER, scale) as f32;
    (band > OUTLINE_PX).then_some(band)
}

/// A `size` square centred in the physical rectangle `area` (the hover square and the
/// glyphs; the renderer and the CPU reference place them alike).
pub fn centred_px(area: Rectangle<i32, Physical>, size: i32) -> Rectangle<i32, Physical> {
    Rectangle::new(
        (
            area.loc.x + (area.size.w - size).div_euclid(2),
            area.loc.y + (area.size.h - size).div_euclid(2),
        )
            .into(),
        (size, size).into(),
    )
}

/// The cursor shape for a resize zone.
pub fn resize_icon(edges: Edges) -> CursorIcon {
    match (edges.left, edges.right, edges.top, edges.bottom) {
        (true, _, true, _) => CursorIcon::NwResize,
        (_, true, true, _) => CursorIcon::NeResize,
        (true, _, _, true) => CursorIcon::SwResize,
        (_, true, _, true) => CursorIcon::SeResize,
        (true, ..) => CursorIcon::WResize,
        (_, true, ..) => CursorIcon::EResize,
        (_, _, true, _) => CursorIcon::NResize,
        _ => CursorIcon::SResize,
    }
}

/// A filled rectangle's buffer, with where and in which colour it was last drawn.
type Fill = crate::render::Solid;

/// What a cached shader element was made for (it is rebuilt only when this changes, so
/// an unchanged ring or bar is no damage).
#[derive(Clone, Debug, PartialEq)]
struct ShaderKey {
    rect: Rect,
    clip: [i32; 4],
    paint: crate::rounded::Paint,
    color: [u32; 4],
    shape: [u32; 8],
    scale: u64,
}

impl ShaderKey {
    fn new(
        rect: Rect,
        clip: Rectangle<i32, Physical>,
        paint: crate::rounded::Paint,
        color: [f32; 4],
        shape: &Shape,
        scale: f64,
    ) -> Self {
        let [a, b, c, d] = shape.radii;
        Self {
            rect,
            clip: [clip.loc.x, clip.loc.y, clip.size.w, clip.size.h],
            paint,
            color: color.map(f32::to_bits),
            shape: [shape.x, shape.y, shape.w, shape.h, a, b, c, d].map(f32::to_bits),
            scale: scale.to_bits(),
        }
    }
}

type Shaders = HashMap<(WindowId, usize), (PixelShaderElement, ShaderKey)>;

/// Glyph buffers by glyph, scale and ink; a handful in practice (bounded anyway).
type GlyphBuffers = HashMap<(Glyph, u64, Color), MemoryRenderBuffer>;
const GLYPH_BUFFERS: usize = 64;

/// The tones kept for small pictures of windows (more than are ever shown at once).
const PREVIEW_TONES: usize = 64;

/// The smallest glyph worth drawing in a small picture (physical pixels): below it the
/// three buttons are only specks.
const LEAST_GLYPH: i32 = 4;

/// The pointer on decorations, and the buffers drawn for them (kept from frame to
/// frame so damage tracking sees unchanged decorations as unchanged).
pub struct Decorations {
    /// The decoration under the pointer.
    pub hover: Option<(WindowId, Part)>,
    /// A button pressed and not released yet: it acts on release over it.
    pressed: Option<(WindowId, Button, u32)>,
    /// The last left press on a bar: a second one there is a double click.
    bar_press: Option<(WindowId, std::time::Instant, Point<f64, Logical>)>,
    fills: RefCell<HashMap<(WindowId, usize), Fill>>,
    /// The ring and clipped fills of rounded windows (rounded.rs).
    shaders: RefCell<Shaders>,
    /// The bar's tone behind the row of an app in a small picture of its window.
    previews: RefCell<HashMap<WindowId, (PixelShaderElement, ShaderKey)>>,
    glyphs: RefCell<GlyphBuffers>,
}

impl Decorations {
    pub fn new() -> Self {
        Self {
            hover: None,
            pressed: None,
            bar_press: None,
            fills: RefCell::new(HashMap::new()),
            shaders: RefCell::new(HashMap::new()),
            previews: RefCell::new(HashMap::new()),
            glyphs: RefCell::new(HashMap::new()),
        }
    }

    /// The glyph's buffer at `scale` in `ink`, made on first use.
    fn glyph(&self, glyph: Glyph, scale: f64, ink: Color) -> MemoryRenderBuffer {
        let mut glyphs = self.glyphs.borrow_mut();
        if glyphs.len() >= GLYPH_BUFFERS {
            glyphs.clear();
        }
        glyphs
            .entry((glyph, scale.to_bits(), ink))
            .or_insert_with(|| {
                let n = crate::glyphs::size_px(scale);
                MemoryRenderBuffer::from_slice(
                    &crate::glyphs::argb(glyph, scale, ink),
                    Fourcc::Argb8888,
                    (n, n),
                    1,
                    Transform::Normal,
                    None,
                )
            })
            .clone()
    }

    /// Forgets the buffers of windows that are not drawn any more.
    pub fn retain(&self, drawn: &[WindowId]) {
        self.fills
            .borrow_mut()
            .retain(|(window, _), _| drawn.contains(window));
        self.shaders
            .borrow_mut()
            .retain(|(window, _), _| drawn.contains(window));
    }
}

impl Sash {
    /// How window `id`'s decorations look this frame.
    pub fn decoration_look(&self, id: WindowId, rounded: bool) -> Look {
        // Its own monitor's layout; focus is the keyboard's, wherever it is drawn.
        let layout = self.windows.layout_of(id).unwrap_or(&self.windows.layout);
        let hover = match self.decorations.hover {
            Some((window, Part::Button(button))) if window == id => Some(button),
            _ => None,
        };
        let row = self.windows.by_id(id).and_then(|m| m.row.as_ref());
        Look {
            focused: self.windows.focused() == Some(id),
            hover,
            maximized: layout.is_maximized(id),
            rounded,
            dim: self.dim && layout.fullscreen() != Some(id),
            focus: None,
            glass: (self.glass_enabled()
                && self
                    .windows
                    .by_id(id)
                    .and_then(|m| crate::xwayland::surface_of(&m.window))
                    .is_some_and(|s| crate::blur::region_of(&s).is_some()))
            .then_some(self.settings.values.transparency),
            tone: row.and_then(|r| r.tone),
            content: row.is_some_and(|r| r.content),
        }
    }
}

/// One window's decorations as drawn this frame. `outer` is the rectangle drawn (the
/// layout's, or where motion draws it); `frame` and `shape` the same rectangle at the
/// output scale (`layout.frame` and `layout.shape` when still); `title` the bar's title
/// image and where it goes; `fade` the window's opacity (1 except while it opens or
/// closes). A closing window (ghosts.rs) passes what it looked like last.
pub struct Drawing<'a> {
    pub id: WindowId,
    pub outer: Rect,
    pub decoration: Decoration,
    pub frame: Frame,
    pub shape: Option<Shape>,
    pub look: Look,
    pub title: Option<(&'a crate::titles::Drawn, Rectangle<i32, Physical>)>,
    /// During a focus cross-fade: the title as it looked before, where it goes, and how
    /// far the fade is (the new title at that opacity, the old one at the rest).
    pub old_title: Option<(&'a crate::titles::Drawn, Rectangle<i32, Physical>, f32)>,
    pub fade: f32,
}

/// Render elements for one window's decorations, front to back.
pub fn decoration_elements(
    state: &Sash,
    renderer: &mut GlesRenderer,
    drawing: &Drawing<'_>,
    scale: Scale<f64>,
) -> Vec<OutputElement> {
    let Drawing {
        id,
        outer,
        decoration,
        frame,
        shape,
        look,
        title,
        old_title,
        fade,
    } = *drawing;
    // The rounded shape (M15b step 2) clips the bar and the dim and carries the outline.
    let programs = crate::rounded::programs(renderer);
    let shaped = shape.and_then(|shape| programs.as_ref().map(|p| (p.shape.clone(), shape)));
    let look = Look {
        rounded: shaped.is_some(),
        ..look
    };
    let pieces = pieces(state.theme(), outer, decoration, look);
    // Everything is placed by the window's frame, so it lines up with its edges.
    let decorations = &state.decorations;
    let mut fills = decorations.fills.borrow_mut();
    let mut shader_cache = decorations.shaders.borrow_mut();
    let mut out = Vec::with_capacity(pieces.len() + 1);
    let mut shader = |index: usize,
                      rect: Rect,
                      clip: Rectangle<i32, Physical>,
                      shape: &Shape,
                      program: &smithay::backend::renderer::gles::GlesPixelProgram,
                      paint: crate::rounded::Paint,
                      color: Color| {
        let mut color = color.rgba_f32();
        color[3] *= fade;
        let key = ShaderKey::new(rect, clip, paint, color, shape, scale.x);
        let cached = shader_cache.remove(&(id, index));
        let element = match cached {
            Some((element, was)) if was == key => element,
            cached => crate::rounded::shape_element(
                program,
                cached.map(|(e, _)| e),
                rect,
                clip,
                shape,
                scale.x,
                paint,
                color,
            ),
        };
        shader_cache.insert((id, index), (element.clone(), key));
        OutputElement::Shader(element)
    };
    // The title goes above the bar and glyphs, below the outline.
    let mut title_at = None;
    for (index, piece) in pieces.into_iter().enumerate() {
        if matches!(
            piece,
            Piece::Ring(..) | Piece::Band(..) | Piece::Outline(..)
        ) {
            title_at.get_or_insert(out.len());
        }
        match (piece, &shaped) {
            (Piece::ShapeFill(rect, color), Some((program, shape))) => {
                let clip = frame.map(rect);
                out.push(shader(
                    index,
                    rect,
                    clip,
                    shape,
                    program,
                    crate::rounded::Paint::Fill,
                    color,
                ));
            }
            (Piece::Band(edges, color), Some((program, shape))) => {
                if let Some(width) = band_px(scale.x) {
                    let paint = crate::rounded::Paint::Ring { width, edges };
                    out.push(shader(
                        index,
                        outer,
                        frame.physical,
                        shape,
                        program,
                        paint,
                        color,
                    ));
                }
            }
            (Piece::Ring(edges, color), Some((program, shape))) => {
                let paint = crate::rounded::Paint::Ring {
                    width: OUTLINE_PX,
                    edges,
                };
                out.push(shader(
                    index,
                    outer,
                    frame.physical,
                    shape,
                    program,
                    paint,
                    color,
                ));
            }
            (Piece::Square(area, color), _) => {
                let size = crate::layout::gaps::physical_gap(HOVER_SQUARE, scale.x);
                let square = centred_px(frame.map(area), size);
                match &programs {
                    Some(programs) => {
                        let shape = Shape::from_physical(square, HOVER_RADIUS, scale.x as f32);
                        out.push(shader(
                            index,
                            area,
                            square,
                            &shape,
                            &programs.shape,
                            crate::rounded::Paint::Fill,
                            color,
                        ));
                    }
                    None => {
                        let solid = fills
                            .entry((id, index))
                            .or_insert_with(|| Fill::new(area, color.rgba_f32()));
                        solid.update(area, color.rgba_f32());
                        out.push(OutputElement::Solid(solid.element_at(square, fade)));
                    }
                }
            }
            (Piece::Outline(rect, side, color, under), _) => {
                let strip = frame.map(rect);
                let thin = outer_pixel(strip, side);
                if thin != strip {
                    let band = fills
                        .entry((id, index | UNDER_KEY))
                        .or_insert_with(|| Fill::new(rect, under.rgba_f32()));
                    band.update(rect, under.rgba_f32());
                    out.push(OutputElement::Solid(band.element_at(strip, fade)));
                }
                let solid = fills
                    .entry((id, index))
                    .or_insert_with(|| Fill::new(rect, color.rgba_f32()));
                solid.update(rect, color.rgba_f32());
                out.push(OutputElement::Solid(solid.element_at(thin, fade)));
            }
            (Piece::Fill(rect, color) | Piece::ShapeFill(rect, color), _) => {
                let solid = fills
                    .entry((id, index))
                    .or_insert_with(|| Fill::new(rect, color.rgba_f32()));
                solid.update(rect, color.rgba_f32());
                out.push(OutputElement::Solid(solid.element_in(&frame, fade)));
            }
            (Piece::Ring(..) | Piece::Band(..), None) => {}
            (Piece::Glyph(glyph, area, ink), _) => {
                let size = crate::glyphs::size_px(scale.x);
                let at = centred_px(frame.map(area), size);
                let buffer = decorations.glyph(glyph, scale.x, ink);
                if let Some(element) = crate::render::Exact::new(renderer, &buffer, at, fade) {
                    out.push(OutputElement::Exact(element));
                }
            }
        }
    }
    // The title, above the bar's fill and below the outline (titles.rs); during a focus
    // cross-fade the old one fades out under the new one.
    let progress = old_title.map_or(1.0, |(_, _, t)| t);
    let titles = [
        old_title.map(|(drawn, at, t)| (drawn, at, 1.0 - t)),
        title.map(|(drawn, at)| (drawn, at, progress)),
    ];
    for (drawn, at, alpha) in titles.into_iter().flatten() {
        if alpha > 0.0
            && let Some(element) =
                crate::render::Exact::new(renderer, &drawn.buffer, at, fade * alpha)
        {
            out.insert(title_at.unwrap_or(out.len()), OutputElement::Exact(element));
        }
    }
    // Front to back: the last piece is on top.
    out.reverse();
    out
}

impl Sash {
    /// The pointer moved (no grab): updates the hovered decoration and the cursor shape
    /// (a resize zone shows its resize shape; the bar, buttons and border the arrow).
    pub fn decoration_hover(&mut self, location: Point<f64, Logical>) {
        // While the session lock is active no decoration is under the pointer
        // (session_lock.rs): no resize cursor tells where a hidden window is.
        let hover = if self.session_lock.active() {
            None
        } else {
            self.decoration_at(location)
        };
        let before = std::mem::replace(&mut self.decorations.hover, hover);
        let button = |h: Option<(WindowId, Part)>| match h {
            Some((w, Part::Button(b))) => Some((w, b)),
            _ => None,
        };
        if button(before) != button(hover) {
            self.request_redraw();
        }
        let icon = match hover {
            Some((_, Part::Resize(edges))) => resize_icon(edges),
            _ => CursorIcon::Default,
        };
        if hover.is_some() || before.is_some() {
            self.set_cursor(CursorImageStatus::Named(icon));
        }
    }

    /// A press on a window's decorations (never delivered to the client): focuses and
    /// raises the window; with the left button, a button is armed (it acts on release),
    /// the bar starts a move and a resize zone a resize, as mod+drag does.
    pub fn decoration_press(
        &mut self,
        window: WindowId,
        part: Part,
        button: u32,
        location: Point<f64, Logical>,
        serial: Serial,
    ) {
        record_context!(self, format!("decoration press {part:?}"));
        self.focus_window(window);
        let last = self.decorations.bar_press.take();
        if button == BTN_RIGHT && self.on_bar(window, part, location) {
            self.dismiss_popups(window);
            self.window_menu_at_pointer(window, location);
        }
        if button != BTN_LEFT {
            return;
        }
        if part == Part::Bar {
            let now = std::time::Instant::now();
            let again = last.is_some_and(|(w, at, place)| {
                w == window
                    && now.duration_since(at) <= DOUBLE_CLICK
                    && (place.x - location.x).abs() <= DOUBLE_CLICK_SLOP
                    && (place.y - location.y).abs() <= DOUBLE_CLICK_SLOP
            });
            if again {
                self.dismiss_popups(window);
                self.toggle_maximized(window);
                return;
            }
            self.decorations.bar_press = Some((window, now, location));
        }
        let kind = match part {
            Part::Button(b) => {
                self.decorations.pressed = Some((window, b, button));
                return;
            }
            Part::Bar => DragKind::Move,
            Part::Resize(edges) => DragKind::Resize(edges),
            Part::Border => return,
        };
        // As with mod+drag: a move dismisses the window's popups, a resize keeps them.
        if matches!(kind, DragKind::Move) {
            self.dismiss_popups(window);
        }
        let start = GrabStartData {
            focus: None,
            button,
            location,
        };
        self.start_pointer_drag(window, kind, start, serial);
    }

    /// Whether `part` at `location` is of the bar: it, its buttons, and the resize zone
    /// along its top.
    fn on_bar(&self, window: WindowId, part: Part, location: Point<f64, Logical>) -> bool {
        match part {
            Part::Bar | Part::Button(_) => true,
            Part::Border => false,
            Part::Resize(_) => self.localize(location).is_some_and(|at| {
                self.visible_windows()
                    .into_iter()
                    .find(|v| v.id == window)
                    .and_then(|v| v.decoration.bar_rect(v.outer))
                    .is_some_and(|b| {
                        b.contains(at.local.x.floor() as i32, at.local.y.floor() as i32)
                    })
            }),
        }
    }

    /// A release: a button armed by its press acts if the pointer is still over it.
    pub fn decoration_release(&mut self, button: u32, location: Point<f64, Logical>) {
        let Some((window, pressed, b)) = self.decorations.pressed else {
            return;
        };
        if b != button {
            return;
        }
        self.decorations.pressed = None;
        if self.session_lock.active()
            || self.decoration_at(location) != Some((window, Part::Button(pressed)))
        {
            return;
        }
        record!(self, "decoration_button", "window" => window, "button" => format!("{pressed:?}"));
        record_context!(self, format!("decoration button {pressed:?}"));
        self.dismiss_popups(window);
        match pressed {
            // What mod+C does, for this window.
            Button::Close => {
                if let Some(managed) = self.windows.by_id(window) {
                    self.request_close(&managed.window.clone());
                }
            }
            Button::Minimize => self.minimize_window(window),
            // Toggles the top-zone snap (maximize).
            Button::Maximize => self.toggle_maximized(window),
        }
    }

    #[cfg_attr(not(feature = "debug-record"), expect(dead_code))]
    fn window_of(&self, toplevel: &ToplevelSurface) -> Option<WindowId> {
        self.windows.by_surface(toplevel.wl_surface()).map(|m| m.id)
    }

    /// The client negotiated xdg-decoration, or destroyed its decoration object.
    pub(crate) fn set_server_side(&mut self, toplevel: &ToplevelSurface, server_side: bool) {
        let Some(id) = self.windows.by_surface(toplevel.wl_surface()).map(|m| m.id) else {
            return;
        };
        if server_side {
            tracing::debug!(window = id.0, "decorations negotiated: server_side");
        } else {
            tracing::debug!(
                window = id.0,
                "decoration object destroyed: client-side again"
            );
        }
        self.windows.set_server_side(id, server_side);
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.set_server_side(id, server_side);
        }
        if toplevel.is_initial_configure_sent() {
            self.windows.reply_due(id);
            self.arrange();
        }
    }
}

impl XdgDecorationHandler for Sash {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        record!(self, "decoration_mode", "window" => self.window_of(&toplevel), "requested" => "none");
        self.set_server_side(&toplevel, true);
    }

    /// Every request is answered server_side, also one for client_side (logged and
    /// recorded).
    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        if mode == DecorationMode::ClientSide {
            let window = self
                .windows
                .by_surface(toplevel.wl_surface())
                .map(|m| m.id.0);
            tracing::info!(
                ?window,
                "client asked for client-side decorations; answered server_side"
            );
        }
        record!(
            self,
            "decoration_mode",
            "window" => self.window_of(&toplevel),
            "requested" => format!("{mode:?}"),
        );
        self.set_server_side(&toplevel, true);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        record!(self, "decoration_mode", "window" => self.window_of(&toplevel), "requested" => "unset");
        self.set_server_side(&toplevel, true);
    }
}

crate::limits::counted_global!(ZxdgDecorationManagerV1: XdgDecorationManagerGlobalData => XdgDecorationState);
delegate_dispatch!(Sash: [ZxdgDecorationManagerV1: ()] => XdgDecorationState);

/// Smithay tells the compositor nothing when a client destroys its decoration object;
/// the client then draws its own decorations again, so sash-wm notes it here and lets
/// Smithay handle the request.
impl Dispatch<ZxdgToplevelDecorationV1, ToplevelSurface> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        data: &ToplevelSurface,
        display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let destroy = matches!(request, zxdg_toplevel_decoration_v1::Request::Destroy);
        <XdgDecorationState as Dispatch<ZxdgToplevelDecorationV1, ToplevelSurface, Self>>::request(
            state, client, resource, request, data, display, data_init,
        );
        if destroy {
            data.with_pending_state(|pending| pending.decoration_mode = None);
            state.set_server_side(data, false);
        }
    }

    fn destroyed(
        state: &mut Self,
        client: ClientId,
        resource: &ZxdgToplevelDecorationV1,
        data: &ToplevelSurface,
    ) {
        <XdgDecorationState as Dispatch<ZxdgToplevelDecorationV1, ToplevelSurface, Self>>::destroyed(
            state, client, resource, data,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_icons_cover_every_edge_and_corner() {
        let e = |l, t, r, b| Edges {
            left: l,
            right: r,
            top: t,
            bottom: b,
        };
        assert_eq!(
            resize_icon(e(true, true, false, false)),
            CursorIcon::NwResize
        );
        assert_eq!(
            resize_icon(e(false, true, true, false)),
            CursorIcon::NeResize
        );
        assert_eq!(
            resize_icon(e(true, false, false, true)),
            CursorIcon::SwResize
        );
        assert_eq!(
            resize_icon(e(false, false, true, true)),
            CursorIcon::SeResize
        );
        assert_eq!(
            resize_icon(e(true, false, false, false)),
            CursorIcon::WResize
        );
        assert_eq!(
            resize_icon(e(false, false, true, false)),
            CursorIcon::EResize
        );
        assert_eq!(
            resize_icon(e(false, true, false, false)),
            CursorIcon::NResize
        );
        assert_eq!(
            resize_icon(e(false, false, false, true)),
            CursorIcon::SResize
        );
    }

    const OUTER: Rect = Rect::new(0, 0, 300, 160);

    fn look(focused: bool) -> Look {
        Look {
            focused,
            rounded: true,
            dim: true,
            ..Look::default()
        }
    }

    /// A focus cross-fade (owner, 2026-12-10): the exact tokens at both ends, mixed in
    /// between; the dim thins out as the window gains focus.
    #[test]
    fn focus_cross_fade_mixes_the_two_looks() {
        let t = &Theme::DARK;
        for (amount, focused) in [(Some(255), false), (Some(0), true)] {
            let ends = pieces(
                t,
                OUTER,
                Decoration::FULL,
                Look {
                    focus: amount,
                    ..look(focused)
                },
            );
            let plain = pieces(t, OUTER, Decoration::FULL, look(!focused));
            assert_eq!(ends, plain, "an end of the fade is the plain look");
        }
        let half = pieces(
            t,
            OUTER,
            Decoration::FULL,
            Look {
                focus: Some(128),
                ..look(true)
            },
        );
        let Piece::ShapeFill(_, dim) = half[0] else {
            panic!("the dim first: {half:?}");
        };
        assert_eq!(dim.rgb, t.dim.rgb);
        assert!(dim.alpha > 0 && dim.alpha < t.dim.alpha, "{dim:?}");
        let Piece::ShapeFill(_, bar) = half[1] else {
            panic!("the bar second: {half:?}");
        };
        let between = |x: u8, a: u8, b: u8| x >= a.min(b) && x <= a.max(b);
        let (a, b) = (t.bar(false), t.bar(true));
        assert!(bar != a && bar != b, "{bar:?}");
        assert!(between(bar.r(), a.r(), b.r()) && between(bar.g(), a.g(), b.g()));
        assert!(between(bar.b(), a.b(), b.b()));
    }

    /// Bottom to top: the dim (unfocused only), the bar, glyphs, the outline.
    #[test]
    fn pieces_in_order_from_the_theme() {
        let t = &Theme::DARK;
        let focused = pieces(t, OUTER, Decoration::FULL, look(true));
        assert!(matches!(focused[0], Piece::ShapeFill(_, c) if c == t.chrome));
        let ring = sash_theme::over(t.outline_focused, t.chrome);
        assert!(matches!(focused.last(), Some(Piece::Ring(Edges::ALL, c)) if *c == ring));
        let glyphs: Vec<Color> = focused
            .iter()
            .filter_map(|p| match p {
                Piece::Glyph(_, _, ink) => Some(*ink),
                _ => None,
            })
            .collect();
        assert_eq!(glyphs, [t.text, t.text, t.text]);
        let unfocused = pieces(t, OUTER, Decoration::FULL, look(false));
        let inner = Decoration::FULL.inner(OUTER);
        assert_eq!(
            unfocused[0],
            Piece::ShapeFill(inner, t.dim),
            "the dim first"
        );
        assert!(matches!(unfocused[1], Piece::ShapeFill(_, c) if c == t.unfocused_bar));
        let ring = sash_theme::over(t.outline, t.unfocused_bar);
        assert!(matches!(unfocused.last(), Some(Piece::Ring(_, c)) if *c == ring));
        assert!(
            unfocused
                .iter()
                .any(|p| matches!(p, Piece::Glyph(_, _, c) if *c == t.secondary))
        );
    }

    /// The bar reaches under the outline (the outline is drawn on it) and never under the
    /// client; the dim is the client area exactly.
    #[test]
    fn the_bar_band_and_the_dim() {
        let t = &Theme::LIGHT;
        let p = pieces(t, OUTER, Decoration::FULL, look(false));
        assert_eq!(p[0], Piece::ShapeFill(Rect::new(1, 35, 298, 124), t.dim));
        assert_eq!(
            p[1],
            Piece::ShapeFill(Rect::new(0, 0, 300, 35), t.unfocused_bar)
        );
        let off = Look {
            dim: false,
            ..look(false)
        };
        assert!(!pieces(t, OUTER, Decoration::FULL, off).contains(&p[0]));
    }

    #[test]
    fn hover_squares_and_hovered_glyphs() {
        let t = &Theme::DARK;
        for (button, square) in [
            (Button::Close, t.close_hover),
            (Button::Maximize, t.overlay(Overlay::Strong)),
            (Button::Minimize, t.overlay(Overlay::Strong)),
        ] {
            for focused in [true, false] {
                let p = pieces(
                    t,
                    OUTER,
                    Decoration::FULL,
                    Look {
                        hover: Some(button),
                        ..look(focused)
                    },
                );
                let area = Decoration::FULL.button_rect(OUTER, button).unwrap();
                assert!(p.contains(&Piece::Square(area, square)), "{button:?}");
                // The hovered glyph is the text token (secondary fails 3:1 on red).
                assert!(
                    p.iter()
                        .any(|q| matches!(q, Piece::Glyph(_, a, c) if *a == area && *c == t.text))
                );
            }
        }
        let max = pieces(
            t,
            OUTER,
            Decoration::FULL,
            Look {
                maximized: true,
                ..look(true)
            },
        );
        assert!(
            max.iter()
                .any(|p| matches!(p, Piece::Glyph(Glyph::Restore, ..)))
        );
    }

    #[test]
    fn tiles_get_the_outline_and_fullscreen_nothing() {
        let t = &Theme::DARK;
        let square = Look {
            rounded: false,
            ..look(true)
        };
        let border = pieces(t, OUTER, Decoration::BORDER, square);
        assert_eq!(border.len(), 4);
        assert!(
            border
                .iter()
                .all(|p| matches!(p, Piece::Outline(_, _, c, _) if *c == sash_theme::over(t.outline_focused, t.chrome)))
        );
        assert!(pieces(t, OUTER, Decoration::NONE, look(false)).is_empty());
        // Scale S1: at 2 each strip is two pixels; only the outer one is the outline, the
        // inner one the bar's tone.
        let frame = crate::layout::gaps::Frame::plain(OUTER, 2.0);
        for p in &border {
            let Piece::Outline(rect, side, c, under) = *p else {
                unreachable!()
            };
            assert_eq!(under, t.bar(true));
            assert_ne!(under, c);
            let strip = frame.map(rect);
            let thin = outer_pixel(strip, side);
            let (across, thin_across) = match side {
                Outer::Top | Outer::Bottom => (strip.size.h, thin.size.h),
                Outer::Left | Outer::Right => (strip.size.w, thin.size.w),
            };
            assert_eq!((across, thin_across), (2, 1), "{side:?}");
            let outside = match side {
                Outer::Top => thin.loc.y == strip.loc.y,
                Outer::Bottom => thin.loc.y == strip.loc.y + 1,
                Outer::Left => thin.loc.x == strip.loc.x,
                Outer::Right => thin.loc.x == strip.loc.x + 1,
            };
            assert!(outside, "{side:?}");
        }
        // At 1 the strip is the outline.
        let one = crate::layout::gaps::Frame::plain(OUTER, 1.0);
        for p in &border {
            let Piece::Outline(rect, side, ..) = *p else {
                unreachable!()
            };
            assert_eq!(outer_pixel(one.map(rect), side), one.map(rect));
        }
        // A window too small for its glyphs still draws its bar, without glyphs.
        let tiny = pieces(t, Rect::new(0, 0, 10, 40), Decoration::FULL, square);
        assert!(
            tiny.iter()
                .all(|p| matches!(p, Piece::Fill(..) | Piece::Outline(..)))
        );
    }
}
