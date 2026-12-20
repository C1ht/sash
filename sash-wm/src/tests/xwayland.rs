// SPDX-License-Identifier: Apache-2.0

//! X11 apps (xwayland.rs, xwayland_clipboard.rs): a real Xwayland from /usr/bin, started
//! by the headless harness, and a small X11 client written with x11rb (Smithay's, re-
//! exported; tests only). Where Xwayland is not installed each test says "skipped:
//! Xwayland not installed" and does nothing (never a silent pass of the checks).

use std::{
    io::{Read, Write},
    sync::mpsc,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::ButtonState,
    reexports::x11rb::{
        self as x11rb,
        connection::Connection,
        protocol::{
            Event,
            xproto::{
                Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode,
                SelectionNotifyEvent, Window, WindowClass,
            },
        },
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    },
};

use super::{
    client::TestClient,
    harness::{Harness, Remote, keys::LEFT},
};
use crate::layout::{Mode, WindowId};

const TEXT: &str = "text/plain;charset=utf-8";
/// How long a test waits for Xwayland and the X client.
const WAIT: Duration = Duration::from_secs(30);

/// A harness with X11 apps on (the display taken; Xwayland starts with the first X11
/// client, on demand), or None (and the skip line) where Xwayland is missing.
pub(super) fn harness_with_xwayland(test: &str) -> Option<(Harness, String)> {
    harness_with_xwayland_idle(test, None)
}

/// Like `harness_with_xwayland`, with Xwayland ending `idle` after the last X11 app
/// left (else the session's 30 s).
pub(super) fn harness_with_xwayland_idle(
    test: &str,
    idle: Option<Duration>,
) -> Option<(Harness, String)> {
    if !crate::programs::xwayland_trusted() {
        // Straight to stdout: the test harness captures only println!.
        let _ = writeln!(
            std::io::stdout(),
            "  skipped: Xwayland not installed ({test})"
        );
        return None;
    }
    let mut h = Harness::new();
    h.timeout = WAIT * 2;
    // No GPU behind the harness: Xwayland draws into shm buffers.
    h.server.state.xwayland.test_env = vec![("XWAYLAND_NO_GLAMOR".into(), "1".into())];
    if let Some(idle) = idle {
        h.server.state.xwayland.idle_delay = idle;
    }
    h.server.state.start_xwayland();
    assert!(
        h.server.state.xwayland.waiting(),
        "the display waits for an X11 app"
    );
    let display = h.server.state.xwayland.display_name().expect("a display");
    Some((h, display))
}

