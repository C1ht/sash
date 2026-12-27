// SPDX-License-Identifier: Apache-2.0

//! The dock on another side of the screen (owner, 2026-12-27: beside the dock stood a second
//! one, only glass and an outline): whatever side was saved and however it is changed, each
//! monitor has one dock, one reserved zone and nothing left where the dock was.

#[cfg(debug_assertions)]
use std::cell::RefCell;
use std::time::Duration;

use sash_shell::{dock, shell::Shell};
use sash_ui::app::Runtime;
use smithay::desktop::PopupManager;
#[cfg(debug_assertions)]
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Buffer, Physical, Rectangle, Size, Transform},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    dock_use::{apps, ask, at_spot, click, idle, press_control, settle, start, until},
    harness::{Harness, Remote},
    shell_app::{menu_rows, pump},
};
use crate::{
    layout::Rect,
    seat::{BTN_LEFT, BTN_RIGHT},
    trust::Role,
};

#[cfg(debug_assertions)]
const SIZE: (i32, i32) = (800, 600);

/// The buffers a display draws into in turn.
#[cfg(debug_assertions)]
struct Screen {
    gpu: GlesRenderer,
    buffers: Vec<GlesTexture>,
    damage: OutputDamageTracker,
    n: usize,
}

#[cfg(debug_assertions)]
thread_local! {
    static SCREEN: RefCell<Option<Screen>> = const { RefCell::new(None) };
}

#[cfg(debug_assertions)]
fn read(gpu: &mut GlesRenderer, t: &mut GlesTexture) -> Vec<u8> {
    let fb = gpu.bind(t).expect("bind");
    let all = Rectangle::from_size(Size::<i32, Buffer>::from(SIZE));
    let copy = gpu
        .copy_framebuffer(&fb, all, Fourcc::Abgr8888)
        .expect("copy");
    gpu.map_texture(&copy).expect("map").to_vec()
}

#[cfg(debug_assertions)]
fn buffer(gpu: &mut GlesRenderer) -> GlesTexture {
    gpu.create_buffer(Fourcc::Abgr8888, SIZE.into())
        .expect("buffer")
}

/// Draws a frame as DRM does: only what changed, over the picture of three frames ago. It
/// has to be the whole picture, which it gives.
#[cfg(debug_assertions)]
fn frame(h: &mut Harness) -> Vec<u8> {
    SCREEN.with_borrow_mut(|s| {
        let s = s.get_or_insert_with(|| {
            let mut gpu = super::gpu::renderer();
            Screen {
                buffers: (0..3).map(|_| buffer(&mut gpu)).collect(),
                gpu,
                damage: OutputDamageTracker::new(SIZE, 1.0, Transform::Normal),
                n: 0,
            }
        });
        let state = &mut h.server.state;
        state.frame_started();
        let elements = crate::render::output_elements(state, &mut s.gpu, 1.0);
        let clear = crate::render::clear_color(state);
        let age = if s.n < 3 { 0 } else { 3 };
        let k = s.n % 3;
        s.n += 1;
        {
            let mut fb = s.gpu.bind(&mut s.buffers[k]).expect("bind");
            let _ = s
                .damage
                .render_output(&mut s.gpu, &mut fb, age, &elements, clear)
                .expect("render");
        }
        let got = read(&mut s.gpu, &mut s.buffers[k]);
        let mut whole = buffer(&mut s.gpu);
        {
            let mut fb = s.gpu.bind(&mut whole).expect("bind");
            let _ =
                OutputDamageTracker::new(Size::<i32, Physical>::from(SIZE), 1.0, Transform::Normal)
                    .render_output(&mut s.gpu, &mut fb, 0, &elements, clear)
                    .expect("render");
        }
        let want = read(&mut s.gpu, &mut whole);
        let bad = got
            .chunks(4)
            .zip(want.chunks(4))
            .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3))
            .count();
        assert_eq!(bad, 0, "pixels left from an earlier frame");
        want
    })
}

/// What the shell has on the screen: each layer surface's name, monitor and place, whether
/// it is glass, and how many popups it has.
type Alive = Vec<(String, usize, Rect, bool, usize)>;

fn alive(h: &mut Harness) -> Alive {
    let state = &h.server.state;
    let of = |e: &crate::layer_shell::LayerEntry| {
        let surface = e.handle.wl_surface();
        (
            e.namespace.clone(),
            state.layer_monitor(e),
            e.rect,
            crate::blur::region_of(surface).is_some(),
            PopupManager::popups_for_surface(surface).count(),
        )
    };
    state.layers.entries.iter().map(of).collect()
}

