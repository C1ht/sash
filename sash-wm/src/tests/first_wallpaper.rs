// SPDX-License-Identifier: Apache-2.0

//! The first wallpaper of a session (owner, 2026-12-23: a shorter way from the login
//! screen to the desktop): at login the shell makes its wallpapers once the chosen
//! picture is decoded, so sash-wm's first frame, which waits for them, has it. The wait
//! is bounded, and there is none after a restart, without a picture or for a broken one.

use std::{
    cell::Cell,
    os::unix::net::UnixStream,
    path::Path,
    rc::Rc,
    sync::{
        Arc, Mutex,
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};

use sash_shell::{
    apps::Apps,
    shell::{FIRST_WALLPAPER_TIMER, LoadWallpaper, Shell},
};
use sash_ui::app::Runtime;

use super::{
    harness::{Harness, Remote, WAIT},
    trust::Scratch,
};
use crate::backend::drm::Picture;

/// The dock is made before the wallpapers while they wait.
const WALLPAPER: u32 = 2;

fn png(size: (u32, u32), grey: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size.0, size.1);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    let data = vec![grey; (size.0 * size.1) as usize];
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    out
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

/// The monitors showing a wallpaper.
fn shown_on(server: &Remote) -> Vec<usize> {
    ask(server, |h| {
        let state = &h.server.state;
        let entries = state.layers.entries.iter();
        let mut out: Vec<usize> = entries
            .filter(|e| e.namespace == "wallpaper" && e.mapped.is_some())
            .map(|e| state.layer_monitor(e))
            .collect();
        out.sort_unstable();
        out
    })
}

fn shell() -> Shell {
    Shell::new(Apps::from_entries(Vec::new()), None)
}

/// Runs the shell against `harness` with `wallpaper` chosen.
fn with_shell(
    mut harness: Harness,
    wallpaper: String,
    load: Option<LoadWallpaper>,
    login: bool,
    f: impl FnOnce(Runtime<Shell>, Remote) + Send + 'static,
) {
    let state = &mut harness.server.state;
    state.trust.fake_starts = true;
    state.settings.values.wallpaper = wallpaper;
    state.shell_process.pid = Some(4242);
    let stream = state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        if let Some(load) = load {
            shell = shell.with_wallpaper_loader(load);
        }
        if login {
            shell = shell.with_login(Box::new(|| {}));
        }
        let rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        f(rt, server);
    });
}

