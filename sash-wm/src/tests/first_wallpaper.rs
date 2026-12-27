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
use sash_ui::{app::Runtime, wallpaper::Defaults};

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

/// One picture as the default in both appearances.
fn only(path: &str) -> Defaults {
    let path = std::path::PathBuf::from(path);
    Defaults {
        light: path.clone(),
        dark: path,
    }
}

/// Three upright stripes, black, grey and white, over 16:9; the top and bottom quarters
/// are of another colour: what a 32:9 display cuts.
fn stripes() -> Vec<u8> {
    let (w, h) = (160u32, 90u32);
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let edge = y < h / 4 - 2 || y >= h * 3 / 4 + 2;
            let v = [0u8, 0x80, 0xFF][(x * 3 / w) as usize];
            pixels.extend(if edge {
                [255, 0, 0, 255]
            } else {
                [v, v, v, 255]
            });
        }
    }
    sash_ui::wallpaper::encode_png(&pixels, (w, h)).unwrap()
}

/// The wallpaper while none is chosen (owner, 2026-12-27): the default picture, waited for
/// at login like a chosen one, made for each display's own shape and cut, not stretched.
#[test]
fn the_default_picture_covers_every_display() {
    let dir = Scratch::new();
    let path = write(&dir, "default.png", &stripes());
    let mut harness =
        Harness::new_with_outputs(&[("A", (1600, 900), 1.0), ("B", (1600, 450), 1.0)]);
    let state = &mut harness.server.state;
    state.trust.fake_starts = true;
    state.shell_process.pid = Some(4242);
    let stream = state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = shell()
            .with_default_wallpaper(only(&path))
            .with_login(Box::new(|| {}));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        assert!(rt.app().wallpaper_waiting(), "as for a chosen picture");
        pump(&mut rt, "both displays", |rt| {
            rt.app().wallpaper_loaded() && rt.app().default_wallpapers_for_tests() == (1, true)
        });
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        let at = |rt: &mut Runtime<Shell>, size: (u32, u32), x: u32, y: u32| {
            let surface = (1..12)
                .find(|s| rt.buffer_size(*s) == Some(size))
                .expect("the display's wallpaper");
            let pixels = rt.last_pixels(surface).expect("drawn");
            let i = ((y * size.0 + x) * 4) as usize;
            pixels[i..i + 3].to_vec()
        };
        for size in [(1600, 900), (1600, 450)] {
            for (x, v) in [(200, 0), (800, 0x80), (1400, 0xFF)] {
                assert_eq!(at(&mut rt, size, x, size.1 / 2), [v; 3], "{size:?} at {x}");
            }
        }
        // The whole height at 16:9; its middle half at 32:9.
        assert_eq!(at(&mut rt, (1600, 900), 800, 2), [255, 0, 0]);
        assert_eq!(at(&mut rt, (1600, 450), 800, 2), [0x80; 3]);
        assert_eq!(at(&mut rt, (1600, 450), 800, 447), [0x80; 3]);
        // The display goes, and its picture with it.
        server.on_server(|h| {
            assert!(h.remove_output(1));
        });
        pump(&mut rt, "one display's picture", |rt| {
            rt.app().default_wallpapers_for_tests() == (0, true)
        });
        assert!(rt.app().wallpaper_loaded());
    });
}

/// A default picture that is missing or broken leaves the stand-in, on every display, and
/// login waits for nothing.
#[test]
fn without_a_default_picture_the_stand_in_shows() {
    let dir = Scratch::new();
    let broken = write(&dir, "broken.jpg", b"no picture");
    let missing = dir.file("missing.jpg").to_string_lossy().into_owned();
    for path in [broken, missing] {
        let mut harness =
            Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (640, 480), 1.0)]);
        let state = &mut harness.server.state;
        state.shell_process.pid = Some(4242);
        let stream = state.privileged_connection_for_tests();
        harness.run_with_remote(move |server| {
            let shell = shell()
                .with_default_wallpaper(only(&path))
                .with_login(Box::new(|| {}));
            let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
            pump(&mut rt, "the stand-in", |_| shown_on(&server) == [0, 1]);
            assert_eq!(rt.timers_pending(FIRST_WALLPAPER_TIMER), 1, "no wait");
            pump(&mut rt, "the other display's", |rt| {
                rt.app().default_wallpapers_for_tests() == (1, true)
            });
            assert!(!rt.app().wallpaper_loaded());
            let (from, _) = sash_shell::wallpaper::stand_in(rt.app().theme().tokens);
            let surface = (1..12)
                .find(|s| rt.buffer_size(*s) == Some((640, 480)))
                .unwrap();
            assert_eq!(first_pixel(&mut rt, surface), [from.r, from.g, from.b, 255]);
        });
    }
}