/// Each monitor (`sizes`) has its dock at `side` and nothing else that is glass; with
/// `hides`, one edge strip and no zone, else no strip and one zone.
fn one_dock_each(rt: &mut Runtime<Shell>, server: &Remote, side: &str, hides: bool, what: &str) {
    let right = |(alive, areas): &(Alive, Vec<(Rect, Rect)>)| {
        areas.iter().enumerate().all(|(m, (output, area))| {
            let here = || alive.iter().filter(move |a| a.1 == m);
            let docks: Vec<Rect> = here().filter(|a| a.0 == "dock").map(|a| a.2).collect();
            let placed = |r: &Rect| match side {
                "left" => r.right() <= 94 && r.h > r.w,
                "right" => r.x >= output.w - 94 && r.h > r.w,
                _ => r.y >= output.h - 94 && r.w > r.h,
            };
            let zone = if hides { 0 } else { 94 };
            matches!(&docks[..], [dock] if placed(dock))
                && here().filter(|a| a.3).count() == 1
                && here().all(|a| a.4 == 0)
                && here().filter(|a| a.0 == "dock-edge").count() == usize::from(hides)
                && (output.w - area.w) + (output.h - area.h) == zone
        })
    };
    let look = |h: &mut Harness| {
        let monitors = h.server.state.windows.monitors();
        let areas: Vec<(Rect, Rect)> = monitors
            .iter()
            .map(|m| (m.layout.output(), m.layout.area()))
            .collect();
        (alive(h), areas)
    };
    until(rt, server, what, look, right);
    // And it stays so.
    settle(rt);
    let now = ask(server, look);
    assert!(right(&now), "{what}: {now:?}");
}

fn saved(mut harness: Harness, side: &str, hide: &str) -> Harness {
    harness.timeout = Duration::from_secs(60);
    let values = &mut harness.server.state.settings.values;
    values.set("dock_position", side).expect("a side");
    values.set("dock.autohide", hide).expect("on or off");
    harness
}

fn settings_app(stream: std::os::unix::net::UnixStream) -> (TestClient, impl Fn(&str, &str)) {
    let app = TestClient::from_connection(
        wayland_client::Connection::from_socket(stream).expect("connection"),
    );
    let object = app.events.settings.object.clone().expect("settings");
    let connection = app.conn.clone();
    let set = move |key: &str, value: &str| {
        object.set(key.into(), value.into());
        connection.flush().expect("sent");
    };
    (app, set)
}

/// The settings come before the shell makes its docks: a saved side other than the bottom
/// made each dock twice. The first was never drawn, nor destroyed when the dock moved.
#[test]
fn a_saved_side_makes_one_dock_and_moving_it_leaves_none() {
    let one: &[(&str, (i32, i32), f64)] = &[("A", (800, 600), 1.0)];
    let two: &[(&str, (i32, i32), f64)] = &[("A", (800, 600), 1.0), ("B", (900, 700), 1.0)];
    for outputs in [one, two] {
        for hide in ["off", "on"] {
            for side in ["bottom", "left", "right"] {
                let harness = saved(Harness::new_with_outputs(outputs), side, hide);
                moved_from(harness, side, hide);
            }
        }
    }
}

fn moved_from(mut harness: Harness, side: &'static str, hide: &'static str) {
    let several = harness.server.state.windows.monitors().len() > 1;
    let state = &mut harness.server.state;
    let stream = state.privileged_connection_for_tests();
    let settings = state.privileged_connection_for_tests_as(Role::Settings);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 1);
        let hides = hide == "on";
        let what = format!("saved {side}, auto-hide {hide}");
        if several {
            // Which side each takes is arrangement.rs's (never one that they share).
            idle(&mut rt, Duration::from_millis(300));
            let now = ask(&server, alive);
            for m in 0..2 {
                let docks = now.iter().filter(|a| a.0 == "dock" && a.1 == m).count();
                assert_eq!(docks, 1, "{what}, monitor {m}: {now:?}");
            }
            return;
        }
        one_dock_each(&mut rt, &server, side, hides, &what);
        let (_app, set) = settings_app(settings);
        for to in ["left", "bottom", "right", "bottom", "left", "right"] {
            set("dock_position", to);
            one_dock_each(&mut rt, &server, to, hides, &format!("{what}, then {to}"));
        }
    });
}

/// From its own menu and from Settings, with the menu, the launcher or a panel open, hiding
/// by itself or told to right after, with and without animations.
#[test]
fn a_dock_moves_whole_whatever_is_open() {
    const SIDES: [(&str, &str); 6] = [
        ("right", "bottom"),
        ("bottom", "left"),
        ("left", "right"),
        ("right", "left"),
        ("left", "bottom"),
        ("bottom", "right"),
    ];
    for animations in [true, false] {
        let mut harness = saved(Harness::new(), "right", "off");
        harness.server.state.settings.values.animations = animations;
        harness.server.state.apply_setting("effects.animations");
        let state = &mut harness.server.state;
        let stream = state.privileged_connection_for_tests();
        let settings = state.privileged_connection_for_tests_as(Role::Settings);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 1);
            let (_app, set) = settings_app(settings);
            let opens = ["menu", "launcher", "clock", "menu, from Settings"];
            let mut n = 0;
            for (from, to) in SIDES {
                for hide in ["off", "right after"] {
                    let open = opens[n % 4];
                    n += if hide == "off" { 1 } else { 2 };
                    let what = format!("{from} to {to}, {open} open, auto-hide {hide}");
                    set("dock.autohide", "off");
                    set("dock_position", from);
                    one_dock_each(&mut rt, &server, from, false, &what);
                    open_on_the_dock(&mut rt, &server, open);
                    if open == "menu" {
                        let name = match to {
                            "left" => "Left",
                            "right" => "Right",
                            _ => "Bottom",
                        };
                        press_control(&mut rt, &server, name);
                    } else {
                        set("dock_position", to);
                        // Told twice.
                        set("dock_position", to);
                    }
                    if hide != "off" {
                        pump(&mut rt, "moved", |rt| rt.app().dock().side.name() == to);
                        set("dock.autohide", "on");
                    }
                    one_dock_each(&mut rt, &server, to, hide != "off", &what);
                }
            }
        });
    }
}

