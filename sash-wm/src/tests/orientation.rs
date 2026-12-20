// SPDX-License-Identifier: Apache-2.0

//! Orientation (owner, 2026-12-19): the output turned 90, 180 or 270. The layout's
//! logical output swaps for 90 and 270 with its outer edges pinned at every scale; tiles
//! cover it with exact gaps; an absolute pointer on the panel lands on the window drawn
//! there; a panel (the dock's place) and the usable area follow the turned output;
//! `monitor.transform` goes on the display trial (back by itself unless kept, saved
//! only when kept, read back at startup); only Settings may set it. The rendered frame
//! (turned) and screenshots (upright) are checked with a GPU in tests/gpu.rs.

use std::time::{Duration, Instant};

use smithay::{
    backend::input::ButtonState,
    utils::{Physical, Rectangle, Transform},
};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, Remote},
};
use crate::{
    layout::{
        Rect, WindowId,
        gaps::{Gaps, logical_output_size, physical_gap},
    },
    output::{SCALES, TRANSFORMS},
    seat::BTN_LEFT,
    trust::Role,
};

const INVALID: u32 = 1;
const READ_ONLY: u32 = 2;

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().unwrap()
}

/// Puts the harness's output at `mode` (physical, as the panel scans out), `scale`
/// and `transform`, the layout on its logical size.
fn turn(h: &mut Harness, mode: (i32, i32), scale: f64, transform: Transform) {
    let state = &mut h.server.state;
    let output = state.output().cloned().expect("output");
    crate::output::set_size(&output, mode.into());
    state.set_output_transform(transform);
    // Lays out on the logical size whatever changed.
    state.set_output_scale(scale);
}

fn swapped((w, h): (i32, i32), transform: Transform) -> (i32, i32) {
    match transform {
        Transform::_90 | Transform::_270 => (h, w),
        _ => (w, h),
    }
}

/// The logical output is round(upright physical / scale) on each axis, the upright
/// size being the mode's with width and height swapped for 90 and 270; its outer
/// edges land exactly on the upright physical edges (exact coverage), at every
/// transform, scale and common resolution (the 175% cases of Scale S1 included,
/// turned).
#[test]
fn the_logical_output_turns_and_its_edges_stay_pinned() {
    let mut harness = Harness::new();
    for mode in [
        (5120, 1440),
        (3440, 1440),
        (3840, 2160),
        (2560, 1440),
        (1920, 1080),
        (800, 600),
    ] {
        for scale in SCALES {
            for transform in TRANSFORMS {
                turn(&mut harness, mode, scale, transform);
                let state = &harness.server.state;
                let output = state.output().unwrap();
                let upright = swapped(mode, transform);
                let what = format!("{mode:?} x{scale} {transform:?}");
                assert_eq!(crate::output::transform_of(output), transform, "{what}");
                assert_eq!(crate::output::mode_size(output), mode.into(), "{what}");
                assert_eq!(
                    crate::output::physical_size(output),
                    upright.into(),
                    "{what}"
                );
                let logical = state.windows.layout.output();
                assert_eq!(
                    (logical.w, logical.h),
                    logical_output_size(upright, scale),
                    "{what}"
                );
                let px = state.px(scale);
                assert_eq!((px.x(0), px.y(0)), (0, 0), "{what}");
                assert_eq!((px.x(logical.w), px.y(logical.h)), upright, "{what}");
                // Every interior edge maps inside, in order.
                let mut last = 0;
                for x in 1..=logical.w {
                    let p = px.x(x);
                    assert!(p >= last && p <= upright.0, "{what}: x {x} -> {p}");
                    last = p;
                }
            }
        }
    }
}

/// Opens `n` tiled windows, each splitting the focused one.
fn open_tiled(socket: &std::path::Path, server: &Remote, n: usize) -> Vec<TestClient> {
    let mut clients = Vec::new();
    for _ in 0..n {
        let mut c = TestClient::connect(socket);
        let w = c.map_window();
        server.pointer_over_focused();
        std::mem::forget(w);
        clients.push(c);
    }
    clients
}

