// SPDX-License-Identifier: Apache-2.0

//! Smooth scrolling in a whole app, on a clock of the test's own (the apps' tests use
//! it): the wheel's notches as the runtime sends them, a frame every 4 ms while the app
//! asks for one, and what it looks like half way and at rest.

#![allow(dead_code)]

use std::time::{Duration, Instant};

use sash_ui::{
    Canvas, Input, Pointer, Rect,
    app::{App, Ctl, Event},
    scroll,
};

pub const SURFACE: u32 = 77;

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Smooth scrolling on until dropped.
pub struct Smooth;

impl Smooth {
    pub fn on() -> Self {
        scroll::set_smooth(true);
        Self
    }
}

impl Drop for Smooth {
    fn drop(&mut self) {
        scroll::set_smooth(false);
        scroll::set_fine(false);
        scroll::apply_setting("effects.animations", "on");
        scroll::apply_setting("pointer.smooth_scrolling", "off");
        scroll::set_smooth(false);
    }
}

pub struct Window<A: App> {
    pub app: A,
    pub ctl: Ctl,
    pub surface: u32,
    /// Buffer pixels.
    pub size: (u32, u32),
    pub scale: f32,
    pub now: Duration,
}

impl<A: App> Window<A> {
    pub fn new(app: A, surface: u32, size: (i32, i32)) -> Self {
        Self {
            app,
            ctl: Ctl::detached(),
            surface,
            size: (size.0 as u32, size.1 as u32),
            scale: 1.0,
            now: ms(10_000),
        }
    }

    pub fn input(&mut self, input: Input) {
        self.app.event(
            Event::Input {
                surface: self.surface,
                input,
                now: self.now,
            },
            &mut self.ctl,
        );
    }

    pub fn point(&mut self, (x, y): (f64, f64)) {
        self.input(Input::Pointer(Pointer::Motion { x, y }));
        self.settle();
    }

    pub fn wheel(&mut self, dy: f64) {
        self.input(Input::Pointer(Pointer::Scroll { dy }));
    }

    pub fn moving(&self) -> bool {
        self.app.animating(self.surface)
    }

    /// One frame `after` the last.
    pub fn frame(&mut self, after: Duration) {
        self.now += after;
        self.app.frame(self.surface, self.now, &mut self.ctl);
    }

    /// Frames while the app asks for them: how many.
    pub fn settle(&mut self) -> usize {
        let mut frames = 0;
        while self.moving() {
            self.frame(ms(4));
            frames += 1;
            assert!(frames < 200, "it never comes to rest");
        }
        frames
    }

    pub fn draw(&mut self, pixels: &mut [u8]) {
        let (w, h) = self.size;
        let mut canvas = Canvas::new(pixels, w, h, Rect::sized(w as i32, h as i32))
            .expect("canvas")
            .with_scale(self.scale);
        canvas.clear();
        self.app.draw(self.surface, &mut canvas);
    }

    pub fn picture(&mut self) -> Vec<u8> {
        let mut pixels = vec![0; (self.size.0 * self.size.1 * 4) as usize];
        self.draw(&mut pixels);
        pixels
    }
}

/// `notches` of the wheel at `at` end on the very picture a jump gives, with something
/// else on the way and no frame at rest; turning round and the ends too. The picture
/// half way is written to $SASH_LOOK/NAME.png to be looked at.
pub fn glides_as_it_jumps<A: App>(
    name: &str,
    make: impl Fn() -> Window<A>,
    at: (f64, f64),
    notches: usize,
) {
    let _on = Smooth::on();
    scroll::set_smooth(false);
    let mut jumped = make();
    jumped.point(at);
    let before = jumped.picture();
    for _ in 0..notches {
        jumped.wheel(55.0);
        jumped.now += ms(12);
    }
    jumped.settle();
    let end = jumped.picture();
    assert!(before != end, "{name}: the wheel does something here");

    scroll::set_smooth(true);
    let mut glided = make();
    glided.point(at);
    assert!(glided.picture() == before, "{name}: at rest as before");
    for i in 0..notches {
        if i > 0 {
            for _ in 0..3 {
                glided.frame(ms(4));
            }
        }
        glided.wheel(55.0);
        assert!(glided.moving(), "{name}: it glides");
    }
    glided.frame(ms(16));
    let half = glided.picture();
    assert!(half != before && half != end, "{name}: on its way");
    save(name, &half, glided.size);
    let frames = glided.settle();
    // The glide's 144 ms, then the fade of what the pointer came to rest on.
    assert!(frames <= 75, "{name}: {frames} frames after the last notch");
    let rest = glided.picture();
    if rest != end {
        save(&format!("{name}-rest"), &rest, glided.size);
        save(&format!("{name}-jump"), &end, glided.size);
        panic!("{name}: not where a jump ends");
    }
    assert!(!glided.moving());
    // Back up past the start: it stops there, nothing left running.
    for _ in 0..notches + 2 {
        glided.wheel(-55.0);
        glided.frame(ms(8));
    }
    glided.settle();
    let back = glided.picture();
    if back != before {
        save(&format!("{name}-back"), &back, glided.size);
        save(&format!("{name}-before"), &before, glided.size);
        panic!("{name}: not back where it was");
    }
    glided.wheel(-55.0);
    assert!(!glided.moving(), "{name}: at its end nothing runs");
}

fn save(name: &str, pixels: &[u8], (w, h): (u32, u32)) {
    let Some(dir) = std::env::var_os("SASH_LOOK") else {
        return;
    };
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    let file = std::fs::File::create(path).expect("a picture's file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(pixels).expect("png data");
}

/// Measurement: the frames of quick spins down and up, the page's work and the drawing
/// of the whole window together (the runtime draws only what changed: a little less).
pub fn measure<A: App>(name: &str, window: &mut Window<A>, at: (f64, f64)) {
    let _on = Smooth::on();
    window.point(at);
    let mut pixels = vec![0; (window.size.0 * window.size.1 * 4) as usize];
    window.draw(&mut pixels);
    let mut took = Vec::new();
    let mut wheel = Vec::new();
    for spin in 0..10 {
        for _ in 0..6 {
            let t = Instant::now();
            window.wheel(if spin % 5 == 4 { -55.0 } else { 55.0 });
            wheel.push(t.elapsed());
            for _ in 0..6 {
                if window.moving() {
                    let t = Instant::now();
                    window.frame(Duration::from_micros(4167));
                    window.draw(&mut pixels);
                    took.push(t.elapsed());
                }
            }
        }
        while window.moving() {
            let t = Instant::now();
            window.frame(Duration::from_micros(4167));
            window.draw(&mut pixels);
            took.push(t.elapsed());
        }
    }
    if took.is_empty() {
        eprintln!(
            "GLIDE {name} {:?}: it all shows, nothing scrolls",
            window.size
        );
        return;
    }
    took.sort();
    wheel.sort();
    let part = |v: &[Duration], p: usize| v[(v.len() * p / 100).min(v.len() - 1)];
    let f = |d: Duration| d.as_secs_f64() * 1000.0;
    eprintln!(
        "GLIDE {name} {}x{}: p50 {:.2} p95 {:.2} p99 {:.2} max {:.2} ms ({} frames); a notch p95 {:.2} ms",
        window.size.0,
        window.size.1,
        f(part(&took, 50)),
        f(part(&took, 95)),
        f(part(&took, 99)),
        f(part(&took, 100)),
        took.len(),
        f(part(&wheel, 95)),
    );
}

pub const SIZES: [(i32, i32); 3] = [(1100, 700), (2560, 1440), (5120, 1440)];
