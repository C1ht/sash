// SPDX-License-Identifier: Apache-2.0

//! The emoji picker's compositor half (owner, 2026-12-22; emoji.rs, text_input.rs):
//! where it opens, that the keyboard stays with the app, and the four ways in.

use std::{io::Read, os::unix::net::UnixStream};

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ContentPurpose;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{A, ALT, BACKSPACE, CTRL, DOWN, ENTER, ESC, F, SHIFT},
    },
};
use crate::{layout::Rect, seat::BTN_LEFT, trust::Role};

const PERIOD: u32 = 52;
const TEXT: u32 = 0;
const KEYS: u32 = 1;
const COPY: u32 = 2;

fn shell_stream(harness: &mut Harness) -> UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

fn client(stream: UnixStream) -> TestClient {
    let mut client =
        TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
    // The compositor knows it as the shell once it has bound sash_shell_v1.
    client.roundtrip();
    client
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().expect("server answer")
}

fn chord(server: &Remote, keys: &'static [u32]) {
    ask(server, move |h| h.chord(keys));
}

fn is_open(server: &Remote) -> bool {
    ask(server, |h| h.server.state.emoji.is_open())
}

/// The shell, an app with a window that has the keyboard, and the server.
fn with_app(test: impl FnOnce(TestClient, TestClient, &Remote) + Send + 'static) {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_stream(&mut harness);
    harness.run_with_remote(move |server| {
        let shell = client(stream);
        let mut app = TestClient::connect(&socket);
        let _window = app.map_window();
        app.roundtrip();
        assert!(app.events.has_keyboard_focus);
        test(shell, app, &server);
    });
}

/// A text field: the picker opens at its cursor, the keys go to the shell and not the
/// app, and a pick is committed. The keyboard never leaves the app.
#[test]
fn beside_the_text_cursor_and_committed() {
    with_app(|mut shell, mut app, server| {
        let input = app.text_input();
        assert!(
            app.events.text.entered,
            "entered at once: the app has the keyboard"
        );
        app.enable_text(&input, (12, 30, 1, 17), ContentPurpose::Normal);
        let origin = ask(server, |h| {
            let w = h.server.state.windows.focused().unwrap();
            h.server.state.windows.layout.shown_rect(w).unwrap()
        });
        chord(server, &[ALT, PERIOD]);
        shell.roundtrip();
        let at = (origin.x + 12, origin.y + 30, 1, 17);
        assert_eq!(shell.events.shell.emoji_shows, [(1, TEXT, at)]);
        app.roundtrip();
        let before = app.events.keys_pressed.len();
        chord(server, &[SHIFT, A]);
        chord(server, &[ALT, DOWN]);
        chord(server, &[ENTER]);
        shell.roundtrip();
        let keys: Vec<(String, u32)> = shell.events.shell.emoji_keys[..]
            .iter()
            .map(|(_, t, m)| (t.clone(), *m))
            .collect();
        assert_eq!(
            keys,
            [("A".into(), 1), (String::new(), 4), (String::new(), 0)]
        );
        assert_eq!(shell.events.shell.emoji_keys[1].0, 0xff54, "Down");
        app.roundtrip();
        let after = &app.events.keys_pressed[before..];
        assert!(!after.contains(&A) && !after.contains(&ENTER) && !after.contains(&DOWN));
        assert!(app.events.has_keyboard_focus && app.events.text.entered);
        // Kept open, then not.
        shell.shell().emoji_picker_pick("🎉".into(), 1);
        shell.roundtrip();
        assert_eq!(shell.events.shell.emoji_hides, 0);
        shell.shell().emoji_picker_pick("👋🏽".into(), 0);
        shell.roundtrip();
        assert_eq!(shell.events.shell.emoji_hides, 1);
        app.roundtrip();
        assert_eq!(app.events.text.committed, ["🎉", "👋🏽"]);
        assert_eq!(
            app.events.text.done,
            [1, 1],
            "the serial is the app's commits"
        );
        assert_eq!(app.events.text.keymaps, 1, "no key was typed");
        // Closed: a pick does nothing, and the keys are the app's again.
        shell.shell().emoji_picker_pick("🎉".into(), 0);
        shell.roundtrip();
        chord(server, &[A]);
        app.roundtrip();
        assert_eq!(app.events.text.committed.len(), 2);
        assert_eq!(app.events.keys_pressed.last(), Some(&A));
    });
}

