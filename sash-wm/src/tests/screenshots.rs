// SPDX-License-Identifier: Apache-2.0

//! The screenshot tool, sash-wm's side (owner, 2026-12-16; screenshot.rs): the keys ask,
//! the picture goes to the shell only as a sealed memfd, nothing while locked, and the
//! shell may put a PNG on the clipboard without the keyboard. The harness has no
//! renderer, so the picture is handed over through `deliver_screenshot` (the GPU path is
//! in tests/gpu.rs).

use smithay::backend::input::KeyState;
use wayland_client::{Connection, Proxy};

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ALT, SHIFT},
    },
};
use crate::{
    screenshot::{Kind, Picture},
    trust::Role,
};

/// evdev's KEY_SYSRQ: the Print key.
const PRINT: u32 = 99;

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

fn press(h: &mut Harness, keys: &[u32]) {
    for k in keys {
        h.key(*k, KeyState::Pressed);
    }
    for k in keys.iter().rev() {
        h.key(*k, KeyState::Released);
    }
}

fn pending(h: &Harness) -> Vec<(u32, Kind)> {
    h.server.state.screenshots.pending_for_tests()
}

/// Print, Shift+Print and Alt+Print ask for the screen, a region and the focused
/// window; the keys never reach the focused app; with no window, Alt+Print asks
/// nothing.
#[test]
fn the_keys_ask_for_their_screenshot() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        server.on_server(|h| {
            press(h, &[ALT, PRINT]);
            assert!(pending(h).is_empty(), "no window: no window shot");
            press(h, &[PRINT]);
            press(h, &[SHIFT, PRINT]);
            assert_eq!(pending(h), [(0, Kind::Screen), (0, Kind::Region)]);
        });
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        app.roundtrip();
        server.on_server(|h| {
            h.server.state.screenshots.clear_for_tests();
            press(h, &[ALT, PRINT]);
            assert_eq!(pending(h), [(0, Kind::Window)]);
        });
        app.roundtrip();
        assert!(
            !app.events.keys_pressed.contains(&PRINT),
            "Print is not passed to the app"
        );
        assert!(
            !app.events.keys_pressed.is_empty(),
            "Alt reached it (control)"
        );
    });
}

/// The picture reaches the shell as a sealed memfd read from offset 0, with its kind
/// and size; a normal client never sees sash_shell_v1.
#[test]
fn the_picture_goes_to_the_shell_sealed() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let pixels: Vec<u8> = (0..(7 * 5 * 4)).map(|i| (i * 3 % 256) as u8).collect();
        let expected = pixels.clone();
        server.on_server(move |h| {
            let picture = Picture {
                width: 7,
                height: 5,
                pixels,
            };
            assert!(h.server.state.deliver_screenshot(0, Kind::Region, &picture));
        });
        shell.dispatch_until("the screenshot", |e| !e.shell.screenshots.is_empty());
        let shot = &shell.events.shell.screenshots[0];
        assert_eq!((shot.id, shot.kind), (0, 1), "a key's region");
        assert_eq!((shot.width, shot.height), (7, 5));
        assert_eq!(shot.pixels, expected);
        // F_SEAL_SEAL | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_WRITE.
        assert_eq!(shot.seals & 0xF, 0xF, "sealed against every change");
    });
}

/// While the session lock is active the keys ask for nothing, a waiting request is
/// dropped, and the shell's take_screenshot is refused with screenshot_failed.
#[test]
fn nothing_is_taken_while_locked() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        // Requests waiting when the lock comes are dropped at the next frame; the
        // shell's (id 5) is told it failed, so nothing waits for it.
        server.on_server(|h| press(h, &[PRINT]));
        shell.shell().take_screenshot(
            5,
            crate::tests::sash_client::shell::sash_shell_v1::ScreenshotKind::Region,
        );
        shell.roundtrip();
        server.on_server(|h| assert_eq!(pending(h), [(0, Kind::Screen), (5, Kind::Region)]));
        let lock = shell.lock();
        shell.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.session_lock.active());
            h.server.state.screenshot_frame_for_tests();
            assert!(pending(h).is_empty(), "dropped while locked");
            press(h, &[PRINT]);
            press(h, &[SHIFT, PRINT]);
            assert!(pending(h).is_empty(), "the keys do nothing while locked");
        });
        shell.shell().take_screenshot(
            7,
            crate::tests::sash_client::shell::sash_shell_v1::ScreenshotKind::Screen,
        );
        shell.dispatch_until("refused", |e| e.shell.screenshots_failed.contains(&7));
        assert!(shell.events.shell.screenshots.is_empty());
        assert_eq!(
            shell.events.shell.screenshots_failed,
            [5, 7],
            "the dropped one and the refused one"
        );
        let _ = lock;
    });
}

/// take_screenshot is queued with its id (0 is the keys' and ignored); a window shot
/// with no focused window is refused at once.
#[test]
fn the_shell_asks_with_an_id() {
    let mut harness = Harness::new();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        use crate::tests::sash_client::shell::sash_shell_v1::ScreenshotKind as K;
        let mut shell = client(shell);
        shell.roundtrip();
        shell.shell().take_screenshot(0, K::Screen);
        shell.shell().take_screenshot(5, K::Region);
        shell.shell().take_screenshot(6, K::Window);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(pending(h), [(5, Kind::Region)]));
        assert_eq!(shell.events.shell.screenshots_failed, [6]);
    });
}

/// set_screenshot_selection: the shell's image/png source becomes the selection while
/// an app has the keyboard, and the app can paste it; other sources are ignored.
#[test]
fn the_shell_copies_a_png_without_the_keyboard() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        shell.data_device();
        let mut app = TestClient::connect(&socket);
        app.data_device();
        let _w = app.map_window();
        app.roundtrip();
        // A text source from the shell is ignored.
        let text = shell.new_source(&["text/plain"], b"no".to_vec(), None);
        shell.shell().set_screenshot_selection(&text);
        shell.roundtrip();
        app.roundtrip();
        assert!(app.events.data.selection_offer().is_none(), "not a PNG");
        // A PNG source becomes the selection, offered to the focused app.
        let png = shell.new_source(&["image/png"], b"\x89PNG-MARKER".to_vec(), None);
        shell.shell().set_screenshot_selection(&png);
        shell.roundtrip();
        app.roundtrip();
        let offer = app
            .events
            .data
            .selection_offer()
            .expect("offered to the app");
        assert_eq!(app.events.data.offers[&offer.id()].mimes, ["image/png"]);
        let reader = app.receive(&offer, "image/png");
        app.roundtrip();
        shell.roundtrip();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut { reader }, &mut out).unwrap();
        shell.join_writers();
        assert_eq!(out, b"\x89PNG-MARKER");
    });
}
