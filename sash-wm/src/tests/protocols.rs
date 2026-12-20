// SPDX-License-Identifier: Apache-2.0

//! The standard protocols added on 2026-12-16 (owner): pointer constraints and relative
//! pointers (pointer_lock.rs), xdg-dialog and xdg-foreign (xdg_hints.rs), single-pixel
//! buffers, content type and fractional scale (surface_hints.rs).

use smithay::{
    backend::input::{ButtonState, KeyState},
    reexports::wayland_server::Resource,
    utils::{Logical, Point},
};
use wayland_client::{Connection, Proxy};
use wayland_protocols::wp::{
    content_type::v1::client::wp_content_type_v1,
    pointer_constraints::zv1::client::zwp_pointer_constraints_v1::Lifetime,
};

use super::{
    client::{TestClient, TestWindow},
    harness::{Harness, Remote, keys::*},
};
use crate::{layout::WindowId, seat::BTN_LEFT};

const NEW_GLOBALS: [&str; 8] = [
    "zwp_pointer_constraints_v1",
    "zwp_relative_pointer_manager_v1",
    "xdg_wm_dialog_v1",
    "zxdg_exporter_v2",
    "zxdg_importer_v2",
    "wp_single_pixel_buffer_manager_v1",
    "wp_content_type_manager_v1",
    "wp_fractional_scale_manager_v1",
];

fn location(server: &Remote) -> Point<f64, Logical> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let at = h
            .server
            .state
            .seat
            .get_pointer()
            .unwrap()
            .current_location();
        tx.send((at.x, at.y)).unwrap();
    });
    rx.recv().unwrap().into()
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(f(h)).unwrap());
    rx.recv().unwrap()
}

/// The origin of window `id`'s surface: its tile inside the 1 px outline.
fn origin(server: &Remote, id: u64) -> Point<f64, Logical> {
    ask(server, move |h| {
        let r = h.rect_of(id).expect("tiled");
        ((r.x + 1) as f64, (r.y + 1) as f64)
    })
    .into()
}

/// Two windows of one client side by side (1 left, 2 right), the pointer over 2, which
/// has both focuses. Focus follows the cursor (the real default).
fn two_windows(socket: &std::path::Path, server: &Remote) -> (TestClient, TestWindow, TestWindow) {
    let mut client = TestClient::connect(socket);
    server.on_server(|h| h.server.state.focus.follows_pointer = true);
    let left = client.map_window();
    // Right of the centre: the next window takes the right half, under the pointer.
    server.on_server(|h| h.pointer_to(600.0, 300.0));
    let right = client.map_window();
    let id = right.surface.id();
    client.dispatch_until("both focuses on the right window", |e| {
        e.pointer_focus.as_ref() == Some(&id) && e.keyboard_focus.as_ref() == Some(&id)
    });
    (client, left, right)
}

#[test]
fn the_new_globals_are_open_to_every_client() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_| {
        let client = TestClient::connect(&socket);
        for interface in NEW_GLOBALS {
            assert!(client.advertised(interface), "{interface} not advertised");
        }
    });
}

/// A lock holds the pointer still: motion goes out as relative motion only, no
/// wl_pointer.motion, no frame is asked for (a drawn cursor would not move) and focus
/// does not follow it into the other window.
#[test]
fn a_lock_keeps_the_pointer_still_and_sends_relative_motion() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let _relative = client.relative_pointer();
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        assert!(client.constraint_active(&lock));
        let before = location(&server);
        let motions = client.events.pointer_motions;
        let relative = client.events.hints.relative.len();
        server.on_server(|h| {
            assert!(h.server.state.pointer_lock.locked());
            h.server.state.draws_named_cursor = true;
            h.take_redraw();
            h.server.state.pointer_moved_by((-300.0, 5.0).into(), 0);
            h.server.flush();
            assert!(!h.take_redraw(), "a locked pointer asks for no frame");
            assert_eq!(h.keyboard_focus(), Some(2), "focus does not follow a lock");
        });
        assert_eq!(location(&server), before, "the pointer stays");
        client.roundtrip();
        assert_eq!(
            client.events.pointer_motions, motions,
            "no wl_pointer.motion"
        );
        assert_eq!(client.events.hints.relative.len(), relative + 1);
        let (dx, dy, ux, uy) = *client.events.hints.relative.last().unwrap();
        assert_eq!((dx, dy, ux, uy), (-300.0, 5.0, -300.0, 5.0));
        assert!(client.constraint_active(&lock));
    });
}

