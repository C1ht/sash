// SPDX-License-Identifier: Apache-2.0

//! The login screen's picture over the first desktop (arrival.rs; owner, 2026-12-25): who
//! may show it and when, that it is nothing but a picture, and that it always goes. The GPU
//! tests (ignored) draw it for real: `cargo test -p sash-wm -- --ignored gpu_arrival`.

use std::time::Duration;

use smithay::backend::{input::KeyState, renderer::ContextId};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, Remote},
    trust::Scratch,
};
use crate::{
    arrival::{LIMIT, NAMESPACE, STAND, UNSEEN},
    backend::drm::Picture,
    ghosts::LauncherSnap,
    motion::LOCK_SLIDE,
    trust::Role,
};

fn whole(layer: Layer, namespace: &str, keyboard: KeyboardInteractivity) -> LayerSpec {
    LayerSpec {
        layer,
        namespace: namespace.into(),
        anchor: Anchor::all(),
        size: (0, 0),
        margin: (0, 0, 0, 0),
        zone: -1,
        keyboard,
    }
}

/// The shell's surface as it asks for it, but for the keyboard: it asks for that too, and
/// must not get it.
fn arrival() -> LayerSpec {
    whole(Layer::Overlay, NAMESPACE, KeyboardInteractivity::Exclusive)
}

fn wallpaper() -> LayerSpec {
    whole(Layer::Background, "wallpaper", KeyboardInteractivity::None)
}

/// A login being handed over, its shell started, the clock standing still.
fn handed_over(mut harness: Harness) -> (Harness, impl FnMut() -> TestClient) {
    let state = &mut harness.server.state;
    state.motion.set_enabled(true);
    state.motion.freeze_clock();
    state.arrival.get_mut().expect();
    state.shell_process.pid = Some(4242);
    let mut stream = Some(state.privileged_connection_for_tests_as(Role::Shell));
    let shell = move || {
        let stream = stream.take().expect("one shell");
        TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
    };
    (harness, shell)
}

fn picture(h: &Harness) -> Picture {
    h.server.state.shell_picture()
}

/// What the first frame does where there is a GPU: keeps every display's picture.
fn draw_first(h: &mut Harness) {
    let state = &mut h.server.state;
    let now = state.motion.clock_now();
    let ids: Vec<_> = state.windows.monitors().iter().map(|m| m.id).collect();
    for id in ids {
        if state.arrival_surface(id).is_some() {
            let snap = LauncherSnap {
                surfaces: Vec::new(),
                scale: 1.0,
                context: ContextId::new(),
                edge: None,
            };
            state.arrival.get_mut().keep(id, snap, now);
        }
    }
}

fn flip(h: &mut Harness, monitor: usize) {
    let id = h.server.state.windows.monitor(monitor).id;
    h.server.state.arrival_flipped(id);
}

/// How far it has risen now; None: it is gone.
fn risen(h: &mut Harness) -> Option<Duration> {
    let ready = picture(h) != Picture::Nothing;
    let state = &mut h.server.state;
    let now = state.motion.clock_now();
    state.arrival.get_mut().risen(now, ready)
}

fn wait(h: &mut Harness, ms: u64) {
    h.server.state.motion.advance(Duration::from_millis(ms));
}

fn closed(client: &mut TestClient, layer: &super::client::layer::TestLayer) -> bool {
    client.roundtrip();
    client.layer_info(layer).closed
}

/// The first frame waits for it with the wallpaper; the first page flip closes the shell's
/// surface, and it rises in the lock's time with nothing of the shell's in it.
#[test]
fn the_first_frame_has_it_and_then_it_rises() {
    let (mut harness, mut shell) = handed_over(Harness::new());
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        server.on_server(|h| assert_eq!(picture(h), Picture::Nothing, "it is waited for"));
        let layer = shell.map_layer(&arrival());
        server.on_server(|h| {
            assert_eq!(picture(h), Picture::Drawn);
            draw_first(h);
            wait(h, 500);
            assert_eq!(risen(h), Some(Duration::ZERO), "nobody has seen it");
        });
        assert!(
            !closed(&mut shell, &layer),
            "kept until it is on the display"
        );
        server.on_server(|h| flip(h, 0));
        assert!(closed(&mut shell, &layer));
        shell.layer_shell().unwrap(); // the shell lives on
        layer.layer.destroy();
        layer.surface.destroy();
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(risen(h), Some(Duration::ZERO), "it starts where it stood");
            let mut frames = 0;
            while risen(h).is_some() {
                assert!(h.server.state.arrival.get_mut().is_shown());
                wait(h, 4);
                frames += 1;
                assert!(frames < 100);
            }
            assert_eq!(frames, LOCK_SLIDE.as_millis().div_ceil(4));
            assert!(!h.server.state.arrival.get_mut().is_shown());
        });
        // Never again in this session.
        let again = shell.create_layer(&arrival());
        assert!(closed(&mut shell, &again));
    });
}