/// It never opens over a password, and closes when the field becomes one.
#[test]
fn never_in_a_password_field() {
    with_app(|mut shell, mut app, server| {
        let input = app.text_input();
        for purpose in [ContentPurpose::Password, ContentPurpose::Pin] {
            app.enable_text(&input, (0, 0, 1, 17), purpose);
            chord(server, &[ALT, PERIOD]);
            assert!(!is_open(server));
        }
        app.enable_text(&input, (0, 0, 1, 17), ContentPurpose::Normal);
        chord(server, &[ALT, PERIOD]);
        assert!(is_open(server));
        app.enable_text(&input, (0, 0, 1, 17), ContentPurpose::Password);
        assert!(!is_open(server));
        shell.roundtrip();
        assert_eq!(shell.events.shell.emoji_shows.len(), 1);
        assert_eq!(shell.events.shell.emoji_hides, 1);
    });
}

/// An app that says nothing of its text: beside the pointer, and the emoji comes as
/// keys of its own; every key the user has still types what it did.
#[test]
fn typed_as_a_key_when_the_app_says_nothing() {
    with_app(|mut shell, mut app, server| {
        ask(server, |h| h.pointer_to(300.0, 200.0));
        chord(server, &[ALT, PERIOD]);
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.emoji_shows,
            [(1, KEYS, (300, 200, 0, 0))]
        );
        app.roundtrip();
        app.events.text.typed.clear();
        for pick in ["🎉", "👨‍👩‍👧‍👦", "🎉", "👋🏽", "é", "👩🏻‍❤️‍💋‍👩🏻", "½"]
        {
            // With Shift held, as Shift+Enter picks.
            ask(server, |h| h.key(SHIFT, KeyState::Pressed));
            shell.shell().emoji_picker_pick(pick.into(), 1);
            shell.roundtrip();
            app.roundtrip();
            assert_eq!(std::mem::take(&mut app.events.text.typed), pick);
            ask(server, |h| h.key(SHIFT, KeyState::Released));
        }
        let maps = app.events.text.keymaps;
        shell.shell().emoji_picker_pick("½".into(), 0);
        shell.roundtrip();
        app.roundtrip();
        assert_eq!(app.events.text.keymaps, maps, "it already had that key");
        app.events.text.typed.clear();
        chord(server, &[A]);
        chord(server, &[SHIFT, F]);
        app.roundtrip();
        assert_eq!(app.events.text.typed, "aF");
        // Hostile or silly picks type nothing.
        chord(server, &[ALT, PERIOD]);
        for bad in ["", "a\nb", "\u{1b}[A", &"x".repeat(65)] {
            shell.shell().emoji_picker_pick(bad.into(), 1);
        }
        shell.roundtrip();
        app.roundtrip();
        assert_eq!(app.events.text.typed, "aF");
    });
}

/// Nothing to type in: the shell copies, only text, and only while the picker is open
/// for it.
#[test]
fn copied_when_there_is_nothing_to_type_in() {
    with_app(|mut shell, mut app, server| {
        shell.data_device();
        // It talks text-input, and has no field.
        let _input = app.text_input();
        app.data_device();
        const ALL: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
        let early = shell.new_source(&ALL, "🎉".into(), None);
        shell.shell().set_text_selection(&early);
        shell.roundtrip();
        app.roundtrip();
        assert!(
            app.events.data.selection_offer().is_none(),
            "the picker is closed"
        );
        chord(server, &[ALT, PERIOD]);
        shell.roundtrip();
        assert_eq!(shell.events.shell.emoji_shows[0].1, COPY);
        let other = shell.new_source(&["text/plain", "text/html"], "x".into(), None);
        shell.shell().set_text_selection(&other);
        shell.roundtrip();
        app.roundtrip();
        assert!(
            app.events.data.selection_offer().is_none(),
            "plain text only"
        );
        let source = shell.new_source(&ALL, "🎉".into(), None);
        shell.shell().set_text_selection(&source);
        shell.shell().emoji_picker_close();
        shell.roundtrip();
        assert_eq!(shell.events.shell.emoji_hides, 1);
        app.roundtrip();
        let offer = app.events.data.selection_offer().expect("the emoji");
        let mut pipe = app.receive(&offer, "text/plain");
        app.roundtrip();
        shell.roundtrip();
        shell.join_writers();
        let mut got = String::new();
        pipe.read_to_string(&mut got).unwrap();
        assert_eq!(got, "🎉");
    });
}

