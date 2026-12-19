// SPDX-License-Identifier: Apache-2.0

//! Background blur, the glass of the first-party panels (owner, 2026-12-12, "Panels
//! from the mockups"; docs/design.md, "PANELS": blur 55, saturation 135%, owner
//! 2026-12-15).
//!
//! A privileged client (the shell, Settings) names one rounded rectangle of a surface
//! (sash_blur_v1). While drawing, the surface's elements are followed by a blur slot;
//! once the frame's elements are known, each slot gets what is drawn below it, inside
//! its rectangle plus a margin, rendered offscreen, blurred by a few down- and
//! up-sampling passes (dual Kawase) and drawn through the rounded shape at half
//! resolution. The client's translucent tint goes on top.
//!
//! The result is cached per surface: it is drawn again only when something below it
//! changed (an element's id, commit, place or opacity in the area), so a still desktop
//! still costs no frames and no passes.

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, ContextId, Frame, Offscreen, Renderer,
            element::{
                Element, Id, Kind, RenderElement, UnderlyingStorage, texture::TextureRenderElement,
            },
            gles::{
                GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform,
                UniformName, UniformType,
            },
            utils::{CommitCounter, DamageSet, OpaqueRegions, draw_render_elements},
        },
    },
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        backend::ObjectId, protocol::wl_surface::WlSurface,
    },
    utils::{Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::compositor,
};

use crate::{
    layout::shape::Shape,
    render::OutputElement,
    rounded::MaskedSurface,
    sash_protocols::blur::sash_blur_v1::{self, SashBlurV1},
    state::Sash,
};

/// The blur's default standard deviation in logical pixels (docs/design.md, "PANELS":
/// the mockups' CSS blur(55px)); the setting glass.blur changes it.
pub const BLUR: f32 = 55.0;
/// Saturation of what shows through (135%; owner, 2026-12-15, was 110%).
pub const SATURATION: f32 = 1.35;
/// How far around the rectangle the content below is drawn, in standard deviations:
/// the passes read that far, so the edges blur like the middle.
const MARGIN_SIGMAS: f32 = 2.0;
/// Down-sampling passes: each halves the size; the last level is at most this deep.
const MAX_LEVELS: usize = 6;

/// A surface's blur region: surface-local logical rectangle and corner radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub rect: Rectangle<i32, Logical>,
    pub radius: f32,
}

type Stored = RefCell<Option<Region>>;

/// The region a client set on `surface`, if any.
pub fn region_of(surface: &WlSurface) -> Option<Region> {
    compositor::with_states(surface, |states| {
        states.data_map.get::<Stored>().and_then(|r| *r.borrow())
    })
}

pub(crate) fn set_region(surface: &WlSurface, region: Option<Region>) {
    compositor::with_states(surface, |states| {
        states.data_map.insert_if_missing(Stored::default);
        if let Some(stored) = states.data_map.get::<Stored>() {
            *stored.borrow_mut() = region;
        }
    });
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashBlurV1, ()>(1, ());
}

impl GlobalDispatch<SashBlurV1, ()> for Sash {
    fn bind(
        _state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashBlurV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::first_party(&client)
    }
}

impl Dispatch<SashBlurV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        _resource: &SashBlurV1,
        request: sash_blur_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            sash_blur_v1::Request::Destroy => {}
            sash_blur_v1::Request::SetRegion {
                surface,
                x,
                y,
                width,
                height,
                radius,
            } => {
                let region = (width > 0 && height > 0).then(|| Region {
                    rect: Rectangle::new((x, y).into(), (width, height).into()),
                    // At most half the shorter side, like every shape.
                    radius: (radius.min(4096) as f32).min(width.min(height) as f32 / 2.0),
                });
                set_region(&surface, region);
                state.request_redraw();
            }
        }
    }
}

/// Where a slot blurs: its owner (the surface, for the cache), its shape in output
/// pixels, and the opacity of the owner while it fades in.
pub struct Request {
    owner: ObjectId,
    shape: Shape,
    alpha: f32,
}

