// SPDX-License-Identifier: Apache-2.0

//! The dock as drawn (CPU, deterministic: a fixed clock, the built-in glyphs): a
//! golden image, SASH_UI_BLESS=1 writes it (looked at before keeping).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_shell::{
    apps::Apps,
    clock::Local,
    desktop,
    dock::{self, Dock, Win},
};
use sash_ui::{Canvas, Rect, View, icon::IconLoader, theme::Theme};

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("foot.desktop", "Terminal"),
        entry("firefox.desktop", "Browser"),
        entry("org.gnome.Nautilus.desktop", "Files"),
    ])
}

fn win(identifier: &str, app_id: &str, state: u32) -> Win {
    Win {
        identifier: identifier.into(),
        title: identifier.into(),
        app_id: app_id.into(),
        state,
        focused_at: 0,
    }
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(pixels).expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    // As sash-ui's goldens: within 2 on all but 0.5% of the pixels, none beyond 32.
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

#[test]
fn the_dock() {
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut dock = Dock::new(Theme::dark(), loader, dock::Side::Bottom);
    let mut windows = HashMap::new();
    // The terminal focused, the browser running, a minimized window of Files.
    windows.insert(1, win("t", "foot", dock::FOCUSED));
    windows.insert(2, win("b", "firefox", 0));
    windows.insert(3, win("f", "org.gnome.Nautilus", dock::MINIMIZED));
    let clock = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
    };
    dock.update(&apps, &windows, false, Some(clock));
    let w = dock.width();
    let h = dock::HEIGHT as u32;
    View::configure(&mut dock.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    dock.ui.draw(&mut canvas);
    golden("dock-dark-x1", &pixels, w, h);
}

#[test]
fn the_launcher() {
    use sash_shell::{launcher::Launcher, recents::Recent};
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader, true);
    // Launched on 1 Nov and 20 Oct 2026 at noon UTC: their dates hold in any zone.
    let recents = vec![
        Recent {
            at: 1_793_534_400,
            id: "firefox.desktop".into(),
        },
        Recent {
            at: 1_792_497_600,
            id: "foot.desktop".into(),
        },
    ];
    launcher.reset(&apps, &recents, true);
    let (w, h) = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    View::configure(&mut launcher.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    launcher.ui.draw(&mut canvas);
    golden("launcher-dark-x1", &pixels, w, h);
}

/// The stand-in wallpaper has no visible steps: neighbours differ by at most one level
/// per channel (it was drawn in 64 px blocks once; found in the VM screenshot).
#[test]
fn the_stand_in_gradient_is_smooth() {
    let (w, h) = (640u32, 360u32);
    let (from, to) = sash_shell::wallpaper::stand_in(&sash_theme::Theme::DARK);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    sash_shell::wallpaper::draw_gradient(&mut canvas, (w, h), from, to);
    let at = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    for y in 0..h {
        for x in 1..w {
            let (a, b) = (at(x - 1, y), at(x, y));
            assert!(
                a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 1),
                "a step at ({x}, {y})"
            );
        }
    }
    assert_ne!(at(0, 0), at(w - 1, h - 1), "a gradient, not a fill");
}
