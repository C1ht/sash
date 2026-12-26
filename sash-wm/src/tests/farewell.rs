// SPDX-License-Identifier: Apache-2.0

//! The login screen's last fade (farewell.rs; owner, 2026-12-25): it stays as it is until
//! sash-dm's word, only then fades, and hangs up when that is on the display or there is
//! nothing to fade. The GPU test (ignored) draws it for real:
//! `cargo test -p sash-wm -- --ignored gpu_farewell`.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use smithay::backend::renderer::ContextId;
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor, KeyboardInteractivity},
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{Harness, Remote},
};
use crate::{farewell::NAMESPACE, ghosts::LauncherSnap, motion::FADE, trust::Role};

const SOON: u16 = 5_000;

fn whole(layer: Layer, namespace: &str) -> LayerSpec {
    LayerSpec {
        layer,
        namespace: namespace.into(),
        anchor: Anchor::all(),
        size: (0, 0),
        margin: (0, 0, 0, 0),
        zone: -1,
        keyboard: KeyboardInteractivity::None,
    }
}

/// A login screen that stays, its clock standing still, and sash-dm's end of the socket.
fn login_screen(mut harness: Harness) -> (Harness, UnixStream, UnixStream) {
    let (daemon, ours) = UnixStream::pair().expect("a pair");
    let copy = ours.try_clone().expect("a copy");
    let state = &mut harness.server.state;
    state.enter_greeter_mode(Some(ours.into()));
    state.login_screen_stays();
    state.motion.set_enabled(true);
    state.motion.freeze_clock();
    state.trust.fake_starts = true;
    state.greeter.as_mut().unwrap().pid = Some(4242);
    (harness, daemon, copy)
}