/// A blur under a surface's elements: empty until `fill` draws it.
pub struct Slot {
    id: Id,
    commit: CommitCounter,
    request: Option<Request>,
    inner: Option<MaskedSurface>,
    at: Rectangle<i32, Physical>,
}

impl Slot {
    /// A slot for `surface`'s region drawn with its buffer at `origin` (global
    /// logical), at `scale`; None if it set none or glass is off.
    pub fn for_surface(
        state: &Sash,
        surface: &WlSurface,
        origin: Point<f64, Logical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Option<Self> {
        let region = region_of(surface)?;
        let radii = [region.radius * scale.x as f32; 4];
        let shape = if origin.x.fract() == 0.0 && origin.y.fract() == 0.0 {
            // At rest: the edges go through the output's pinned map, like the
            // surface drawn over the glass, so the two never sit a pixel apart.
            let px = state.px(scale.x);
            let (x, y) = (
                origin.x as i32 + region.rect.loc.x,
                origin.y as i32 + region.rect.loc.y,
            );
            let (x0, y0) = (px.x(x), px.y(y));
            let (x1, y1) = (px.x(x + region.rect.size.w), px.y(y + region.rect.size.h));
            Shape {
                x: x0 as f32,
                y: y0 as f32,
                w: (x1 - x0) as f32,
                h: (y1 - y0) as f32,
                radii,
            }
        } else {
            let rect = region.rect.to_f64();
            Shape {
                x: ((origin.x + rect.loc.x) * scale.x).round() as f32,
                y: ((origin.y + rect.loc.y) * scale.y).round() as f32,
                w: (rect.size.w * scale.x).round() as f32,
                h: (rect.size.h * scale.y).round() as f32,
                radii,
            }
        };
        Self::with_shape(state, surface, shape, alpha)
    }

    /// A slot over `shape` (output pixels) for `surface`, if it set a region (a
    /// decorated window: the window's whole shape, its bar included).
    pub fn with_shape(state: &Sash, surface: &WlSurface, shape: Shape, alpha: f32) -> Option<Self> {
        region_of(surface)?;
        if !state.glass_enabled() || shape.w < 1.0 || shape.h < 1.0 {
            return None;
        }
        Some(Self {
            id: Id::new(),
            commit: CommitCounter::default(),
            request: Some(Request {
                owner: surface.id(),
                shape,
                alpha,
            }),
            inner: None,
            at: Rectangle::default(),
        })
    }
}

impl Element for Slot {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.inner.as_ref().map(|i| i.src()).unwrap_or_default()
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.at
    }

    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        if commit == Some(self.commit) {
            DamageSet::default()
        } else {
            DamageSet::from_slice(&[Rectangle::from_size(self.at.size)])
        }
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        OpaqueRegions::default()
    }

    fn alpha(&self) -> f32 {
        1.0
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for Slot {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        match &self.inner {
            Some(inner) => inner.draw(frame, src, dst, damage, opaque_regions),
            None => Ok(()),
        }
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

/// One surface's blur, kept between frames.
struct Entry {
    key: u64,
    id: Id,
    commit: CommitCounter,
    /// Level 0 is half the drawn area; each next level half the one before; the
    /// last texture is the result: the shape's bounds at half size, saturated.
    levels: Vec<(GlesTexture, Size<i32, BufferCoords>)>,
    /// The drawn area (the shape's bounds plus the margin, inside the output).
    area: Rectangle<i32, Physical>,
    /// The shape's bounds.
    bounds: Rectangle<i32, Physical>,
    seen: bool,
}

/// The cache of every blurred surface, and the scratch the content below is drawn
/// into (output-sized, one per GL context).
#[derive(Default)]
pub struct Cache {
    entries: HashMap<ObjectId, Entry>,
    scratch: Option<(GlesTexture, Size<i32, BufferCoords>, ContextId<GlesTexture>)>,
    /// Passes drawn since startup (tests: a still desktop draws none).
    pub passes: u64,
}

#[cfg(test)]
impl Cache {
    /// Tests: every kept blur is drawn again next frame (as when something moves
    /// below it), its textures reused.
    pub fn invalidate(&mut self) {
        for entry in self.entries.values_mut() {
            entry.key = 0;
        }
    }
}

/// The compiled programs of one GL context.
#[derive(Clone)]
struct Programs {
    down: GlesTexProgram,
    up: GlesTexProgram,
}

const PRECISION: &str = r#"
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
"#;

fn source(body: &str) -> String {
    format!(
        r#"#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
{PRECISION}
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
varying vec2 v_coords;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif
uniform vec2 texel;
uniform float offset;
uniform float saturation;
void main() {{
    vec2 uv = v_coords;
{body}
    float grey = dot(sum.rgb, vec3(0.2126, 0.7152, 0.0722));
    sum.rgb = mix(vec3(grey) * sum.a, sum.rgb, saturation);
    gl_FragColor = sum * alpha;
}}
"#
    )
}

/// Dual Kawase down-sampling: the centre and four diagonal taps.
const DOWN: &str = r#"
    vec2 o = texel * offset;
    vec4 sum = texture2D(tex, uv) * 4.0;
    sum += texture2D(tex, uv - o);
    sum += texture2D(tex, uv + o);
    sum += texture2D(tex, uv + vec2(o.x, -o.y));
    sum += texture2D(tex, uv - vec2(o.x, -o.y));
    sum = sum / 8.0;
"#;

/// Dual Kawase up-sampling: eight taps around the point.
const UP: &str = r#"
    vec2 o = texel * offset * 0.5;
    vec4 sum = texture2D(tex, uv + vec2(-o.x * 2.0, 0.0));
    sum += texture2D(tex, uv + vec2(-o.x, o.y)) * 2.0;
    sum += texture2D(tex, uv + vec2(0.0, o.y * 2.0));
    sum += texture2D(tex, uv + vec2(o.x, o.y)) * 2.0;
    sum += texture2D(tex, uv + vec2(o.x * 2.0, 0.0));
    sum += texture2D(tex, uv + vec2(o.x, -o.y)) * 2.0;
    sum += texture2D(tex, uv + vec2(0.0, -o.y * 2.0));
    sum += texture2D(tex, uv + vec2(-o.x, -o.y)) * 2.0;
    sum = sum / 12.0;
"#;

fn programs(renderer: &mut GlesRenderer) -> Option<Programs> {
    #[derive(Clone)]
    struct Compiled(Option<Programs>);
    if let Some(Compiled(programs)) = renderer.egl_context().user_data().get::<Compiled>() {
        return programs.clone();
    }
    let uniforms = [
        UniformName::new("texel", UniformType::_2f),
        UniformName::new("offset", UniformType::_1f),
        UniformName::new("saturation", UniformType::_1f),
    ];
    let compiled = (|| -> Result<Programs, GlesError> {
        Ok(Programs {
            down: renderer.compile_custom_texture_shader(source(DOWN), &uniforms)?,
            up: renderer.compile_custom_texture_shader(source(UP), &uniforms)?,
        })
    })()
    .inspect_err(|err| tracing::warn!(%err, "blur shaders did not compile: no blur"))
    .ok();
    renderer
        .egl_context()
        .user_data()
        .insert_if_missing(|| Compiled(compiled.clone()));
    compiled
}

#[cfg(test)]
thread_local! {
    /// Tests only: forces the levels and offset (the fit's measurement).
    pub static PASSES_FOR_TESTS: std::cell::Cell<Option<(usize, f32)>> =
        const { std::cell::Cell::new(None) };
}

/// The passes for a standard deviation of `sigma` output pixels: the number of
/// down-sampling levels and the tap offset (measured by `gpu_blur_fit` in tests/gpu.rs:
/// the spread of a step follows this up to about 55; past about 60 the kernel's tail
/// spreads further while the step's 16 to 84% width stays near 60, so 89 is a
/// stronger blur but not a Gaussian of 89).
pub fn passes_for(sigma: f32) -> (usize, f32) {
    #[cfg(test)]
    if let Some(forced) = PASSES_FOR_TESTS.with(std::cell::Cell::get) {
        return forced;
    }
    // Each level doubles the reach; the offset tunes within a level. Fitted so the
    // spread of a thin line matches sigma (tests/gpu.rs measures it).
    let mut levels = 1;
    while levels < MAX_LEVELS && sigma > 1.6 * (1u32 << levels) as f32 {
        levels += 1;
    }
    let offset = (sigma / (0.8 * (1u32 << levels) as f32)).clamp(1.0, 4.0);
    (levels, offset)
}

/// Fills every blur slot of `elements` (front to back), bottom first so a blur sees
/// the blurs below it.
pub fn fill(
    state: &Sash,
    renderer: &mut GlesRenderer,
    elements: &mut [OutputElement],
    scale: Scale<f64>,
) {
    let slots: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, OutputElement::Blur(_)))
        .map(|(i, _)| i)
        .collect();
    let mut cache = state.blur.borrow_mut();
    for entry in cache.entries.values_mut() {
        entry.seen = false;
    }
    if !slots.is_empty()
        && let (Some(programs), Some(size)) = (
            programs(renderer),
            // The upright size (Orientation): the passes draw in the layout's orientation.
            state
                .output
                .as_ref()
                .filter(|o| o.current_mode().is_some())
                .map(crate::output::physical_size),
        )
    {
        let sigma = state.blur_strength() * scale.x as f32;
        for &i in slots.iter().rev() {
            let (head, below) = elements.split_at_mut(i + 1);
            let OutputElement::Blur(slot) = &mut head[i] else {
                continue;
            };
            if let Err(err) = fill_slot(
                &mut cache, renderer, &programs, slot, below, scale, size, sigma,
            ) {
                tracing::debug!(%err, "a blur pass failed: drawn without blur");
            }
        }
    }
    cache.entries.retain(|_, e| e.seen);
}

