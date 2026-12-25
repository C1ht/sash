// SPDX-License-Identifier: Apache-2.0

//! What a glass panel has outside its edge (owner, 2026-12-24; docs/design.md, "THE EDGE
//! OF THE GLASS"): a hairline just outside its shape, a contact shadow and a soft shadow,
//! all black.
//!
//! The panels' surfaces end at their edge, so sash-wm draws this under them, for a
//! surface the shell asked it for (sash_blur_v1.set_shadow) that also has a blur region:
//! the shape is the blur's, so the edge follows the dock's slide, a menu's fade and the
//! scale by itself, and with the glass effect off there is none. Nothing about the
//! surface, its place, its input or the usable area changes.
//!
//! It is one shader element per surface, drawn straight above the blur (so no panel
//! blurs its own shadow) and only outside the shape (so the glass is never darker for
//! it). The element is kept from frame to frame and changes only when the shape or the
//! opacity does: a still panel is no damage and no frame. `Look::alpha` is the same maths
//! on the CPU, for the tests.

use std::cell::RefCell;

use sash_theme::{GLASS_CONTACT, GLASS_SOFT, GlassEdge};
use smithay::{
    backend::renderer::{
        ContextId, Renderer,
        element::Kind,
        gles::{
            GlesError, GlesPixelProgram, GlesRenderer, GlesTexture, Uniform, UniformName,
            UniformType, element::PixelShaderElement,
        },
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Physical, Point, Rectangle, Scale},
    wayland::compositor,
};

use crate::{layout::shape::Shape, rounded, state::Sash};

/// Samples of the shape's rows per pixel of shadow: the soft shadow's Gaussian is 27.5
/// wide, so a sample every 10 pixels or so is far below one step of 255.
const SAMPLES: usize = 16;
/// How far a shadow reaches, in standard deviations. Past it the soft shadow is under
/// half a step of 255 (25% of the 0.6% of a Gaussian beyond 2.5).
const REACH: f32 = 2.5;

type Asked = RefCell<bool>;

/// Whether the shell asked for the edge around `surface`'s glass.
pub(crate) fn asked(surface: &WlSurface) -> bool {
    compositor::with_states(surface, |states| {
        states.data_map.get::<Asked>().is_some_and(|a| *a.borrow())
    })
}

pub(crate) fn set(surface: &WlSurface, on: bool) {
    compositor::with_states(surface, |states| {
        states.data_map.insert_if_missing(Asked::default);
        if let Some(asked) = states.data_map.get::<Asked>() {
            *asked.borrow_mut() = on;
        }
    });
}

/// A blurred copy of the shape: how far it is moved down and its Gaussian, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cast {
    down: f32,
    sigma: f32,
}

impl Cast {
    /// CSS `box-shadow: 0 down blur`: the Gaussian's sigma is half the blur.
    fn new((down, blur): (i32, i32), scale: f32) -> Self {
        Self {
            down: down as f32 * scale,
            sigma: blur as f32 / 2.0 * scale,
        }
    }

    /// The pixels it reaches beyond the shape: to the sides, up and down.
    fn reach(self) -> (f32, f32, f32) {
        let r = self.sigma * REACH;
        (r, r - self.down, r + self.down)
    }

    /// How much of it lies on the point (`px`, `py`), 0 to 1: the shape's rows, each
    /// blurred along itself exactly (the error function), summed over a Gaussian of
    /// the distance to them.
    #[cfg(test)]
    fn on(self, shape: &Shape, px: f32, py: f32) -> f32 {
        let (hw, hh) = (shape.w / 2.0, shape.h / 2.0);
        let r = shape.radii[0];
        let (qx, qy) = (px - shape.x - hw, py - shape.y - hh - self.down);
        let s = self.sigma;
        let (low, high) = ((-hh).max(qy - 3.0 * s), hh.min(qy + 3.0 * s));
        if low >= high {
            return 0.0;
        }
        let step = (high - low) / SAMPLES as f32;
        let k = 1.0 / (s * std::f32::consts::SQRT_2);
        let mut sum = 0.0;
        for i in 0..SAMPLES {
            let y = low + (i as f32 + 0.5) * step;
            let c = (y.abs() - (hh - r)).max(0.0);
            let half = hw - r + (r * r - c * c).max(0.0).sqrt();
            let d = (qy - y) / s;
            sum += (-0.5 * d * d).exp() * 0.5 * (erf((qx + half) * k) - erf((qx - half) * k));
        }
        sum * step / (s * (2.0 * std::f32::consts::PI).sqrt())
    }
}