/// What ends it: the keybind again, another keybind, a press outside (which still
/// reaches what it is on), focus moving, the shell going away. A press on it does not,
/// and gives nothing the keyboard.
#[test]
fn what_ends_it() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_stream(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut app = TestClient::connect(&socket);
        let _window = app.map_window();
        app.roundtrip();
        chord(&server, &[ALT, PERIOD]);
        assert!(is_open(&server));
        chord(&server, &[ALT, PERIOD]);
        assert!(!is_open(&server));
        chord(&server, &[ALT, PERIOD]);
        chord(&server, &[ALT, F]);
        assert!(!is_open(&server), "a keybind ends it");
        chord(&server, &[ALT, F]);

        // The picker, 200 x 100 in the middle of 800 x 600.
        chord(&server, &[ALT, PERIOD]);
        let mut spec = LayerSpec::centered(Layer::Overlay, (200, 100), KeyboardInteractivity::None);
        spec.namespace = "emoji-picker".into();
        let picker = shell.map_layer(&spec);
        let click = |x: f64, y: f64| {
            ask(&server, move |h| {
                h.pointer_to(x, y);
                h.button(BTN_LEFT, ButtonState::Pressed);
                h.button(BTN_LEFT, ButtonState::Released);
            })
        };
        click(400.0, 300.0);
        assert!(is_open(&server));
        shell.roundtrip();
        app.roundtrip();
        assert_eq!(shell.events.buttons_pressed, [BTN_LEFT]);
        assert!(app.events.has_keyboard_focus);
        let pressed = app.events.buttons_pressed.len();
        click(50.0, 300.0);
        assert!(!is_open(&server));
        app.roundtrip();
        assert_eq!(
            app.events.buttons_pressed.len(),
            pressed + 1,
            "the app got it"
        );

        // Another window opens and takes the keyboard.
        chord(&server, &[ALT, PERIOD]);
        assert!(is_open(&server));
        let mut second = TestClient::connect(&socket);
        let _w2 = second.map_window();
        ask(&server, |h| {
            let w = h.server.state.windows.focused().unwrap();
            let other = h.server.state.windows.all().map(|m| m.id).find(|i| *i != w);
            h.server.state.focus_window(other.unwrap());
        });
        assert!(!is_open(&server));

        chord(&server, &[ALT, PERIOD]);
        assert!(is_open(&server));
        // Every object holds its connection open.
        drop((shell, picker));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while is_open(&server) {
            assert!(
                std::time::Instant::now() < end,
                "the shell's end was not seen"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        chord(&server, &[ALT, PERIOD]);
        assert!(!is_open(&server), "no shell, no picker");
    });
}

/// A held key repeats at the settings' rate until it is let go; Enter never does.
#[test]
fn held_keys_repeat() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_stream(&mut harness);
    harness.server.state.settings.values.repeat_delay = 100;
    harness.server.state.settings.values.repeat_rate = 50;
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut app = TestClient::connect(&socket);
        let _window = app.map_window();
        app.roundtrip();
        chord(&server, &[ALT, PERIOD]);
        ask(&server, |h| h.key(BACKSPACE, KeyState::Pressed));
        shell.dispatch_until("three", |e| e.shell.emoji_keys.len() >= 3);
        ask(&server, |h| h.key(BACKSPACE, KeyState::Released));
        shell.roundtrip();
        let n = shell.events.shell.emoji_keys.len();
        ask(&server, |h| h.key(ENTER, KeyState::Pressed));
        std::thread::sleep(std::time::Duration::from_millis(250));
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.emoji_keys.len(),
            n + 1,
            "neither repeats now"
        );
        ask(&server, |h| h.key(ENTER, KeyState::Released));
        // Ctrl+A is the picker's too, without text; Escape as well.
        chord(&server, &[CTRL, A]);
        chord(&server, &[ESC]);
        shell.roundtrip();
        let keys = &shell.events.shell.emoji_keys[n + 1..];
        assert_eq!(keys, [(0x61, String::new(), 2), (0xff1b, String::new(), 0)]);
        assert!(is_open(&server), "Escape is the shell's to answer");
    });
}

