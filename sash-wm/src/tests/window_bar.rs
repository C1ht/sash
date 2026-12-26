// SPDX-License-Identifier: Apache-2.0

//! A bar its app fills (sash_window_bar_v1; docs/design.md, "WINDOW BAR"), end to end with
//! real clients (output 800x600, default mode tiled, modifier Alt): who may, the size and
//! the buttons in one configure, whose the pointer is where, and an app that hangs.

use smithay::backend::input::ButtonState;
use wayland_client::{Connection, Proxy};

use super::{
    client::{TestClient, TestWindow},
    decorations::{FLOAT, floating, size},
    harness::{
        Harness, Remote,
        keys::{ALT, F, M},
    },
};
use crate::{
    layout::{
        Mode, Rect, WindowId,
        decor::{Button, Decoration, Part},
    },
    seat::BTN_LEFT,
    tests::sash_client::window_bar::sash_window_row_v1::SashWindowRowV1,
    trust::Role,
};

/// The app's things in these tests, in its surface: one at the first place after the
/// buttons, one at the right end of a 398 wide bar.
const ITEMS: [[i32; 4]; 2] = [[113, 3, 28, 28], [365, 3, 28, 28]];

pub(super) fn app(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Calendar)
}

pub(super) fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// A first-party window that fills its bar from before its first commit.
pub(super) fn filled(c: &mut TestClient) -> (TestWindow, SashWindowRowV1) {
    let w = c.create_window_without_commit();
    c.decorate(&w, None);
    let row = c.window_row(&w.surface);
    w.surface.commit();
    let seen = c.events.configures;
    c.dispatch_until("initial configure", |e| e.configures > seen);
    c.ack_and_commit(&w);
    (w, row)
}

fn told(c: &TestClient, row: &SashWindowRowV1) -> Vec<i32> {
    c.events
        .window_bar
        .told
        .get(&row.id().protocol_id())
        .cloned()
        .unwrap_or_default()
}

fn click(server: &Remote, x: f64, y: f64) {
    server.on_server(move |h| {
        h.pointer_to(x, y);
        h.button(BTN_LEFT, ButtonState::Pressed);
        h.button(BTN_LEFT, ButtonState::Released);
    });
}

/// An app sash-wm started itself sees the global; an ordinary client neither sees it nor
/// can bind it by guessing its name, and the shell and the file dialog do not see it.
#[test]
fn only_first_party_programs_can_fill_a_bar() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let ours = app(&mut harness);
    let state = &mut harness.server.state;
    let without =
        [Role::Shell, Role::FileChooser].map(|r| state.privileged_connection_for_tests_as(r));
    harness.run_with_remote(move |_| {
        let has = |c: &TestClient| {
            let mut all = c.events.globals.iter();
            all.find(|(_, i)| i == "sash_window_bar_v1").cloned()
        };
        let mine = client(ours);
        let (name, _) = has(&mine).expect("a first-party program sees it");
        for stream in without {
            assert_eq!(has(&client(stream)), None, "it has no bar to fill");
        }
        let mut other = TestClient::connect(&socket);
        assert_eq!(has(&other), None, "an ordinary client does not");
        other.bind_guessed_window_bar(name);
        assert!(other.try_roundtrip().is_err(), "a guessed bind was served");
    });
}