/// The error function (Abramowitz and Stegun 7.1.27; within 0.0005).
#[cfg(test)]
fn erf(x: f32) -> f32 {
    let a = x.abs();
    let t = 1.0 + a * (0.278393 + a * (0.230389 + a * (0.000972 + a * 0.078108)));
    let t = t * t;
    x.signum() * (1.0 - 1.0 / (t * t))
}

/// The edge around one shape at one scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub shape: Shape,
    /// The hairline's width in pixels.
    line: f32,
    soft: Cast,
    contact: Cast,
    /// The outer line's, the contact shadow's and the soft shadow's black, 0 to 1.
    black: [f32; 3],
}

impl Look {
    pub fn new(shape: Shape, edge: &GlassEdge, scale: f32) -> Self {
        Self {
            shape,
            line: scale.round().max(1.0),
            soft: Cast::new(GLASS_SOFT, scale),
            contact: Cast::new(GLASS_CONTACT, scale),
            black: [edge.outer, edge.contact, edge.soft].map(|c| c.rgba_f32()[3]),
        }
    }

    /// The pixels it can darken.
    fn bounds(&self) -> Rectangle<i32, Physical> {
        let line = (self.line, self.line, self.line);
        let (mut side, mut up, mut down) = line;
        for (s, u, d) in [self.soft.reach(), self.contact.reach()] {
            (side, up, down) = (side.max(s), up.max(u), down.max(d));
        }
        let s = &self.shape;
        let (x0, y0) = ((s.x - side).floor(), (s.y - up).floor());
        let (x1, y1) = ((s.x + s.w + side).ceil(), (s.y + s.h + down).ceil());
        Rectangle::new(
            (x0 as i32, y0 as i32).into(),
            ((x1 - x0) as i32, (y1 - y0) as i32).into(),
        )
    }

    /// How black the pixel whose centre is (`px`, `py`) gets, 0 to 1. The shader below
    /// computes the same.
    #[cfg(test)]
    pub fn alpha(&self, px: f32, py: f32) -> f32 {
        let d = self.shape.distance(px, py);
        let inside = (0.5 - d).clamp(0.0, 1.0);
        let outside = 1.0 - inside;
        let ring = (0.5 - (d - self.line)).clamp(0.0, 1.0) - inside;
        let contact = self.contact.on(&self.shape, px, py) * outside;
        let soft = self.soft.on(&self.shape, px, py) * outside;
        let [o, c, s] = self.black;
        1.0 - (1.0 - o * ring) * (1.0 - c * contact) * (1.0 - s * soft)
    }
}

fn source() -> String {
    format!(
        r#"{precision}
uniform vec2 size;
uniform float alpha;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
uniform vec2 extent;
uniform float line;
uniform vec2 soft;
uniform vec2 contact;
uniform vec3 black;
{sdf}
float erf(float x) {{
    float a = abs(x);
    float t = 1.0 + a * (0.278393 + a * (0.230389 + a * (0.000972 + a * 0.078108)));
    t = t * t;
    return sign(x) * (1.0 - 1.0 / (t * t));
}}

float cast_on(vec2 p, vec2 how) {{
    vec2 h = shape.zw * 0.5;
    float r = radii.x;
    vec2 q = p - (shape.xy + h) - vec2(0.0, how.x);
    float s = how.y;
    float low = max(-h.y, q.y - 3.0 * s);
    float high = min(h.y, q.y + 3.0 * s);
    if (low >= high) return 0.0;
    float gap = (high - low) / {samples}.0;
    float k = 1.0 / (s * 1.41421356);
    float sum = 0.0;
    for (int i = 0; i < {samples}; i++) {{
        float y = low + (float(i) + 0.5) * gap;
        float c = max(abs(y) - (h.y - r), 0.0);
        float across = h.x - r + sqrt(max(r * r - c * c, 0.0));
        float d = (q.y - y) / s;
        sum += exp(-0.5 * d * d) * 0.5 * (erf((q.x + across) * k) - erf((q.x - across) * k));
    }}
    return sum * gap / (s * 2.50662827);
}}

void main() {{
    vec2 p = v_coords * extent;
    float d = sdf(p);
    float inside = clamp(0.5 - d, 0.0, 1.0);
    float a = 0.0;
    if (inside < 1.0) {{
        float outside = 1.0 - inside;
        float ring = clamp(0.5 - (d - line), 0.0, 1.0) - inside;
        a = 1.0 - (1.0 - black.x * ring)
            * (1.0 - black.y * cast_on(p, contact) * outside)
            * (1.0 - black.z * cast_on(p, soft) * outside);
    }}
    vec4 c = vec4(0.0, 0.0, 0.0, a * alpha);
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        c = vec4(0.0, 0.2, 0.0, 0.2) + c * 0.8;
#endif
    gl_FragColor = c;
}}
"#,
        precision = rounded::PRECISION,
        sdf = rounded::SDF,
        samples = SAMPLES,
    )
}