/// What holds a frame up (the input devices, a probe of the display) waits while it moves,
/// but not for a display that takes no frames.
#[test]
fn nothing_waits_for_it_longer_than_it_may_be_there() {
    let (mut harness, mut shell) = handed_over(Harness::new());
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        server.on_server(|h| assert!(!moving(h)));
        shell.map_layer(&arrival());
        server.on_server(|h| {
            draw_first(h);
            assert!(moving(h));
            flip(h, 0);
            wait(h, LIMIT.as_millis() as u64 - 1);
            assert!(moving(h));
            wait(h, 1);
            assert!(!moving(h) && h.server.state.arrival.get_mut().is_shown());
        });
    });
}

fn moving(h: &mut Harness) -> bool {
    let state = &mut h.server.state;
    let now = state.motion.clock_now();
    state.arrival.get_mut().is_moving(now)
}

/// Typing and the pointer go to the desktop under it, though its surface asks for the
/// keyboard and covers everything.
#[test]
fn it_takes_no_input() {
    let (mut harness, mut shell) = handed_over(Harness::new());
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        shell.map_layer(&arrival());
        let mut app = TestClient::connect(&socket);
        let window = app.map_window();
        app.roundtrip();
        assert!(app.activated(&window), "a window can have the keyboard");
        server.on_server(|h| {
            assert!(h.keyboard_focus().is_some());
            h.pointer_to(400.0, 300.0);
            let state = &h.server.state;
            assert!(state.arrival_surface(state.windows.id).is_some());
            let pointer = state.seat.get_pointer().unwrap();
            let keyboard = state.seat.get_keyboard().unwrap();
            assert!(pointer.current_focus().is_some());
            assert!(pointer.current_focus() == keyboard.current_focus());
            h.key(30, KeyState::Pressed);
            h.key(30, KeyState::Released);
        });
    });
}

/// Only at a login that sash-dm hands over, only from the shell, not with animations off
/// and not on a locked session.
#[test]
fn nothing_else_shows_it() {
    // No handover: nothing waits, and the surface is refused.
    let (mut harness, mut shell) = handed_over(Harness::new());
    *harness.server.state.arrival.get_mut() = Default::default();
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        server.on_server(|h| assert_eq!(picture(h), Picture::Drawn));
        let layer = shell.create_layer(&arrival());
        assert!(closed(&mut shell, &layer));
    });
    // Animations off.
    let (mut harness, mut shell) = handed_over(Harness::new());
    harness.server.state.motion.set_enabled(false);
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        server.on_server(|h| assert_eq!(picture(h), Picture::Drawn));
        let layer = shell.create_layer(&arrival());
        assert!(closed(&mut shell, &layer));
    });
    // Another privileged program: a surface like any other, never this one.
    let (mut harness, _) = handed_over(Harness::new());
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |server| {
        let mut other =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        other.map_layer(&arrival());
        server.on_server(|h| {
            let state = &h.server.state;
            assert!(state.arrival_surface(state.windows.id).is_none());
        });
    });
}

/// The shell takes an undrawn one back, or dies: the first frame waits no longer, and the
/// desktop is as without it.
#[test]
fn the_shell_can_give_up() {
    let (mut harness, mut shell) = handed_over(Harness::new());
    harness.run_with_remote(move |server| {
        let mut shell = shell();
        shell.map_layer(&wallpaper());
        server.on_server(|h| assert_eq!(picture(h), Picture::Nothing));
        let layer = shell.create_layer(&arrival());
        layer.layer.destroy();
        layer.surface.destroy();
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(picture(h), Picture::Drawn);
            draw_first(h);
            flip(h, 0);
            assert_eq!(risen(h), None);
        });
    });
}