/// Runs `check` on the server thread until it returns true.
pub(super) fn wait_for(
    server: &Remote,
    what: &str,
    check: impl Fn(&mut Harness) -> bool + Send + Clone + 'static,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        let (tx, rx) = mpsc::channel();
        let c = check.clone();
        server.on_server(move |h| {
            let _ = tx.send(c(h));
        });
        if rx.recv().expect("the server answered") {
            return;
        }
        if Instant::now() >= deadline {
            let state = ask(server, |h| {
                h.server
                    .state
                    .windows
                    .all()
                    .map(|m| {
                        (
                            m.id.0,
                            m.window.is_x11(),
                            m.mapped,
                            crate::xwayland::surface_of(&m.window).is_some(),
                        )
                    })
                    .collect::<Vec<_>>()
            });
            panic!("timed out waiting for {what}; windows (id, x11, mapped, surface): {state:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A value computed on the server thread.
pub(super) fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("the server answered")
}

/// The managed X11 windows, oldest first.
pub(super) fn x11_windows(h: &Harness) -> Vec<WindowId> {
    let mut ids: Vec<WindowId> = h
        .server
        .state
        .windows
        .all()
        .filter(|m| m.mapped && m.window.is_x11())
        .map(|m| m.id)
        .collect();
    ids.sort();
    ids
}

/// A small X11 client.
pub(super) struct X {
    conn: RustConnection,
    root: Window,
    white: u32,
}

impl X {
    pub(super) fn connect(display: &str) -> Self {
        let (conn, screen) = RustConnection::connect(Some(display)).expect("connect to Xwayland");
        let screen = &conn.setup().roots[screen];
        let (root, white) = (screen.root, screen.white_pixel);
        Self { conn, root, white }
    }

    fn atom(&self, name: &str) -> Atom {
        self.conn
            .intern_atom(false, name.as_bytes())
            .expect("intern")
            .reply()
            .expect("atom")
            .atom
    }

    /// A window (not yet mapped) with a background, so Xwayland commits a buffer.
    pub(super) fn window(&self, rect: (i16, i16, u16, u16), override_redirect: bool) -> Window {
        let id = self.conn.generate_id().expect("id");
        let aux = CreateWindowAux::new()
            .background_pixel(self.white)
            .override_redirect(u32::from(override_redirect))
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY);
        self.conn
            .create_window(
                0,
                id,
                self.root,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &aux,
            )
            .expect("create window");
        id
    }

    fn set_strings(&self, window: Window, title: &str, class: &[u8]) {
        let utf8 = self.atom("UTF8_STRING");
        let name = self.atom("_NET_WM_NAME");
        self.conn
            .change_property8(PropMode::REPLACE, window, name, utf8, title.as_bytes())
            .expect("title");
        self.conn
            .change_property8(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                class,
            )
            .expect("class");
    }

    pub(super) fn map(&self, window: Window) {
        self.conn.map_window(window).expect("map");
        self.conn.flush().expect("flush");
    }

    /// Who has X input focus.
    fn input_focus(&self) -> Window {
        self.conn
            .get_input_focus()
            .expect("focus")
            .reply()
            .expect("focus reply")
            .focus
    }

    /// The window's size as the X server has it.
    fn size(&self, window: Window) -> (u16, u16) {
        let g = self
            .conn
            .get_geometry(window)
            .expect("geometry")
            .reply()
            .expect("geometry reply");
        (g.width, g.height)
    }
}

/// A window maps, tiles over the whole output, is configured to its tile, takes the
/// keyboard (and X input focus), is listed with its WM_CLASS, and is what the pointer
/// hits.
#[test]
fn an_x11_window_maps_and_tiles() {
    let Some((mut h, display)) = harness_with_xwayland("an_x11_window_maps_and_tiles") else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((10, 10, 300, 200), false);
        x.set_strings(w, "an X window", b"xtest\0XTest\0");
        x.map(w);
        wait_for(&server, "the X11 window to map", |h| {
            x11_windows(h).len() == 1
        });
        let (id, rect, mode, focus, listed, surface_hit) = ask(&server, |h| {
            let id = x11_windows(h)[0];
            let state = &h.server.state;
            let hit = state.surface_at((400.0, 300.0).into()).map(|(s, _)| s)
                == state
                    .windows
                    .by_id(id)
                    .and_then(|m| crate::xwayland::surface_of(&m.window));
            (
                id,
                h.rect_of(id.0),
                h.mode_of(id.0),
                h.keyboard_focus(),
                state.listed_strings(id),
                hit,
            )
        });
        assert_eq!(rect, Some(crate::layout::Rect::new(0, 0, 800, 600)));
        assert_eq!(mode, Some(Mode::Tiled));
        assert_eq!(focus, Some(id.0), "a new window takes the keyboard");
        assert!(surface_hit, "the pointer hits its surface");
        assert_eq!(
            listed,
            Some(("an X window".to_string(), "XTest".to_string())),
            "listed with its title and WM_CLASS class"
        );
        // Configured to the tile inside its 1 px border; X input focus on it.
        let want = super::harness::tile(800, 600).expect("tile");
        let deadline = Instant::now() + WAIT;
        while x.size(w) != (want.0 as u16, want.1 as u16) {
            assert!(
                Instant::now() < deadline,
                "configured to the tile: {:?}",
                x.size(w)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(x.input_focus(), w, "X input focus follows the keyboard");
    });
}

/// A transient window and a dialog float (forced); a normal second window tiles.
#[test]
fn x11_dialogs_and_transients_float() {
    let Some((mut h, display)) = harness_with_xwayland("x11_dialogs_and_transients_float") else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let main = x.window((0, 0, 300, 200), false);
        x.map(main);
        wait_for(&server, "the main window", |h| x11_windows(h).len() == 1);
        let transient = x.window((0, 0, 200, 100), false);
        x.conn
            .change_property32(
                PropMode::REPLACE,
                transient,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                &[main],
            )
            .expect("transient");
        x.map(transient);
        wait_for(&server, "the transient", |h| x11_windows(h).len() == 2);
        let dialog = x.window((0, 0, 220, 120), false);
        let wm_type = x.atom("_NET_WM_WINDOW_TYPE");
        let dialog_type = x.atom("_NET_WM_WINDOW_TYPE_DIALOG");
        x.conn
            .change_property32(
                PropMode::REPLACE,
                dialog,
                wm_type,
                AtomEnum::ATOM,
                &[dialog_type],
            )
            .expect("type");
        x.map(dialog);
        wait_for(&server, "the dialog", |h| x11_windows(h).len() == 3);
        let modes = ask(&server, |h| {
            x11_windows(h)
                .into_iter()
                .map(|id| h.mode_of(id.0))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            modes,
            [
                Some(Mode::Tiled),
                Some(Mode::Floating),
                Some(Mode::Floating)
            ]
        );
        // The dialog keeps the size it asked for (inside the bar and border).
        let dialog_size = ask(&server, |h| {
            let id = x11_windows(h)[2];
            let layout = &h.server.state.windows.layout;
            let rect = layout.rect_of(id).expect("placed");
            layout.decoration(id).client_size((rect.w, rect.h))
        });
        assert_eq!(dialog_size, (220, 120));
    });
}

/// An override-redirect window (a menu) is not managed, is placed where it asked, and
/// is what the pointer hits there, above the tile below.
#[test]
fn an_x11_override_redirect_window_is_placed() {
    let Some((mut h, display)) = harness_with_xwayland("an_x11_override_redirect_window_is_placed")
    else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let main = x.window((0, 0, 300, 200), false);
        x.map(main);
        wait_for(&server, "the main window", |h| x11_windows(h).len() == 1);
        let menu = x.window((100, 120, 50, 40), true);
        x.map(menu);
        wait_for(&server, "the menu to be drawn", |h| {
            h.server
                .state
                .unmanaged_surfaces()
                .iter()
                .any(|(_, at)| (at.x, at.y) == (100, 120))
        });
        let (managed, hit_menu) = ask(&server, |h| {
            let state = &h.server.state;
            let menu = state.unmanaged_surfaces()[0].0.clone();
            let hit = state.surface_at((110.0, 130.0).into()).map(|(s, _)| s);
            (x11_windows(h).len(), hit == Some(menu))
        });
        assert_eq!(managed, 1, "never managed");
        assert!(hit_menu, "the pointer hits the menu");
    });
}