#[allow(clippy::too_many_arguments)]
fn fill_slot(
    cache: &mut Cache,
    renderer: &mut GlesRenderer,
    programs: &Programs,
    slot: &mut Slot,
    below: &[OutputElement],
    scale: Scale<f64>,
    output: Size<i32, Physical>,
    sigma: f32,
) -> Result<(), GlesError> {
    let Some(request) = slot.request.take() else {
        return Ok(());
    };
    let shape = request.shape;
    let bounds = Rectangle::<i32, Physical>::new(
        (shape.x.floor() as i32, shape.y.floor() as i32).into(),
        (shape.w.ceil() as i32, shape.h.ceil() as i32).into(),
    );
    let margin = (sigma * MARGIN_SIGMAS).ceil() as i32;
    let Some(area) = Rectangle::new(
        bounds.loc - Point::from((margin, margin)),
        bounds.size + Size::from((2 * margin, 2 * margin)),
    )
    .intersection(Rectangle::from_size(output)) else {
        return Ok(());
    };
    let (levels, offset) = passes_for(sigma);
    // What below shows in the area decides whether the blur changed.
    let key = {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let rect = |r: Rectangle<i32, Physical>| (r.loc.x, r.loc.y, r.size.w, r.size.h);
        (
            rect(area),
            rect(bounds),
            levels,
            offset.to_bits(),
            sigma.to_bits(),
            scale.x.to_bits(),
        )
            .hash(&mut hasher);
        for element in below {
            let geometry = element.geometry(scale);
            if geometry.overlaps(area) {
                element.id().hash(&mut hasher);
                element
                    .current_commit()
                    .distance(Some(CommitCounter::default()))
                    .hash(&mut hasher);
                rect(geometry).hash(&mut hasher);
                element.alpha().to_bits().hash(&mut hasher);
            }
        }
        hasher.finish()
    };
    let context = renderer.context_id();
    let fresh = match cache.entries.get(&request.owner) {
        Some(entry) => entry.key != key || entry.area != area,
        None => true,
    };
    if fresh {
        // The textures of the last time are drawn over when the sizes still fit.
        let old = cache
            .entries
            .get_mut(&request.owner)
            .filter(|e| e.area.size == area.size && e.bounds.size == bounds.size)
            .map(|e| std::mem::take(&mut e.levels))
            .unwrap_or_default();
        let job = Job {
            below,
            scale,
            output,
            area,
            bounds,
            levels,
            offset,
            context: &context,
        };
        draw_passes(cache, renderer, programs, &job, old).map(|levels| {
            let entry = cache
                .entries
                .entry(request.owner.clone())
                .or_insert_with(|| Entry {
                    key,
                    id: Id::new(),
                    commit: CommitCounter::default(),
                    levels: Vec::new(),
                    area,
                    bounds,
                    seen: true,
                });
            entry.key = key;
            entry.area = area;
            entry.bounds = bounds;
            entry.levels = levels;
            entry.commit.increment();
        })?;
    }
    let Some(entry) = cache.entries.get_mut(&request.owner) else {
        return Ok(());
    };
    entry.seen = true;
    let Some((texture, texture_size)) = entry.levels.last() else {
        return Ok(());
    };
    // The result covers the shape's bounds (in logical size: the element scales it).
    let size = Size::<i32, Logical>::from((
        (bounds.size.w as f64 / scale.x).round() as i32,
        (bounds.size.h as f64 / scale.y).round() as i32,
    ));
    let element = TextureRenderElement::from_static_texture(
        entry.id.clone(),
        context,
        bounds.loc.to_f64(),
        texture.clone(),
        1,
        Transform::Normal,
        (request.alpha < 1.0).then_some(request.alpha),
        // The whole texture (Smithay sizes an element by its src; from 0, as the mask
        // expects).
        Some(Rectangle::from_size(
            (texture_size.w as f64, texture_size.h as f64).into(),
        )),
        Some(size),
        None,
        Kind::Unspecified,
    );
    let mask = crate::rounded::programs(renderer).map(|p| (p.mask, shape));
    slot.inner = Some(MaskedSurface::scaled(
        element,
        bounds.loc,
        Scale::from(1.0),
        mask,
    ));
    slot.id = entry.id.clone();
    slot.commit = entry.commit;
    slot.at = bounds;
    Ok(())
}

