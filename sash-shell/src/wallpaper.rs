// SPDX-License-Identifier: Apache-2.0

//! The wallpaper (docs/plan.md, "Usable desktop", decision 1): a background-layer
//! surface over the whole output, drawn by the shell so the compositor never decodes
//! an image. Until a wallpaper is chosen (D6) it is the default picture
//! (`sash_ui::wallpaper::Defaults`), and without that the labelled stand-in: a diagonal
//! gradient between two spec tokens (dark: the chrome colour to the accent tile;
//! light: raised to the light accent tile). Drawn once per size; nothing animates.

use sash_ui::{Canvas, Color, theme::color};

/// The stand-in's two ends for an appearance.
pub fn stand_in(theme: &sash_theme::Theme) -> (Color, Color) {
    match theme.mode {
        sash_theme::Mode::Dark => (color(theme.chrome), color(theme.accent_tile)),
        sash_theme::Mode::Light => (color(theme.raised), color(theme.accent_tile)),
    }
}

/// Draws the gradient from the top-left (`from`) to the bottom-right (`to`) over a
/// surface of `size` buffer pixels, inside the canvas's clip only, pixel by pixel (no
/// visible steps; drawn once per size).
pub fn draw_gradient(canvas: &mut Canvas, size: (u32, u32), from: Color, to: Color) {
    let clip = canvas.clip();
    if clip.w <= 0 || clip.h <= 0 {
        return;
    }
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let mut row = vec![0u8; clip.w as usize * 4];
    for y in clip.y..clip.bottom() {
        for (i, x) in (clip.x..clip.right()).enumerate() {
            let t = ((x as f32 / w) + (y as f32 / h)) / 2.0;
            let c = lerp(from, to, t.clamp(0.0, 1.0));
            row[i * 4..i * 4 + 4].copy_from_slice(&[c.r, c.g, c.b, 255]);
        }
        canvas.pixels(&row, clip.w as u32, 1, clip.x, y);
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