/// A click moves the keyboard between two X11 windows; X input focus follows.
#[test]
fn x11_focus_follows_clicks() {
    let Some((mut h, display)) = harness_with_xwayland("x11_focus_follows_clicks") else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let first = x.window((0, 0, 300, 200), false);
        x.map(first);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        server.pointer_over_focused();
        let second = x.window((0, 0, 300, 200), false);
        x.map(second);
        wait_for(&server, "the second window", |h| x11_windows(h).len() == 2);
        let wait_x_focus = |want: Window| {
            let deadline = Instant::now() + WAIT;
            while x.input_focus() != want {
                assert!(Instant::now() < deadline, "X input focus on {want}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait_x_focus(second);
        // Click into the first window.
        let first_id = ask(&server, |h| {
            let id = x11_windows(h)[0];
            let r = h.rect_of(id.0).expect("tile");
            h.pointer_to((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
            h.button(0x110, ButtonState::Pressed);
            h.button(0x110, ButtonState::Released);
            id
        });
        wait_for(&server, "the keyboard on the first window", move |h| {
            h.keyboard_focus() == Some(first_id.0)
        });
        wait_x_focus(first);
    });
}

/// Serves CLIPBOARD for `owner` with `payload` (UTF8_STRING) until `requests` were
/// answered.
fn serve_clipboard(x: &X, owner: Window, payload: &[u8], mut requests: usize) {
    let targets = x.atom("TARGETS");
    let utf8 = x.atom("UTF8_STRING");
    let deadline = Instant::now() + WAIT;
    while requests > 0 {
        assert!(Instant::now() < deadline, "X selection requests");
        let Some(event) = x.conn.poll_for_event().expect("event") else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let Event::SelectionRequest(r) = event else {
            continue;
        };
        assert_eq!(r.owner, owner);
        let ok = if r.target == targets {
            x.conn
                .change_property32(
                    PropMode::REPLACE,
                    r.requestor,
                    r.property,
                    AtomEnum::ATOM,
                    &[targets, utf8],
                )
                .expect("targets");
            true
        } else if r.target == utf8 {
            x.conn
                .change_property8(PropMode::REPLACE, r.requestor, r.property, utf8, payload)
                .expect("data");
            requests -= 1;
            true
        } else {
            false
        };
        let notify = SelectionNotifyEvent {
            response_type: 31,
            sequence: 0,
            time: r.time,
            requestor: r.requestor,
            selection: r.selection,
            target: r.target,
            property: if ok { r.property } else { 0 },
        };
        x.conn
            .send_event(false, r.requestor, EventMask::NO_EVENT, notify)
            .expect("notify");
        x.conn.flush().expect("flush");
    }
}

/// Answers the first TARGETS request (Smithay asking a new CLIPBOARD owner what it
/// offers) with UTF8_STRING, waiting at most `wait`; false if none came.
fn answer_targets(x: &X, wait: Duration) -> bool {
    let targets = x.atom("TARGETS");
    let utf8 = x.atom("UTF8_STRING");
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        match x.conn.poll_for_event().expect("event") {
            Some(Event::SelectionRequest(r)) if r.target == targets => {
                x.conn
                    .change_property32(
                        PropMode::REPLACE,
                        r.requestor,
                        r.property,
                        AtomEnum::ATOM,
                        &[targets, utf8],
                    )
                    .expect("targets");
                let notify = SelectionNotifyEvent {
                    response_type: 31,
                    sequence: 0,
                    time: r.time,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: r.property,
                };
                x.conn
                    .send_event(false, r.requestor, EventMask::NO_EVENT, notify)
                    .expect("notify");
                x.conn.flush().expect("flush");
                return true;
            }
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    false
}

/// Waits until X says the bridge owns CLIPBOARD (it takes it after the keyboard moved
/// to an X11 window): a paste asked for before then goes to the earlier owner (`xw`
/// itself, if it copied before, whose requests the caller does not answer) or to none.
fn wait_bridge_owns(x: &X, clipboard: Atom, xw: Window) {
    let deadline = Instant::now() + WAIT;
    loop {
        let owner = x
            .conn
            .get_selection_owner(clipboard)
            .expect("owner")
            .reply()
            .expect("owner reply")
            .owner;
        if owner != xw && owner != x11rb::NONE {
            return;
        }
        assert!(Instant::now() < deadline, "the bridge owns the X selection");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Copy in an X11 app, paste in a Wayland app; and the other way. The X11 selection is
/// taken only while an X11 window has the keyboard.
#[test]
fn x11_copy_and_paste_both_ways() {
    let Some((mut h, display)) = harness_with_xwayland("x11_copy_and_paste_both_ways") else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |server| copy_and_paste_both_ways(&server, &socket, &display));
}

/// The body of `x11_copy_and_paste_both_ways`, on the client thread.
fn copy_and_paste_both_ways(server: &Remote, socket: &std::path::Path, display: &str) {
    {
        // A Wayland window first, then the X11 window (focused, on the right).
        let mut c = TestClient::connect(socket);
        c.data_device();
        let _w = c.map_window();
        c.roundtrip();
        server.pointer_over_focused();
        let x = X::connect(display);
        let xw = x.window((0, 0, 300, 200), false);
        x.map(xw);
        wait_for(server, "the X11 window", |h| x11_windows(h).len() == 1);
        let x_id = ask(server, |h| x11_windows(h)[0]);
        wait_for(server, "the keyboard on X11", move |h| {
            h.keyboard_focus() == Some(x_id.0)
        });

        // X11 copies.
        let clipboard = x.atom("CLIPBOARD");
        x.conn
            .set_selection_owner(xw, clipboard, 0u32)
            .expect("owner");
        x.conn.flush().expect("flush");
        // Smithay asks the owner for its TARGETS; then the Sash selection is X11's.
        assert!(answer_targets(&x, WAIT), "the TARGETS request");
        let utf8 = x.atom("UTF8_STRING");
        wait_for(server, "the X11 selection", |h| {
            h.server.state.clipboard.x11_selection().is_some()
        });
        // Focus to the Wayland window (mod+Left): it is offered the X11 selection.
        server.on_server(|h| {
            h.key(
                super::harness::keys::ALT,
                smithay::backend::input::KeyState::Pressed,
            );
            h.key(LEFT, smithay::backend::input::KeyState::Pressed);
            h.key(LEFT, smithay::backend::input::KeyState::Released);
            h.key(
                super::harness::keys::ALT,
                smithay::backend::input::KeyState::Released,
            );
        });
        c.roundtrip();
        let offer = c
            .events
            .data
            .selection_offer()
            .expect("the X11 selection offered");
        let mut reader = c.receive(&offer, TEXT);
        c.roundtrip();
        // Two requests: the clipboard keeper's copy at the copy, then the paste.
        serve_clipboard(&x, xw, b"from X11", 2);
        let mut got = Vec::new();
        reader.read_to_end(&mut got).expect("read");
        assert_eq!(got, b"from X11");

        // Wayland copies (it has the keyboard); then X11 gets the keyboard and pastes.
        c.copy(&[TEXT], b"from Wayland".to_vec());
        server.on_server(move |h| {
            h.server.state.focus_window(x_id);
        });
        wait_for(server, "the keyboard on X11 again", move |h| {
            h.keyboard_focus() == Some(x_id.0)
        });
        wait_bridge_owns(&x, clipboard, xw);
        let property = x.atom("SASH_TEST_PASTE");
        x.conn
            .convert_selection(xw, clipboard, utf8, property, 0u32)
            .expect("convert");
        x.conn.flush().expect("flush");
        let deadline = Instant::now() + WAIT;
        let notify = loop {
            assert!(Instant::now() < deadline, "the SelectionNotify");
            // The Wayland source writes when its client dispatches the send event.
            c.roundtrip();
            match x.conn.poll_for_event().expect("event") {
                Some(Event::SelectionNotify(n)) => break n,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        c.join_writers();
        assert_eq!(notify.property, property, "the transfer succeeded");
        let value = x
            .conn
            .get_property(true, xw, property, AtomEnum::ANY, 0, 1024)
            .expect("property")
            .reply()
            .expect("property reply");
        assert_eq!(value.value, b"from Wayland");
    }
}

/// An X11 app's copy stays pasteable after the app quits: the clipboard keeper read it
/// through the bridge when it was copied, and its copy becomes the selection when the X
/// owner goes away.
#[test]
fn an_x11_copy_survives_the_x11_app_quitting() {
    let Some((mut h, display)) = harness_with_xwayland("an_x11_copy_survives_the_x11_app_quitting")
    else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        c.data_device();
        let _w = c.map_window();
        c.roundtrip();
        server.pointer_over_focused();
        let x = X::connect(&display);
        let xw = x.window((0, 0, 300, 200), false);
        x.map(xw);
        wait_for(&server, "the X11 window", |h| x11_windows(h).len() == 1);
        let x_id = ask(&server, |h| x11_windows(h)[0]);
        wait_for(&server, "the keyboard on X11", move |h| {
            h.keyboard_focus() == Some(x_id.0)
        });
        let clipboard = x.atom("CLIPBOARD");
        x.conn
            .set_selection_owner(xw, clipboard, 0u32)
            .expect("owner");
        x.conn.flush().expect("flush");
        assert!(answer_targets(&x, WAIT), "the TARGETS request");
        // The keeper asks for the text at once.
        serve_clipboard(&x, xw, b"kept from X11", 1);
        wait_for(&server, "the X11 copy kept", |h| {
            let k = &h.server.state.clipboard.keeper;
            !k.reading() && k.standby().is_some()
        });
        // The X11 app quits: its copy becomes the selection.
        drop(x);
        wait_for(&server, "the kept copy as the selection", |h| {
            h.server.state.clipboard.has_kept_selection()
        });
        wait_for(&server, "the keyboard on the Wayland window", move |h| {
            h.keyboard_focus().is_some() && h.keyboard_focus() != Some(x_id.0)
        });
        c.roundtrip();
        let offer = c
            .events
            .data
            .selection_offer()
            .expect("the kept copy offered");
        let mut reader = c.receive(&offer, TEXT);
        let mut got = Vec::new();
        reader.read_to_end(&mut got).expect("read");
        assert_eq!(got, b"kept from X11");
    });
}

/// A Wayland copy kept after its app quit is announced to X11 only while an X11 window
/// has the keyboard, and an X11 app pastes it from sash-wm's copy.
#[test]
fn a_kept_copy_is_pasted_into_x11() {
    let Some((mut h, display)) = harness_with_xwayland("a_kept_copy_is_pasted_into_x11") else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let xw = x.window((0, 0, 300, 200), false);
        x.map(xw);
        wait_for(&server, "the X11 window", |h| x11_windows(h).len() == 1);
        let x_id = ask(&server, |h| x11_windows(h)[0]);
        server.pointer_over_focused();
        let mut c = TestClient::connect(&socket);
        c.data_device();
        let w = c.map_window();
        c.roundtrip();
        wait_for(&server, "the keyboard on the Wayland window", move |h| {
            h.keyboard_focus().is_some() && h.keyboard_focus() != Some(x_id.0)
        });
        c.copy(&[TEXT], b"kept for X11".to_vec());
        wait_for(&server, "the copy kept", |h| {
            let k = &h.server.state.clipboard.keeper;
            !k.reading() && k.standby().is_some()
        });
        c.join_writers();
        drop(w);
        drop(c);
        wait_for(&server, "the kept copy as the selection", |h| {
            h.server.state.clipboard.has_kept_selection()
        });
        wait_for(&server, "the keyboard on X11", move |h| {
            h.keyboard_focus() == Some(x_id.0)
        });
        let clipboard = x.atom("CLIPBOARD");
        let utf8 = x.atom("UTF8_STRING");
        wait_bridge_owns(&x, clipboard, xw);
        let property = x.atom("SASH_TEST_PASTE");
        x.conn
            .convert_selection(xw, clipboard, utf8, property, 0u32)
            .expect("convert");
        x.conn.flush().expect("flush");
        let deadline = Instant::now() + WAIT;
        let notify = loop {
            assert!(Instant::now() < deadline, "the SelectionNotify");
            match x.conn.poll_for_event().expect("event") {
                Some(Event::SelectionNotify(n)) => break n,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        assert_eq!(notify.property, property, "the transfer succeeded");
        let value = x
            .conn
            .get_property(true, xw, property, AtomEnum::ANY, 0, 1024)
            .expect("property")
            .reply()
            .expect("property reply");
        assert_eq!(value.value, b"kept for X11");
    });
}

/// The Xwayland process this test process started for `display` (our own child, by
/// its display argument), killed with SIGKILL as a crash.
fn kill_xwayland(display: &str) {
    let pid = xwayland_pid(display).expect("our Xwayland child");
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGKILL,
    )
    .expect("kill our Xwayland");
}

/// The Xwayland process this test process started for `display`, if it runs.
fn xwayland_pid(display: &str) -> Option<i32> {
    let me = std::process::id();
    let mut children = String::new();
    for task in std::fs::read_dir(format!("/proc/{me}/task"))
        .expect("tasks")
        .flatten()
    {
        children += &std::fs::read_to_string(task.path().join("children")).unwrap_or_default();
        children.push(' ');
    }
    children
        .split_whitespace()
        .filter_map(|p| p.parse::<i32>().ok())
        .find(|pid| {
            let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
            let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            exe == std::path::Path::new(crate::programs::XWAYLAND)
                && cmdline
                    .split(|b| *b == 0)
                    .any(|arg| arg == display.as_bytes())
        })
}

/// The display's socket file.
fn socket_file(display: &str) -> std::path::PathBuf {
    format!("/tmp/.X11-unix/X{}", display.trim_start_matches(':')).into()
}

/// Xwayland exits (it crashed): it is not started again until an X11 app connects,
/// then on the same display; its windows are gone; a new X11 window maps on it.
#[test]
fn xwayland_starts_again_after_it_exits() {
    let Some((mut h, display)) = harness_with_xwayland("xwayland_starts_again_after_it_exits")
    else {
        return;
    };
    let shown = display.clone();
    h.run_with_remote(move |server| {
        let x = X::connect(&shown);
        let w = x.window((0, 0, 100, 100), false);
        x.map(w);
        wait_for(&server, "a window", |h| x11_windows(h).len() == 1);
        // Old enough that its exit is an ordinary one, not a failure.
        std::thread::sleep(Duration::from_millis(5200));
        // It crashes: the test kills its own child process, found by its display.
        kill_xwayland(&shown);
        wait_for(&server, "the exit seen", |h| {
            let x = &h.server.state.xwayland;
            !x.running() && x.waiting() && x11_windows(h).is_empty()
        });
        drop(x);
        std::thread::sleep(Duration::from_millis(700));
        let (starts, gave_up) = ask(&server, |h| {
            (
                h.server.state.xwayland.starts,
                h.server.state.xwayland.gave_up,
            )
        });
        assert_eq!((starts, gave_up), (1, false), "not started again by itself");
        assert!(xwayland_pid(&shown).is_none());
    });
    assert_eq!(
        h.server.state.xwayland.display_name(),
        Some(display.clone())
    );
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((0, 0, 100, 100), false);
        x.map(w);
        wait_for(&server, "a window on the new Xwayland", |h| {
            h.server.state.xwayland.starts == 2 && x11_windows(h).len() == 1
        });
        // An X client kills the window manager's connection: that X server is ended
        // (an early exit: a failure, retried after its delay) and its windows are
        // forgotten; the next X11 app starts a third one.
        let check = x.atom("_NET_SUPPORTING_WM_CHECK");
        let wm = x
            .conn
            .get_property(false, x.root, check, AtomEnum::WINDOW, 0, 1)
            .expect("property")
            .reply()
            .expect("reply")
            .value32()
            .and_then(|mut v| v.next())
            .expect("the WM's window");
        x.conn.kill_client(wm).expect("kill");
        x.conn.flush().expect("flush");
        wait_for(&server, "the old server gone", |h| {
            !h.server.state.xwayland.running() && x11_windows(h).is_empty()
        });
        drop(x);
        let x = X::connect(&display);
        let w = x.window((0, 0, 100, 100), false);
        x.map(w);
        wait_for(&server, "a window on a third Xwayland", |h| {
            let x = &h.server.state.xwayland;
            x.starts == 3 && x.ready() && x11_windows(h).len() == 1
        });
    });
}

/// Nothing runs before the first X11 app: only the display's lock and socket. The
/// first client is served (it waited in the socket's queue) and its window maps.
#[test]
fn xwayland_starts_with_the_first_x11_app() {
    let Some((mut h, display)) = harness_with_xwayland("xwayland_starts_with_the_first_x11_app")
    else {
        return;
    };
    let n = display.trim_start_matches(':').to_string();
    assert!(socket_file(&display).exists(), "the socket is there");
    assert!(std::path::Path::new(&format!("/tmp/.X{n}-lock")).exists());
    // Some time passes with a busy server: still nothing starts.
    let until = Instant::now() + Duration::from_millis(300);
    h.run_until("a while", |_| Instant::now() >= until);
    assert_eq!(h.server.state.xwayland.starts, 0);
    assert!(!h.server.state.xwayland.running());
    assert!(xwayland_pid(&display).is_none(), "no Xwayland process");
    h.run_with_remote(move |server| {
        let connect = Instant::now();
        let x = X::connect(&display);
        let served = connect.elapsed();
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        let _ = writeln!(
            std::io::stdout(),
            "  measured: first X11 connect to setup reply {} ms (no GPU)",
            served.as_millis()
        );
        assert_eq!(ask(&server, |h| h.server.state.xwayland.starts), 1);
        let pid = xwayland_pid(&display).expect("Xwayland runs");
        let rss = std::fs::read_to_string(format!("/proc/{pid}/status"))
            .unwrap_or_default()
            .lines()
            .find(|l| l.starts_with("VmRSS:"))
            .map(|l| l.split_whitespace().nth(1).unwrap_or("?").to_string())
            .unwrap_or_default();
        let _ = writeln!(
            std::io::stdout(),
            "  measured: Xwayland resident memory with one X11 app {rss} kB (no GPU)"
        );
    });
}

/// Xwayland ends by itself once no X11 app is left (the window manager's connection
/// does not count), not as a failure; the display keeps its number and socket, and
/// the next X11 app starts it again there.
#[test]
fn xwayland_ends_when_idle_and_starts_again() {
    let Some((mut h, display)) = harness_with_xwayland_idle(
        "xwayland_ends_when_idle_and_starts_again",
        Some(Duration::from_secs(2)),
    ) else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        // While an app is connected it stays.
        std::thread::sleep(Duration::from_secs(3));
        assert!(ask(&server, |h| h.server.state.xwayland.ready()));
        let left = Instant::now();
        drop(x);
        wait_for(&server, "the idle exit", |h| {
            let x = &h.server.state.xwayland;
            !x.running() && x.waiting()
        });
        let idle = left.elapsed();
        assert!(
            idle >= Duration::from_millis(1900),
            "after the delay: {idle:?}"
        );
        let (gave_up, name) = ask(&server, |h| {
            (
                h.server.state.xwayland.gave_up,
                h.server.state.xwayland.display_name(),
            )
        });
        assert!(!gave_up, "an idle exit is no failure");
        assert_eq!(name.as_deref(), Some(display.as_str()), "the same DISPLAY");
        assert!(socket_file(&display).exists(), "the socket stays");
        let deadline = Instant::now() + WAIT;
        while xwayland_pid(&display).is_some() {
            assert!(Instant::now() < deadline, "the Xwayland process ends");
            std::thread::sleep(Duration::from_millis(20));
        }
        // The next X11 app starts it again.
        let x = X::connect(&display);
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "a window on the second Xwayland", |h| {
            h.server.state.xwayland.starts == 2 && x11_windows(h).len() == 1
        });
    });
}

