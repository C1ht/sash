// SPDX-License-Identifier: Apache-2.0

//! What drawing the launcher costs (design 78, 72 px icons; CLAUDE.md, "a full upload
//! only when it opens"). Run by hand, in release:
//! `cargo test --release -p sash-shell --test launcher_cost -- --ignored --nocapture`.
//! Made-up apps with the system's own icons (whatever is installed: read only).

use std::{cell::RefCell, rc::Rc, time::Instant};

use sash_shell::{apps::Apps, desktop, launcher::Launcher};
use sash_ui::{Canvas, Input, Key, Rect, View, icon::IconLoader, theme::Theme};

const ICONS: [&str; 18] = [
    "folder",
    "user-home",
    "user-trash",
    "folder-documents",
    "folder-download",
    "folder-music",
    "folder-pictures",
    "folder-videos",
    "text-x-generic",
    "image-x-generic",
    "audio-x-generic",
    "video-x-generic",
    "application-x-executable",
    "package-x-generic",
    "x-office-document",
    "x-office-spreadsheet",
    "x-office-presentation",
    "font-x-generic",
];

fn draw(launcher: &mut Launcher, (w, h): (u32, u32), pixels: &mut [u8], clip: Rect) {
    let mut canvas = Canvas::new(pixels, w, h, clip).expect("canvas");
    launcher.ui.draw(&mut canvas);
}

#[test]
#[ignore = "a measurement, run by hand"]
fn cost() {
    let entries = ICONS
        .iter()
        .enumerate()
        .map(|(i, icon)| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=App {i}\nExec=/bin/true\nIcon={icon}\n"
            );
            desktop::parse(text.as_bytes(), &format!("app{i}.desktop"), "", None).expect("entry")
        })
        .collect();
    let mut apps = Apps::from_entries(entries);
    apps.pinned = (0..ICONS.len()).collect();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader.clone());
    launcher.set_account("Alex Doe");
    let t = Instant::now();
    launcher.reset(&apps, Vec::new());
    let (w, h) = launcher.size();
    View::configure(&mut launcher.ui, (w, h));
    println!("build and layout {:?}", t.elapsed());
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let full = Rect::new(0, 0, w as i32, h as i32);
    let t = Instant::now();
    draw(&mut launcher, (w, h), &mut pixels, full);
    println!("first full draw, icons loaded {:?}", t.elapsed());
    let mut times: Vec<_> = (0..200)
        .map(|_| {
            let t = Instant::now();
            draw(&mut launcher, (w, h), &mut pixels, full);
            t.elapsed()
        })
        .collect();
    times.sort();
    println!("full draw p50 {:?} p95 {:?}", times[100], times[190]);
    // The selection moving one app: only what changed is drawn.
    let now = std::time::Duration::ZERO;
    launcher.input(Input::Key(Key::Down), now, &apps);
    let _ = launcher.handle(&apps);
    launcher.ui.advance(std::time::Duration::from_secs(1));
    let _ = launcher.ui.take_damage();
    let (mut times, mut area) = (Vec::new(), 0i64);
    for i in 0..100u64 {
        let key = if i % 2 == 0 { Key::Right } else { Key::Left };
        let mut damage = launcher.input(
            Input::Key(key),
            std::time::Duration::from_secs(2 + i),
            &apps,
        );
        let _ = launcher.handle(&apps);
        launcher.ui.advance(std::time::Duration::from_secs(3 + i));
        damage.add_all(&launcher.ui.take_damage());
        let t = Instant::now();
        for rect in damage.rects() {
            area = area.max(i64::from(rect.w) * i64::from(rect.h));
            draw(&mut launcher, (w, h), &mut pixels, *rect);
        }
        times.push(t.elapsed());
    }
    times.sort();
    println!(
        "selection step p50 {:?} p95 {:?}, largest damage {area} px",
        times[50], times[95]
    );
    println!(
        "surface {w} x {h}: {} KiB a buffer; icon cache {} KiB",
        w * h * 4 / 1024,
        loader.borrow().cache_bytes() / 1024
    );
}