/// Three tiles (1 | 2 / 3) on a turned output at scales 1, 1.5 and 2: every visible
/// rectangle lies inside the upright physical output, 13 px (the outer gap rounded once
/// per scale) from each output edge it borders and 8 px (likewise) from each
/// neighbour, so the tiles and gaps cover it exactly.
#[test]
fn tiles_cover_the_turned_output_with_exact_gaps() {
    let mut harness = Harness::new();
    harness.server.state.windows.layout.set_gaps(Gaps::DEFAULT);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _clients = open_tiled(&socket, &server, 3);
        for transform in TRANSFORMS {
            for scale in [1.0, 1.5, 2.0] {
                let what = format!("{transform:?} x{scale}");
                let (rects, upright) = ask(&server, move |h| {
                    turn(h, (1920, 1080), scale, transform);
                    let state = &h.server.state;
                    let px = state.px(scale);
                    let rects: Vec<Rectangle<i32, Physical>> = (1..=3)
                        .map(|i| {
                            state
                                .windows
                                .layout
                                .frame(WindowId(i), px)
                                .expect("a frame")
                                .physical
                        })
                        .collect();
                    let o = crate::output::physical_size(state.output().unwrap());
                    (rects, (o.w, o.h))
                });
                let (outer, inner) = (physical_gap(13, scale), physical_gap(8, scale));
                let left = rects.iter().map(|r| r.loc.x).min().unwrap();
                let top = rects.iter().map(|r| r.loc.y).min().unwrap();
                let right = rects.iter().map(|r| r.loc.x + r.size.w).max().unwrap();
                let bottom = rects.iter().map(|r| r.loc.y + r.size.h).max().unwrap();
                assert_eq!(
                    (left, top, upright.0 - right, upright.1 - bottom),
                    (outer, outer, outer, outer),
                    "{what}: {rects:?}"
                );
                // Neighbours: side by side (overlapping rows) or stacked.
                let mut pairs = 0;
                for a in &rects {
                    for b in &rects {
                        let rows = a.loc.y < b.loc.y + b.size.h && b.loc.y < a.loc.y + a.size.h;
                        let cols = a.loc.x < b.loc.x + b.size.w && b.loc.x < a.loc.x + a.size.w;
                        if rows && b.loc.x > a.loc.x + a.size.w - 1 {
                            assert_eq!(b.loc.x - (a.loc.x + a.size.w), inner, "{what}");
                            pairs += 1;
                        }
                        if cols && b.loc.y > a.loc.y + a.size.h - 1 {
                            assert_eq!(b.loc.y - (a.loc.y + a.size.h), inner, "{what}");
                            pairs += 1;
                        }
                    }
                }
                assert!(pairs >= 2, "{what}: {rects:?}");
            }
        }
    });
}

/// Where a point of the panel (as scanned out, `mode` pixels) is in the upright
/// logical output, by hand for the 800 x 600 panel at scale 1: Smithay draws the
/// upright picture with the inverse of the output's transform (gpu.rs checks the
/// drawing agrees).
fn by_hand(transform: Transform, (x, y): (f64, f64)) -> (f64, f64) {
    match transform {
        Transform::_90 => (600.0 - y, x),
        Transform::_180 => (800.0 - x, 600.0 - y),
        Transform::_270 => (y, 800.0 - x),
        _ => (x, y),
    }
}

/// An absolute pointer (a tablet, the nested window, a VM's pointer) points at the
/// panel as it is scanned out: at every transform its position is turned into the
/// upright layout, and a click there lands on the window under it.
#[test]
fn a_click_on_the_panel_lands_on_the_window_drawn_there() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let _clients = open_tiled(&socket, &server, 2);
        for transform in TRANSFORMS {
            ask(&server, move |h| turn(h, (800, 600), 1.0, transform));
            // Spots on the panel and where they land, by hand.
            for spot in [
                (100.0, 100.0),
                (700.0, 500.0),
                (650.0, 120.0),
                (90.0, 480.0),
            ] {
                let want = by_hand(transform, spot);
                let (at, focused, under) = ask(&server, move |h| {
                    let fraction = (spot.0 / 800.0, spot.1 / 600.0);
                    h.server.state.pointer_moved_on_panel(fraction.into(), 0);
                    h.server.flush();
                    h.button(BTN_LEFT, ButtonState::Pressed);
                    h.button(BTN_LEFT, ButtonState::Released);
                    let at = h
                        .server
                        .state
                        .seat
                        .get_pointer()
                        .unwrap()
                        .current_location();
                    let layout = &h.server.state.windows.layout;
                    let under = (1..=2).find(|i| {
                        layout
                            .rect_of(WindowId(*i))
                            .is_some_and(|r: Rect| r.contains(want.0 as i32, want.1 as i32))
                    });
                    (at, h.keyboard_focus(), under)
                });
                let what = format!("{transform:?} {spot:?}");
                assert!(
                    (at.x - want.0).abs() < 1e-6 && (at.y - want.1).abs() < 1e-6,
                    "{what}: the pointer at {at:?}, by hand {want:?}"
                );
                assert!(under.is_some(), "{what}");
                assert_eq!(focused, under, "{what}: the click focused the window there");
            }
        }
    });
}