/// Xwayland failing again and again (here: killed as soon as it is ready) is retried
/// with the delays; after the cap the display's socket goes, so an X11 app is refused
/// at once instead of waiting forever.
#[test]
fn xwayland_failures_stop_the_display() {
    let Some((mut h, display)) = harness_with_xwayland("xwayland_failures_stop_the_display") else {
        return;
    };
    h.run_with_remote(move |server| {
        // Five failures are retried; the sixth within the minute gives up.
        for round in 1..=crate::xwayland::MAX_FAILURES as u32 + 1 {
            // An app connects: Xwayland starts, and dies at once (an early exit).
            let shown = display.clone();
            let app = std::thread::spawn(move || RustConnection::connect(Some(&shown)).ok());
            wait_for(&server, "Xwayland ready", move |h| {
                let x = &h.server.state.xwayland;
                x.starts == round && x.ready()
            });
            kill_xwayland(&display);
            let _ = app.join();
            wait_for(&server, "the failure seen", |h| {
                !h.server.state.xwayland.ready()
            });
        }
        wait_for(&server, "given up", |h| h.server.state.xwayland.gave_up);
        assert!(!ask(&server, |h| h.server.state.xwayland.waiting()));
        assert!(!socket_file(&display).exists(), "the socket is gone");
        let started = Instant::now();
        assert!(RustConnection::connect(Some(&display)).is_err(), "refused");
        assert!(started.elapsed() < Duration::from_secs(2), "at once");
    });
}

