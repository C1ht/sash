// SPDX-License-Identifier: Apache-2.0

//! Settings as drawn (CPU): goldens of two pages, SASH_UI_BLESS=1 writes them (looked
//! at before keeping).

use sash_settings::app::{Page, SettingsApp};
use sash_ui::{Canvas, Rect, View};

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(pixels)
            .expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

fn draw(app: &mut SettingsApp) -> Vec<u8> {
    let (w, h) = (960u32, 640u32);
    View::configure(&mut app.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    app.ui.draw(&mut canvas);
    pixels
}

fn defaults() -> SettingsApp {
    let mut app = SettingsApp::default();
    for (k, v) in [
        ("appearance", "automatic"),
        ("accent", "teal"),
        ("effects.dim", "on"),
        ("pointer.speed", "0"),
        ("pointer.natural_scrolling", "off"),
        ("pointer.tap_to_click", "on"),
        ("cursor.size", "24"),
    ] {
        app.values.insert(k.into(), v.into());
    }
    app
}

#[test]
fn the_appearance_page() {
    let mut app = defaults();
    app.rebuild();
    golden("settings-appearance-dark-x1", &draw(&mut app), 960, 640);
}

#[test]
fn the_pointer_page() {
    let mut app = defaults();
    app.page = Page::Pointer;
    app.rebuild();
    golden("settings-pointer-dark-x1", &draw(&mut app), 960, 640);
}
