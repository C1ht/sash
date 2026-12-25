// SPDX-License-Identifier: Apache-2.0

//! The start of a session on the hardware, as far as it goes without any (owner,
//! 2026-12-23): what the first frame waits for (backend/drm/startup.rs has the rules),
//! a program started before the backend, and its end when the backend does not start.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::Harness,
    trust::{Scratch, helper, process_harness, wait_for_list},
};
use crate::{backend::drm::Picture, trust::Role};

fn spec(layer: Layer) -> LayerSpec {
    LayerSpec::centered(layer, (200, 100), KeyboardInteractivity::None)
}

fn picture(h: &Harness) -> Picture {
    h.server.state.shell_picture()
}

/// The shell can draw before any frame was presented, and only its background with
/// everything else it has made counts.
#[test]
fn the_first_frame_waits_for_the_background_and_the_dock() {
    let mut harness = Harness::new();
    assert_eq!(picture(&harness), Picture::NotComing, "no shell runs");
    harness.server.state.shell_process.pid = Some(4242);
    assert_eq!(picture(&harness), Picture::Nothing);
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        let dock = shell.create_layer(&spec(Layer::Top));
        let wallpaper = shell.create_layer(&spec(Layer::Background));
        shell.roundtrip();
        server.on_server(|h| assert_eq!(picture(h), Picture::Nothing));
        shell.ack_and_commit_layer(&wallpaper);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(picture(h), Picture::Nothing, "no dock yet"));
        shell.ack_and_commit_layer(&dock);
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(picture(h), Picture::Drawn);
            h.server.state.shell_process.pid = None;
            assert_eq!(picture(h), Picture::NotComing, "it went away");
        });
    });
}

/// The login screen: its surface on any layer.
#[test]
fn the_login_screens_surface_counts_on_any_layer() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    assert_eq!(picture(&harness), Picture::NotComing);
    harness.server.state.greeter.as_mut().unwrap().pid = Some(4242);
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Greeter);
    harness.run_with_remote(move |server| {
        let mut c =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        server.on_server(|h| assert_eq!(picture(h), Picture::Nothing));
        c.map_layer(&spec(Layer::Overlay));
        server.on_server(|h| assert_eq!(picture(h), Picture::Drawn));
    });
}

/// A program started before the backend sees the globals the backend adds later: it is
/// not served before the event loop runs.
#[test]
fn a_program_started_early_sees_the_backends_globals() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("early");
    let command = helper("spawned", &out, &harness);
    let state = &mut harness.server.state;
    state.backend_starting();
    state.spawn_privileged(command, Role::Shell).expect("spawn");
    // The backend takes its time; the program asks for the globals meanwhile.
    std::thread::sleep(Duration::from_millis(300));
    state.enable_presentation();
    state.backend_started();
    let list = wait_for_list(&mut harness, &out);
    assert!(list.iter().any(|i| i == "wp_presentation"), "{list:?}");
    harness.run_until("it ends", |h| h.server.state.trust.open == 0);
}

fn exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

/// The backend does not start: the program is ended and reaped before sash-wm goes, also
/// one that ignores SIGTERM.
#[test]
fn a_program_is_ended_and_reaped_when_the_backend_fails() {
    let mut harness = process_harness();
    for (script, stubborn) in [
        ("exec sleep 60", false),
        ("trap '' TERM; exec sleep 60", true),
    ] {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        let state = &mut harness.server.state;
        state.backend_starting();
        let pid = state.spawn_privileged(command, Role::Shell).expect("spawn");
        std::thread::sleep(Duration::from_millis(200));
        assert!(exists(pid));
        let start = Instant::now();
        state.backend_failed();
        assert!(!exists(pid), "ended and reaped");
        assert_eq!(start.elapsed() >= Duration::from_millis(500), stubborn);
        // Nothing left to end; a program started later is not its business.
        state.backend_failed();
    }
}

/// A program that has ended by itself, or a backend that started: nothing is signalled.
#[test]
fn nothing_is_ended_once_the_backend_started() {
    let mut harness = process_harness();
    let state = &mut harness.server.state;
    state.backend_starting();
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "read _ <&0; exec sleep 5"]);
    command.stdin(std::process::Stdio::null());
    let pid = state.spawn_privileged(command, Role::Shell).expect("spawn");
    state.backend_started();
    state.backend_failed();
    assert!(exists(pid));
    // The test's own child.
    let fd = crate::force_quit::pidfd_open(pid).expect("a pidfd");
    assert!(crate::force_quit::pidfd_signal(
        &fd,
        crate::force_quit::SIGKILL
    ));
}
