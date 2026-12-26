// SPDX-License-Identifier: Apache-2.0

//! A window with every part sash-ui has, in every state, dark beside light (owner,
//! 2026-12-26). For developers only: it is an example, so it is in no program and never
//! installed (tools/check-release.sh), and it runs in debug builds only.
//!
//!     cargo run -p sash-ui --example components [1 | 1.5 | 2]
//!
//! Ctrl+1, Ctrl+2 and Ctrl+3 choose the scale; the wheel, Page Up and Page Down, Home and
//! End scroll. The part under "normal" works: click it, or reach it with Tab.

#[allow(dead_code)] // what only its tests use
mod parts;

use std::time::Duration;

use parts::{SCALES, Sheet};
use sash_ui::{
    Canvas, Input, Key, Pointer,
    app::{App, Ctl, Event, Runtime, SurfaceId, WindowSpec},
};

/// tools/check-release.sh looks for this in every program.
const TITLE: &str = "All parts of sash-ui (never installed)";

struct Window {
    sheet: Sheet,
    surface: Option<SurfaceId>,
    /// The window in logical pixels, and what the compositor draws it at.
    size: (u32, u32),
    scale: f64,
    /// How far down, in the picture's own pixels.
    top: i32,
}

impl Window {
    fn view(&self) -> i32 {
        (f64::from(self.size.1) * self.scale).round() as i32
    }

    fn scroll(&mut self, by: i32) {
        let most = (self.sheet.size().1 as i32 - self.view()).max(0);
        self.top = (self.top + by).clamp(0, most);
    }

    /// A point of the window in the picture's pixels.
    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        (x * self.scale, y * self.scale + f64::from(self.top))
    }

    fn input(&mut self, input: Input, now: Duration) {
        let page = (self.view() * 9 / 10).max(1);
        match input {
            Input::Shortcut(c) => {
                let place = c.to_digit(10).and_then(|n| (n as usize).checked_sub(1));
                if let Some(scale) = place.and_then(|i| SCALES.get(i)) {
                    self.sheet = Sheet::new(*scale);
                    self.scroll(0);
                }
            }
            Input::Pointer(Pointer::Scroll { dy }) => self.scroll((dy * self.scale) as i32),
            Input::Key(Key::PageDown) => self.scroll(page),
            Input::Key(Key::PageUp) => self.scroll(-page),
            Input::Key(Key::Home) => self.scroll(i32::MIN / 2),
            Input::Key(Key::End) => self.scroll(i32::MAX / 2),
            Input::Key(k @ (Key::Tab | Key::BackTab)) => {
                if let Some((from, to)) = self.sheet.step(k == Key::Tab) {
                    let view = self.view();
                    if from < self.top || to > self.top + view {
                        self.scroll(from - view / 3 - self.top);
                    }
                }
            }
            Input::Pointer(p) => {
                let p = match p {
                    Pointer::Motion { x, y } => {
                        let (x, y) = self.at(x, y);
                        Pointer::Motion { x, y }
                    }
                    Pointer::Press { x, y } => {
                        let (x, y) = self.at(x, y);
                        Pointer::Press { x, y }
                    }
                    Pointer::Release { x, y } => {
                        let (x, y) = self.at(x, y);
                        Pointer::Release { x, y }
                    }
                    p => p,
                };
                self.sheet.pointer(p, now);
            }
            input => self.sheet.keyboard(input, now),
        }
    }
}

impl App for Window {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.sheet.draw(canvas, self.top);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                self.size = size;
                self.scale = ctl.scale(surface);
                self.scroll(0);
            }
            Event::Closed { .. } => return ctl.quit(),
            Event::Input { input, now, .. } => {
                self.input(input, now);
                // Only what changed is worth a frame.
                if !self.sheet.take_changed() {
                    return;
                }
            }
            _ => return,
        }
        if let Some(surface) = self.surface {
            ctl.damage_all(surface);
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.sheet.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        self.sheet.frame(now);
        if self.sheet.take_changed() {
            ctl.damage_all(surface);
        }
    }
}

fn main() {
    if !cfg!(debug_assertions) {
        eprintln!("components: debug builds only");
        std::process::exit(1);
    }
    let asked = std::env::args().nth(1).and_then(|a| a.parse().ok());
    let scale = asked.filter(|s| SCALES.contains(s)).unwrap_or(SCALES[0]);
    let window = Window {
        sheet: Sheet::new(scale),
        surface: None,
        size: (1, 1),
        scale: 1.0,
        top: 0,
    };
    let start = |w: &mut Window, ctl: &mut Ctl| {
        w.surface = Some(ctl.create_window(WindowSpec {
            title: TITLE.into(),
            app_id: "sash-components".into(),
            size: (1600, 987),
            min_size: (377, 233),
            fills_bar: false,
        }));
    };
    let done = Runtime::connect_env(window, start).and_then(Runtime::run);
    if let Err(err) = done {
        eprintln!("components: {err}");
        std::process::exit(1);
    }
}