/// text-input by itself: state starts over with enable, leaves with the focus, unknown
/// enum values are ignored, and more objects than the limit are inert.
#[test]
fn text_input_follows_focus_and_takes_anything() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut app = TestClient::connect(&socket);
        let _window = app.map_window();
        let input = app.text_input();
        let field = |server: &Remote| ask(server, |h| h.server.state.text_inputs.field());
        assert_eq!(field(&server), None);
        app.enable_text(&input, (5, 6, -7, i32::MAX), ContentPurpose::Password);
        let f = field(&server).unwrap();
        assert_eq!(f.caret, Some(Rect::new(5, 6, 0, 16384)));
        assert!(f.secret);
        input.enable();
        input.commit();
        app.roundtrip();
        assert_eq!(field(&server), Some(Default::default()));
        input.set_surrounding_text("secret".into(), 99, -4);
        input.commit();
        input.disable();
        input.commit();
        app.roundtrip();
        assert_eq!(field(&server), None);
        app.enable_text(&input, (0, 0, 1, 1), ContentPurpose::Normal);
        let mut second = TestClient::connect(&socket);
        let _w = second.map_window();
        second.roundtrip();
        app.roundtrip();
        assert!(!app.events.text.entered);
        assert_eq!(field(&server), None, "the focused app has none");
        // Said while it does not have the keyboard: nothing.
        app.enable_text(&input, (0, 0, 1, 1), ContentPurpose::Normal);
        assert_eq!(field(&server), None);
        for _ in 0..crate::text_input::PER_CLIENT + 4 {
            second.events.text.entered = false;
            second.text_input();
        }
        assert_eq!(
            second.events.text.enters as usize,
            crate::text_input::PER_CLIENT
        );
    });
}