/// Relative motion goes with every real motion, also when the pointer is pinned at an
/// edge (no pointer motion, no frame), and only to the surface with the pointer.
#[test]
fn relative_motion_at_an_edge_and_only_to_the_pointer_focus() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        // Fullscreen: no outline, so the surface reaches the output's edge.
        right.toplevel.set_fullscreen(None);
        client.roundtrip();
        client.ack_and_commit(&right);
        let mut other = TestClient::connect(&socket);
        let _theirs = other.relative_pointer();
        let _relative = client.relative_pointer();
        server.on_server(|h| {
            h.pointer_to(799.0, 300.0);
            h.server.state.draws_named_cursor = true;
            h.take_redraw();
            h.server.state.pointer_moved_by((40.0, 0.0).into(), 0);
            h.server.flush();
            assert!(!h.take_redraw(), "pinned at the edge: no frame");
        });
        client.roundtrip();
        assert_eq!(
            client.events.hints.relative.last().map(|r| (r.0, r.1)),
            Some((40.0, 0.0))
        );
        other.roundtrip();
        assert!(
            other.events.hints.relative.is_empty(),
            "another client got motion"
        );
    });
}

/// Destroying a lock moves the pointer to the client's cursor-position hint (on its
/// surface), with a wl_pointer.motion there.
#[test]
fn the_hint_is_honoured_on_unlock() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        lock.set_cursor_position_hint(20.0, 30.0);
        right.surface.commit();
        client.roundtrip();
        lock.destroy();
        client.roundtrip();
        let o = origin(&server, 2);
        assert_eq!(location(&server), Point::from((o.x + 20.0, o.y + 30.0)));
        client.dispatch_until("a motion at the hint", |e| {
            e.pointer_at == Some((20.0, 30.0))
        });
        server.on_server(|h| assert!(!h.server.state.pointer_lock.constrained()));
    });
}

/// A client that dies (or closes its window) while it holds a lock leaves the pointer
/// free, and nothing breaks.
#[test]
fn a_lock_ends_with_its_client_or_window() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        lock.set_cursor_position_hint(20.0, 30.0);
        right.surface.commit();
        client.roundtrip();
        drop(client); // the connection closes with the lock held
        server.on_server(|h| {
            h.run_until("the client gone", |h| h.mapped_windows() == 0);
            assert!(!h.server.state.pointer_lock.constrained());
            h.server.state.pointer_moved_by((10.0, 0.0).into(), 0);
        });

        let (mut client, _left, right) = two_windows(&socket, &server);
        let _lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        let before = location(&server);
        client.destroy(right);
        server.on_server(|h| {
            h.run_until("the window gone", |h| h.mapped_windows() == 1);
            assert!(!h.server.state.pointer_lock.constrained());
            h.server.state.pointer_moved_by((-10.0, 0.0).into(), 0);
        });
        assert_ne!(location(&server), before, "the pointer moves again");
    });
}

/// A hint committed before the lock is active is kept for the unlock.
#[test]
fn a_hint_before_the_lock_is_active_counts() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        lock.set_cursor_position_hint(20.0, 30.0);
        right.surface.commit();
        client.roundtrip();
        assert!(!client.constraint_active(&lock));
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        lock.destroy();
        client.roundtrip();
        let o = origin(&server, 2);
        assert_eq!(location(&server), Point::from((o.x + 20.0, o.y + 30.0)));
    });
}

/// A hint off the surface is ignored.
#[test]
fn a_hint_off_the_surface_is_ignored() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        let before = location(&server);
        lock.set_cursor_position_hint(-500.0, 30.0);
        right.surface.commit();
        lock.destroy();
        client.roundtrip();
        assert_eq!(location(&server), before);
    });
}