/// A panel along the bottom (the dock's place) on a turned output: it is configured
/// as wide as the upright logical output and reserves its zone at the upright bottom;
/// the usable area and the tiles follow.
#[test]
fn a_bottom_panel_and_the_usable_area_follow_the_turned_output() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut panel = TestClient::from_connection(Connection::from_socket(stream).unwrap());
        let spec = LayerSpec {
            layer: Layer::Top,
            namespace: "dock".into(),
            anchor: Anchor::Bottom | Anchor::Left | Anchor::Right,
            size: (0, 97),
            margin: (0, 0, 13, 0),
            zone: 110,
            keyboard: KeyboardInteractivity::None,
        };
        let layer = panel.map_layer(&spec);
        let _clients = open_tiled(&socket, &server, 1);
        for transform in TRANSFORMS {
            let before = panel.layer_info(&layer).configures.len();
            ask(&server, move |h| turn(h, (2560, 1440), 1.0, transform));
            panel.roundtrip();
            if panel.layer_info(&layer).configures.len() > before {
                panel.ack_and_commit_layer(&layer);
                panel.roundtrip();
            }
            let (w, h) = swapped((2560, 1440), transform);
            let configured = *panel.layer_info(&layer).configures.last().unwrap();
            assert_eq!(
                (configured.1, configured.2),
                (w as u32, 97),
                "{transform:?}"
            );
            let (usable, tile) = ask(&server, |h| {
                let layout = &h.server.state.windows.layout;
                (layout.area(), layout.rect_of(WindowId(1)))
            });
            assert_eq!(usable, Rect::new(0, 0, w, h - 110), "{transform:?}");
            assert_eq!(tile, Some(usable), "{transform:?}");
        }
    });
}

fn value(c: &TestClient, key: &str) -> String {
    c.events
        .settings
        .values
        .get(key)
        .cloned()
        .unwrap_or_default()
}

fn wait(settings: &mut TestClient, what: &str, done: impl Fn(&TestClient) -> bool) {
    let start = Instant::now();
    while !done(settings) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
        settings.roundtrip();
    }
}