/// The bar lies inside the app's rectangle; the buttons' width and the size come in one
/// configure at every change: tiled, floating, maximized, full screen and back.
#[test]
fn the_size_and_the_buttons_come_in_one_configure() {
    let mut harness = Harness::new();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (w, row) = filled(&mut c);
        // Alone in a tile: the whole output less the outline, no buttons.
        assert_eq!((size(&c, &w), told(&c, &row)), ((798, 598), vec![0]));
        let mut step = |what: &str, act: &dyn Fn(), want: ((i32, i32), Vec<i32>)| {
            let before = c.events.configures;
            act();
            c.roundtrip();
            server.on_server(|_| {});
            c.roundtrip();
            assert_eq!(c.events.configures, before + 1, "{what}: one configure");
            assert_eq!((size(&c, &w), told(&c, &row)), want, "{what}");
            c.ack_and_commit(&w);
        };
        // The same size as in the tile: only the buttons came.
        let toggle = || server.on_server(|h| h.chord(&[ALT, F]));
        step("floating", &toggle, ((798, 598), vec![0, 102]));
        let place = || {
            server.on_server(|h| {
                let layout = &mut h.server.state.windows.layout;
                layout.set_floating_rect(WindowId(1), FLOAT);
                h.server.state.arrange();
            })
        };
        step("placed", &place, ((398, 298), vec![0, 102]));
        let toplevel = w.toplevel.clone();
        let on = || toplevel.set_fullscreen(None);
        step("full screen", &on, ((800, 600), vec![0, 102, 0]));
        let off = || toplevel.unset_fullscreen();
        step("and back", &off, ((398, 298), vec![0, 102, 0, 102]));
        step("tiled", &toggle, ((798, 598), vec![0, 102, 0, 102, 0]));
        // The app gives its bar back: the ordinary one, in one configure.
        step(
            "floating",
            &toggle,
            ((398, 298), vec![0, 102, 0, 102, 0, 102]),
        );
        let before = c.events.configures;
        row.destroy();
        c.roundtrip();
        assert_eq!(c.events.configures, before + 1);
        assert_eq!(size(&c, &w), (398, 264), "less the bar");
        c.ack_and_commit(&w);
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            assert_eq!(layout.decoration(WindowId(1)), Decoration::FULL);
        });
        // And fills it again, while floating.
        let row = c.window_row(&w.surface);
        c.roundtrip();
        assert_eq!((size(&c, &w), told(&c, &row)), ((398, 298), vec![102]));
    });
}

/// Whose the pointer is: the app's on its things only, sash-wm's on the buttons whatever
/// the app names, and on everything between.
#[test]
fn the_app_gets_the_pointer_on_its_things_only() {
    let mut harness = Harness::new();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (w, row) = filled(&mut c);
        floating(&server, 1);
        c.roundtrip();
        c.ack_and_commit(&w);
        // The surface starts at 101,101, the bar's top.
        let mut focus_at = |x: f64, y: f64| {
            server.on_server(move |h| h.pointer_to(x, y));
            c.roundtrip();
            c.events.pointer_focus.clone()
        };
        let on = Some(w.surface.id());
        assert_eq!(focus_at(228.0, 118.0), None, "nothing named yet");
        assert_eq!(focus_at(300.0, 200.0), on, "below the bar");
        assert_eq!(focus_at(228.0, 118.0), None);
        // Named under a still pointer: it is the app's at once, and no longer when not.
        c.row_items(&row, &ITEMS);
        server.on_server(|_| {});
        c.roundtrip();
        assert_eq!(c.events.pointer_focus, on);
        c.row_items(&row, &[]);
        server.on_server(|_| {});
        c.roundtrip();
        assert_eq!(c.events.pointer_focus, None);
        // The app names its whole surface: the buttons stay sash-wm's.
        c.row_items(&row, &[[0, 0, 398, 298]]);
        for (x, button) in [
            (115.0, Button::Close),
            (150.0, Button::Maximize),
            (185.0, Button::Minimize),
        ] {
            server.on_server(move |h| {
                h.pointer_to(x, 118.0);
                assert_eq!(
                    h.server.state.decoration_at((x, 118.0).into()),
                    Some((WindowId(1), Part::Button(button)))
                );
            });
            c.roundtrip();
            assert_eq!(c.events.pointer_focus, None, "{button:?}");
        }
        // A press between the things drags; nothing of it reaches the app.
        c.row_items(&row, &ITEMS);
        let seen = c.events.buttons_pressed.len();
        server.on_server(|h| {
            h.pointer_to(320.0, 118.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(340.0, 138.0);
            h.button(BTN_LEFT, ButtonState::Released);
            let to = Rect::new(FLOAT.x + 20, FLOAT.y + 20, FLOAT.w, FLOAT.h);
            assert_eq!(h.rect_of(1), Some(to));
        });
        c.roundtrip();
        assert_eq!(c.events.buttons_pressed.len(), seen);
        // A press on a thing is the app's, and moves nothing.
        server.on_server(|h| {
            h.pointer_to(248.0, 138.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
        });
        c.roundtrip();
        assert_eq!(c.events.buttons_pressed.len(), seen + 1);
        // A malformed list is the app's mistake, not something to guess at.
        row.set_items(vec![1, 2, 3]);
        assert!(c.try_roundtrip().is_err());
    });
}