/// After an idle exit the clipboard works both ways with the new Xwayland.
#[test]
fn x11_copy_and_paste_after_an_idle_restart() {
    let Some((mut h, display)) = harness_with_xwayland_idle(
        "x11_copy_and_paste_after_an_idle_restart",
        Some(Duration::from_secs(2)),
    ) else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        drop(x);
        wait_for(&server, "the idle exit", |h| {
            let x = &h.server.state.xwayland;
            !x.running() && x.waiting() && x11_windows(h).is_empty()
        });
        copy_and_paste_both_ways(&server, &socket, &display);
        assert_eq!(ask(&server, |h| h.server.state.xwayland.starts), 2);
    });
}

/// Only Xwayland's own connection sees xwayland_shell_v1 (Smithay's filter): an
/// ordinary Wayland client cannot pair its surfaces with X11 windows.
#[test]
fn wayland_clients_do_not_see_xwayland_shell() {
    let Some((mut h, _display)) =
        harness_with_xwayland("wayland_clients_do_not_see_xwayland_shell")
    else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |_server| {
        let client = TestClient::connect(&socket);
        assert!(!client.events.globals.is_empty());
        assert!(
            client
                .events
                .globals
                .iter()
                .all(|(_, interface)| interface != "xwayland_shell_v1"),
            "xwayland_shell_v1 is hidden"
        );
    });
}