/// However the desktop, the shell and the displays behave, it goes.
#[test]
fn it_is_never_left_standing() {
    let shown = |then: fn(&mut Harness)| {
        let (mut harness, mut shell) = handed_over(Harness::new());
        harness.run_with_remote(move |server| {
            let mut shell = shell();
            shell.map_layer(&wallpaper());
            shell.map_layer(&arrival());
            server.on_server(draw_first);
            // A new surface that is never drawn: the desktop is not ready.
            shell.create_layer(&whole(Layer::Top, "dock", KeyboardInteractivity::None));
            shell.roundtrip();
            server.on_server(then);
        });
    };
    // A desktop that is never ready.
    shown(|h| {
        flip(h, 0);
        assert_eq!(picture(h), Picture::Nothing);
        let mut stood = 0;
        while risen(h) == Some(Duration::ZERO) {
            wait(h, 1);
            stood += 1;
        }
        let stand = STAND.as_millis();
        assert!((stand..=stand + 2).contains(&stood), "{stood}");
        for _ in 0..LOCK_SLIDE.as_millis() {
            wait(h, 1);
            risen(h);
        }
        assert_eq!(risen(h), None);
    });
    // One frame, then none for as long as it may be there.
    shown(|h| {
        flip(h, 0);
        assert!(risen(h).is_some());
        wait(h, LIMIT.as_millis() as u64);
        assert_eq!(risen(h), None);
    });
    // No page flip is ever reported.
    shown(|h| {
        wait(h, UNSEEN.as_millis() as u64);
        assert_eq!(risen(h), None);
    });
    // Frames are asked for as long as it is there, so that it does go.
    shown(|h| {
        flip(h, 0);
        h.take_redraw();
        h.server.state.frame_started();
        assert!(h.take_redraw() || h.server.state.redraw_wanted_on(0));
    });
}

/// With several displays each shows its own, and they leave together: when the last one
/// shows it.
#[test]
fn several_displays_rise_together() {
    let outputs = [("A", (800, 600), 1.0), ("B", (600, 800), 1.5)];
    let (mut harness, mut shell) = handed_over(Harness::new_with_outputs(&outputs));
    harness.run_with_remote(move |server: Remote| {
        let mut shell = shell();
        for n in 0..2 {
            let output = shell.bind_output_n(n);
            let papers = [wallpaper(), arrival()].map(|spec| {
                let layer = shell.create_layer_on(&spec, Some(&output));
                shell.roundtrip();
                shell.ack_and_commit_layer(&layer);
                layer
            });
            std::mem::forget(papers);
            server.on_server(move |h| {
                let want = [Picture::Nothing, Picture::Drawn][n];
                assert_eq!(picture(h), want, "every display's is waited for");
            });
        }
        server.on_server(|h| {
            draw_first(h);
            flip(h, 0);
            for _ in 0..20 {
                wait(h, 4);
                assert_eq!(risen(h), Some(Duration::ZERO), "the other is dark still");
            }
            flip(h, 1);
            risen(h);
            wait(h, 4);
            assert_eq!(risen(h), Some(Duration::from_millis(4)));
        });
    });
}

/// A lock while it stands or rises: it is gone at once, and the lock is as ever. None is
/// taken on a locked session.
#[test]
fn a_lock_wins_at_once() {
    for flipped in [false, true] {
        let (mut harness, mut shell) = handed_over(Harness::new());
        harness.run_with_remote(move |server| {
            let mut shell = shell();
            shell.map_layer(&wallpaper());
            let layer = shell.map_layer(&arrival());
            server.on_server(move |h| {
                draw_first(h);
                if flipped {
                    flip(h, 0);
                    risen(h);
                    wait(h, 20);
                    assert!(risen(h).is_some());
                }
            });
            let lock = shell.lock();
            shell.roundtrip();
            server.on_server(|h| {
                assert!(h.server.state.session_lock.active());
                assert_eq!(h.server.state.lock_state_name(), "pending");
                let arrival = h.server.state.arrival.get_mut();
                assert!(!arrival.is_shown() && !arrival.is_open());
            });
            assert!(!shell.is_locked(&lock), "its own lock surface comes first");
            assert!(closed(&mut shell, &layer));
            let again = shell.create_layer(&arrival());
            assert!(closed(&mut shell, &again));
        });
    }
}