/// `monitor.transform`: Settings sets it; it applies at once (the logical output
/// swaps), goes back by itself unless kept, and only a kept transform is saved;
/// anything but the four texts is refused, and only Settings may set it. A transform
/// and a scale tried together are kept or reverted together.
#[test]
fn a_tried_orientation_goes_back_unless_kept_and_only_a_kept_one_is_saved() {
    let dir = std::env::temp_dir().join(format!("sash-transform-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.server.state.monitor.trial_length = Duration::from_millis(600);
    harness.server.state.settings.path = Some(path.clone());
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let saved = path.clone();
    harness.run_with_remote(move |server| {
        let mut settings = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        let mut shell = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.transform"), "normal");
        assert_eq!(value(&shell, "monitor.headless.transform"), "normal");
        let now = |server: &Remote| {
            ask(server, |h| {
                let s = &h.server.state;
                let o = s.windows.layout.output();
                (s.output_transform(), o.w, o.h)
            })
        };
        let object = settings.events.settings.object.clone().unwrap();

        // Refused: not one of the four, and the shell.
        for bad in ["", "Normal", "0", "45", "flipped", "90 "] {
            object.set("monitor.headless.transform".into(), bad.into());
        }
        settings.roundtrip();
        assert_eq!(settings.events.settings.refused.len(), 6);
        assert!(
            settings
                .events
                .settings
                .refused
                .iter()
                .all(|(k, r)| k == "monitor.headless.transform" && *r == INVALID)
        );
        let shell_object = shell.events.settings.object.clone().unwrap();
        shell_object.set("monitor.headless.transform".into(), "90".into());
        shell.roundtrip();
        assert_eq!(
            shell.events.settings.refused,
            [("monitor.headless.transform".into(), READ_ONLY)]
        );
        assert_eq!(now(&server), (Transform::Normal, 800, 600));

        // 90 on trial: portrait at once, sent to every bound client; 270 during the
        // trial still goes back to normal, by itself, nothing saved.
        object.set("monitor.headless.transform".into(), "90".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "on");
        assert_eq!(value(&settings, "monitor.headless.transform"), "90");
        assert_eq!(value(&shell, "monitor.headless.transform"), "90");
        assert_eq!(now(&server), (Transform::_90, 600, 800));
        object.set("monitor.headless.transform".into(), "270".into());
        settings.roundtrip();
        assert_eq!(now(&server), (Transform::_270, 600, 800));
        wait(&mut settings, "the trial ends", |s| {
            value(s, "monitor.trial") == "off"
        });
        assert_eq!(value(&settings, "monitor.headless.transform"), "normal");
        assert_eq!(now(&server), (Transform::Normal, 800, 600));
        assert!(
            !std::fs::read_to_string(&saved)
                .unwrap_or_default()
                .contains("monitor.transform=270"),
            "never saved"
        );

        // Revert asked for at once.
        object.set("monitor.headless.transform".into(), "180".into());
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.transform"), "normal");
        assert_eq!(value(&settings, "monitor.trial"), "off");

        // 180 kept: saved, and the timer no longer goes back.
        object.set("monitor.headless.transform".into(), "180".into());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        std::thread::sleep(Duration::from_millis(900));
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.headless.transform"), "180");
        assert_eq!(now(&server), (Transform::_180, 800, 600));
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.transform=180\n"), "{kept}");

        // The transform in use set again: kept at once, no trial.
        object.set("monitor.headless.transform".into(), "180".into());
        settings.roundtrip();
        assert_eq!(value(&settings, "monitor.trial"), "off");

        // With the scale: tried together, back together (each to what was kept).
        object.set("monitor.headless.transform".into(), "90".into());
        object.set("monitor.headless.scale".into(), "1.5".into());
        settings.roundtrip();
        let want = logical_output_size((600, 800), 1.5);
        assert_eq!(now(&server), (Transform::_90, want.0, want.1));
        wait(&mut settings, "the joint trial ends", |s| {
            value(s, "monitor.trial") == "off"
        });
        assert_eq!(value(&settings, "monitor.headless.transform"), "180");
        assert_eq!(value(&settings, "monitor.headless.scale"), "1");
        assert_eq!(now(&server), (Transform::_180, 800, 600));
        // And kept together.
        object.set("monitor.headless.transform".into(), "270".into());
        object.set("monitor.headless.scale".into(), "2".into());
        object.set("monitor.trial".into(), "keep".into());
        settings.roundtrip();
        let kept = std::fs::read_to_string(&saved).expect("the state file");
        assert!(kept.contains("monitor.transform=270\n"), "{kept}");
        assert!(kept.contains("monitor.scale=2\n"), "{kept}");
        assert_eq!(now(&server), (Transform::_270, 300, 400));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nested (no modes to choose): the orientation still changes and goes on trial.
#[test]
fn nested_turns_the_output() {
    let mut harness = Harness::new();
    harness.server.state.set_window_size(1280, 800);
    harness.server.state.monitor.trial_length = Duration::from_secs(30);
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut settings = TestClient::from_connection(Connection::from_socket(settings).unwrap());
        settings.roundtrip();
        let object = settings.events.settings.object.clone().unwrap();
        object.set("monitor.headless.transform".into(), "270".into());
        settings.roundtrip();
        assert!(settings.events.settings.refused.is_empty());
        assert_eq!(value(&settings, "monitor.trial"), "on");
        assert_eq!(
            ask(&server, |h| h.server.state.output_transform()),
            Transform::_270
        );
        object.set("monitor.trial".into(), "revert".into());
        settings.roundtrip();
        assert_eq!(
            ask(&server, |h| h.server.state.output_transform()),
            Transform::Normal
        );
    });
}

/// The state file: a kept transform is read back and applied at startup (the output
/// turned, the layout on the swapped size); anything but the four texts is ignored.
#[test]
fn the_kept_orientation_is_read_back_and_garbage_ignored() {
    let s = crate::settings::Settings::parse("monitor.transform=90\nmonitor.scale=2\n");
    assert_eq!(s.monitor_transform, "90");
    assert!(s.serialize().contains("monitor.transform=90\n"));
    assert_eq!(
        crate::settings::Settings::default().monitor_transform,
        "normal"
    );
    for bad in [
        "monitor.transform=",
        "monitor.transform=0",
        "monitor.transform=Portrait",
        "monitor.transform=flipped-90",
        "monitor.transform=-90",
    ] {
        assert_eq!(
            crate::settings::Settings::parse(bad).monitor_transform,
            "normal",
            "{bad}"
        );
    }
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.settings.values = s;
    state.apply_kept_monitor();
    assert_eq!(state.output_transform(), Transform::_90);
    let o = state.windows.layout.output();
    assert_eq!((o.w, o.h), (300, 400));
}

/// A pointer left outside the output when it turns (800 x 600 to 600 x 800) is moved
/// to the nearest point inside, as a refresh (the keyboard focus stays).
#[test]
fn the_pointer_stays_on_the_turned_output() {
    let mut harness = Harness::new();
    harness.pointer_to(780.0, 300.0);
    harness.server.state.set_output_transform(Transform::_90);
    let at = harness
        .server
        .state
        .seat
        .get_pointer()
        .unwrap()
        .current_location();
    assert_eq!((at.x, at.y), (599.0, 300.0));
}
