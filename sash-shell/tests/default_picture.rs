// SPDX-License-Identifier: Apache-2.0

//! Sash's own wallpapers as shipped (data/backgrounds; owner, 2026-12-27): they load, and a
//! default is drawn by the login screen for a person who shares no picture exactly as their
//! lock screen draws it, on every display's size. (It is the dark one there; the light one
//! is drawn too, to see why.)
//!
//! SASH_LOOK_OUT=<dir> also writes the login screen on it and prints how white text stands
//! out against it: look at both when the picture is changed.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use sash_shell::{
    greeter::{
        Greeter,
        data::{Account, Session},
    },
    lockscreen::{LockScreen, Shown, Wallpaper},
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Rect,
    app::{App, Ctl, Event},
    icon::IconLoader,
    wallpaper::load,
};

/// Wednesday 23 December 2026, 13:32 UTC.
const EPOCH: i64 = 1_798_032_720;

fn picture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../data/backgrounds")
        .join(name)
}

fn canvas((w, h): (u32, u32), draw: impl FnOnce(&mut Canvas)) -> Vec<u8> {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let area = Rect::new(0, 0, w as i32, h as i32);
    draw(&mut Canvas::new(&mut pixels, w, h, area).expect("canvas"));
    pixels
}

fn luminance(p: &[u8]) -> f64 {
    let line = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * line(p[0]) + 0.7152 * line(p[1]) + 0.0722 * line(p[2])
}

/// White against the picture under each of the screen's texts: on the picture itself, and
/// on the darkest that is drawn there (the shadow at its deepest).
fn print_contrasts(screen: &LockScreen, drawn: &[u8], paper: &[u8], w: u32) {
    let tree = screen.ui.tree();
    for id in tree.order() {
        let Some(node) = tree.get(id) else { continue };
        let (Some(sash_ui::Text::Own(name)), r) = (node.name(), node.rect()) else {
            continue;
        };
        let at = |pixels: &[u8]| {
            let mut out: Vec<f64> = (r.y..r.bottom())
                .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                .filter_map(|(x, y)| {
                    let i = (y as usize * w as usize + x as usize) * 4;
                    pixels.get(i..i + 4).map(luminance)
                })
                .collect();
            out.sort_by(f64::total_cmp);
            out
        };
        let (behind, with) = (at(paper), at(drawn));
        if behind.is_empty() || r.w as u32 >= w {
            continue;
        }
        let white = |l: f64| 1.05 / (l + 0.05);
        println!(
            "  {name:?} at {},{} {}x{}: {:.2} on the picture, {:.2} at its shadow's deepest",
            r.x,
            r.y,
            r.w,
            r.h,
            white(behind[behind.len() / 2]),
            white(with[with.len() / 20])
        );
    }
}

#[test]
fn the_login_screen_shows_the_default_as_the_lock_screen_does() {
    let out = std::env::var_os("SASH_LOOK_OUT").map(PathBuf::from);
    let save = |name: String, pixels: &[u8], size| {
        if let Some(dir) = &out {
            let png = sash_ui::wallpaper::encode_png(pixels, size).expect("encodes");
            std::fs::write(dir.join(format!("{name}.png")), png).expect("written");
        }
    };
    let sizes = if out.is_some() {
        vec![(1920, 1080), (5120, 1440)]
    } else {
        vec![(960, 540), (1280, 360)]
    };
    for file in ["default-dark.jpg", "default-light.jpg"] {
        let mut greeter = Greeter::new(
            vec![Account {
                name: "alex".into(),
                real: "Alex Example".into(),
                uid: 1000,
            }],
            vec![Session {
                id: "sash.desktop".into(),
                name: ClientText::from("Sash"),
                cmd: vec!["/usr/bin/sash-wm".into()],
            }],
            None,
            None,
        )
        .with_animations(false)
        .with_clock(|| Shown::clock_at(EPOCH))
        .with_default_wallpaper(&picture(file));
        let mut ctl = Ctl::detached();
        greeter.start(&mut ctl);
        let surface = greeter.surface().unwrap();
        for size in &sizes {
            let size = *size;
            let paper = load(&picture(file), size).expect("it loads");
            greeter.event(Event::Configured { surface, size }, &mut ctl);
            let idle = canvas(size, |c| greeter.draw(surface, c));
            let mut lock = LockScreen::with_look(
                std::rc::Rc::new(std::cell::RefCell::new(IconLoader::system())),
                greeter.shown(),
                sash_shell::lock_presets::Look::standard(),
            );
            lock.configure(size);
            // Beside the login screen's own pills the same: the picture, the date and the time.
            let locked = canvas(size, |c| lock.draw(c, Wallpaper::Pixels(&paper, size)));
            let half = idle.len() / 2;
            assert!(idle[..half] == locked[..half], "{file} at {size:?}");
            save(format!("{file}-{}-idle", size.0), &idle, size);
            let now = ctl.now();
            let input = Input::Text("w".into());
            greeter.event(
                Event::Input {
                    surface,
                    input,
                    now,
                },
                &mut ctl,
            );
            let active = canvas(size, |c| greeter.draw(surface, c));
            save(format!("{file}-{}-password", size.0), &active, size);
            if out.is_some() {
                println!("{file} {size:?}, the first view");
                print_contrasts(&lock, &locked, &paper, size.0);
                println!("{file} {size:?}, the password view");
                print_contrasts(greeter.screen.as_ref().unwrap(), &active, &paper, size.0);
            }
            greeter
                .screen
                .as_mut()
                .unwrap()
                .set_mode(sash_shell::lockscreen::Mode::Idle, Duration::ZERO);
        }
    }
}
