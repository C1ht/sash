// SPDX-License-Identifier: Apache-2.0

//! The wallpaper (docs/plan.md, "Usable desktop", decision 1): a background-layer
//! surface over the whole output, drawn by the shell so the compositor never decodes
//! an image. Until a wallpaper is chosen (D6) it is the labelled stand-in: a diagonal
//! gradient between two spec tokens (dark: the chrome colour to the accent tile;
//! light: raised to the light accent tile). Drawn once per size; nothing animates.

use sash_ui::{Canvas, Color, Rect, theme::color};

/// The stand-in's two ends for an appearance.
pub fn stand_in(theme: &sash_theme::Theme) -> (Color, Color) {
    match theme.mode {
        sash_theme::Mode::Dark => (color(theme.chrome), color(theme.accent_tile)),
        sash_theme::Mode::Light => (color(theme.raised), color(theme.accent_tile)),
    }
}

/// Draws the gradient from the top-left (`from`) to the bottom-right (`to`) over a
/// surface of `size` buffer pixels, inside the canvas's clip only.
pub fn draw_gradient(canvas: &mut Canvas, size: (u32, u32), from: Color, to: Color) {
    let clip = canvas.clip();
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    // Bands of 4 pixels: invisible steps, a quarter of the fills.
    const BAND: i32 = 4;
    let mut y = clip.y;
    while y < clip.bottom() {
        let mut x = clip.x;
        // A diagonal gradient: t from the top-left corner to the bottom-right.
        while x < clip.right() {
            let t = ((x as f32 / w) + (y as f32 / h)) / 2.0;
            let c = lerp(from, to, t.clamp(0.0, 1.0));
            let band = Rect::new(
                x,
                y,
                (clip.right() - x).min(64),
                (clip.bottom() - y).min(BAND),
            );
            canvas.fill(band, c);
            x += 64;
        }
        y += BAND;
    }
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: 255,
    }
}
