// SPDX-License-Identifier: Apache-2.0

//! Pictures of the shell's glass for the owner: the real dock and an app's menu over a
//! made-up wallpaper, from sash-wm's own offscreen frames (never a screen). Run with
//! `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored gpu_capture_glass`.

use std::time::Duration;

use sash_shell::{apps::Apps, desktop, dock::Item, shell::Shell};
use sash_ui::app::Runtime;
use smithay::backend::input::ButtonState;

use super::{
    gpu::{frame_at_scale, frame_of, renderer, save_frame, save_picture},
    harness::Harness,
    shell_app::{pump, tile},
};
use crate::seat::{BTN_LEFT, BTN_RIGHT};

/// Soft diagonal bands of made-up colours, 800 x 600.
fn wallpaper(path: &std::path::Path) {
    let bands: [[u8; 3]; 4] = [
        [0x2E, 0x5E, 0x7A],
        [0xC9, 0x8A, 0x5B],
        [0x6E, 0x8F, 0x5A],
        [0xB7, 0xC4, 0xD0],
    ];
    let mut pixels = Vec::with_capacity(800 * 600 * 3);
    for y in 0..600 {
        for x in 0..800 {
            let t = (x + y) as f32 / 1400.0 * 3.0;
            let (i, f) = ((t as usize).min(2), t.fract());
            for (a, b) in bands[i].into_iter().zip(bands[i + 1]) {
                let (a, b) = (f32::from(a), f32::from(b));
                pixels.push((a + (b - a) * f) as u8);
            }
        }
    }
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 800, 600);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
}

#[test]
#[ignore = "needs a GPU"]
fn gpu_capture_glass() {
    let dir = std::env::temp_dir().join(format!("sash-glass-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let picture = dir.join("wall.png");
    wallpaper(&picture);
    for (appearance, name) in [
        (sash_theme::Appearance::Dark, "dark"),
        (sash_theme::Appearance::Light, "light"),
    ] {
        let mut harness = Harness::new();
        harness.timeout = Duration::from_secs(60);
        let state = &mut harness.server.state;
        state.trust.fake_starts = true;
        state.settings.values.wallpaper = picture.to_string_lossy().into_owned();
        state.settings.values.appearance = appearance;
        state.appearance = appearance;
        let stream = state.privileged_connection_for_tests();
        harness.run_with_remote(move |server| {
            let entry = |id: &str, name: &str| {
                let text =
                    format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
                desktop::parse(text.as_bytes(), id, "", None).expect("entry")
            };
            let apps = Apps::from_entries(vec![entry("foot.desktop", "Terminal")]);
            let mut rt = Runtime::connect(stream, Shell::new(apps, None), |s, ctl| s.start(ctl))
                .expect("the shell");
            pump(&mut rt, "the wallpaper and the dock", |rt| {
                rt.app().wallpaper_loaded() && rt.size(2).is_some()
            });
            let settle = |rt: &mut Runtime<Shell>| {
                for _ in 0..100 {
                    rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                }
            };
            settle(&mut rt);
            let item = Item::App(rt.app().apps.pinned[0]);
            let (_, x, y) = tile(&rt, &item, (800, 600));
            server.on_server(move |h| {
                // The dock alone, without the menu's shadow on it.
                let (_, _, frame) = frame_at_scale(&mut renderer(), &h.server.state, 1.0);
                save_frame(&format!("glass-dock-{name}.png"), 1.0, &frame);
                h.pointer_to(x, y);
                h.button(BTN_RIGHT, ButtonState::Pressed);
                h.button(BTN_RIGHT, ButtonState::Released);
            });
            pump(&mut rt, "the menu", |rt| rt.app().menu.is_some());
            settle(&mut rt);
            server.on_server(move |h| {
                // Off the dock, so nothing on it is lit.
                h.pointer_to(400.0, 100.0);
                let mut gpu = renderer();
                let (_, _, frame) = frame_at_scale(&mut gpu, &h.server.state, 1.0);
                save_frame(&format!("glass-{name}.png"), 1.0, &frame);
                for e in &h.server.state.layers.entries {
                    println!("{} {:?}", e.namespace, e.rect);
                }
            });
        });
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The shipped default wallpapers (data/backgrounds) on a 1920 x 1080 display, dark and light:
/// names on the desktop, the dock, the launcher and the lock screen. To look at when the picture changes.
#[test]
#[ignore = "needs a GPU"]
fn gpu_capture_default_wallpaper() {
    const SIZE: (i32, i32) = (1920, 1080);
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/backgrounds");
    let pictures = sash_ui::wallpaper::Defaults {
        light: folder.join("default-light.jpg"),
        dark: folder.join("default-dark.jpg"),
    };
    for (appearance, name) in [
        (sash_theme::Appearance::Dark, "dark"),
        (sash_theme::Appearance::Light, "light"),
    ] {
        let dir = std::env::temp_dir().join(format!("sash-default-{}", std::process::id()));
        let (desk, data) = (dir.join("Desktop"), dir.join("data"));
        std::fs::create_dir_all(desk.join("Holiday pictures")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(desk.join("Report.txt"), b"a").unwrap();
        std::fs::write(desk.join("Shopping list.txt"), b"a").unwrap();
        let mut harness = Harness::new_with_outputs(&[("A", SIZE, 1.0)]);
        harness.timeout = Duration::from_secs(60);
        let state = &mut harness.server.state;
        state.trust.fake_starts = true;
        state.settings.values.appearance = appearance;
        state.appearance = appearance;
        let stream = state.privileged_connection_for_tests();
        let pictures = pictures.clone();
        harness.run_with_remote(move |server| {
            let entry = |id: &str, name: &str| {
                let text =
                    format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
                desktop::parse(text.as_bytes(), id, "", None).expect("entry")
            };
            let apps = Apps::from_entries(vec![entry("foot.desktop", "Terminal")]);
            let shell = Shell::new(apps, None)
                .with_default_wallpaper(pictures)
                .with_desktop(desk, None, Some(data));
            let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
            pump(&mut rt, "the wallpaper, the dock and the items", |rt| {
                rt.app().wallpaper_loaded()
                    && rt.size(2).is_some()
                    && rt.app().desktop().is_some_and(|d| d.items.len() == 3)
            });
            let settle = |rt: &mut Runtime<Shell>| {
                for _ in 0..150 {
                    rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                }
            };
            let capture = |what: &str| {
                let file = format!("default-{what}-{name}.png");
                server.on_server(move |h| {
                    let (w, h, frame) = frame_of(&mut renderer(), &h.server.state, SIZE, 1.0);
                    save_picture(&file, (w as u32, h as u32), &frame);
                });
            };
            settle(&mut rt);
            capture("desktop");
            let (_, x, y) = tile(&rt, &Item::Launcher, SIZE);
            server.on_server(move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            });
            settle(&mut rt);
            capture("launcher");
            // The dark picture in both.
            server.on_server(|h| {
                h.chord(&[super::harness::keys::ALT, super::harness::keys::L]);
            });
            pump(&mut rt, "locked", |rt| {
                rt.app().lock_phase() == sash_shell::shell::LockPhase::Locked
            });
            settle(&mut rt);
            capture("lock");
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