/// One blur to draw.
struct Job<'a> {
    below: &'a [OutputElement],
    scale: Scale<f64>,
    output: Size<i32, Physical>,
    area: Rectangle<i32, Physical>,
    bounds: Rectangle<i32, Physical>,
    levels: usize,
    offset: f32,
    context: &'a ContextId<GlesTexture>,
}

type Levels = Vec<(GlesTexture, Size<i32, BufferCoords>)>;

/// Draws the content below into the scratch, then the passes; returns the levels
/// (drawn into `old` when its sizes fit).
fn draw_passes(
    cache: &mut Cache,
    renderer: &mut GlesRenderer,
    programs: &Programs,
    job: &Job<'_>,
    old: Levels,
) -> Result<Levels, GlesError> {
    let Job {
        below,
        scale,
        output,
        area,
        bounds,
        levels,
        offset,
        context,
    } = *job;
    let output_buffer = Size::<i32, BufferCoords>::from((output.w, output.h));
    let scratch_ok =
        matches!(&cache.scratch, Some((_, s, c)) if *s == output_buffer && c == context);
    if !scratch_ok {
        let texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, output_buffer)?;
        cache.scratch = Some((texture, output_buffer, context.clone()));
    }
    let Some((scratch, _, _)) = cache.scratch.as_mut() else {
        return Ok(Vec::new());
    };
    {
        let mut target = renderer.bind(scratch)?;
        let mut frame = renderer.render(&mut target, output, Transform::Normal)?;
        frame.clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[area])?;
        draw_render_elements::<GlesRenderer, _, OutputElement>(&mut frame, scale, below, &[area])?;
        // Same GL context as the frame that samples it: GL keeps the order.
        let _ = frame.finish()?;
    }
    let scratch = scratch.clone();
    // The levels: half the area, then half again.
    let mut sizes = Vec::new();
    let mut size = Size::<i32, BufferCoords>::from(((area.size.w + 1) / 2, (area.size.h + 1) / 2));
    for _ in 0..levels {
        sizes.push(size);
        size = Size::from((((size.w + 1) / 2).max(1), ((size.h + 1) / 2).max(1)));
    }
    let result_size =
        Size::<i32, BufferCoords>::from(((bounds.size.w + 1) / 2, (bounds.size.h + 1) / 2));
    sizes.push(result_size);
    let mut textures = if old.iter().map(|(_, s)| *s).eq(sizes.iter().copied()) {
        old
    } else {
        let mut textures = Vec::with_capacity(levels);
        for size in &sizes {
            let texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, *size)?;
            textures.push((texture, *size));
        }
        textures
    };
    let pass = |renderer: &mut GlesRenderer,
                from: &GlesTexture,
                from_size: Size<i32, BufferCoords>,
                src: Rectangle<f64, BufferCoords>,
                to: &mut GlesTexture,
                to_size: Size<i32, BufferCoords>,
                program: &GlesTexProgram,
                saturation: f32,
                tap: f32|
     -> Result<(), GlesError> {
        let size = Size::<i32, Physical>::from((to_size.w, to_size.h));
        let mut target = renderer.bind(to)?;
        let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
        let dest = Rectangle::from_size(size);
        frame.clear(Color32F::new(0.0, 0.0, 0.0, 0.0), &[dest])?;
        frame.render_texture_from_to(
            from,
            src,
            dest,
            &[dest],
            &[],
            Transform::Normal,
            1.0,
            Some(program),
            &[
                Uniform::new(
                    "texel",
                    [1.0 / from_size.w as f32, 1.0 / from_size.h as f32],
                ),
                Uniform::new("offset", tap),
                Uniform::new("saturation", saturation),
            ],
        )?;
        // Same GL context as the frame that samples it: GL keeps the order.
        let _ = frame.finish()?;
        Ok(())
    };
    // Down: the scratch's area into level 0, then each level into the next.
    let area_src = Rectangle::<f64, BufferCoords>::new(
        (area.loc.x as f64, area.loc.y as f64).into(),
        (area.size.w as f64, area.size.h as f64).into(),
    );
    {
        let (to, to_size) = &mut textures[0];
        pass(
            renderer,
            &scratch,
            output_buffer,
            area_src,
            to,
            *to_size,
            &programs.down,
            1.0,
            offset,
        )?;
    }
    for i in 1..levels {
        let (from, from_size) = textures[i - 1].clone();
        let (to, to_size) = &mut textures[i];
        let src = Rectangle::from_size((from_size.w as f64, from_size.h as f64).into());
        pass(
            renderer,
            &from,
            from_size,
            src,
            to,
            *to_size,
            &programs.down,
            1.0,
            offset,
        )?;
    }
    // Up: each level into the one above; the last pass adds the saturation.
    for i in (1..levels).rev() {
        let (from, from_size) = textures[i].clone();
        let (to, to_size) = &mut textures[i - 1];
        let src = Rectangle::from_size((from_size.w as f64, from_size.h as f64).into());
        pass(
            renderer,
            &from,
            from_size,
            src,
            to,
            *to_size,
            &programs.up,
            1.0,
            offset,
        )?;
    }
    // The result: the shape's bounds out of level 0 (half the area), saturated; an
    // up pass with no offset only copies.
    {
        let (from, from_size) = textures[0].clone();
        let src = Rectangle::<f64, BufferCoords>::new(
            (
                (bounds.loc.x - area.loc.x) as f64 / 2.0,
                (bounds.loc.y - area.loc.y) as f64 / 2.0,
            )
                .into(),
            (bounds.size.w as f64 / 2.0, bounds.size.h as f64 / 2.0).into(),
        );
        let (to, to_size) = &mut textures[levels];
        pass(
            renderer,
            &from,
            from_size,
            src,
            to,
            *to_size,
            &programs.up,
            SATURATION,
            0.0,
        )?;
    }
    cache.passes += 1;
    Ok(textures)
}

impl Sash {
    /// Whether glass surfaces get their blur (the glass effect setting).
    pub fn glass_enabled(&self) -> bool {
        self.settings.values.glass
    }

    /// The blur's standard deviation in logical pixels (the blur strength setting).
    pub fn blur_strength(&self) -> f32 {
        self.settings.values.blur as f32
    }
}
