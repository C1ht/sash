// SPDX-License-Identifier: Apache-2.0

//! Screen sharing end to end (owner, 2026-12-17) with the real shell on the harness,
//! a portal with no bus and a fake producer (no PipeWire): a Start shows the picker
//! with the keyboard on Cancel; Right, Enter shares the entire screen; the shell
//! captures through sash-wm, the first frame opens the stream and its node answers the
//! portal; sash-wm's count brings up the dock's indicator, whose menu stops the cast;
//! a shared window that closes ends its cast and the app's session; Escape cancels.

use std::time::{Duration, Instant};

use sash_shell::{
    apps::Apps,
    dock,
    menu::Action,
    screencast::{FakeProducer, MONITOR, Produced, Started, WINDOW},
    shell::Shell,
};
use sash_ui::app::Runtime;
use smithay::backend::input::ButtonState;

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ENTER, ESC, RIGHT, TAB},
    },
};
use crate::{screenshot::Picture, seat::BTN_LEFT};

fn pump(rt: &mut Runtime<Shell>, what: &str, done: impl Fn(&mut Runtime<Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

fn tap(server: &super::harness::Remote, key: u32) {
    use smithay::backend::input::KeyState;
    server.on_server(move |h| {
        h.key(key, KeyState::Pressed);
        h.key(key, KeyState::Released);
    });
}

fn ask<T: Send + 'static>(
    server: &super::harness::Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(f(h)).unwrap());
    rx.recv().unwrap()
}