/// An app that hangs (it never reads, acks or draws again): its window still moves,
/// maximizes, minimizes and is asked to close, all by sash-wm.
#[test]
fn the_window_of_an_app_that_hangs_can_still_be_used() {
    let mut harness = Harness::new();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (w, row) = filled(&mut c);
        floating(&server, 1);
        c.roundtrip();
        c.ack_and_commit(&w);
        c.row_items(&row, &ITEMS);
        // From here on the app does nothing until the end.
        server.on_server(|h| {
            h.pointer_to(320.0, 118.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(330.0, 118.0);
            h.button(BTN_LEFT, ButtonState::Released);
            assert_eq!(h.rect_of(1).unwrap().x, FLOAT.x + 10);
        });
        click(&server, 160.0, 118.0);
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_maximized(WindowId(1)));
        });
        // Its buttons are at the corner of the output now.
        click(&server, 85.0, 18.0);
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            assert!(layout.is_minimized(WindowId(1)));
            layout.restore(WindowId(1), None);
            h.server.state.arrange();
        });
        click(&server, 15.0, 18.0);
        // It wakes up: the close was asked for.
        c.roundtrip();
        assert!(c.events.close_requested);
    });
}

/// A double click on the bar maximizes, another restores; two slow or distant clicks, or a
/// button between them, do not. The same on an ordinary bar and on an app's.
#[test]
fn a_double_click_on_the_bar_maximizes() {
    for fill in [false, true] {
        let mut harness = Harness::new();
        let ours = app(&mut harness);
        harness.run_with_remote(move |server| {
            let mut c = client(ours);
            let w = if fill {
                filled(&mut c).0
            } else {
                let w = c.create_window_without_commit();
                c.decorate(&w, None);
                w.surface.commit();
                c.dispatch_until("initial configure", |e| e.configures > 0);
                c.ack_and_commit(&w);
                w
            };
            floating(&server, 1);
            c.roundtrip();
            c.ack_and_commit(&w);
            let maximized = || {
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| {
                    let layout = &h.server.state.windows.layout;
                    tx.send(layout.is_maximized(WindowId(1))).unwrap();
                });
                rx.recv().unwrap()
            };
            click(&server, 300.0, 118.0);
            assert!(!maximized(), "one click");
            click(&server, 330.0, 118.0);
            assert!(!maximized(), "too far apart");
            std::thread::sleep(crate::window_menu::DOUBLE_CLICK);
            click(&server, 330.0, 118.0);
            assert!(!maximized(), "too slow");
            click(&server, 331.0, 119.0);
            assert!(maximized(), "a double click");
            // The second press did not start a drag, and a third is a first again.
            click(&server, 331.0, 16.0);
            assert!(maximized());
            click(&server, 331.0, 16.0);
            assert!(!maximized(), "restored");
            server.on_server(|h| assert_eq!(h.rect_of(1), Some(FLOAT)));
        });
    }
}

/// In a tile the row stays and moves the tile as mod+drag does: nothing is configured
/// while it is lifted, and let go where it was it is back in its place.
#[test]
fn a_tile_with_a_row_is_lifted_with_no_configure() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut other = TestClient::connect(&socket);
        let first = other.map_window();
        let mut c = client(ours);
        let (w, row) = filled(&mut c);
        assert_eq!(told(&c, &row), [0]);
        other.roundtrip();
        other.ack_and_commit(&first);
        c.row_items(&row, &[[5, 3, 28, 28]]);
        let before = c.events.configures;
        server.on_server(|h| {
            let tile = h.rect_of(2).unwrap();
            // Its first thing is 5 from the left, where a floating window has its buttons.
            let thing = (f64::from(tile.x) + 20.0, f64::from(tile.y) + 18.0);
            assert_eq!(h.server.state.decoration_at(thing.into()), None);
            let (x, y) = (thing.0 + 100.0, thing.1);
            assert_eq!(
                h.server.state.decoration_at((x, y).into()),
                Some((WindowId(2), Part::Bar))
            );
            h.pointer_to(x, y);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(x + 30.0, y + 60.0);
        });
        c.roundtrip();
        assert_eq!(c.events.configures, before, "nothing while it is lifted");
        assert_eq!(told(&c, &row), [0]);
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            let decoration = layout.decoration(WindowId(2));
            assert!(decoration.row && !decoration.bar);
            // Back over the cell it came from: the right half.
            h.pointer_to(600.0, 300.0);
            h.button(BTN_LEFT, ButtonState::Released);
            assert_eq!(h.mode_of(2), Some(Mode::Tiled));
        });
        c.roundtrip();
        let _ = w;
    });
}