/// The focused-client rule on the X11 side: an X11 app without the keyboard cannot
/// take the clipboard (the Wayland selection stays), and cannot read it (its request
/// finds no owner).
#[test]
fn unfocused_x11_apps_neither_set_nor_read_the_clipboard() {
    let Some((mut h, display)) =
        harness_with_xwayland("unfocused_x11_apps_neither_set_nor_read_the_clipboard")
    else {
        return;
    };
    let socket = h.socket_path();
    h.run_with_remote(move |server| {
        // The X11 window first, then a Wayland window, which has the keyboard.
        let x = X::connect(&display);
        let xw = x.window((0, 0, 300, 200), false);
        x.map(xw);
        wait_for(&server, "the X11 window", |h| x11_windows(h).len() == 1);
        server.pointer_over_focused();
        let mut c = TestClient::connect(&socket);
        c.data_device();
        let w = c.map_window();
        c.roundtrip();
        let wayland_focused = |h: &mut Harness| {
            let focus = h.keyboard_focus();
            focus.is_some() && x11_windows(h).iter().all(|id| Some(id.0) != focus)
        };
        wait_for(
            &server,
            "the keyboard on the Wayland window",
            wayland_focused,
        );
        c.copy(&[TEXT], b"from Wayland".to_vec());
        wait_for(&server, "the Wayland selection", |h| {
            h.server.state.clipboard.wayland_selection().is_some()
        });
        drop(w);

        // The X11 app asks for CLIPBOARD: the Wayland data is not announced to X11
        // while Wayland has the keyboard, so there is no owner and nothing comes.
        let clipboard = x.atom("CLIPBOARD");
        let utf8 = x.atom("UTF8_STRING");
        let property = x.atom("SASH_TEST_PASTE");
        x.conn
            .convert_selection(xw, clipboard, utf8, property, 0u32)
            .expect("convert");
        x.conn.flush().expect("flush");
        let deadline = Instant::now() + WAIT;
        let notify = loop {
            assert!(Instant::now() < deadline, "the SelectionNotify");
            c.roundtrip();
            match x.conn.poll_for_event().expect("event") {
                Some(Event::SelectionNotify(n)) => break n,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        assert_eq!(notify.property, u32::from(AtomEnum::NONE), "refused");
        // Asked once only: the clipboard keeper's own copy at the copy, never for X11.
        assert!(
            c.events.data.sources.values().all(|s| s.sends.len() == 1),
            "the Wayland source was never asked for X11"
        );

        // The X11 app takes CLIPBOARD (and answers TARGETS if asked): not taken up.
        x.conn
            .set_selection_owner(xw, clipboard, 0u32)
            .expect("owner");
        x.conn.flush().expect("flush");
        // Smithay always asks a new owner for its TARGETS, then tells sash-wm.
        assert!(answer_targets(&x, WAIT), "the TARGETS request");
        std::thread::sleep(Duration::from_millis(500));
        let (x11, wayland) = ask(&server, |h| {
            let clipboard = &h.server.state.clipboard;
            (
                clipboard.x11_selection().is_some(),
                clipboard.wayland_selection().is_some(),
            )
        });
        assert!(!x11, "no X11 selection without the keyboard");
        assert!(wayland, "the Wayland selection stays");
    });
}

/// X11 clients that connect and leave (xset, xrdb) right after the start do not end
/// Xwayland: an exit would count as an early failure, and a few of them would stop
/// X11 for the session.
#[test]
fn short_lived_x11_clients_leave_xwayland_running() {
    let Some((mut h, display)) =
        harness_with_xwayland("short_lived_x11_clients_leave_xwayland_running")
    else {
        return;
    };
    h.run_with_remote(move |server| {
        for _ in 0..6 {
            let x = X::connect(&display);
            let w = x.window((0, 0, 10, 10), false);
            x.map(w);
            drop(x);
            std::thread::sleep(Duration::from_millis(300));
        }
        std::thread::sleep(Duration::from_secs(2));
        let (starts, ready, gave_up) = ask(&server, |h| {
            let x = &h.server.state.xwayland;
            (x.starts, x.ready(), x.gave_up)
        });
        assert_eq!((starts, ready, gave_up), (1, true, false));
    });
}

/// The CPU time the calling thread used so far, in clock ticks.
fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").expect("stat");
    // After the command name in parentheses: utime and stime are fields 14 and 15.
    let rest = &stat[stat.rfind(')').expect("comm") + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    fields[11].parse::<u64>().unwrap_or(0) + fields[12].parse::<u64>().unwrap_or(0)
}

/// An Xwayland that dies before it is ready (here: the shim refuses its arguments)
/// counts as a failure, without spinning on its closed ready pipe; the waiting client
/// stays queued through the retries and is refused once sash-wm gives up.
#[test]
fn xwayland_dying_while_starting_is_a_failure() {
    let Some((mut h, display)) =
        harness_with_xwayland("xwayland_dying_while_starting_is_a_failure")
    else {
        return;
    };
    h.server
        .state
        .xwayland
        .test_env
        .push(("SASH_XWAYLAND_LISTENFD".into(), "not a number".into()));
    h.run_with_remote(move |server| {
        let shown = display.clone();
        let app = std::thread::spawn(move || RustConnection::connect(Some(&shown)).is_ok());
        wait_for(&server, "two starts", |h| {
            h.server.state.xwayland.starts >= 2
        });
        // The server thread's own time (other tests run beside this one).
        let (ticks, at) = (ask(&server, |_| cpu_ticks()), Instant::now());
        std::thread::sleep(Duration::from_secs(2));
        let used =
            (ask(&server, |_| cpu_ticks()) - ticks) as f64 / 100.0 / at.elapsed().as_secs_f64();
        assert!(
            used < 0.5,
            "no busy loop while retrying: {:.0}% CPU",
            used * 100.0
        );
        wait_for(&server, "given up", |h| h.server.state.xwayland.gave_up);
        let starts = ask(&server, |h| h.server.state.xwayland.starts);
        assert_eq!(starts, crate::xwayland::MAX_FAILURES as u32 + 1);
        assert!(
            !app.join().expect("app thread"),
            "the waiting app is refused"
        );
        assert!(!socket_file(&display).exists());
    });
}

/// The socket inodes `pid` holds open (`socket:[n]` in /proc/<pid>/fd).
fn socket_inodes(pid: i32) -> Vec<u64> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter_map(|l| {
            let l = l.to_string_lossy().into_owned();
            l.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()
        })
        .collect()
}

fn signal(pid: i32, signal: nix::sys::signal::Signal) {
    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), signal);
}

