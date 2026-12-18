// SPDX-License-Identifier: Apache-2.0

//! The dock menu's window previews and Show all windows (owner, 2026-12-18; mockup 52;
//! sash_shell_v1 version 20): set_menu_preview on the shell's own layer surfaces (also
//! before their first buffer, owner 2026-12-18) and their popups only, fitted
//! to the window's shape and answered with menu_preview_placed; at most four; removed
//! by a zero size, clear_menu_previews, the window closing and the session locking.
//! show_app_windows opens the window switcher at once with one app's windows; it stays
//! without Alt, Enter chooses, Esc and a press outside end it.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, TestWindow, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, DOWN, ENTER, ESC},
    },
};
use crate::{
    layout::{Rect, WindowId},
    seat::BTN_LEFT,
    trust::Role,
};

fn shell_client(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Windows with these titles and app ids, focused in that order (ids 1, 2, ...).
fn windows(
    socket: &std::path::Path,
    server: &Remote,
    which: &[(&str, &str)],
) -> Vec<(TestClient, TestWindow)> {
    let mut out = Vec::new();
    for (title, app) in which {
        let mut c = TestClient::connect(socket);
        let w = c.create_window_titled(title, app);
        server.pointer_over_focused();
        out.push((c, w));
    }
    for (c, _) in &mut out {
        c.roundtrip();
    }
    out
}

fn identifier(shell: &mut TestClient, title: &str) -> String {
    shell.dispatch_until(title, |e| e.shell.identifier(title).is_some());
    shell.events.shell.identifier(title).expect("listed")
}

/// A preview on the shell's own surface is kept, fitted and answered; a surface that is
/// not shown, a fifth window, a zero size and clear_menu_previews are handled; the window
/// closing and the session locking forget it.
#[test]
fn previews_are_kept_fitted_capped_and_forgotten() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let apps = [
            ("one", "org.example.App"),
            ("two", "org.example.App"),
            ("three", "org.example.App"),
            ("four", "org.example.App"),
            ("five", "org.example.App"),
        ];
        let mut wins = windows(&socket, &server, &apps);
        let ids: Vec<String> = ["one", "two", "three", "four", "five"]
            .iter()
            .map(|t| identifier(&mut shell, t))
            .collect();
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Top,
            (233, 300),
            KeyboardInteractivity::None,
        ));
        // A surface that is not one of the shell's shown layer surfaces or popups:
        // ignored, no answer. (Another client's surface cannot even be named on the
        // shell's connection.)
        let qh = shell.qh();
        let bare = shell
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        shell
            .shell()
            .set_menu_preview(&bare, ids[0].clone(), 10, 10, 89, 55);
        shell.roundtrip();
        assert!(shell.events.shell.menu_placed.is_empty());
        server.on_server(|h| assert_eq!(h.server.state.menu_previews.len(), 0));
        // Four on the shell's surface: kept and answered with the fitted rectangle.
        for (i, id) in ids.iter().enumerate() {
            shell.shell().set_menu_preview(
                &panel.surface,
                id.clone(),
                10,
                10 + 65 * i as i32,
                89,
                55,
            );
        }
        shell.roundtrip();
        let placed = shell.events.shell.menu_placed.clone();
        assert_eq!(placed.len(), 4, "a fifth is ignored: {placed:?}");
        let (size_w, size_h) = {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let m = h.server.state.windows.by_id(WindowId(1)).unwrap();
                let g = m.window.geometry().size;
                tx.send((g.w, g.h)).unwrap();
            });
            rx.recv().unwrap()
        };
        let fitted = crate::menu_previews::fit((size_w, size_h), Rect::new(10, 10, 89, 55));
        assert_eq!(
            placed[0],
            (ids[0].clone(), fitted.x, fitted.y, fitted.w, fitted.h)
        );
        assert!(fitted.w <= 89 && fitted.h <= 55 && (fitted.w == 89 || fitted.h == 55));
        server.on_server(|h| {
            assert_eq!(h.server.state.menu_previews.len(), 4);
            assert_eq!(
                h.server.state.menu_previews.placed(WindowId(5)),
                None,
                "the fifth"
            );
        });
        // A zero size removes one; then the fifth fits.
        shell
            .shell()
            .set_menu_preview(&panel.surface, ids[3].clone(), 0, 0, 0, 0);
        shell
            .shell()
            .set_menu_preview(&panel.surface, ids[4].clone(), 10, 205, 89, 55);
        shell.roundtrip();
        server.on_server(|h| {
            let p = &h.server.state.menu_previews;
            assert_eq!(p.len(), 4);
            assert!(p.placed(WindowId(4)).is_none());
            assert!(p.placed(WindowId(5)).is_some());
        });
        // A window closing takes its picture.
        let (mut c2, w2) = wins.remove(1);
        c2.destroy(w2);
        c2.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.menu_previews.placed(WindowId(2)).is_none());
            assert_eq!(h.server.state.menu_previews.len(), 3);
        });
        shell.shell().clear_menu_previews();
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.menu_previews.len(), 0));
        // Locking forgets them.
        shell
            .shell()
            .set_menu_preview(&panel.surface, ids[0].clone(), 10, 10, 89, 55);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.menu_previews.len(), 1));
        let _lock = shell.lock();
        shell.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.session_lock.active());
            assert_eq!(h.server.state.menu_previews.len(), 0, "forgotten on lock");
        });
    });
}

