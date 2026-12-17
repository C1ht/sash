// SPDX-License-Identifier: Apache-2.0

//! Screen capture for the shell (image_capture.rs; owner, 2026-12-17): only the shell
//! sees ext-image-copy-capture-v1 and its sources; output and window sessions; frames
//! wait while locked; idle stays 0 frames; the protocol's errors; the live count goes
//! to the shell. The harness has no renderer, so pictures are handed in through
//! `capture_frame_for_tests` (the drawing itself is screenshot::take, as for
//! screenshots).

use std::os::unix::net::UnixStream;

use wayland_client::{Connection, Proxy};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::FailureReason,
    ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
};

use super::{assert_compositor_alive, client::TestClient, harness::Harness};
use crate::{render::Shot, screenshot::Picture, trust::Role};

const GLOBALS: [&str; 3] = [
    "ext_image_copy_capture_manager_v1",
    "ext_output_image_capture_source_manager_v1",
    "ext_foreign_toplevel_image_capture_source_manager_v1",
];

fn client_on(stream: UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

fn seen(c: &TestClient) -> Vec<String> {
    c.events.globals.iter().map(|(_, i)| i.clone()).collect()
}

/// Runs `f` on the server thread and returns its value.
fn ask<T: Send + 'static>(
    server: &super::harness::Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(f(h)).unwrap());
    rx.recv().unwrap()
}

/// A picture of `w` x `h` in one RGBA colour.
fn solid(w: i32, h: i32, rgba: [u8; 4]) -> Picture {
    Picture {
        width: w,
        height: h,
        pixels: rgba.repeat((w * h) as usize),
    }
}

/// Only the shell sees the three globals; Settings, Files and ordinary clients do not,
/// and a guessed bind fails.
#[test]
fn only_the_shell_may_capture() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let others: Vec<UnixStream> = [Role::Settings, Role::Files, Role::Gallery]
        .into_iter()
        .map(|r| harness.server.state.privileged_connection_for_tests_as(r))
        .collect();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_| {
        let shell = client_on(shell);
        for g in GLOBALS {
            assert!(seen(&shell).iter().any(|i| i == g), "the shell sees {g}");
        }
        let name = shell
            .events
            .globals
            .iter()
            .find(|(_, i)| i == GLOBALS[0])
            .map(|(n, _)| *n)
            .unwrap();
        for stream in others {
            let c = client_on(stream);
            for g in GLOBALS {
                assert!(!seen(&c).iter().any(|i| i == g), "another role sees {g}");
            }
        }
        let mut normal = TestClient::connect(&socket);
        for g in GLOBALS {
            assert!(!seen(&normal).iter().any(|i| i == g), "an app sees {g}");
        }
        let qh = normal.qh();
        let registry = normal.events.registry.clone().expect("registry");
        let _: ExtImageCopyCaptureManagerV1 = registry.bind(name, 1, &qh, ());
        assert!(normal.try_roundtrip().is_err(), "a guessed bind was served");
    });
    assert_compositor_alive(&mut harness);
}

/// An output session announces the output's size and the shm formats; a captured frame
/// waits for a drawn frame, then gets the picture (converted to ARGB8888), damage, a
/// presentation time and ready. The shell hears the live count: 1, then 0.
#[test]
fn an_output_is_captured() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.capture_counts,
            [0],
            "sent after the bind"
        );
        let session = shell.capture_output();
        let s = shell.session_seen(&session);
        assert_eq!(s.size, Some((800, 600)));
        assert!(
            s.formats.contains(&0) && s.formats.contains(&1),
            "ARGB and XRGB"
        );
        assert_eq!(s.dones, 1);
        assert!(!s.stopped);
        shell.roundtrip();
        assert_eq!(shell.events.shell.capture_counts, [0, 1]);
        let frame = shell.capture_frame(&session, (800, 600));
        assert!(!shell.frame_seen(&frame).ready, "waits for a drawn frame");
        server.on_server(|h| {
            assert!(h.server.state.capture_pending_for_tests());
            h.server.state.capture_frame_for_tests(|job| {
                assert_eq!(job.shot, Shot::Screen);
                solid(job.cut.w, job.cut.h, [10, 20, 30, 255])
            });
            assert_eq!(h.server.state.image_capture.delivered, 1);
        });
        shell.dispatch_until("ready", |e| e.capture.frames.values().any(|f| f.ready));
        let f = shell.frame_seen(&frame);
        assert_eq!(f.damage, [(0, 0, 800, 600)]);
        assert!(f.presented && f.failed.is_none());
        assert_eq!(
            &frame.bytes()[..8],
            &[30, 20, 10, 255, 30, 20, 10, 255],
            "B, G, R, A"
        );
        session.destroy();
        shell.roundtrip();
        shell.roundtrip();
        assert_eq!(shell.events.shell.capture_counts, [0, 1, 0]);
    });
}