/// The minimize button GTK apps draw themselves asks xdg_toplevel.set_minimized: honoured
/// for the window with the keyboard, not for one behind.
#[test]
fn an_apps_own_minimize_button_works_for_the_window_in_front() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let behind = c.map_window();
        let front = c.map_window();
        let state = |id: u64| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let layout = &h.server.state.windows.layout;
                tx.send(layout.is_minimized(WindowId(id))).unwrap();
            });
            rx.recv().unwrap()
        };
        behind.toplevel.set_minimized();
        c.roundtrip();
        assert!(!state(1), "a window behind cannot");
        front.toplevel.set_minimized();
        c.roundtrip();
        assert!(state(2));
        server.on_server(|h| {
            h.chord(&[ALT, M]);
        });
        assert!(state(1), "and the keybind as before");
    });
}

/// Version 2: a tone of the app's own is the bar's, and its glyphs are the ones that are
/// read on it; an alpha of 0 gives the theme's back.
#[test]
fn an_app_can_give_its_bar_a_tone() {
    let mut harness = Harness::new();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (_w, row) = filled(&mut c);
        floating(&server, 1);
        let red = sash_theme::Theme::DARK.terminal().admin;
        row.set_tone(0xFF00_0000 | red.rgb);
        c.roundtrip();
        server.on_server(move |h| {
            let look = h.server.state.decoration_look(WindowId(1), true);
            assert_eq!(look.tone, Some(red));
            for theme in [&sash_theme::Theme::DARK, &sash_theme::Theme::LIGHT] {
                assert_eq!(crate::decorations::bar_tone(theme, &look), red);
                let ink = crate::decorations::ink_theme(theme, &look).bar_ink(false);
                assert!(sash_theme::contrast(ink, red) >= 3.0);
            }
        });
        row.set_tone(0);
        c.roundtrip();
        server.on_server(|h| {
            let look = h.server.state.decoration_look(WindowId(1), true);
            assert_eq!(look.tone, None);
        });
    });
}

/// Version 2: a row that is content is the app's in a tile, and still a bar in a window.
#[test]
fn a_row_can_be_content_in_a_tile() {
    let mut harness = Harness::new();
    let ours = app(&mut harness);
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (w, row) = filled(&mut c);
        let at = |x: f64, y: f64| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                tx.send(h.server.state.decoration_at((x, y).into()))
                    .unwrap();
            });
            rx.recv().unwrap()
        };
        let bar = Some((WindowId(1), Part::Bar));
        assert_eq!(at(400.0, 20.0), bar);
        row.set_content(1);
        c.roundtrip();
        assert_eq!(at(400.0, 20.0), None, "the app's");
        floating(&server, 1);
        c.roundtrip();
        c.ack_and_commit(&w);
        assert_eq!(at(320.0, 118.0), bar, "with buttons it is a bar");
    });
}

/// Version 2: a window with the keyboard can open another of its app; one without cannot.
#[test]
fn an_app_opens_another_window_of_its_own() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let (ours, theirs) = (app(&mut harness), app(&mut harness));
    harness.run_with_remote(move |server| {
        let mut c = client(ours);
        let (_w, row) = filled(&mut c);
        row.new_window();
        c.roundtrip();
        server.on_server(|h| {
            let started = &h.server.state.trust.running;
            assert_eq!(started.len(), 1);
        });
        // Another app's window has the keyboard now.
        let mut other = client(theirs);
        let _other = other.map_window();
        other.roundtrip();
        row.new_window();
        c.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.trust.running.len(), 1));
    });
}