/// The shell is told at the start of such a login, and only then.
#[test]
fn only_the_login_after_a_login_screen_is_told() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.shell_process.login = true;
    assert_eq!(state.login_variables(), ["SASH_LOGIN"], "ly, or nested");
    state.arrival.get_mut().expect();
    assert!(state.login_variables().is_empty(), "a restart");
    state.shell_process.login = true;
    assert_eq!(state.login_variables(), ["SASH_LOGIN", "SASH_ARRIVAL"]);
    // A shell that ends before it drew it: the next one is not waited for.
    state.motion.set_enabled(true);
    assert!(state.arrival_missing());
    state.shell_process.pid = Some(4242);
    state.trust.fake_starts = true;
    state.shell_closed(4242);
    assert!(!state.arrival_missing());
}

/// Monitor `m` drawn for real over magenta; every row of it has to be one colour: theirs.
#[cfg(debug_assertions)]
pub(super) fn rows(
    renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
    h: &Harness,
    m: usize,
    scale: f64,
) -> Vec<[u8; 3]> {
    use crate::render;
    use smithay::{
        backend::{
            allocator::Fourcc,
            renderer::{
                Bind, ExportMem, Offscreen, damage::OutputDamageTracker, gles::GlesTexture,
            },
        },
        utils::{Buffer, Physical, Rectangle, Size, Transform},
    };
    let logical = h.server.state.windows.monitor(m).layout.output();
    let px = |v: i32| (f64::from(v) * scale).round() as i32;
    let (w, h_px) = (px(logical.w), px(logical.h));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (w, h_px).into())
        .expect("a buffer");
    let elements = render::monitor_elements(&h.server.state, renderer, m, scale);
    let mut framebuffer = renderer.bind(&mut target).expect("bind");
    OutputDamageTracker::new(
        Size::<i32, Physical>::from((w, h_px)),
        scale,
        Transform::Normal,
    )
    .render_output(
        renderer,
        &mut framebuffer,
        0,
        &elements,
        [1.0, 0.0, 1.0, 1.0],
    )
    .expect("render");
    let area = Rectangle::from_size(Size::<i32, Buffer>::from((w, h_px)));
    let copy = renderer
        .copy_framebuffer(&framebuffer, area, Fourcc::Abgr8888)
        .expect("copy");
    let pixels = renderer.map_texture(&copy).expect("map").to_vec();
    // One colour a row, everywhere: its colour.
    pixels
        .chunks((w * 4) as usize)
        .map(|row| {
            let first = [row[0], row[1], row[2]];
            assert!(row.chunks(4).all(|p| p[..3] == first), "a whole row");
            first
        })
        .collect::<Vec<_>>()
}