/// The program of `renderer`'s GL context, compiled on first use and kept with it. None
/// if it does not compile: the panels then have no outer edge (logged once).
fn program(renderer: &mut GlesRenderer) -> Option<GlesPixelProgram> {
    #[derive(Clone)]
    struct Compiled(Option<GlesPixelProgram>);
    if let Some(Compiled(program)) = renderer.egl_context().user_data().get::<Compiled>() {
        return program.clone();
    }
    let compiled = compile(renderer)
        .inspect_err(|err| tracing::warn!(%err, "the glass shadow's shader did not compile"))
        .ok();
    renderer
        .egl_context()
        .user_data()
        .insert_if_missing(|| Compiled(compiled.clone()));
    compiled
}

fn compile(renderer: &mut GlesRenderer) -> Result<GlesPixelProgram, GlesError> {
    renderer.compile_custom_pixel_shader(
        source(),
        &[
            UniformName::new("shape", UniformType::_4f),
            UniformName::new("radii", UniformType::_4f),
            UniformName::new("extent", UniformType::_2f),
            UniformName::new("line", UniformType::_1f),
            UniformName::new("soft", UniformType::_2f),
            UniformName::new("contact", UniformType::_2f),
            UniformName::new("black", UniformType::_3f),
        ],
    )
}

/// The element of one surface as last drawn.
struct Kept {
    /// None: the launcher's last picture, closing (its surface is gone).
    surface: Option<WlSurface>,
    look: Look,
    scale: f64,
    alpha: f32,
    context: ContextId<GlesTexture>,
    element: PixelShaderElement,
}

/// The elements drawn, kept while their surface lives.
#[derive(Default)]
pub struct Cache(Vec<Kept>);

/// The edge under `surface`'s glass drawn with its buffer at `origin`, at opacity
/// `alpha`: None unless the shell asked for it and the surface is glass now.
pub fn element(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: &WlSurface,
    origin: Point<f64, Logical>,
    scale: Scale<f64>,
    alpha: f32,
) -> Option<PixelShaderElement> {
    let shape = shape_of(state, surface, origin, scale)?;
    for_shape(state, renderer, Some(surface), shape, scale, alpha)
}

/// The shape `element` goes around.
pub fn shape_of(
    state: &Sash,
    surface: &WlSurface,
    origin: Point<f64, Logical>,
    scale: Scale<f64>,
) -> Option<Shape> {
    if !asked(surface) {
        return None;
    }
    crate::blur::shape_of(state, surface, origin, scale)
}

/// The edge around `shape` (output pixels) for `surface` (None: the closing launcher).
pub fn for_shape(
    state: &Sash,
    renderer: &mut GlesRenderer,
    surface: Option<&WlSurface>,
    shape: Shape,
    scale: Scale<f64>,
    alpha: f32,
) -> Option<PixelShaderElement> {
    let output = state.windows.layout.output();
    let whole = (f64::from(output.w) * scale.x, f64::from(output.h) * scale.y);
    let alpha = alpha * shown(&shape, (whole.0 as f32, whole.1 as f32));
    if alpha <= 0.0 {
        return None;
    }
    let program = program(renderer)?;
    let context = renderer.context_id();
    let look = Look::new(shape, &state.theme().glass_edge(), scale.x as f32);
    let mut cache = state.glass_shadows.borrow_mut();
    cache
        .0
        .retain(|k| k.surface.as_ref().is_none_or(|s| s.is_alive()));
    let at = cache
        .0
        .iter()
        .position(|k| k.surface.as_ref() == surface && k.context == context);
    if let Some(k) = at.map(|i| &cache.0[i])
        && (k.look, k.scale, k.alpha) == (look, scale.x, alpha)
    {
        return Some(k.element.clone());
    }
    let old = at.map(|i| cache.0.swap_remove(i).element);
    let element = made(&program, old, &look, scale, alpha);
    cache.0.push(Kept {
        surface: surface.cloned(),
        look,
        scale: scale.x,
        alpha,
        context,
        element: element.clone(),
    });
    Some(element)
}