fn open_on_the_dock(rt: &mut Runtime<Shell>, server: &Remote, open: &str) {
    if open.starts_with("menu") {
        let docks = ask(server, alive);
        let r = docks.iter().find(|a| a.0 == "dock").expect("a dock").2;
        // Between things: the dock's end, past the clock.
        let at = if r.w > r.h {
            (r.right() - 3, r.y + r.h / 2)
        } else {
            (r.x + r.w / 2, r.bottom() - 3)
        };
        click(server, (f64::from(at.0), f64::from(at.1)), BTN_RIGHT);
        menu_rows(rt);
        return;
    }
    let launcher = open == "launcher";
    let spot = if launcher {
        dock::Spot::Item(dock::Item::Launcher)
    } else {
        dock::Spot::Clock
    };
    let at = at_spot(rt, server, &spot);
    click(server, at, BTN_LEFT);
    pump(rt, "open", |rt| {
        if launcher {
            rt.app().launcher_open
        } else {
            rt.app().popover.is_some()
        }
    });
}

/// Glass is drawn under a picture only: a surface that asked for it and has none yet, or
/// none any more, gets neither the blur nor the edge.
#[test]
fn no_glass_without_a_picture() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(stream).expect("connection"),
        );
        let spec = LayerSpec::centered(Layer::Top, (400, 200), KeyboardInteractivity::None);
        let layer = shell.create_layer(&spec);
        shell.glass_panel(&layer.surface, (400, 200), true);
        shell.roundtrip();
        let glass = |h: &mut Harness| {
            let state = &h.server.state;
            let surface = state.layers.entries[0].handle.wl_surface();
            assert!(crate::blur::region_of(surface).is_some());
            let (at, scale) = ((200.0, 200.0).into(), 1.0.into());
            let blur = crate::blur::Slot::for_surface(state, surface, at, scale, 1.0);
            let edge = crate::glass_shadow::shape_of(state, surface, at, scale);
            (blur.is_some(), edge.is_some())
        };
        assert_eq!(ask(&server, glass), (false, false), "no picture yet");
        shell.ack_and_commit_layer(&layer);
        shell.roundtrip();
        assert_eq!(ask(&server, glass), (true, true));
        shell.unmap_layer(&layer);
        shell.roundtrip();
        assert_eq!(ask(&server, glass), (false, false), "no picture any more");
    });
}

/// Drawn for real, as a display draws it (only what changed, over older pictures), from
/// every saved side to the bottom: every frame is whole, and the last one is the picture of
/// a dock that was always there.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_nothing_is_left_where_the_dock_was() {
    for animations in [true, false] {
        let mut always = None;
        for from in ["bottom", "left", "right"] {
            let mut harness = saved(Harness::new(), from, "off");
            harness.server.state.settings.values.animations = animations;
            harness.server.state.apply_setting("effects.animations");
            let state = &mut harness.server.state;
            let stream = state.privileged_connection_for_tests();
            let settings = state.privileged_connection_for_tests_as(Role::Settings);
            let socket = harness.socket_path();
            let (tx, rx) = std::sync::mpsc::channel();
            harness.run_with_remote(move |server| {
                // No window: a test client keeps its first size, which the dock's side decides.
                let (mut rt, _clients) = start(stream, &socket, apps("/bin/true"), 0);
                let (_app, set) = settings_app(settings);
                let mut last = Vec::new();
                let mut frames = |rt: &mut Runtime<Shell>, n: usize| {
                    for _ in 0..n {
                        rt.dispatch(Some(Duration::from_millis(8))).expect("shell");
                        last = ask(&server, frame);
                    }
                    last.clone()
                };
                frames(&mut rt, 10);
                set("dock_position", "bottom");
                frames(&mut rt, 40);
                one_dock_each(&mut rt, &server, "bottom", false, from);
                tx.send(frames(&mut rt, 4)).expect("the picture");
            });
            let last = rx.recv().expect("the picture");
            let want = always.get_or_insert_with(|| last.clone());
            // Above the dock and its shadow: its clock may turn meanwhile.
            let above = (SIZE.0 * 440) as usize;
            let off = last
                .chunks(4)
                .zip(want.chunks(4))
                .take(above)
                .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 3))
                .count();
            assert_eq!(off, 0, "from {from}, animations {animations}");
        }
    }
}