/// Show all windows: the switcher at once with only that app's windows (most recently
/// used first, other workspaces' after); letting go of Alt does not end it; Down and
/// Enter choose (a window elsewhere shows its workspace); Esc and a press outside
/// cancel.
#[test]
fn show_app_windows_lists_one_app_and_stays_until_chosen() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _wins = windows(
            &socket,
            &server,
            &[
                ("a1", "org.example.A"),
                ("b1", "org.example.B"),
                ("a2", "org.example.A"),
                ("b2", "org.example.B"),
            ],
        );
        let a1 = identifier(&mut shell, "a1");
        let _ = identifier(&mut shell, "a2");
        shell.shell().show_app_windows(a1.clone());
        shell.dispatch_until("shown", |e| !e.shell.switcher_shown.is_empty());
        let (list, selected) = shell.events.shell.switcher_shown[0].clone();
        let titles: Vec<String> = list
            .iter()
            .map(|(id, _, _)| {
                shell
                    .events
                    .shell
                    .windows
                    .values()
                    .find(|w| w.identifier == *id)
                    .map(|w| w.title.clone())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(titles, ["a2", "a1"], "only A's, most recent first");
        assert_eq!(selected, 0);
        server.on_server(|h| {
            assert_eq!(h.keyboard_focus(), Some(4), "b2 still focused");
            // Alt pressed and let go: still open (nothing holds it).
            h.key(ALT, KeyState::Pressed);
            h.key(ALT, KeyState::Released);
            assert!(h.server.state.switcher.is_open());
            h.chord(&[DOWN]);
            h.chord(&[ENTER]);
            assert!(!h.server.state.switcher.is_open());
            assert_eq!(h.keyboard_focus(), Some(1), "Down then Enter: a1");
        });
        shell.dispatch_until("hidden", |e| e.shell.switcher_hides == 1);
        // Esc cancels.
        shell.shell().show_app_windows(a1.clone());
        shell.dispatch_until("shown again", |e| e.shell.switcher_shown.len() == 2);
        server.on_server(|h| {
            h.chord(&[ESC]);
            assert!(!h.server.state.switcher.is_open());
            assert_eq!(h.keyboard_focus(), Some(1));
        });
        // A press outside the panel cancels and reaches nothing.
        shell.shell().show_app_windows(a1.clone());
        shell.dispatch_until("shown a third time", |e| e.shell.switcher_shown.len() == 3);
        server.on_server(|h| {
            h.pointer_to(20.0, 20.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            assert!(!h.server.state.switcher.is_open());
            assert_eq!(h.keyboard_focus(), Some(1));
        });
        // Unknown identifiers do nothing.
        shell.shell().show_app_windows("nothing".into());
        shell.roundtrip();
        server.on_server(|h| assert!(!h.server.state.switcher.is_open()));
        // A window on another workspace is listed after the shown one's; choosing it
        // shows its workspace.
        server.on_server(|h| {
            h.server.state.move_window_to_workspace(WindowId(1), 1);
            assert_eq!(
                h.server.state.windows.layout.workspace_of(WindowId(1)),
                Some(1)
            );
            assert_eq!(h.server.state.windows.layout.active(), 0);
        });
        shell.shell().show_app_windows(a1.clone());
        shell.dispatch_until("shown a fourth time", |e| e.shell.switcher_shown.len() == 4);
        let (list, _) = shell.events.shell.switcher_shown[3].clone();
        assert_eq!(list.len(), 2, "both of A's windows");
        assert_eq!(list[1].0, a1, "the other workspace's last");
        server.on_server(|h| {
            h.chord(&[DOWN]);
            h.chord(&[ENTER]);
            assert_eq!(
                h.server.state.windows.layout.active(),
                1,
                "its workspace shown"
            );
            assert_eq!(h.keyboard_focus(), Some(1));
        });
    });
}