/// How much of the shape is on the output, 0 to 1: a dock sliding out over its edge takes
/// its shadow with it, and a hidden one leaves none along the edge.
fn shown(shape: &Shape, (w, h): (f32, f32)) -> f32 {
    let across = (shape.x + shape.w).min(w) - shape.x.max(0.0);
    let down = (shape.y + shape.h).min(h) - shape.y.max(0.0);
    let area = shape.w * shape.h;
    if area <= 0.0 {
        return 0.0;
    }
    (across.max(0.0) * down.max(0.0) / area).clamp(0.0, 1.0)
}

fn made(
    program: &GlesPixelProgram,
    reuse: Option<PixelShaderElement>,
    look: &Look,
    scale: Scale<f64>,
    alpha: f32,
) -> PixelShaderElement {
    // Smithay places the element in whole logical pixels: the ones around the bounds.
    let b = look.bounds().to_f64();
    let (x0, y0) = (
        (b.loc.x / scale.x).floor() as i32,
        (b.loc.y / scale.y).floor() as i32,
    );
    let (x1, y1) = (
        ((b.loc.x + b.size.w) / scale.x).ceil() as i32,
        ((b.loc.y + b.size.h) / scale.y).ceil() as i32,
    );
    let area = Rectangle::<i32, Logical>::new((x0, y0).into(), (x1 - x0, y1 - y0).into());
    let drawn: Rectangle<i32, Physical> = area.to_physical_precise_round(scale);
    let (dx, dy) = (drawn.loc.x as f32, drawn.loc.y as f32);
    let s = &look.shape;
    let uniforms = vec![
        Uniform::new("shape", [s.x - dx, s.y - dy, s.w, s.h]),
        Uniform::new("radii", s.radii),
        Uniform::new("extent", [drawn.size.w as f32, drawn.size.h as f32]),
        Uniform::new("line", look.line),
        Uniform::new("soft", [look.soft.down, look.soft.sigma]),
        Uniform::new("contact", [look.contact.down, look.contact.sigma]),
        Uniform::new("black", look.black.map(|b| b * alpha)),
    ];
    match reuse {
        Some(mut element) => {
            element.resize(area, None);
            element.update_uniforms(uniforms);
            element
        }
        None => PixelShaderElement::new(
            program.clone(),
            area,
            None,
            1.0,
            uniforms,
            Kind::Unspecified,
        ),
    }
}

#[cfg(test)]
mod tests {
    use sash_theme::Theme;

    use super::*;

    /// A panel of 400 x 200 at (200, 200) with corners of 34, at `scale`.
    fn look(scale: f32) -> Look {
        let shape = Shape {
            x: 200.0 * scale,
            y: 200.0 * scale,
            w: 400.0 * scale,
            h: 200.0 * scale,
            radii: [34.0 * scale; 4],
        };
        Look::new(shape, &Theme::DARK.glass_edge(), scale)
    }