/// A chosen wallpaper wins, also a broken one (the stand-in, as before); with none chosen
/// again the default is back.
#[test]
fn a_chosen_wallpaper_wins_over_the_default() {
    let dir = Scratch::new();
    let default = write(&dir, "default.png", &png((4, 2), 0x40));
    let chosen = write(&dir, "chosen.png", &png((4, 2), 0x90));
    let broken = write(&dir, "broken.png", b"no picture");
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.settings.values.wallpaper = chosen;
    state.shell_process.pid = Some(4242);
    let stream = state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = shell().with_default_wallpaper(only(&default));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        let sample = |rt: &mut Runtime<Shell>| rt.app().wallpaper_sample().map(|p| p[0]);
        pump(&mut rt, "the chosen one", |rt| sample(rt) == Some(0x90));
        let set = |server: &Remote, value: String| {
            server.on_server(move |h| {
                let pair = ("wallpaper".to_owned(), value);
                h.server.state.broadcast_settings(&[pair]);
                h.server.flush();
            });
        };
        set(&server, String::new());
        pump(&mut rt, "the default", |rt| sample(rt) == Some(0x40));
        set(&server, broken);
        pump(&mut rt, "the stand-in", |rt| sample(rt).is_none());
    });
}

/// The top left of a surface's last picture (the lock screen draws nothing there).
fn corner(rt: &mut Runtime<Shell>, surface: u32) -> [u8; 3] {
    let p = first_pixel(rt, surface);
    [p[0], p[1], p[2]]
}

fn appearance(server: &Remote, value: &str) {
    let pair = ("appearance".to_owned(), value.to_owned());
    server.on_server(move |h| {
        h.server.state.broadcast_settings(&[pair]);
        h.server.flush();
    });
}

/// Each appearance has its default picture on the desktop, of every display, and changes to
/// the other with no gradient in between; the lock screen has the dark one throughout
/// (owner, 2026-12-27). Starting in either appearance.
#[test]
fn the_default_follows_the_appearance_and_the_lock_screen_stays_dark() {
    const LIGHT: u8 = 0xE0;
    const DARK: u8 = 0x20;
    for start in ["dark", "light"] {
        let dir = Scratch::new();
        let files = Defaults {
            light: write(&dir, "light.png", &png((4, 2), LIGHT)).into(),
            dark: write(&dir, "dark.png", &png((4, 2), DARK)).into(),
        };
        let mut harness =
            Harness::new_with_outputs(&[("A", (800, 600), 1.0), ("B", (640, 480), 1.0)]);
        let state = &mut harness.server.state;
        state.shell_process.pid = Some(4242);
        state.settings.values.appearance = match start {
            "light" => sash_theme::Appearance::Light,
            _ => sash_theme::Appearance::Dark,
        };
        let stream = state.privileged_connection_for_tests();
        harness.run_with_remote(move |server| {
            let shell = shell().with_default_wallpaper(files);
            let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
            let on = |rt: &mut Runtime<Shell>, size| {
                (1..12)
                    .find(|s| rt.buffer_size(*s) == Some(size))
                    .expect("a wallpaper")
            };
            let grey = |of: &str| [if of == "light" { LIGHT } else { DARK }; 3];
            // Dark: one picture for the other display; light: the lock screen's as well.
            let kept = |of: &str| (if of == "light" { 2 } else { 1 }, true);
            pump(&mut rt, "both displays and the lock's glass", |rt| {
                rt.app().wallpaper_loaded()
                    && rt.app().default_wallpapers_for_tests() == kept(start)
                    && rt.app_mut().lock_glass_ready()
            });
            let (a, b) = (on(&mut rt, (800, 600)), on(&mut rt, (640, 480)));
            pump(&mut rt, "drawn", |rt| {
                corner(rt, a) == grey(start) && corner(rt, b) == grey(start)
            });
            let changed = |rt: &mut Runtime<Shell>, next: &str| {
                rt.app_mut().lock_glass_ready()
                    && rt.app().default_wallpapers_for_tests() == kept(next)
                    // Only the light desktop's lock screen has a picture of its own.
                    && rt.app().lock_picture_loaded() == (next == "light")
            };
            let other = if start == "dark" { "light" } else { "dark" };
            for next in [other, start, other, start] {
                appearance(&server, next);
                pump(&mut rt, "the appearance's pictures", |rt| {
                    for surface in [a, b] {
                        let seen = corner(rt, surface);
                        assert!(
                            seen == grey("light") || seen == grey("dark"),
                            "a gradient in between: {seen:?}"
                        );
                    }
                    corner(rt, a) == grey(next) && corner(rt, b) == grey(next) && changed(rt, next)
                });
            }
            // Locked, the desktop is not drawn; the lock screen stays the dark one.
            server.on_server(|h| {
                h.chord(&[super::harness::keys::ALT, super::harness::keys::L]);
            });
            pump(&mut rt, "locked", |rt| {
                rt.app().lock_phase() == sash_shell::shell::LockPhase::Locked
                    && rt.app().lock_clock_surfaces().len() == 1
            });
            let locks = [
                rt.app().lock_surface().unwrap(),
                rt.app().lock_clock_surfaces()[0],
            ];
            for next in [start, other, start, other] {
                appearance(&server, next);
                let settled = Instant::now() + Duration::from_millis(150);
                pump(&mut rt, "the change while locked", |rt| {
                    for surface in locks {
                        assert_eq!(corner(rt, surface), grey("dark"), "the lock screen");
                    }
                    Instant::now() > settled && changed(rt, next)
                });
            }
        });
    }
}

