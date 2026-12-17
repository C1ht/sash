// SPDX-License-Identifier: Apache-2.0

//! Debug builds only: renders the current output once more into an offscreen texture
//! and writes it as a PNG. Screenshots never touch the host screen. Triggered by
//! SIGUSR1; the files go to the directory in $SASH_CAPTURE_DIR.

use std::{error::Error, io::BufWriter, path::Path};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Buffer, Physical, Rectangle, Size, Transform},
};

use crate::{render, state::Sash};

pub const CAPTURE_DIR_VAR: &str = "SASH_CAPTURE_DIR";

/// Renders what the output shows right now (`size` in physical pixels, at the output's
/// scale) and
/// writes it to `path` as an 8-bit RGBA PNG.
pub fn write_png(
    renderer: &mut GlesRenderer,
    state: &Sash,
    size: Size<i32, Physical>,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let pixels = render_rgba(renderer, state, size)?;
    let png = encode_png(&pixels, size.w as u32, size.h as u32)?;
    std::fs::write(path, png)?;
    Ok(())
}

/// Renders what the output shows right now into an offscreen buffer (never the
/// screen) and reads it back: RGBA, 8 bits per channel, rows top to bottom.
pub fn render_rgba(
    renderer: &mut GlesRenderer,
    state: &Sash,
    size: Size<i32, Physical>,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let buffer_size = Size::<i32, Buffer>::from((size.w, size.h));
    // ABGR8888 is R, G, B, A in memory: PNG's RGBA byte order.
    let mut target: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
    let elements = render::output_elements(state, renderer, state.output_scale());
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target)?;
        // A fresh tracker: no previous frame, so everything is drawn.
        let mut damage = OutputDamageTracker::new(size, state.output_scale(), Transform::Normal);
        damage.render_output(
            renderer,
            &mut framebuffer,
            0,
            &elements,
            render::clear_color(state),
        )?;
        renderer.copy_framebuffer(
            &framebuffer,
            Rectangle::from_size(buffer_size),
            Fourcc::Abgr8888,
        )?
    };
    Ok(renderer.map_texture(&mapping)?.to_vec())
}

/// RGBA pixels as an 8-bit RGBA PNG.
pub fn encode_png(pixels: &[u8], width: u32, height: u32) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(BufWriter::new(&mut png), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(pixels)?;
    }
    Ok(png)
}