fn greeter(h: &mut Harness) -> impl FnOnce() -> TestClient + Send + use<> {
    let state = &mut h.server.state;
    let stream = state.privileged_connection_for_tests_as(Role::Greeter);
    move || TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// What a frame does where there is a GPU.
fn keep(h: &mut Harness) {
    let state = &mut h.server.state;
    assert!(!state.keeps_picture(), "it is drawn");
    if state.farewell_surfaces().is_none() {
        return;
    }
    let snap = || LauncherSnap {
        surfaces: Vec::new(),
        scale: 1.0,
        context: ContextId::new(),
        edge: None,
    };
    let id = state.windows.id;
    state.farewell.get_mut().keep(id, snap(), snap());
}

/// How much of the screen is left now.
fn left(h: &mut Harness) -> Option<f32> {
    let state = &mut h.server.state;
    let now = state.motion.clock_now();
    state.farewell.get_mut().at(now).map(|(_, left, _)| left)
}

fn hung(daemon: &UnixStream) -> bool {
    hangs_up(daemon, PollTimeout::ZERO)
}

/// Every copy is closed: at once, but for one that a test beside this one holds for a
/// moment, starting a program.
pub(super) fn hangs_up(daemon: &UnixStream, within: impl Into<PollTimeout>) -> bool {
    use std::os::fd::AsFd;
    let mut fds = [PollFd::new(daemon.as_fd(), PollFlags::empty())];
    poll(&mut fds, within.into()).expect("poll");
    fds[0]
        .revents()
        .expect("known")
        .contains(PollFlags::POLLHUP)
}

fn steps(h: &mut Harness) {
    for _ in 0..5 {
        h.step();
    }
}

/// sash-greeter draws both and ends; returns after it is gone.
fn accepted(h: Harness, draws_last: bool) -> Harness {
    let mut harness = h;
    let greeter = greeter(&mut harness);
    harness.run_with_remote(move |server: Remote| {
        let mut greeter = greeter();
        greeter.map_layer(&whole(Layer::Overlay, "login"));
        server.on_server(|h| {
            keep(h);
            assert!(!h.server.state.farewell.get_mut().is_kept(), "no end yet");
        });
        if draws_last {
            greeter.map_layer(&whole(Layer::Top, NAMESPACE));
        }
        server.on_server(keep);
        drop(greeter);
        server.on_server(|h| {
            h.run_until("its surfaces go", |h| {
                h.server.state.layers.entries.is_empty()
            });
            assert!(h.server.state.keeps_picture());
            h.server.state.greeter_exited(4242, true);
        });
    });
    steps(&mut harness);
    harness
}

#[test]
fn it_stays_as_it_is_until_the_word_and_then_fades() {
    let (harness, mut daemon, mut copy) = login_screen(Harness::new());
    let mut h = accepted(harness, true);
    // sash-dm: the login screen can say nothing more, whoever has a copy, but it listens.
    assert_eq!(daemon.read(&mut [0; 8]).expect("the end"), 0);
    assert!(copy.write_all(b"x").is_err());
    drop(copy);
    assert!(!hung(&daemon));
    h.server.state.motion.advance(Duration::from_secs(2));
    steps(&mut h);
    assert!(h.server.state.keeps_picture(), "however long it takes");
    assert!(left(&mut h).is_none());

    daemon.write_all(b"F").expect("the word");
    h.run_until("the fade", |h| !h.server.state.keeps_picture());
    assert!(h.server.state.farewell_draws(0));
    assert!(h.server.state.say_farewell() && h.server.state.redraw_wanted_on(0));
    assert_eq!(left(&mut h), Some(1.0), "from how it was");
    let id = h.server.state.windows.id;
    let (mut last, mut n) = (1.0, 0);
    while last > 0.0 {
        h.server.state.farewell_flipped(id);
        assert!(!hung(&daemon), "not before the end shows");
        h.server.state.motion.advance(Duration::from_millis(4));
        let now = left(&mut h).expect("it fades");
        assert!(now < last);
        (last, n) = (now, n + 1);
    }
    assert_eq!(n, FADE.as_millis().div_ceil(4));
    assert!(!hung(&daemon));
    h.server.state.farewell_flipped(id);
    assert!(hangs_up(&daemon, SOON), "done");
    assert!(h.server.state.keeps_picture() && left(&mut h).is_none());
    // Nothing else changed: it stays until it is ended.
    steps(&mut h);
    let greeter = h.server.state.greeter.as_ref().unwrap();
    assert!(!greeter.stopped && h.server.state.login_is_over());
}

/// Nothing to fade, animations off, another console, or sash-dm gone: it hangs up at once
/// and its picture stays.
#[test]
fn without_a_fade_it_hangs_up() {
    let (harness, daemon, copy) = login_screen(Harness::new());
    drop(copy);
    let mut h = accepted(harness, false);
    assert!(hangs_up(&daemon, SOON) && h.server.state.keeps_picture());
    let (mut harness, daemon, copy) = login_screen(Harness::new());
    drop(copy);
    harness.server.state.motion.set_enabled(false);
    let mut h2 = accepted(harness, true);
    assert!(hangs_up(&daemon, SOON) && h2.server.state.keeps_picture());
    // Paused (backend/drm/mod.rs) before or while it fades.
    for told in [false, true] {
        let (harness, mut daemon, copy) = login_screen(Harness::new());
        drop(copy);
        let mut h = accepted(harness, true);
        if told {
            daemon.write_all(b"F").expect("the word");
            h.run_until("the fade", |h| !h.server.state.keeps_picture());
        }
        assert!(!hung(&daemon));
        h.server.state.end_farewell();
        steps(&mut h);
        assert!(hangs_up(&daemon, SOON) && h.server.state.keeps_picture());
    }
    // sash-dm's end closes instead (an older one does, right after the login).
    let (harness, daemon, copy) = login_screen(Harness::new());
    drop(copy);
    let mut h = accepted(harness, true);
    drop(daemon);
    h.run_until("the fade", |h| !h.server.state.keeps_picture());
}

/// A sash-greeter that fails after it drew the end is started again, and nothing is left.
#[test]
fn a_failed_one_leaves_nothing() {
    let (mut harness, daemon, _copy) = login_screen(Harness::new());
    let greeter = greeter(&mut harness);
    harness.run_with_remote(move |server: Remote| {
        let mut greeter = greeter();
        greeter.map_layer(&whole(Layer::Overlay, "login"));
        greeter.map_layer(&whole(Layer::Top, NAMESPACE));
        server.on_server(|h| {
            keep(h);
            assert!(h.server.state.farewell.get_mut().is_kept());
            h.server.state.greeter_exited(4242, false);
            assert!(!h.server.state.farewell.get_mut().is_kept());
        });
    });
    assert!(!hung(&daemon) && !harness.server.state.login_is_over());
}

/// Drawn for real, at each scale: exactly the screen's pixels, then a mix of the two and
/// nothing else, then exactly the clock view's.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_farewell_ends_on_the_clock() {
    const SCREEN: u32 = 0xff_20_40_60;
    const CLOCK: u32 = 0xff_c0_c0_c0;
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    for scale in [1.0, 1.5, 2.0] {
        let outputs = [("A", (1200, 900), scale), ("B", (900, 1200), scale)];
        let (mut harness, mut daemon, _copy) = login_screen(Harness::new_with_outputs(&outputs));
        let connect = greeter(&mut harness);
        let (tx, rx) = std::sync::mpsc::channel();
        harness.run_with_remote(move |_: Remote| {
            let mut greeter = connect();
            let output = greeter.bind_output_n(0);
            for (spec, colour) in [
                (whole(Layer::Overlay, "login"), SCREEN),
                (whole(Layer::Top, NAMESPACE), CLOCK),
            ] {
                let layer = greeter.create_layer_on(&spec, Some(&output));
                greeter.roundtrip();
                greeter.commit_layer_colour(&layer, colour);
                std::mem::forget(layer);
            }
            greeter.roundtrip();
            tx.send(greeter).unwrap();
        });
        let client = rx.recv().unwrap();
        let mut renderer = super::gpu::renderer();
        let mut draw = |h: &mut Harness| {
            h.server.state.frame_started();
            let rows = super::arrival::rows(&mut renderer, h, 0, scale);
            assert!(rows.iter().all(|c| *c == rows[0]), "x{scale}: one colour");
            Some(rows[0]).filter(|c| *c != [255, 0, 255])
        };
        assert_eq!(draw(&mut harness), Some(rgb(SCREEN)), "x{scale}");
        harness.server.state.greeter_exited(4242, true);
        drop(client);
        steps(&mut harness);
        assert!(harness.server.state.layers.entries.is_empty());
        assert_eq!(draw(&mut harness), None, "nothing is drawn meanwhile");
        daemon.write_all(b"F").expect("the word");
        harness.run_until("the fade", |h| !h.server.state.keeps_picture());
        assert!(harness.server.state.farewell_draws(0) && !harness.server.state.farewell_draws(1));
        assert_eq!(
            draw(&mut harness),
            Some(rgb(SCREEN)),
            "x{scale}: it starts in place"
        );
        let mut last = rgb(SCREEN);
        for _ in 0..FADE.as_millis() / 8 {
            harness
                .server
                .state
                .motion
                .advance(Duration::from_millis(8));
            let now = draw(&mut harness).expect("one colour");
            for i in 0..3 {
                assert!(now[i] >= last[i] && now[i] <= rgb(CLOCK)[i], "x{scale}");
            }
            last = now;
        }
        assert_eq!(last, rgb(CLOCK), "x{scale}: exactly the end");
    }
}