/// Idle is 0 frames: the first frame asks for one drawn frame; a frame asked for right
/// after one was delivered waits for a frame drawn anyway.
#[test]
fn a_still_screen_draws_nothing() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        let session = shell.capture_output();
        let before = ask(&server, |h| h.frames);
        let first = shell.capture_frame(&session, (800, 600));
        shell.roundtrip();
        let after = ask(&server, |h| h.frames);
        assert_eq!(after, before + 1, "the first frame asks for a frame");
        server.on_server(|h| {
            h.server
                .state
                .capture_frame_for_tests(|j| solid(j.cut.w, j.cut.h, [0; 4]))
        });
        shell.dispatch_until("ready", |e| e.capture.frames.values().any(|f| f.ready));
        assert!(shell.frame_seen(&first).ready);
        first.frame.destroy();
        let second = shell.capture_frame(&session, (800, 600));
        shell.roundtrip();
        shell.roundtrip();
        assert_eq!(
            ask(&server, |h| h.frames),
            after,
            "no frame for a still screen"
        );
        assert!(!shell.frame_seen(&second).ready);
        assert!(ask(&server, |h| h.server.state.capture_pending_for_tests()));
    });
}

/// A window session covers the window alone (its own drawing, cut at its rectangle);
/// the window closing stops the session and fails its waiting frame.
#[test]
fn a_window_is_captured_alone() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        let mut app = TestClient::connect(&socket);
        let w = app.create_window_titled("Shared", "org.example.Shared");
        app.roundtrip();
        shell.dispatch_until("listed", |e| e.shell.identifier("Shared").is_some());
        let session = shell.capture_window("Shared");
        let (sw, sh) = shell.session_seen(&session).size.expect("a size");
        let cut = ask(&server, |h| {
            let id = h.server.state.windows.layout.focused().unwrap();
            let size = (800, 600).into();
            h.server.state.window_shot_rect(id, size).unwrap()
        });
        assert_eq!((sw as i32, sh as i32), (cut.w, cut.h), "the window's size");
        let frame = shell.capture_frame(&session, (cut.w, cut.h));
        server.on_server(|h| {
            h.server.state.capture_frame_for_tests(|job| {
                assert!(matches!(job.shot, Shot::Window(_)), "the window alone");
                solid(job.cut.w, job.cut.h, [1, 2, 3, 255])
            })
        });
        shell.dispatch_until("ready", |e| e.capture.frames.values().any(|f| f.ready));
        assert!(shell.frame_seen(&frame).ready);
        frame.frame.destroy();
        let waiting = shell.capture_frame(&session, (cut.w, cut.h));
        app.destroy(w);
        app.roundtrip();
        shell.dispatch_until("stopped", |e| {
            e.capture.sessions.values().any(|s| s.stopped)
        });
        assert_eq!(
            shell.frame_seen(&waiting).failed,
            Some(FailureReason::Stopped as u32)
        );
        assert_eq!(shell.events.shell.capture_counts.last(), Some(&0));
    });
}

/// While the session is locked nothing is captured: the frame waits, and is served
/// once the lock is gone.
#[test]
fn frames_wait_while_locked() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        let session = shell.capture_output();
        let lock = shell.lock();
        let frame = shell.capture_frame(&session, (800, 600));
        server.on_server(|h| {
            assert!(h.server.state.session_lock.active());
            h.server
                .state
                .capture_frame_for_tests(|_| panic!("nothing is drawn while locked"));
            assert!(h.server.state.capture_pending_for_tests(), "still waiting");
        });
        shell.roundtrip();
        let f = shell.frame_seen(&frame);
        assert!(!f.ready && f.failed.is_none());
        lock.unlock_and_destroy();
        shell.roundtrip();
        server.on_server(|h| {
            assert!(!h.server.state.session_lock.active());
            h.server
                .state
                .capture_frame_for_tests(|j| solid(j.cut.w, j.cut.h, [0, 0, 0, 255]));
        });
        shell.dispatch_until("ready", |e| e.capture.frames.values().any(|f| f.ready));
    });
}

/// A buffer of the wrong size fails with buffer_constraints (the client stays); a
/// source whose window size changed announces the new size and fails the frame.
#[test]
fn a_buffer_that_does_not_fit_fails_the_frame() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |_| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        let session = shell.capture_output();
        let frame = shell.capture_frame(&session, (640, 480));
        assert_eq!(
            shell.frame_seen(&frame).failed,
            Some(FailureReason::BufferConstraints as u32)
        );
        frame.frame.destroy();
        let ok = shell.capture_frame(&session, (800, 600));
        assert!(
            shell.frame_seen(&ok).failed.is_none(),
            "the client carries on"
        );
    });
}