/// Waits until the layer surface `namespace` is mapped (it then has the keyboard).
fn mapped(rt: &mut Runtime<Shell>, server: &super::harness::Remote, namespace: &'static str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ask(server, move |h| {
        h.server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.namespace == namespace && e.mapped.is_some())
    }) {
        assert!(Instant::now() < deadline, "{namespace} mapped");
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

/// Serves sash-wm's waiting capture frames with a solid picture until the shell has
/// one, and returns what the producer got by then.
fn serve_frames(
    rt: &mut Runtime<Shell>,
    server: &super::harness::Remote,
    log: &FakeProducer,
    what: &str,
    done: impl Fn(&[Produced]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(&log.log.lock().unwrap()) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        server.on_server(|h| {
            h.server.state.capture_frame_for_tests(|job| Picture {
                width: job.cut.w,
                height: job.cut.h,
                pixels: [40, 50, 60, 255].repeat((job.cut.w * job.cut.h) as usize),
            })
        });
        rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
    }
}

#[test]
fn sharing_the_screen_through_the_shell() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let portal = sash_shell::portal::Portal::detached();
        let casts = portal.casts.clone();
        let producer = FakeProducer::default();
        let shell = Shell::new(Apps::from_entries(Vec::new()), None)
            .with_portal(Some(portal))
            .with_producer(Box::new(producer.clone()));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());

        // Escape cancels: response 1, nothing captured.
        let (_, mut cancelled) = casts
            .ask_for_tests("/s/0", "org.example.Call", MONITOR)
            .unwrap();
        pump(&mut rt, "the picker", |rt| {
            rt.app().cast_picker_surface().is_some()
        });
        mapped(&mut rt, &server, "cast-picker");
        tap(&server, ESC);
        pump(&mut rt, "the picker gone", |rt| {
            rt.app().cast_picker_surface().is_none()
        });
        assert_eq!(cancelled.poll_now(), Some(Some(Started::Cancelled)));
        assert_eq!(ask(&server, |h| h.server.state.image_capture.live()), 0);

        // Share the entire screen: Right (to Share), Enter.
        let (id, mut answer) = casts
            .ask_for_tests("/s/1", "org.example.Call", MONITOR | WINDOW)
            .unwrap();
        pump(&mut rt, "the picker", |rt| {
            rt.app().cast_picker_surface().is_some()
        });
        mapped(&mut rt, &server, "cast-picker");
        tap(&server, RIGHT);
        tap(&server, ENTER);
        pump(&mut rt, "the picker gone", |rt| {
            rt.app().cast_picker_surface().is_none()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while ask(&server, |h| h.server.state.image_capture.live()) != 1 {
            assert!(Instant::now() < deadline, "a capture session");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        serve_frames(&mut rt, &server, &producer, "the stream", |log| {
            log.iter().any(|p| matches!(p, Produced::Frame { .. }))
        });
        let log = producer.log.lock().unwrap().clone();
        assert_eq!(
            log[0],
            Produced::Opened {
                cast: id,
                width: 800,
                height: 600
            }
        );
        assert!(
            log.contains(&Produced::Frame {
                cast: id,
                width: 800,
                height: 600,
                first: [60, 50, 40, 255],
            }),
            "B, G, R, A: {log:?}"
        );
        pump(&mut rt, "the portal answered", |_| !casts.is_waiting(id));
        assert_eq!(
            answer.poll_now(),
            Some(Some(Started::Streaming {
                node: 100 + id as u32,
                size: (800, 600),
                source_type: MONITOR
            }))
        );

        // sash-wm's count shows the indicator; its menu stops the cast.
        pump(&mut rt, "the indicator", |rt| {
            rt.app().dock().sharing_button().is_some()
        });
        let output = (800, 600);
        let (x, y) = {
            let shell = rt.app();
            let ui = &shell.dock().ui;
            let node = shell.dock().sharing_button().unwrap();
            let r = ui.tree().get(node).unwrap().rect();
            let width = ui.tree().get(ui.root()).unwrap().rect().w;
            let left = (output.0 - width) / 2;
            let top = output.1 - dock::MARGIN - dock::HEIGHT;
            (
                f64::from(left + r.x + r.w / 2),
                f64::from(top + r.y + r.h / 2),
            )
        };
        // The dock reached its new size on the server first.
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        server.on_server(move |h| {
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        pump(&mut rt, "the sharing menu", |rt| rt.app().menu.is_some());
        for _ in 0..5 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert_eq!(
            rt.app().menu.as_ref().unwrap().actions(),
            [Action::StopSharing(id), Action::StopAllSharing]
        );
        tap(&server, TAB);
        tap(&server, ENTER);
        pump(&mut rt, "stopped", |rt| rt.app().active_casts().is_empty());
        assert!(
            producer
                .log
                .lock()
                .unwrap()
                .contains(&Produced::Closed { cast: id })
        );
        assert!(casts.app_of(id).is_none(), "the app's session is closed");
        let deadline = Instant::now() + Duration::from_secs(5);
        while ask(&server, |h| h.server.state.image_capture.live()) != 0 {
            assert!(Instant::now() < deadline, "the capture ended");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        pump(&mut rt, "the indicator gone", |rt| {
            rt.app().dock().sharing_button().is_none()
        });
    });
}

/// A shared window that closes ends its cast; the app ending its session ends the
/// capture.
#[test]
fn a_window_cast_ends_with_its_window_or_the_app() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let portal = sash_shell::portal::Portal::detached();
        let casts = portal.casts.clone();
        let producer = FakeProducer::default();
        let shell = Shell::new(Apps::from_entries(Vec::new()), None)
            .with_portal(Some(portal))
            .with_producer(Box::new(producer.clone()));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let mut app = TestClient::connect(&socket);
        let w = app.create_window_titled("Slides", "org.example.Slides");
        app.roundtrip();
        // A minimized window is not offered (sash-wm draws nothing of it, so its
        // stream would never start).
        let mut other = TestClient::connect(&socket);
        let _hidden = other.create_window_titled("Hidden", "org.example.Hidden");
        other.roundtrip();
        pump(&mut rt, "two windows", |rt| rt.app().windows.len() == 2);
        server.on_server(|h| h.server.state.minimize_window(crate::layout::WindowId(2)));
        pump(&mut rt, "one minimized", |rt| {
            rt.app()
                .windows
                .values()
                .any(|w| w.state & dock::MINIMIZED != 0)
        });

        // Windows only: the shown window is the one choice, chosen.
        let (id, mut answer) = casts
            .ask_for_tests("/s/1", "org.example.Call", WINDOW)
            .unwrap();
        pump(&mut rt, "the picker", |rt| {
            rt.app().cast_picker_surface().is_some()
        });
        assert_eq!(
            rt.app().cast_picker_choices().len(),
            1,
            "the shown window only"
        );
        mapped(&mut rt, &server, "cast-picker");
        tap(&server, RIGHT);
        tap(&server, ENTER);
        serve_frames(&mut rt, &server, &producer, "the stream", |log| {
            log.iter().any(|p| matches!(p, Produced::Frame { .. }))
        });
        pump(&mut rt, "the portal answered", |_| !casts.is_waiting(id));
        assert!(matches!(
            answer.poll_now(),
            Some(Some(Started::Streaming {
                source_type: WINDOW,
                ..
            }))
        ));
        app.destroy(w);
        app.roundtrip();
        pump(&mut rt, "the cast ended", |rt| {
            rt.app().active_casts().is_empty()
        });
        assert!(
            producer
                .log
                .lock()
                .unwrap()
                .contains(&Produced::Closed { cast: id })
        );
        assert_eq!(casts.sessions(), 0, "the app's session is closed");

        // A screen cast the app ends itself: the capture ends in sash-wm.
        let (id, _answer) = casts
            .ask_for_tests("/s/2", "org.example.Call", MONITOR)
            .unwrap();
        pump(&mut rt, "the picker", |rt| {
            rt.app().cast_picker_surface().is_some()
        });
        mapped(&mut rt, &server, "cast-picker");
        tap(&server, RIGHT);
        tap(&server, ENTER);
        serve_frames(&mut rt, &server, &producer, "the second stream", |log| {
            log.iter()
                .any(|p| matches!(p, Produced::Frame { cast, .. } if *cast == id))
        });
        casts.close_session_for_tests("/s/2");
        // The shell hears it at its next wake.
        let deadline = Instant::now() + Duration::from_secs(5);
        while ask(&server, |h| h.server.state.image_capture.live()) != 0 {
            assert!(Instant::now() < deadline, "the capture ended");
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
        }
        assert!(rt.app().active_casts().is_empty());
    });
}