/// mod+drag breaks a lock; a persistent lock comes back when the pointer is on its
/// surface again, a oneshot one does not.
#[test]
fn a_mouse_grab_breaks_a_lock() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let grab = |server: &Remote| {
            server.on_server(|h| {
                h.key(ALT, KeyState::Pressed);
                h.button(BTN_LEFT, ButtonState::Pressed);
                assert!(h.pointer_grabbed());
                assert!(!h.server.state.pointer_lock.constrained());
            });
        };
        let release = |server: &Remote| {
            server.on_server(|h| {
                h.button(BTN_LEFT, ButtonState::Released);
                h.key(ALT, KeyState::Released);
                // The pointer comes back to the window (a motion of nothing).
                let at = h
                    .server
                    .state
                    .seat
                    .get_pointer()
                    .unwrap()
                    .current_location();
                h.pointer_to(at.x, at.y);
            });
        };
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        grab(&server);
        client.dispatch_until("unlocked by the grab", |e| {
            !e.hints.constraint_active.values().any(|a| *a)
        });
        release(&server);
        client.dispatch_until("locked again", |e| {
            e.hints.constraint_active.values().any(|a| *a)
        });
        assert_eq!(client.constraint_activations(&lock), 2);
        lock.destroy();
        client.roundtrip();

        let once = client.lock_pointer(&right, Lifetime::Oneshot, None);
        client.dispatch_until("oneshot locked", |e| {
            e.hints.constraint_active.get(&once.id()) == Some(&true)
        });
        grab(&server);
        release(&server);
        client.roundtrip();
        assert!(
            !client.constraint_active(&once),
            "a oneshot lock never returns"
        );
        assert_eq!(client.constraint_activations(&once), 1);
        server.on_server(|h| assert!(!h.server.state.pointer_lock.constrained()));
    });
}

/// The lock holds only while its window has the keyboard; the switcher breaks it.
#[test]
fn keyboard_focus_and_the_switcher_break_a_lock() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        client.dispatch_until("unlocked: the keyboard went", |e| {
            !e.hints.constraint_active.values().any(|a| *a)
        });
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        client.dispatch_until("locked again", |e| {
            e.hints.constraint_active.values().any(|a| *a)
        });

        server.on_server(|h| {
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            assert!(h.server.state.switcher.is_open());
            assert!(!h.server.state.pointer_lock.constrained());
        });
        client.roundtrip();
        assert!(
            !client.constraint_active(&lock),
            "the switcher breaks a lock"
        );
        server.on_server(|h| {
            h.chord(&[ESC]);
            h.key(ALT, KeyState::Released);
            assert!(!h.server.state.switcher.is_open());
        });
        client.dispatch_until("locked after the switcher", |e| {
            e.hints.constraint_active.values().any(|a| *a)
        });
        assert_eq!(client.constraint_activations(&lock), 3);
    });
}

/// mod+arrows move the keyboard but leave a locked pointer where the app keeps it
/// (owner, 2026-12-20: the pointer follows a focus move only without a constraint).
#[test]
fn a_lock_keeps_the_pointer_on_a_focus_move() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let _lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        let before = location(&server);
        server.on_server(|h| {
            assert!(h.server.state.pointer_lock.locked());
            h.chord(&[ALT, LEFT]);
            assert_eq!(h.keyboard_focus(), Some(1), "the keyboard moved");
        });
        assert_eq!(location(&server), before, "the pointer stays");
        // Unlocked (the keyboard went), the next move takes it along.
        server.on_server(|h| h.chord(&[ALT, RIGHT]));
        assert_eq!(ask(&server, |h| h.keyboard_focus()), Some(2));
        assert_eq!(location(&server), (600.0, 300.0).into());
    });
}

/// No lock without both focuses: one asked for while the keyboard is elsewhere waits.
#[test]
fn a_lock_waits_for_keyboard_focus() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        server.on_server(|h| h.server.state.focus_window(WindowId(1)));
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.roundtrip();
        assert!(!client.constraint_active(&lock));
        server.on_server(|h| h.server.state.focus_window(WindowId(2)));
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
    });
}

/// The session lock breaks a pointer lock and no relative motion reaches the session.
#[test]
fn the_session_lock_breaks_a_pointer_lock() {
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let _relative = client.relative_pointer();
        let lock = client.lock_pointer(&right, Lifetime::Persistent, None);
        client.dispatch_until("locked", |e| e.hints.constraint_active.values().any(|a| *a));
        let mut locker =
            TestClient::from_connection(Connection::from_socket(shell).expect("connection"));
        let _session = locker.lock();
        client.dispatch_until("unlocked by the session lock", |e| {
            !e.hints.constraint_active.values().any(|a| *a)
        });
        let relative = client.events.hints.relative.len();
        server.on_server(|h| {
            h.server.state.pointer_moved_by((10.0, 10.0).into(), 0);
            assert!(!h.server.state.pointer_lock.constrained());
        });
        client.roundtrip();
        assert_eq!(client.events.hints.relative.len(), relative);
        assert!(!client.constraint_active(&lock));
    });
}