/// One default missing or broken: the gradient of its own appearance, and the other
/// picture as it is. The lock screen in the dark one's place: the dark gradient.
#[test]
fn one_default_missing_leaves_the_other() {
    let dir = Scratch::new();
    let good = write(&dir, "good.png", &png((4, 2), 0x90));
    let broken = write(&dir, "broken.jpg", b"no picture");
    let missing = dir.file("missing.jpg").to_string_lossy().into_owned();
    let ends = |mode| {
        let c = sash_shell::wallpaper::stand_in(sash_theme::Theme::of(mode)).0;
        [c.r, c.g, c.b]
    };
    let (light, dark) = (ends(sash_theme::Mode::Light), ends(sash_theme::Mode::Dark));
    // (light's file, dark's file, the light desktop, the dark desktop, the lock screen)
    let cases = [
        (good.clone(), broken.clone(), [0x90; 3], dark, dark),
        (good.clone(), missing, [0x90; 3], dark, dark),
        (broken, good, light, [0x90; 3], [0x90; 3]),
    ];
    for (light, dark, on_light, on_dark, on_lock) in cases {
        let mut harness = Harness::new();
        let state = &mut harness.server.state;
        state.shell_process.pid = Some(4242);
        let stream = state.privileged_connection_for_tests();
        harness.run_with_remote(move |server| {
            let shell = shell().with_default_wallpaper(Defaults {
                light: light.into(),
                dark: dark.into(),
            });
            let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
            pump(&mut rt, "a wallpaper", |_| shown_on(&server) == [0]);
            let wallpaper = (1..12)
                .find(|s| rt.buffer_size(*s) == Some((800, 600)))
                .unwrap();
            pump(&mut rt, "dark", |rt| corner(rt, wallpaper) == on_dark);
            appearance(&server, "light");
            pump(&mut rt, "light", |rt| corner(rt, wallpaper) == on_light);
            server.on_server(|h| {
                h.chord(&[super::harness::keys::ALT, super::harness::keys::L]);
            });
            pump(&mut rt, "locked", |rt| {
                rt.app().lock_phase() == sash_shell::shell::LockPhase::Locked
            });
            let lock = rt.app().lock_surface().unwrap();
            assert_eq!(corner(&mut rt, lock), on_lock, "in light");
            appearance(&server, "dark");
            for _ in 0..40 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                assert_eq!(corner(&mut rt, lock), on_lock, "and in dark");
            }
        });
    }
}

/// A lock preset whose picture is the desktop's, blurred: the dark default too, in both
/// appearances, and made again when a wallpaper is chosen.
#[test]
fn a_blurred_desktop_preset_has_the_dark_default() {
    let dir = Scratch::new();
    let files = Defaults {
        light: write(&dir, "light.png", &png((4, 2), 0xE0)).into(),
        dark: write(&dir, "dark.png", &png((4, 2), 0x20)).into(),
    };
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.shell_process.pid = Some(4242);
    let stream = state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let shell = shell().with_default_wallpaper(files);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        let set = |pairs: &[(&str, &str)]| {
            let pairs: Vec<_> = pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            server.on_server(move |h| {
                h.server.state.broadcast_settings(&pairs);
                h.server.flush();
            });
        };
        pump(&mut rt, "the default", |rt| rt.app().wallpaper_loaded());
        set(&[
            ("lock.preset.1", "places=|desktop=on|blur=34"),
            ("lock.preset", "1"),
        ]);
        pump(&mut rt, "the blurred picture", |rt| {
            rt.app_mut().lock_glass_ready() && rt.app().lock_picture_loaded()
        });
        server.on_server(|h| {
            h.chord(&[super::harness::keys::ALT, super::harness::keys::L]);
        });
        pump(&mut rt, "locked", |rt| {
            rt.app().lock_phase() == sash_shell::shell::LockPhase::Locked
        });
        let lock = rt.app().lock_surface().unwrap();
        let near = |rt: &mut Runtime<Shell>, grey: u8| corner(rt, lock)[0].abs_diff(grey) < 3;
        pump(&mut rt, "dark", |rt| near(rt, 0x20));
        for next in ["light", "dark", "light"] {
            appearance(&server, next);
            for _ in 0..40 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                assert!(near(&mut rt, 0x20), "still the dark one in {next}");
            }
        }
    });
}