/// After sash-wm let `old` (a stopped Xwayland, still alive) go: the display waits on a
/// socket the old process does not hold, the next app starts a new Xwayland and is
/// served, and the old one waking up and dying takes nothing with it.
fn next_app_is_served_while_old_lives(server: &Remote, display: &str, old: i32, starts: u32) {
    let inode = ask(server, |h| h.server.state.xwayland.display_socket_inode()).expect("a socket");
    assert!(
        !socket_inodes(old).contains(&inode),
        "the old Xwayland still holds the socket the display waits on"
    );
    let x = X::connect(display);
    let w = x.window((0, 0, 200, 100), false);
    x.map(w);
    wait_for(server, "the app on a new Xwayland", move |h| {
        h.server.state.xwayland.starts == starts && x11_windows(h).len() == 1
    });
    signal(old, nix::sys::signal::Signal::SIGCONT);
    signal(old, nix::sys::signal::Signal::SIGKILL);
    std::thread::sleep(Duration::from_millis(300));
    x.conn
        .get_input_focus()
        .expect("request")
        .reply()
        .expect("still connected");
    assert_eq!(ask(server, |h| x11_windows(h).len()), 1);
}

/// The idle end while the old Xwayland cannot exit (stopped): sash-wm waits again at
/// once, on a fresh socket.
#[test]
fn an_old_xwayland_still_alive_takes_no_app_after_the_idle_end() {
    let Some((mut h, display)) = harness_with_xwayland_idle(
        "an_old_xwayland_still_alive_takes_no_app_after_the_idle_end",
        Some(Duration::from_secs(1)),
    ) else {
        return;
    };
    let n: u32 = display.trim_start_matches(':').parse().expect("number");
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        drop(x);
        let deadline = Instant::now() + WAIT;
        while crate::xwayland_display::connected_apps(n) != Some(0) {
            assert!(Instant::now() < deadline, "the app's connection closed");
            std::thread::sleep(Duration::from_millis(10));
        }
        let old = xwayland_pid(&display).expect("the first Xwayland");
        signal(old, nix::sys::signal::Signal::SIGSTOP);
        wait_for(&server, "waiting again", |h| {
            let x = &h.server.state.xwayland;
            !x.running() && x.waiting()
        });
        next_app_is_served_while_old_lives(&server, &display, old, 2);
    });
}

/// sash-wm lets Xwayland go (its window manager connection ended) while the process
/// lives on (stopped): the next app goes to a new Xwayland on a fresh socket. The case
/// of `xwayland_starts_again_after_it_exits` (ECONNRESET under load), made certain.
#[test]
fn an_old_xwayland_still_alive_takes_no_app_after_it_was_let_go() {
    let Some((mut h, display)) =
        harness_with_xwayland("an_old_xwayland_still_alive_takes_no_app_after_it_was_let_go")
    else {
        return;
    };
    h.run_with_remote(move |server| {
        let x = X::connect(&display);
        let w = x.window((0, 0, 200, 100), false);
        x.map(w);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        // Old enough that the end is not a failure (no backoff before the next start).
        std::thread::sleep(Duration::from_millis(5200));
        let old = xwayland_pid(&display).expect("the first Xwayland");
        signal(old, nix::sys::signal::Signal::SIGSTOP);
        ask(&server, |h| h.server.state.let_xwayland_go());
        wait_for(&server, "waiting again", |h| {
            let x = &h.server.state.xwayland;
            !x.running() && x.waiting()
        });
        drop(x);
        next_app_is_served_while_old_lives(&server, &display, old, 2);
    });
}
