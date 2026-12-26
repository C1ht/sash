// SPDX-License-Identifier: Apache-2.0

//! The three dots in the bar of every app of Sash's own, in the real programs (sealed), with
//! a real press: something shows under them, and stays. Found missing on 2026-12-26: Files'
//! dots did nothing, and no test had pressed them. With `SASH_CAPTURE_DIR` the windows are
//! saved with their menus open (not the System monitor's: it shows this computer's programs). Run: `cargo test -p sash-wm -- --ignored gpu_the_three_dots`.

use std::time::{Duration, Instant};

use smithay::backend::input::ButtonState;

use super::{
    gpu::{frame_of, renderer, save_picture},
    harness::Harness,
    trust::Scratch,
};
use crate::{
    layout::{Rect, WindowId},
    seat::BTN_LEFT,
    trust::Role,
};

const SCREEN: (i32, i32) = (1700, 1000);
/// All but the Calculator and Settings, which have no menu there.
const APPS: [(&str, Role); 7] = [
    ("sash-files", Role::Files),
    ("sash-terminal", Role::Terminal),
    ("sash-text-editor", Role::TextEditor),
    ("sash-gallery", Role::Gallery),
    ("sash-software", Role::Software),
    ("sash-calendar", Role::Calendar),
    ("sash-system-monitor", Role::SystemMonitor),
];

fn wait(h: &mut Harness, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    h.run_until("a moment", |_| Instant::now() > until);
}

/// Presses the bar's last thing and says how much changed under it, 13 to 89 below the bar.
fn press(h: &mut Harness, gpu: &mut impl FnMut(&Harness) -> Vec<u8>, at: Rect) -> (usize, Vec<u8>) {
    let (x, y) = (at.right() - 1 - 5 - 14, at.y + 1 + 17);
    h.pointer_to(f64::from(at.x + 300), f64::from(at.bottom() + 5));
    h.pointer_to(f64::from(x), f64::from(y));
    wait(h, 200);
    let before = gpu(h);
    h.button(BTN_LEFT, ButtonState::Pressed);
    wait(h, 80);
    h.pointer_to(f64::from(x + 1), f64::from(y + 1));
    h.button(BTN_LEFT, ButtonState::Released);
    wait(h, 700);
    let after = gpu(h);
    let mut changed = 0;
    for row in at.y + 47..at.y + 123 {
        for column in x - 144..x {
            let i = ((row * SCREEN.0 + column) * 4) as usize;
            changed += usize::from(before[i..i + 3] != after[i..i + 3]);
        }
    }
    (changed, after)
}

#[test]
#[ignore = "needs a GPU and builds every app"]
fn gpu_the_three_dots_of_every_app() {
    let mut renderer = renderer();
    let mut gpu = |h: &Harness| frame_of(&mut renderer, &h.server.state, SCREEN, 1.0).2;
    let mut silent = Vec::new();
    for (name, role) in APPS {
        let dir = Scratch::new();
        let mut h = Harness::new();
        h.timeout = Duration::from_secs(60);
        h.server.state.set_layout_area(SCREEN.into());
        h.server.state.settings.values.animations = true;
        let command = if role == Role::Terminal {
            let script = dir.file("script");
            std::fs::write(&script, "while :; do sleep 0.5; printf .; done").expect("a script");
            let mut c = super::sealed::terminal(&dir, &h);
            c.arg(&script).arg(dir.file("home/report"));
            c
        } else {
            super::sealed::app(name, &dir, &h)
        };
        let pid = h.server.state.spawn_privileged(command, role);
        let pid = pid.expect("it starts");
        h.run_until("its window", |h| h.mapped_windows() == 1);
        wait(&mut h, 1500);
        let id = WindowId(1);
        for (shape, rect) in [
            ("tile", None),
            ("wide", Some(Rect::new(40, 40, 1240, 760))),
            ("narrow", Some(Rect::new(300, 200, 10, 10))),
        ] {
            let layout = &mut h.server.state.windows.layout;
            if let Some(rect) = rect {
                layout.float_all();
                layout.set_floating_rect(id, rect);
                h.server.state.arrange();
                h.server.state.focus_window(id);
            }
            wait(&mut h, 700);
            let at = h.server.state.windows.layout.shown_rect(id).expect("shown");
            for time in ["first", "second"] {
                let (changed, picture) = press(&mut h, &mut gpu, at);
                println!("{name} {shape} {time}: {changed} pixels");
                if role == Role::SystemMonitor {
                    println!("not saved");
                } else {
                    save_picture(
                        &format!("{name}-{shape}-{time}.png"),
                        (SCREEN.0 as u32, SCREEN.1 as u32),
                        &picture,
                    );
                }
                if changed < 1000 {
                    silent.push(format!("{name} {shape} {time}"));
                }
                h.key(1, smithay::backend::input::KeyState::Pressed);
                h.key(1, smithay::backend::input::KeyState::Released);
                wait(&mut h, 400);
            }
        }
        // Only what this test started.
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
    }
    assert!(silent.is_empty(), "nothing showed: {silent:?}");
}
