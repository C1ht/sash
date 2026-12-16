// SPDX-License-Identifier: Apache-2.0

//! How long the viewer takes per frame on a 5120 x 1440 window showing a 6000 x 4000
//! picture: opening it, panning at each zoom and stepping the zoom. Each frame is what
//! the app loop does: the input, then the damage drawn rectangle by rectangle (the
//! loop adds the other buffer's missed damage, the same stage rectangle while panning,
//! which merges). The shm commit and the compositor are not counted. A measurement,
//! not a check: `cargo test --release -p sash-gallery --test viewer_speed -- --ignored
//! --nocapture`. Runs on a generated picture in a temporary folder.

mod common;

use std::time::{Duration, Instant};

use common::{Scratch, icons, png};
use sash_gallery::{
    app::{GalleryApp, Places},
    dates::Civil,
    library,
};
use sash_ui::{Canvas, Input, Pointer, Rect, View};

const SIZE: (i32, i32) = (5120, 1440);

fn send(app: &mut GalleryApp, input: Input) {
    if app.input(&input) {
        let _ = View::input(&mut app.ui, input, Duration::ZERO);
    }
    app.react(None);
}

fn click(app: &mut GalleryApp, name: &str) {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    send(app, Input::Pointer(Pointer::Motion { x, y }));
    send(app, Input::Pointer(Pointer::Press { x, y }));
    send(app, Input::Pointer(Pointer::Release { x, y }));
}

/// Draws what is damaged, as the app loop does; returns the pixels drawn.
fn draw(app: &mut GalleryApp, pixels: &mut [u8]) -> u64 {
    let (w, h) = (SIZE.0 as u32, SIZE.1 as u32);
    let mut drawn = 0;
    for rect in app.ui.take_damage().rects() {
        let r = rect.intersect(&Rect::new(0, 0, SIZE.0, SIZE.1));
        if r.is_empty() {
            continue;
        }
        drawn += (r.w * r.h) as u64;
        if let Some(mut canvas) = Canvas::new(pixels, w, h, r) {
            canvas.clear();
            app.ui.draw(&mut canvas);
        }
    }
    drawn
}

fn report(what: &str, mut times: Vec<Duration>, drawn: u64) {
    times.sort();
    let p = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    println!(
        "{what:<28} n={:>3}  p50 {:>7.2} ms  p95 {:>7.2} ms  max {:>7.2} ms  ({:.1} Mpx drawn per frame)",
        times.len(),
        p(0.5).as_secs_f64() * 1e3,
        p(0.95).as_secs_f64() * 1e3,
        times.last().unwrap().as_secs_f64() * 1e3,
        drawn as f64 / times.len() as f64 / 1e6,
    );
}

#[test]
#[ignore = "a measurement: run with --release --ignored --nocapture"]
fn viewer_frame_times_at_5120x1440() {
    let s = Scratch::new("speed");
    let path = s.0.join("Pictures/big.png");
    png(&path, 6000, 4000, [20, 40, 90], [220, 120, 60]);
    let places = Places {
        home: Some(s.0.clone()),
        roots: library::watched(&s.0),
        store: Some(s.0.join("state/sash/gallery")),
    };
    let mut app = GalleryApp::new(places)
        .with_icons(icons(&s.0))
        .with_today(Civil::new(2026, 11, 7, 12, 0, 0).unwrap());
    app.set_size(SIZE);
    app.set_scale(1.0);
    let item = library::item(&path, 0, None).expect("a picture");
    app.set_items(vec![item]);
    let mut pixels = vec![0u8; (SIZE.0 * SIZE.1 * 4) as usize];
    let _ = View::frame(&mut app.ui, Duration::from_secs(60));
    draw(&mut app, &mut pixels);

    // Opening (the decode included: inline loader).
    let t = Instant::now();
    click(&mut app, "big.png");
    report("open (decode, inline)", vec![t.elapsed()], 0);
    // The first draw of the picture (fitting it), then the whole window again.
    let _ = View::frame(&mut app.ui, Duration::from_secs(120));
    app.ui.redraw_all();
    let t = Instant::now();
    let drawn = draw(&mut app, &mut pixels);
    report("first draw, fitted", vec![t.elapsed()], drawn);
    app.ui.redraw_all();
    let t = Instant::now();
    let drawn = draw(&mut app, &mut pixels);
    report("whole window again", vec![t.elapsed()], drawn);

    let stage = (SIZE.0 as f64 / 2.0, SIZE.1 as f64 / 2.0 - 100.0);
    for level in 1..5 {
        let t = Instant::now();
        click(&mut app, "Zoom in");
        let drawn = draw(&mut app, &mut pixels);
        report(
            &format!("zoom in to step {level}"),
            vec![t.elapsed()],
            drawn,
        );
        // A pan: press on the picture, then motions of a few pixels, one per frame.
        let (mut x, mut y) = stage;
        send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
        send(&mut app, Input::Pointer(Pointer::Press { x, y }));
        let mut times = Vec::new();
        let mut total = 0;
        for i in 0..60 {
            let t = Instant::now();
            x += if i < 30 { 7.0 } else { -5.0 };
            y += if i % 2 == 0 { 3.0 } else { -1.0 };
            send(&mut app, Input::Pointer(Pointer::Motion { x, y }));
            total += draw(&mut app, &mut pixels);
            times.push(t.elapsed());
        }
        send(&mut app, Input::Pointer(Pointer::Release { x, y }));
        draw(&mut app, &mut pixels);
        report(&format!("pan at step {level}"), times, total);
    }
}