/// Drawn for real, at each scale: exactly the shell's pixels in place, then those pixels
/// moved up with the desktop under them (no third colour, no gap), then only the desktop.
/// The shell's surface is gone from the first page flip on.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_arrival_rises_over_the_desktop() {
    const PAPER: u32 = 0xff_20_40_60; // what the test client draws
    let frame = rows;
    for scale in [1.0, 1.5, 2.0] {
        let outputs = [("A", (1200, 900), scale), ("B", (900, 1200), scale)];
        let (harness, mut shell) = handed_over(Harness::new_with_outputs(&outputs));
        let mut harness = harness;
        let mut keep = Vec::new();
        harness.run_with_remote({
            let keep = &mut keep;
            let (tx, rx) = std::sync::mpsc::channel();
            let run = move |_server: Remote| {
                let mut shell = shell();
                for n in 0..2 {
                    let output = shell.bind_output_n(n);
                    for (spec, colour) in [(wallpaper(), 0xff_c0_c0_c0), (arrival(), PAPER)] {
                        let layer = shell.create_layer_on(&spec, Some(&output));
                        shell.roundtrip();
                        shell.commit_layer_colour(&layer, colour);
                        std::mem::forget(layer);
                    }
                }
                tx.send(shell).unwrap();
            };
            keep.push(rx);
            run
        });
        let client = keep[0].recv().unwrap();
        let mut renderer = super::gpu::renderer();
        let (paper, desktop) = ([0x20, 0x40, 0x60], [0xc0, 0xc0, 0xc0]);
        for m in 0..2 {
            harness.server.state.frame_started();
            let first = frame(&mut renderer, &harness, m, scale);
            assert!(
                first.iter().all(|c| *c == paper),
                "x{scale}: the first frame"
            );
        }
        flip(&mut harness, 0);
        flip(&mut harness, 1);
        // The shell goes: nothing of the picture is its any more.
        drop(client);
        let mut heights = [Vec::new(), Vec::new()];
        for _ in 0..90 {
            harness.server.state.frame_started();
            for (m, seen) in heights.iter_mut().enumerate() {
                let rows = frame(&mut renderer, &harness, m, scale);
                let left = rows.iter().take_while(|c| **c == paper).count();
                assert!(
                    rows[left..].iter().all(|c| *c == desktop),
                    "x{scale}: the desktop under it and nothing else"
                );
                seen.push((left, rows.len()));
            }
            wait(&mut harness, 4);
        }
        for seen in heights {
            assert_eq!(seen[0].0, seen[0].1, "x{scale}: it starts in place");
            assert!(seen.windows(2).all(|w| w[1].0 <= w[0].0), "only up");
            assert_eq!(seen.last().unwrap().0, 0, "and is gone");
            let steps = seen
                .iter()
                .filter(|(left, all)| *left > 0 && left < all)
                .count();
            assert!(steps > 30, "x{scale}: {steps} pictures of it on its way");
        }
    }
}

/// The real shell, told as at such a login: its picture is there with its wallpaper and
/// dock, on both displays, and once it is on the display the shell keeps nothing of it. A
/// shell that is not told makes none.
#[test]
fn the_real_shell_draws_it_once() {
    use sash_shell::{apps::Apps, shell::Shell};
    use sash_ui::app::Runtime;
    for told in [true, false] {
        let dir = Scratch::new();
        let folder = dir.file("shared");
        let outputs = [("A", (800, 600), 1.0), ("B", (600, 800), 1.5)];
        let (mut harness, _) = handed_over(Harness::new_with_outputs(&outputs));
        let state = &mut harness.server.state;
        state.trust.fake_starts = true;
        let stream = state.privileged_connection_for_tests();
        harness.run_with_remote(move |server: Remote| {
            let mut shell = Shell::new(Apps::from_entries(Vec::new()), None);
            if told {
                shell = shell.with_arrival(&folder, 1000);
            }
            let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
            let ask = |f: fn(&mut Harness) -> bool| {
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| tx.send(f(h)).unwrap());
                rx.recv().unwrap()
            };
            let deadline = std::time::Instant::now() + super::harness::WAIT;
            let pump = |rt: &mut Runtime<Shell>, what: &str, done: &dyn Fn(&Shell) -> bool| {
                while !done(rt.app()) {
                    assert!(std::time::Instant::now() < deadline, "{what}");
                    rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                }
            };
            let desktop = |_: &Shell| {
                ask(|h| {
                    let names = ["wallpaper", "dock"];
                    let entries = &h.server.state.layers.entries;
                    let mapped = |n: &str| {
                        let of = |e: &&crate::layer_shell::LayerEntry| e.namespace == n;
                        entries
                            .iter()
                            .filter(of)
                            .filter(|e| e.mapped.is_some())
                            .count()
                    };
                    names.iter().all(|n| mapped(n) == 2)
                })
            };
            pump(&mut rt, "the desktop", &desktop);
            if !told {
                assert!(!rt.app().is_arriving());
                assert!(ask(|h| h.server.state.arrival_missing()));
                return;
            }
            pump(&mut rt, "the picture", &|_| {
                ask(|h| picture(h) == Picture::Drawn)
            });
            assert_eq!(rt.app().arrival_surfaces().len(), 2);
            server.on_server(|h| {
                draw_first(h);
                flip(h, 0);
            });
            pump(&mut rt, "its end", &|shell| !shell.is_arriving());
            pump(&mut rt, "its surfaces' end", &|_| {
                ask(|h| !h.server.state.layers.entries.iter().any(|e| e.arrival))
            });
        });
    }
}
