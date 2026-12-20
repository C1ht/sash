// SPDX-License-Identifier: Apache-2.0

//! Window titles in the bars (M15, owner).
//!
//! A title comes from xdg_toplevel.set_title and is untrusted: it is held only as
//! sash-text's `ClientText` (no Debug or Display), never logged or recorded. app_id is
//! never used instead; a window without a title has an empty bar.
//!
//! Shaping is limited per window: a new title is shaped at most `SHAPINGS_PER_SECOND`
//! times a second (the rest are coalesced, the last title wins; a timer brings the last
//! one in), and only while a frame is drawn, so at most once per frame. A focus change
//! reshapes the shaped text at the other weight at once (it is the compositor's, not
//! the client's). Cutting to the bar's width (a live resize) reuses the shaped line
//! (`Line::fit`); glyphs come from sash-text's cache.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::{Duration, Instant},
};

use sash_text::{ClientText, Image, Line, Style, TextStack};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Physical, Rectangle, Scale, Transform},
    wayland::{
        compositor,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::{
    layout::{Rect, WindowId, decor::Decoration, gaps::Frame},
    state::Sash,
};

/// The weight of a focused window's title, and of an unfocused one's (owner, M18b: 500
/// and 400); the ink is the theme's (text focused, secondary not).
pub const FOCUSED_WEIGHT: u16 = sash_theme::BAR.title_weight_focused as u16;
pub const UNFOCUSED_WEIGHT: u16 = sash_theme::BAR.title_weight_unfocused as u16;
/// New titles shaped per second and window, at most.
pub const SHAPINGS_PER_SECOND: u32 = 20;
const SHAPING_INTERVAL: Duration = Duration::from_millis(1000 / SHAPINGS_PER_SECOND as u64);

/// The interface font size (the setting font.size), in logical pixels.
static FONT_PX: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(sash_text::UI_SIZE as u32);

/// Sets the title size from the setting font.size (13, 14 or 15).
pub fn set_font_px(px: u32) {
    FONT_PX.store(px, std::sync::atomic::Ordering::Relaxed);
}

/// The title size in logical pixels: the setting font.size (sash-text's UI size, 13,
/// by default). Debug builds only: SASH_DEBUG_FONT_PX (6 to 48) overrides it to
/// compare sizes by eye on hardware.
pub fn title_px() -> f32 {
    #[cfg(debug_assertions)]
    {
        static PX: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
        let px = PX.get_or_init(|| {
            let px = std::env::var("SASH_DEBUG_FONT_PX")
                .ok()?
                .parse::<f32>()
                .ok()
                .filter(|px| (6.0..=48.0).contains(px))?;
            tracing::info!(px, "SASH_DEBUG_FONT_PX: title size");
            Some(px)
        });
        if let Some(px) = *px {
            return px;
        }
    }
    FONT_PX.load(std::sync::atomic::Ordering::Relaxed) as f32
}

/// A title drawn in `ink` for the bar: `width` logical pixels at most (cut with an
/// ellipsis), at `scale`; with the cut line's width in logical pixels (what is centred).
/// Also what the golden tests draw.
pub fn draw(
    stack: &mut TextStack,
    line: &Line,
    ink: sash_theme::Color,
    width: i32,
    scale: f32,
) -> (Image, f32) {
    let line = line.fit(Some(width.max(0) as f32));
    (stack.draw(&line, scale, ink.rgba8()), line.width())
}

/// Shapes a title for the bar.
pub fn shape(stack: &mut TextStack, text: &ClientText, focused: bool) -> Line {
    let weight = if focused {
        FOCUSED_WEIGHT
    } else {
        UNFOCUSED_WEIGHT
    };
    stack.line(text, Style::new(title_px(), weight), None)
}

struct Shaped {
    generation: u64,
    focused: bool,
    line: Line,
}

/// What the bar shows: the image and where the line's box starts in it.
#[derive(Clone)]
pub struct Drawn {
    key: (u64, bool, i32, u32, sash_theme::Color),
    pub buffer: MemoryRenderBuffer,
    /// The image's size in physical pixels.
    pub size: (i32, i32),
    /// Physical pixels: where the line box's top-left corner is in the image.
    pub origin: (i32, i32),
    /// Logical width of the cut line and height of its box (for centring in the bar).
    pub line_width: f32,
    pub line_height: f32,
}

#[derive(Default)]
struct Title {
    text: ClientText,
    /// Bumped on every change from the client.
    generation: u64,
    /// The text that was last shaped (a focus change reshapes this one).
    shaped_text: ClientText,
    shaped: Option<Shaped>,
    /// When a new title was last shaped.
    last_new: Option<Instant>,
    /// When a new title last asked for a frame at once: a window that shows no title
    /// (tiled, its own decorations, a hidden workspace) is never shaped, so without
    /// this every title change asked for a frame (optimisation pass, 2026-12-20).
    last_asked: Option<Instant>,
    timer_armed: bool,
    drawn: Option<Drawn>,
}

/// Every window's title, the text stack, and counters for the tests.
#[derive(Default)]
pub struct Titles {
    map: RefCell<HashMap<WindowId, Title>>,
    stack: RefCell<TextStack>,
    /// Titles shaped (new text or a focus change) and drawn, since startup.
    pub shapings: Cell<u64>,
    pub draws: Cell<u64>,
}

impl Titles {
    /// A new title from the client. Returns when a frame should come to show it: now,
    /// or after the wait the rate limit asks for (None: a timer is already armed).
    fn set(&self, id: WindowId, text: ClientText, now: Instant) -> Option<Duration> {
        let mut map = self.map.borrow_mut();
        let title = map.entry(id).or_default();
        if title.text == text {
            return None;
        }
        title.text = text;
        title.generation += 1;
        let wait = [title.last_new, title.last_asked]
            .into_iter()
            .flatten()
            .map(|at| (at + SHAPING_INTERVAL).saturating_duration_since(now))
            .max()
            .unwrap_or(Duration::ZERO);
        if wait.is_zero() {
            title.last_asked = Some(now);
            return Some(Duration::ZERO);
        }
        if title.timer_armed {
            return None;
        }
        title.timer_armed = true;
        Some(wait)
    }

    fn timer_fired(&self, id: WindowId) {
        if let Some(title) = self.map.borrow_mut().get_mut(&id) {
            title.timer_armed = false;
            // The timer's frame counts as asked for (the next one waits its turn).
            title.last_asked = Some(Instant::now());
        }
    }

    /// Tests: a new title, as from the client (no timer).
    #[cfg(test)]
    pub fn set_for_tests(&self, id: WindowId, text: ClientText) {
        let mut map = self.map.borrow_mut();
        let title = map.entry(id).or_default();
        title.text = text;
        title.generation += 1;
    }

    /// Tests: whether the latest title from the client is the one shaped.
    #[cfg(test)]
    pub fn is_current(&self, id: WindowId) -> bool {
        self.map.borrow().get(&id).is_some_and(|t| {
            t.shaped
                .as_ref()
                .is_some_and(|s| s.generation == t.generation)
        })
    }

    /// The title size changed: every title is shaped and drawn again at the next frame.
    pub fn reshape_all(&self) {
        for title in self.map.borrow_mut().values_mut() {
            title.shaped = None;
            title.drawn = None;
            title.last_new = None;
        }
    }

    pub fn forget(&self, id: WindowId) {
        self.map.borrow_mut().remove(&id);
    }

    /// The title to draw for window `id` in a title area `width` logical pixels wide,
    /// at `scale`; None for an empty title or no room. Shapes and draws only when the
    /// title, the focus, the width or the scale changed.
    pub fn prepare(
        &self,
        id: WindowId,
        width: i32,
        focused: bool,
        ink: sash_theme::Color,
        scale: f32,
        now: Instant,
    ) -> Option<Drawn> {
        let mut map = self.map.borrow_mut();
        let title = map.get_mut(&id)?;
        if width <= 0 {
            return None;
        }
        let mut stack = self.stack.borrow_mut();
        let new_text = title
            .shaped
            .as_ref()
            .is_none_or(|s| s.generation != title.generation);
        let allowed = title.last_new.is_none_or(|at| now >= at + SHAPING_INTERVAL);
        if new_text && allowed {
            title.shaped_text = title.text.clone();
            title.last_new = Some(now);
            title.shaped = Some(Shaped {
                generation: title.generation,
                focused,
                line: shape(&mut stack, &title.shaped_text, focused),
            });
            self.shapings.set(self.shapings.get() + 1);
        } else if let Some(shaped) = title.shaped.as_mut().filter(|s| s.focused != focused) {
            shaped.focused = focused;
            shaped.line = shape(&mut stack, &title.shaped_text, focused);
            self.shapings.set(self.shapings.get() + 1);
        }
        let shaped = title.shaped.as_ref()?;
        if title.shaped_text.is_empty() {
            return None;
        }
        let key = (shaped.generation, focused, width, scale.to_bits(), ink);
        if title.drawn.as_ref().is_none_or(|d| d.key != key) {
            let (image, line_width) = draw(&mut stack, &shaped.line, ink, width, scale);
            self.draws.set(self.draws.get() + 1);
            if image.width == 0 || image.height == 0 {
                title.drawn = None;
                return None;
            }
            let buffer = MemoryRenderBuffer::from_slice(
                &image.pixels,
                Fourcc::Argb8888,
                (image.width as i32, image.height as i32),
                1,
                Transform::Normal,
                None,
            );
            title.drawn = Some(Drawn {
                key,
                buffer,
                size: (image.width as i32, image.height as i32),
                origin: (image.origin.0 as i32, image.origin.1 as i32),
                line_width,
                line_height: shaped.line.height(),
            });
        }
        title.drawn.clone()
    }
}

/// Where a title's line box (`width` x `height` logical pixels, the cut line) goes in
/// a bar at `bar` (physical pixels): centred both ways, on whole pixels.
pub fn title_box(
    (width, height): (f32, f32),
    bar: Rectangle<i32, Physical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let w = (f64::from(width) * scale).round() as i32;
    let h = (f64::from(height) * scale).round() as i32;
    let x = bar.loc.x + (bar.size.w - w).div_euclid(2);
    let y = bar.loc.y + (bar.size.h - h).div_euclid(2);
    Rectangle::new((x, y).into(), (w, h).into())
}

/// Where a title image laid out for `outer` goes on the bar of the rectangle drawn,
/// `drawn_outer` (with its `frame`): centred; None while the drawn bar is too narrow for
/// it (a window moving or closing: the image is not laid out again per frame).
pub fn place_title(
    drawn: &Drawn,
    outer: Rect,
    drawn_outer: Rect,
    decoration: Decoration,
    frame: &Frame,
) -> Option<Rectangle<i32, Physical>> {
    // A kept image (a closing window, a focus cross-fade) made at another scale (an
    // offscreen capture) is not drawn: it would have the wrong size.
    if f32::from_bits(drawn.key.3) != frame.scale as f32 {
        return None;
    }
    let bar = decoration.bar_rect(drawn_outer)?;
    if drawn_outer != outer {
        let room = decoration.title_rect(drawn_outer)?;
        if drawn.line_width > room.w as f32 {
            return None;
        }
    }
    let line = title_box(
        (drawn.line_width, drawn.line_height),
        frame.map(bar),
        frame.scale,
    );
    Some(Rectangle::new(
        (line.loc.x - drawn.origin.0, line.loc.y - drawn.origin.1).into(),
        drawn.size.into(),
    ))
}

impl Sash {
    /// The title of window `id` for its bar (shaped and drawn if needed) and the exact
    /// physical rectangle its image goes to; None without a bar, title or room.
    #[cfg(test)]
    pub fn bar_title(
        &self,
        id: WindowId,
        outer: Rect,
        decoration: Decoration,
        scale: Scale<f64>,
    ) -> Option<(Drawn, Rectangle<i32, Physical>)> {
        let frame = self.windows.layout.frame(id, self.px(scale.x))?;
        self.bar_title_in(id, outer, outer, decoration, &frame)
    }

    /// The title laid out for the layout's rectangle `outer`, placed on the bar of the
    /// rectangle drawn, `drawn` (with its `frame`). While a window moves the image is not
    /// laid out again for every in-between width (no shaping per frame): it is centred
    /// on the drawn bar, and left out while it does not fit there.
    pub fn bar_title_in(
        &self,
        id: WindowId,
        outer: Rect,
        drawn_outer: Rect,
        decoration: Decoration,
        frame: &Frame,
    ) -> Option<(Drawn, Rectangle<i32, Physical>)> {
        let scale = Scale::from(frame.scale);
        let area = decoration.title_rect(outer)?;
        let focused = self.windows.focused() == Some(id);
        let ink = self.theme().bar_ink(focused);
        let drawn =
            self.titles
                .prepare(id, area.w, focused, ink, scale.x as f32, Instant::now())?;
        let at = place_title(&drawn, outer, drawn_outer, decoration, frame)?;
        Some((drawn, at))
    }

    /// Tests (the harness draws nothing): what a frame does for the titles, for every
    /// window drawn.
    #[cfg(test)]
    pub fn draw_bar_titles(&self) {
        for visible in self.visible_windows() {
            let _ = self.bar_title(
                visible.id,
                visible.outer,
                visible.decoration,
                Scale::from(1.0),
            );
        }
    }

    /// xdg_toplevel.set_title: kept as client text; a frame comes when the rate limit
    /// allows. The title itself is never logged.
    pub fn title_changed(&mut self, toplevel: &ToplevelSurface) {
        let Some(id) = self.windows.by_surface(toplevel.wl_surface()).map(|m| m.id) else {
            return;
        };
        let text = compositor::with_states(toplevel.wl_surface(), |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|data| {
                    data.lock()
                        .ok()
                        .map(|d| ClientText::new(d.title.as_deref().unwrap_or("").as_bytes()))
                })
                .unwrap_or_default()
        });
        self.set_title_text(id, text);
    }

    /// Window `id`'s title is now `text` (an xdg title, or an X11 window's
    /// _NET_WM_NAME / WM_NAME): a frame comes when the rate limit allows.
    pub fn set_title_text(&mut self, id: WindowId, text: ClientText) {
        match self.titles.set(id, text, Instant::now()) {
            Some(wait) if wait.is_zero() => self.request_redraw(),
            Some(wait) => {
                let armed = self.loop_handle.insert_source(
                    Timer::from_duration(wait),
                    move |_, _, server| {
                        server.state.titles.timer_fired(id);
                        server.state.request_redraw();
                        TimeoutAction::Drop
                    },
                );
                if armed.is_err() {
                    self.titles.timer_fired(id);
                    self.request_redraw();
                }
            }
            None => {}
        }
    }
}