/// With no way to make a stream (the session today: the PipeWire producer is not
/// built), a Start fails at once and no picker is shown.
#[test]
fn no_stream_no_picker() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |_server| {
        let portal = sash_shell::portal::Portal::detached();
        let casts = portal.casts.clone();
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_portal(Some(portal));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let (_, mut answer) = casts
            .ask_for_tests("/s/1", "org.example.Call", MONITOR)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let got = loop {
            rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            if let Some(got) = answer.poll_now() {
                break got;
            }
            assert!(Instant::now() < deadline, "the answer");
        };
        assert_eq!(got, Some(Started::Failed));
        assert!(rt.app().cast_picker_surface().is_none());
    });
}

/// With `dock.autohide` on (owner, 2026-12-17), the dock comes out while the screen is
/// shared, so the indicator stays in sight, and hides again when sharing ends.
#[test]
fn the_hiding_dock_shows_while_sharing() {
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(30);
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Settings);
    harness.run_with_remote(move |server| {
        let portal = sash_shell::portal::Portal::detached();
        let casts = portal.casts.clone();
        let producer = FakeProducer::default();
        let shell = Shell::new(Apps::from_entries(Vec::new()), None)
            .with_portal(Some(portal))
            .with_producer(Box::new(producer.clone()));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        server.on_server(|h| h.pointer_to(400.0, 200.0));
        let mut app = TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("dock.autohide".into(), "on".into());
        app.roundtrip();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rt.app().dock_hidden() {
            assert!(Instant::now() < deadline, "hidden");
            rt.dispatch(Some(Duration::from_millis(20))).expect("shell");
        }

        let (_, _answer) = casts
            .ask_for_tests("/s/1", "org.example.Call", MONITOR)
            .unwrap();
        pump(&mut rt, "the picker", |rt| {
            rt.app().cast_picker_surface().is_some()
        });
        mapped(&mut rt, &server, "cast-picker");
        tap(&server, RIGHT);
        tap(&server, ENTER);
        serve_frames(&mut rt, &server, &producer, "the stream", |log| {
            log.iter().any(|p| matches!(p, Produced::Frame { .. }))
        });
        pump(&mut rt, "shown while sharing", |rt| !rt.app().dock_hidden());
        // It stays out past the hiding delay.
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            rt.dispatch(Some(Duration::from_millis(20))).expect("shell");
            assert!(!rt.app().dock_hidden(), "held while sharing");
        }

        casts.close_session_for_tests("/s/1");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !rt.app().dock_hidden() {
            assert!(Instant::now() < deadline, "hidden again");
            rt.dispatch(Some(Duration::from_millis(20))).expect("shell");
        }
    });
}