/// The real shell: the keybind opens it by the text cursor, typing searches, Enter puts
/// the emoji in and closes it, and the next opening has it under Recent. With nothing
/// to type in it is copied, with a notice, and the picker is in the middle.
#[test]
fn the_real_picker_end_to_end() {
    use sash_shell::{apps::Apps, emoji::store::Store, shell::Shell};
    use sash_ui::app::Runtime;
    use std::time::Duration;

    const KEYS_PARTY: [u32; 5] = [25, 30, 19, 20, 21];
    let dir = std::env::temp_dir().join(format!("sash-emoji-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.clone();
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.trust.fake_starts = true;
    harness.server.state.set_layout_area((1600, 1100).into());
    let socket = harness.socket_path();
    let stream = shell_stream(&mut harness);
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), Some(state.clone()));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("shell");
        let pump = |rt: &mut Runtime<Shell>, what: &str, open: bool| {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                let shown = rt.app().emoji_surface();
                if shown.is_some() == open && shown.is_none_or(|s| rt.size(s).is_some()) {
                    return;
                }
                assert!(std::time::Instant::now() < end, "timed out: {what}");
            }
        };
        let settle = |rt: &mut Runtime<Shell>| {
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
        };
        settle(&mut rt);
        let mut app = TestClient::connect(&socket);
        app.data_device();
        let window = app.map_window();
        let input = app.text_input();
        app.enable_text(&input, (40, 30, 1, 17), ContentPurpose::Normal);
        let caret = ask(&server, |h| {
            let w = h.server.state.windows.focused().unwrap();
            h.server.state.windows.layout.shown_rect(w).unwrap()
        });

        chord(&server, &[ALT, PERIOD]);
        pump(&mut rt, "the picker", true);
        settle(&mut rt);
        let place = |server: &Remote| {
            ask(server, |h| {
                let mut layers = h.server.state.layers.entries.iter();
                let picker = layers.find(|e| e.namespace == "emoji-picker");
                picker.expect("mapped").rect
            })
        };
        // 13 left of the text cursor and 8 under it.
        let want = Rect::new(caret.x + 40 - 13, caret.y + 30 + 17 + 8, 377, 404);
        assert_eq!(place(&server), want);
        for key in KEYS_PARTY {
            ask(&server, move |h| h.chord(&[key]));
        }
        chord(&server, &[57]);
        ask(&server, |h| h.chord(&[KEYS_PARTY[0]]));
        settle(&mut rt);
        assert_eq!(rt.app().emoji_picker().unwrap().chosen(), Some("🎉"));
        app.roundtrip();
        assert!(app.events.has_keyboard_focus);
        chord(&server, &[ENTER]);
        pump(&mut rt, "the picker gone", false);
        app.roundtrip();
        assert_eq!(app.events.text.committed, ["🎉"]);

        // Nothing to type in: the middle, copied, and the notice.
        input.disable();
        input.commit();
        app.roundtrip();
        chord(&server, &[ALT, PERIOD]);
        pump(&mut rt, "the picker again", true);
        settle(&mut rt);
        assert_eq!(place(&server), Rect::new(611, 348, 377, 404));
        let picker = rt.app().emoji_picker().unwrap();
        assert_eq!(
            (picker.tab(), picker.chosen()),
            (Some("Recent"), Some("🎉"))
        );
        let before = rt.app().banner_surfaces().len();
        chord(&server, &[ENTER]);
        pump(&mut rt, "copied", false);
        settle(&mut rt);
        app.roundtrip();
        let offer = app.events.data.selection_offer().expect("the emoji");
        let mut pipe = app.receive(&offer, "text/plain;charset=utf-8");
        app.roundtrip();
        settle(&mut rt);
        let mut got = String::new();
        pipe.read_to_string(&mut got).unwrap();
        assert_eq!(got, "🎉");
        assert_eq!(rt.app().banner_surfaces().len(), before + 1);
        drop(window);
        // Kept with its use count, for this user only.
        let path = state.join("emoji");
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while Store::load(&path).text().split('\t').nth(1) != Some("2") {
            assert!(std::time::Instant::now() < end, "the picks were not saved");
            settle(&mut rt);
        }
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// Sash's own apps say where their text cursor is (sash-ui): the picker opens beside it,
/// what is picked arrives as typed text, and a password field keeps it shut.
#[test]
fn an_own_app_takes_it_in_its_text_field() {
    use sash_ui::{
        Canvas, Node, NodeId, Ui, View,
        app::{App, Ctl, Event, Runtime, SurfaceId, TextCursor, WindowSpec},
        theme::{Surface, Theme},
    };
    use std::time::Duration;

    struct Form {
        ui: Ui,
        fields: [NodeId; 2],
    }
    impl App for Form {
        fn draw(&mut self, _: SurfaceId, canvas: &mut Canvas) {
            self.ui.draw(canvas);
        }
        fn event(&mut self, event: Event, ctl: &mut Ctl) {
            match event {
                Event::Configured { size, .. } => View::configure(&mut self.ui, size),
                Event::Input {
                    surface,
                    input,
                    now,
                } => {
                    for rect in View::input(&mut self.ui, input, now).rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                _ => {}
            }
        }
        fn text_cursor(&self, _: SurfaceId) -> Option<TextCursor> {
            self.ui.text_cursor()
        }
    }

    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_stream(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut ui = Ui::new(Node::column(), Theme::dark(), Surface::Page);
        let root = ui.root();
        let fields = [
            ui.add(root, Node::text_field("Name", None)),
            ui.add(root, Node::text_field("Password", None)),
        ];
        ui.set_field_masked(fields[1], true, "Password".into());
        ui.set_focus(Some(fields[0]));
        let stream = UnixStream::connect(&socket).unwrap();
        let mut rt = Runtime::connect(stream, Form { ui, fields }, |_, ctl| {
            ctl.create_window(WindowSpec {
                title: "Form".into(),
                app_id: "form".into(),
                size: (400, 300),
                min_size: (144, 89),
                fills_bar: false,
            });
        })
        .expect("the app");
        let settle = |rt: &mut Runtime<Form>| {
            for _ in 0..30 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("app");
            }
        };
        settle(&mut rt);
        chord(&server, &[A]);
        settle(&mut rt);
        chord(&server, &[ALT, PERIOD]);
        shell.roundtrip();
        let want = rt.app().ui.text_cursor().unwrap().rect;
        let origin = ask(&server, |h| {
            let w = h.server.state.windows.focused().unwrap();
            h.server.state.windows.layout.shown_rect(w).unwrap()
        });
        let &(_, way, (x, y, w, h)) = shell.events.shell.emoji_shows.last().expect("open");
        assert_eq!(way, TEXT);
        // The window's client area starts inside its 1 px outline.
        assert_eq!((w, h), (want.w, want.h));
        assert!((x - origin.x - want.x).abs() <= 1 && (y - origin.y - want.y).abs() <= 1);
        assert!(want.x > 20, "after the letter: {want:?}");
        shell.shell().emoji_picker_pick("👋🏽".into(), 0);
        shell.roundtrip();
        settle(&mut rt);
        let app = rt.app_mut();
        assert_eq!(app.ui.field_text(app.fields[0]), Some("a👋🏽"));
        let password = app.fields[1];
        app.ui.set_focus(Some(password));
        settle(&mut rt);
        chord(&server, &[ALT, PERIOD]);
        assert!(!is_open(&server), "a password");
        rt.app_mut().ui.set_focus(None);
        settle(&mut rt);
        chord(&server, &[ALT, PERIOD]);
        shell.roundtrip();
        let (_, way, _) = shell.events.shell.emoji_shows.last().unwrap();
        assert_eq!(*way, COPY, "nothing to type in");
    });
}