fn pump(rt: &mut Runtime<Shell>, what: &str, mut done: impl FnMut(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn first_pixel(rt: &mut Runtime<Shell>, surface: u32) -> [u8; 4] {
    let pixels = rt.last_pixels(surface).expect("drawn");
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

fn write(dir: &Scratch, name: &str, bytes: &[u8]) -> String {
    let path = dir.file(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

/// A picture whose loading waits until the test drops the sender.
fn slow(dir: &Scratch) -> (Sender<()>, LoadWallpaper, String) {
    let (go, wait) = channel();
    let wait = Mutex::new(wait);
    let load = move |path: &Path, size| {
        let _ = wait.lock().unwrap().recv();
        sash_ui::wallpaper::load(path, size)
    };
    let path = write(dir, "slow.png", &png((4, 2), 0x40));
    (go, Arc::new(load), path)
}

#[test]
fn at_login_the_first_wallpaper_is_the_chosen_picture() {
    let dir = Scratch::new();
    let (go, load, path) = slow(&dir);
    with_shell(
        Harness::new(),
        path,
        Some(load),
        true,
        move |mut rt, server| {
            assert!(
                rt.app().wallpaper_decoding(),
                "started while connecting, before any surface has a size"
            );
            pump(&mut rt, "the dock", |rt| rt.size(1).is_some());
            assert!(rt.app().wallpaper_waiting());
            drop(go);
            pump(&mut rt, "the wallpaper", |rt| {
                let shown = !shown_on(&server).is_empty();
                assert!(
                    !shown || rt.app().wallpaper_loaded(),
                    "never without the picture"
                );
                shown
            });
            assert_eq!(first_pixel(&mut rt, WALLPAPER), [0x40, 0x40, 0x40, 255]);
            assert_eq!(
                rt.timers_pending(FIRST_WALLPAPER_TIMER),
                1,
                "before the bound"
            );
            assert_eq!(
                ask(&server, |h| h.server.state.shell_picture()),
                Picture::Drawn,
                "the first frame may go"
            );
        },
    );
}

/// A picture that takes too long: the stand-in after
/// the bound, and the picture when it comes.
#[test]
fn the_wait_is_bounded() {
    let dir = Scratch::new();
    let (go, load, path) = slow(&dir);
    with_shell(
        Harness::new(),
        path,
        Some(load),
        true,
        move |mut rt, server| {
            let start = Instant::now();
            pump(&mut rt, "the dock", |rt| rt.size(1).is_some());
            assert!(rt.app().wallpaper_waiting());
            assert_eq!(
                ask(&server, |h| h.server.state.shell_picture()),
                Picture::Nothing
            );
            pump(&mut rt, "the stand-in", |_| !shown_on(&server).is_empty());
            assert!(start.elapsed() >= Duration::from_millis(300));
            assert_eq!(rt.timers_pending(FIRST_WALLPAPER_TIMER), 0);
            assert!(rt.app().wallpaper_decoding() && !rt.app().wallpaper_loaded());
            drop(go);
            pump(&mut rt, "the picture", |rt| rt.app().wallpaper_loaded());
        },
    );
}

#[test]
fn a_broken_picture_ends_the_wait_at_once() {
    let dir = Scratch::new();
    let path = write(&dir, "broken.png", b"not a picture");
    with_shell(Harness::new(), path, None, true, |mut rt, server| {
        pump(&mut rt, "the stand-in", |_| !shown_on(&server).is_empty());
        assert_eq!(
            rt.timers_pending(FIRST_WALLPAPER_TIMER),
            1,
            "before the bound"
        );
        assert!(!rt.app().wallpaper_loaded());
    });
}

/// No picture chosen, or a shell started again in the middle of a session: the wallpaper
/// is made at once. The picture is still decoded from the first moment.
#[test]
fn nothing_waits_without_a_picture_or_after_a_restart() {
    with_shell(Harness::new(), String::new(), None, true, |rt, _| {
        assert!(!rt.app().wallpaper_waiting());
        assert_eq!(rt.timers_pending(FIRST_WALLPAPER_TIMER), 0);
    });
    let dir = Scratch::new();
    let (go, load, path) = slow(&dir);
    with_shell(
        Harness::new(),
        path,
        Some(load),
        false,
        move |mut rt, server| {
            assert!(!rt.app().wallpaper_waiting() && rt.app().wallpaper_decoding());
            pump(&mut rt, "the stand-in", |_| !shown_on(&server).is_empty());
            assert!(rt.app().wallpaper_decoding());
            drop(go);
            pump(&mut rt, "the picture", |rt| rt.app().wallpaper_loaded());
        },
    );
}

/// Every monitor's wallpaper waits, and the picture is decoded for the main one's size
/// (the second here, at another scale).
#[test]
fn every_monitors_wallpaper_waits() {
    let dir = Scratch::new();
    let path = write(&dir, "a.png", &png((4, 2), 0x40));
    let mut harness = Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (1200, 900), 1.5)]);
    let windows = &mut harness.server.state.windows;
    assert!(windows.set_primary_name(Some("B".into())));
    with_shell(harness, path, None, true, |mut rt, server| {
        pump(&mut rt, "the wallpapers", |rt| {
            let shown = shown_on(&server);
            assert!(shown.is_empty() || rt.app().wallpaper_loaded());
            shown == [0, 1]
        });
        let main = (1..8)
            .find(|s| rt.buffer_size(*s) == Some((1200, 900)))
            .expect("the main display's wallpaper");
        assert_eq!(first_pixel(&mut rt, main), [0x40, 0x40, 0x40, 255]);
    });
}

/// The startup apps start once the compositor has answered, and once only. When it goes
/// without answering (the display could not be started) none does.
#[test]
fn startup_apps_start_only_in_a_running_session() {
    let started = Rc::new(Cell::new(0));
    let count = started.clone();
    let shell_at_login = shell().with_login(Box::new(move || count.set(count.get() + 1)));
    let (ours, theirs) = UnixStream::pair().unwrap();
    drop(theirs);
    assert!(Runtime::connect(ours, shell_at_login, |s, ctl| s.start(ctl)).is_err());
    assert_eq!(started.get(), 0);

    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |_| {
        let started = Rc::new(Cell::new(0));
        let count = started.clone();
        let shell = shell().with_login(Box::new(move || count.set(count.get() + 1)));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        assert_eq!(started.get(), 0, "after the first requests went out");
        pump(&mut rt, "the startup apps", |_| started.get() > 0);
        for _ in 0..10 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert_eq!(started.get(), 1);
    });
}