    /// Worked out by hand from the CSS, not from the code. The soft shadow is a Gaussian
    /// of 27.5 around the panel 21 lower; the contact shadow one of 1 around it 1 lower.
    /// Half way along an edge the corners do not matter and it is one Gaussian's tail
    /// each way: the part of it within the panel, Q(distance / sigma).
    #[test]
    fn the_edge_and_the_shadows_are_the_css() {
        let look = look(1.0);
        // Just above the top edge (its pixel's centre is 0.5 above): soft Q(21.5 / 27.5) =
        // Q(0.782) = 0.2171, less the far edge Q(221.5 / 27.5) = 0: 25% x 0.2171 = 5.43%;
        // contact Q(1.5) = 0.0668 x 20% = 1.34%; the line 10%:
        // 1 - 0.9 x 0.9457 x 0.9866 = 16.03%.
        let top = look.alpha(400.5, 199.5);
        assert!((top - 0.1603).abs() < 0.002, "{top}");
        // The pixel above that: soft Q(22.5 / 27.5) = Q(0.818) = 0.2067 -> 5.17%, contact
        // Q(2.5) = 0.0062 -> 0.12%, no line: 5.28%.
        let above = look.alpha(400.5, 198.5);
        assert!((above - 0.0528).abs() < 0.002, "{above}");
        // Just below the bottom edge: soft 1 - Q(20.5 / 27.5) = 1 - Q(0.745) = 0.7720 ->
        // 19.30%, contact 1 - Q(0.5) = 0.6915 -> 13.83%, the line 10%:
        // 1 - 0.9 x 0.8070 x 0.8617 = 37.41%.
        let bottom = look.alpha(400.5, 400.5);
        assert!((bottom - 0.3741).abs() < 0.002, "{bottom}");
        // Inside, and far away: nothing.
        for (x, y) in [
            (400.5, 200.5),
            (200.5, 300.5),
            (400.5, 399.5),
            (300.0, 300.0),
        ] {
            assert_eq!(look.alpha(x, y), 0.0, "inside at {x}, {y}");
        }
        // 90 beyond the side is 3.27 sigma: Q = 0.0005, not a step of 255.
        assert!(look.alpha(110.0, 320.0) * 255.0 < 0.5);
    }

    /// At 1.5 the line is 2 pixels (1.5 rounded), the shadows grow by 1.5.
    #[test]
    fn at_one_and_a_half() {
        let look = look(1.5);
        // The left edge is x = 300; y = 487.5 is 187.5 below the top of 300 and 112.5
        // above the bottom of 600. The soft shadow spans 331.5 to 631.5 down (sigma
        // 41.25): Q(-156 / 41.25) - Q(144 / 41.25) = 0.9999 - 0.0002 = 0.9997 of the row's
        // Q(0.5 / 41.25) = 0.4952 -> 12.38%; contact Q(0.5 / 1.5) = 0.3694 -> 7.39%.
        // 1 - 0.9 x 0.8762 x 0.9261 = 26.97%.
        let first = look.alpha(299.5, 487.5);
        assert!((first - 0.2697).abs() < 0.002, "{first}");
        // The second pixel still has the line, Q(1.5 / 41.25) = 0.4855 -> 12.14%,
        // Q(1) = 0.1587 -> 3.17%: 1 - 0.9 x 0.8786 x 0.9683 = 23.43%.
        let second = look.alpha(298.5, 487.5);
        assert!((second - 0.2343).abs() < 0.002, "{second}");
        // The third has not: Q(2.5 / 41.25) = 0.4758 -> 11.90%, Q(1.667) = 0.0478 ->
        // 0.96%: 12.74%.
        let third = look.alpha(297.5, 487.5);
        assert!((third - 0.1274).abs() < 0.002, "{third}");
    }

    /// Everything it darkens is within the element drawn.
    #[test]
    fn the_bounds_hold_it() {
        for scale in [1.0, 1.5, 2.0] {
            let look = look(scale);
            let b = look.bounds();
            let (cx, cy) = (400.0 * scale, 300.0 * scale);
            let at = |x: i32, y: i32| look.alpha(x as f32 + 0.5, y as f32 + 0.5) * 255.0;
            assert!(at(b.loc.x - 1, cy as i32) < 0.5);
            assert!(at(b.loc.x + b.size.w, cy as i32) < 0.5);
            assert!(at(cx as i32, b.loc.y - 1) < 0.5);
            assert!(at(cx as i32, b.loc.y + b.size.h) < 0.5);
        }
    }

    /// A dock sliding out takes its shadow with it.
    #[test]
    fn a_panel_off_the_output_has_none() {
        let dock = |y: f32| Shape {
            x: 100.0,
            y,
            w: 400.0,
            h: 80.0,
            radii: [34.0; 4],
        };
        assert_eq!(shown(&dock(507.0), (800.0, 600.0)), 1.0);
        assert_eq!(shown(&dock(560.0), (800.0, 600.0)), 0.5);
        assert_eq!(shown(&dock(600.0), (800.0, 600.0)), 0.0);
        assert_eq!(shown(&dock(640.0), (800.0, 600.0)), 0.0);
    }
}