/// As the switchers' previews (owner, 2026-12-18, panels drawn blank on first show): a
/// preview on the shell's layer surface before its first buffer is kept and answered. A
/// popup of a shown layer surface (the dock menu) was already taken before its buffer
/// and still is.
#[test]
fn a_preview_before_the_surfaces_first_buffer_is_kept() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _wins = windows(&socket, &server, &[("one", "org.example.App")]);
        let id = identifier(&mut shell, "one");
        // Configured, no buffer yet.
        let panel = shell.create_layer(&LayerSpec::centered(
            Layer::Top,
            (233, 300),
            KeyboardInteractivity::None,
        ));
        let layer = wayland_client::Proxy::id(&panel.layer);
        shell.dispatch_until("the configure", |e| {
            e.layers
                .surfaces
                .get(&layer)
                .is_some_and(|i| !i.configures.is_empty())
        });
        shell
            .shell()
            .set_menu_preview(&panel.surface, id.clone(), 10, 10, 89, 55);
        shell.roundtrip();
        assert_eq!(shell.events.shell.menu_placed.len(), 1, "answered");
        server.on_server(|h| assert_eq!(h.server.state.menu_previews.len(), 1));
        // Its first buffer: drawn there from the first frame.
        shell.ack_and_commit_layer(&panel);
        server.on_server(|h| {
            assert!(h.server.state.menu_previews.placed(WindowId(1)).is_some());
        });
        // The dock menu is a popup of the dock: the same before the popup's buffer.
        shell.shell().clear_menu_previews();
        shell.roundtrip();
        let qh = shell.qh();
        let positioner = shell.positioner(super::client::PopupSpec::default());
        let surface = shell
            .events
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let wm_base = shell.events.wm_base.as_ref().expect("xdg_wm_base");
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let popup = xdg_surface.get_popup(None, &positioner, &qh, ());
        positioner.destroy();
        panel.layer.get_popup(&popup);
        surface.commit();
        let xdg = wayland_client::Proxy::id(&xdg_surface);
        shell.dispatch_until("the popup's configure", |e| e.serials.contains_key(&xdg));
        shell.shell().set_menu_preview(&surface, id, 10, 10, 89, 55);
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.menu_placed.len(),
            2,
            "answered on the popup"
        );
        server.on_server(|h| assert_eq!(h.server.state.menu_previews.len(), 1));
    });
}