/// A confinement keeps the pointer on its surface: a motion towards the other window
/// slides along the edge on the axis that still fits; its region decides when it
/// starts.
#[test]
fn a_confinement_keeps_the_pointer_on_its_surface() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut client, _left, right) = two_windows(&socket, &server);
        let confine = client.confine_pointer(&right, None);
        client.dispatch_until("confined", |e| {
            e.hints.constraint_active.values().any(|a| *a)
        });
        let before = location(&server);
        server.on_server(|h| {
            h.server.state.pointer_moved_by((-300.0, 10.0).into(), 0);
            h.server.flush();
            assert_eq!(h.keyboard_focus(), Some(2));
        });
        let after = location(&server);
        assert_eq!(
            after,
            Point::from((before.x, before.y + 10.0)),
            "slid on y only"
        );
        server.on_server(|h| h.server.state.pointer_moved_by((-30.0, 0.0).into(), 0));
        assert_eq!(location(&server), Point::from((after.x - 30.0, after.y)));
        assert!(client.constraint_active(&confine));
        confine.destroy();
        client.roundtrip();

        // A region of 10 x 10 at (100, 100) on the surface (clear of the resize zones):
        // not while the pointer is outside it, then as soon as it enters.
        let region = client.confine_pointer(&right, Some((100, 100, 10, 10)));
        client.roundtrip();
        assert!(!client.constraint_active(&region));
        let o = origin(&server, 2);
        server.on_server(move |h| h.pointer_to(o.x + 105.0, o.y + 105.0));
        client.dispatch_until("confined in the region", |e| {
            e.hints.constraint_active.get(&region.id()) == Some(&true)
        });
        server.on_server(|h| h.server.state.pointer_moved_by((100.0, 100.0).into(), 0));
        assert_eq!(location(&server), Point::from((o.x + 105.0, o.y + 105.0)));
        server.on_server(|h| h.server.state.pointer_moved_by((3.0, -2.0).into(), 0));
        assert_eq!(location(&server), Point::from((o.x + 108.0, o.y + 103.0)));
    });
}

/// A modal dialog keeps focus from its parent: the parent focused by a key or a click,
/// or the pointer entering it, gives the dialog focus. Not modal any more, the parent
/// takes focus again.
#[test]
fn a_modal_dialog_keeps_focus_from_its_parent() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut client = TestClient::connect(&socket);
        let parent = client.map_window();
        server.on_server(|h| h.pointer_to(10.0, 10.0));
        let dialog = client.create_window_without_commit();
        dialog.toplevel.set_parent(Some(&parent.toplevel));
        let hint = client.dialog(&dialog);
        hint.set_modal();
        dialog.surface.commit();
        let seen = client.events.configures;
        client.dispatch_until("the dialog's configure", |e| e.configures > seen);
        client.ack_and_commit(&dialog);
        server.on_server(|h| {
            h.server.state.focus.follows_pointer = true;
            assert_eq!(h.keyboard_focus(), Some(2), "the dialog has focus");
            assert!(h.server.state.windows.layout.is_forced(WindowId(2)));
            h.server.state.focus_window(WindowId(1));
            assert_eq!(h.keyboard_focus(), Some(2), "focused by a key");
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            assert_eq!(h.keyboard_focus(), Some(2), "a click on the parent");
            h.pointer_to(400.0, 300.0); // the dialog
            h.pointer_to(20.0, 20.0); // the parent again
            assert_eq!(
                h.keyboard_focus(),
                Some(2),
                "the pointer entering the parent"
            );
            assert_eq!(h.server.state.windows.layout.focused(), Some(WindowId(2)));
        });
        hint.unset_modal();
        client.roundtrip();
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(1));
            assert_eq!(
                h.keyboard_focus(),
                Some(1),
                "not modal: the parent takes focus"
            );
        });
        // Modal again while the parent has focus: only a focus change is redirected,
        // so the parent keeps it until focus leaves and comes back.
        hint.set_modal();
        client.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.keyboard_focus(), Some(1));
            h.server.state.focus_window(WindowId(2));
            h.server.state.focus_window(WindowId(1));
            assert_eq!(
                h.keyboard_focus(),
                Some(2),
                "back to the parent: the dialog"
            );
        });
    });
}