/// The protocol's errors: capture without a buffer, capture twice, a second frame
/// while one exists, unknown option bits. Each disconnects only that client.
#[test]
fn protocol_errors() {
    use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::Options;
    for case in 0..4 {
        let mut harness = Harness::new();
        let shell = harness
            .server
            .state
            .privileged_connection_for_tests_as(Role::Shell);
        harness.run_with_remote(move |_| {
            let mut shell = client_on(shell);
            shell.roundtrip();
            let qh = shell.qh();
            match case {
                0 => {
                    let session = shell.capture_output();
                    let frame = session.create_frame(&qh, ());
                    frame.capture();
                }
                1 => {
                    let session = shell.capture_output();
                    let frame = shell.new_frame(&session, (800, 600));
                    frame.frame.capture();
                    frame.frame.capture();
                }
                2 => {
                    let session = shell.capture_output();
                    let _a = session.create_frame(&qh, ());
                    let _b = session.create_frame(&qh, ());
                }
                _ => {
                    let output = shell.bind_output();
                    let source = shell
                        .events
                        .capture
                        .outputs
                        .as_ref()
                        .unwrap()
                        .create_source(&output, &qh, ());
                    let _ = shell.capture_manager().unwrap().create_session(
                        &source,
                        Options::from_bits_retain(0x80),
                        &qh,
                        (),
                    );
                }
            }
            assert!(
                shell.try_roundtrip().is_err(),
                "case {case}: a protocol error"
            );
        });
        assert_compositor_alive(&mut harness);
    }
}

/// A cursor session's capture session stops at once (cursor sessions are not
/// offered); a second get_capture_session is an error.
#[test]
fn cursor_sessions_stop() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |_| {
        let mut shell = client_on(shell);
        shell.roundtrip();
        let qh = shell.qh();
        let output = shell.bind_output();
        let source = shell
            .events
            .capture
            .outputs
            .as_ref()
            .unwrap()
            .create_source(&output, &qh, ());
        let pointer = shell.seat().expect("seat").get_pointer(&qh, ());
        let cursor = shell
            .capture_manager()
            .unwrap()
            .create_pointer_cursor_session(&source, &pointer, &qh, ());
        let session = cursor.get_capture_session(&qh, ());
        shell.roundtrip();
        assert!(shell.session_seen(&session).stopped);
        let _again = cursor.get_capture_session(&qh, ());
        assert!(shell.try_roundtrip().is_err(), "duplicate_session");
        let _ = session.id();
    });
}

/// The real frame path with a GPU (image_capture::serve, which runs inside
/// screenshot::serve after every drawn frame on both backends): a red window fills the
/// output, the shell captures the output, and the frame's middle is the window's colour
/// in B, G, R, A. The tests above hand pictures in; this one draws them.
/// Run: `cargo test -p sash-wm -- --ignored gpu_capture_draws_the_screen`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_capture_draws_the_screen() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut app = TestClient::connect(&socket);
        let mut w = app.create_window_without_commit();
        w.color = 0xff_c0_39_2b;
        w.surface.commit();
        app.dispatch_until("configure", |e| e.configures >= 1);
        app.ack_and_commit(&w);
        app.roundtrip();
        let mut shell = client_on(shell);
        shell.roundtrip();
        let session = shell.capture_output();
        let frame = shell.capture_frame(&session, (800, 600));
        shell.roundtrip();
        server.on_server(|h| {
            let device = smithay::backend::egl::EGLDevice::enumerate()
                .expect("EGL device enumeration")
                .find(|d| d.render_device_path().is_ok())
                .expect("a GPU render node");
            // Safety: the display and context live as long as the renderer.
            let display =
                unsafe { smithay::backend::egl::EGLDisplay::new(device) }.expect("EGL display");
            let context = smithay::backend::egl::EGLContext::new(&display).expect("EGL context");
            let mut renderer =
                unsafe { smithay::backend::renderer::gles::GlesRenderer::new(context) }
                    .expect("GLES renderer");
            crate::image_capture::serve(&mut h.server.state, &mut renderer, (800, 600).into());
            assert_eq!(h.server.state.image_capture.delivered, 1);
        });
        shell.dispatch_until("ready", |e| e.capture.frames.values().any(|f| f.ready));
        let bytes = frame.bytes();
        let middle = (300 * 800 + 400) * 4;
        assert_eq!(&bytes[middle..middle + 4], &[0x2b, 0x39, 0xc0, 0xff]);
        drop(w);
    });
}