/// The typing guard wins: a modal dialog that maps while the user types in its parent
/// maps unfocused and the parent keeps the keyboard; focus coming back to the parent
/// later goes to the dialog.
#[test]
fn a_modal_dialog_respects_the_typing_guard() {
    let mut harness = Harness::new();
    harness.server.state.focus.typing_guard = crate::focus::TYPING_GUARD;
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut client = TestClient::connect(&socket);
        let parent = client.map_window();
        let mut other = TestClient::connect(&socket);
        server.on_server(|h| h.pointer_to(10.0, 10.0));
        let dialog = client.create_window_without_commit();
        dialog.toplevel.set_parent(Some(&parent.toplevel));
        client.dialog(&dialog).set_modal();
        dialog.surface.commit();
        let seen = client.events.configures;
        client.dispatch_until("the dialog's configure", |e| e.configures > seen);
        server.on_server(|h| {
            h.key(30, KeyState::Pressed); // A, typed into the parent
            h.key(30, KeyState::Released);
        });
        client.ack_and_commit(&dialog);
        server.on_server(|h| assert_eq!(h.keyboard_focus(), Some(1), "mapped unfocused"));
        let _third = other.map_window();
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(3));
            h.server.state.focus_window(WindowId(1));
            assert_eq!(
                h.keyboard_focus(),
                Some(2),
                "focus back on the parent: the dialog"
            );
        });
    });
}

/// A window whose parent is imported (xdg-foreign) floats as a dialog of it, at once
/// (no commit needed); when the export goes away, it is an ordinary window again.
#[test]
fn an_imported_parent_makes_a_dialog() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut exporter = TestClient::connect(&socket);
        let parent = exporter.map_window();
        let (exported, handle) = exporter.export(&parent);
        assert!(!handle.is_empty());

        let mut child_client = TestClient::connect(&socket);
        let child = child_client.map_window();
        server.on_server(|h| assert!(!h.server.state.windows.layout.is_forced(WindowId(2))));
        let imported = child_client.import(&handle);
        imported.set_parent_of(&child.surface);
        child_client.roundtrip();
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            assert!(layout.is_forced(WindowId(2)), "forced floating at once");
            assert_eq!(h.mode_of(2), Some(crate::layout::Mode::Floating));
        });

        // The relationship ends with the export. (Smithay 0.7 sends the import no
        // `destroyed` then: known limit.)
        exported.destroy();
        exporter.roundtrip();
        child_client.roundtrip();
        server.on_server(|h| {
            assert!(!h.server.state.windows.layout.is_forced(WindowId(2)));
        });
    });
}

/// An unknown handle gives an import that is destroyed at once.
#[test]
fn an_unknown_handle_is_destroyed() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_| {
        let mut client = TestClient::connect(&socket);
        let imported = client.import("not-a-handle");
        let id = imported.id();
        client.dispatch_until("destroyed", |e| e.hints.imports_destroyed.contains(&id));
    });
}

/// A window can show a single-pixel buffer (it maps; Smithay draws it as a colour).
#[test]
fn a_single_pixel_buffer_maps_a_window() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut client = TestClient::connect(&socket);
        let window = client.create_window();
        let seen = client.events.configures;
        client.dispatch_until("configure", |e| e.configures > seen);
        let serial = client.events.serials[&window.xdg_surface.id()];
        window.xdg_surface.ack_configure(serial);
        let buffer = client.single_pixel_buffer([u32::MAX, 0, 0, u32::MAX]);
        window.surface.attach(Some(&buffer), 0, 0);
        window.surface.damage_buffer(0, 0, 1, 1);
        window.surface.commit();
        client.roundtrip();
        server.on_server(|h| assert_eq!(h.mapped_windows(), 1));
    });
}

/// The content type is kept with the surface's state.
#[test]
fn the_content_type_is_kept() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut client = TestClient::connect(&socket);
        let window = client.map_window();
        client.set_content_type(&window, wp_content_type_v1::Type::Game);
        window.surface.commit();
        client.roundtrip();
        let kind = ask(&server, |h| {
            let surface = h
                .server
                .state
                .windows
                .by_id(WindowId(1))
                .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
                .expect("window");
            assert!(surface.is_alive());
            format!("{:?}", crate::surface_hints::content_type(&surface))
        });
        assert_eq!(kind, "Game");
    });
}

/// The preferred scale is the output's: 1, sent as 120.
#[test]
fn the_preferred_scale_is_the_outputs() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_| {
        let mut client = TestClient::connect(&socket);
        let window = client.map_window();
        let scale = client.fractional_scale(&window);
        assert_eq!(client.preferred_scale(&scale), Some(120));
    });
}

/// Explicit sync (syncobj.rs, owner 2026-12-17) needs a DRM device that can wait on its
/// points: the headless harness has none, so it never offers the global.
#[test]
fn explicit_sync_is_offered_only_with_a_drm_device() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        server.on_server(|h| assert!(h.server.state.syncobj.is_none()));
        let client = TestClient::connect(&socket);
        assert!(!client.advertised("wp_linux_drm_syncobj_manager_v1"));
    });
}
