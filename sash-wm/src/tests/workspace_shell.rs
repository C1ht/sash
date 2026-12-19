// SPDX-License-Identifier: Apache-2.0

//! Workspaces and the shell (owner, 2026-12-16; steps W2 and W3): sash_shell_v1
//! version 16 tells the shell the workspaces and each window's place, only on change;
//! the shell shows a workspace and sends a window to one; quick settings' Layout
//! follows the shown workspace; the workspace switcher on Super+Tab (mod+Ctrl+Tab
//! nested), its glimpse after mod+1 to mod+9, its cards, pointing and clicks. Output
//! 800x600; the harness's mod is Alt.

use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, TestWindow, layer::LayerSpec},
    harness::{
        Harness, Remote,
        keys::{ALT, CTRL, ESC, F, LEFT, M, ONE, SHIFT, SUPER, TAB, THREE, TWO},
    },
};
use crate::{layout::WindowId, seat::BTN_LEFT, trust::Role};

fn shell_client(harness: &mut Harness) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Windows titled "one", "two", "three" (as many as `n`), focused in that order.
fn windows(socket: &std::path::Path, server: &Remote, n: usize) -> Vec<(TestClient, TestWindow)> {
    let mut out = Vec::new();
    for title in ["one", "two", "three"].into_iter().take(n) {
        let mut c = TestClient::connect(socket);
        let w = c.create_window_titled(title, "org.example.App");
        server.pointer_over_focused();
        out.push((c, w));
    }
    for (c, _) in &mut out {
        c.roundtrip();
    }
    out
}

/// (shown workspace, count).
fn workspaces(server: &Remote) -> (usize, usize) {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let ws = &h.server.state.windows.layout;
        ws.check_invariants();
        tx.send((ws.active(), ws.count())).unwrap();
    });
    rx.recv().unwrap()
}

fn focused(server: &Remote) -> Option<u64> {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(h.keyboard_focus()).unwrap());
    rx.recv().unwrap()
}

/// After the bind the shell hears the workspaces and each window's; then only what
/// changed: a window sent away, a switch, and a middle workspace closing (the windows
/// after it move down a number).
#[test]
fn the_shell_hears_the_workspaces_and_each_windows_only_on_change() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspaces, [(1, 0)], "after the bind");
        let mut ws = windows(&socket, &server, 3);
        shell.roundtrip();
        let id = |shell: &TestClient, t: &str| shell.events.shell.identifier(t).unwrap();
        assert_eq!(shell.events.shell.workspaces.last(), Some(&(2, 0)));
        for t in ["one", "two", "three"] {
            assert_eq!(shell.events.shell.workspace_of(&id(&shell, t)), Some(0));
        }
        assert_eq!(shell.events.shell.window_workspaces.len(), 3, "once each");

        // "two" to workspace 2, "three" to workspace 3 (mod+Shift+n on the focused).
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
            h.server.state.focus_window(WindowId(3));
            h.chord(&[ALT, SHIFT, THREE]);
        });
        shell.roundtrip();
        let two = id(&shell, "two");
        let three = id(&shell, "three");
        assert_eq!(shell.events.shell.workspace_of(&two), Some(1));
        assert_eq!(shell.events.shell.workspace_of(&three), Some(2));
        assert_eq!(shell.events.shell.workspaces.last(), Some(&(4, 0)));
        let sent = shell.events.shell.window_workspaces.len();
        assert_eq!(sent, 5, "only the two that moved");

        // A switch: the active index, nothing about the windows.
        server.on_server(|h| h.chord(&[ALT, THREE]));
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspaces.last(), Some(&(4, 2)));
        assert_eq!(shell.events.shell.window_workspaces.len(), sent);
        // The same state again sends nothing.
        let before = shell.events.shell.workspaces.len();
        server.on_server(|h| h.server.state.refresh_window_list());
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspaces.len(), before);

        // "two" closes: workspace 2 empties while hidden and closes; "three" is now on
        // workspace 2 (index 1), still shown.
        let (c2, w2) = ws.remove(1);
        let mut c2 = c2;
        c2.destroy(w2);
        shell.dispatch_until("renumbered", |e| e.shell.workspace_of(&three) == Some(1));
        assert_eq!(shell.events.shell.workspaces.last(), Some(&(3, 1)));
        assert_eq!(workspaces(&server), (1, 3));
    });
}

/// activate_workspace shows a workspace (past the last: the empty one); move_to_workspace
/// sends a shown window away, brings a hidden one to the shown workspace, moves one
/// between hidden workspaces; an unknown identifier changes nothing.
#[test]
fn the_shell_shows_a_workspace_and_sends_windows() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _ws = windows(&socket, &server, 3);
        shell.roundtrip();
        let one = shell.events.shell.identifier("one").unwrap();
        let two = shell.events.shell.identifier("two").unwrap();
        let three = shell.events.shell.identifier("three").unwrap();
        // Shown to hidden: workspace 2 (index 1).
        shell.shell().move_to_workspace(two.clone(), 1);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspace_of(&two), Some(1));
        assert_eq!(workspaces(&server), (0, 3));
        // Past the last: the empty one at the end.
        shell.shell().move_to_workspace(three.clone(), 99);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspace_of(&three), Some(2));
        assert_eq!(workspaces(&server), (0, 4));
        // Hidden to hidden.
        shell.shell().move_to_workspace(three.clone(), 1);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspace_of(&three), Some(1));
        assert_eq!(workspaces(&server), (0, 3), "the emptied one closed");
        // Hidden to shown: it is drawn again.
        shell.shell().move_to_workspace(two.clone(), 0);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspace_of(&two), Some(0));
        server.on_server(|h| assert!(h.server.state.is_shown(WindowId(2))));
        // Unknown: nothing.
        shell.shell().move_to_workspace("no such window".into(), 1);
        shell.roundtrip();
        assert_eq!(shell.events.shell.workspace_of(&one), Some(0));
        // activate_workspace: workspace 2, then far past the last.
        shell.shell().activate_workspace(1);
        shell.roundtrip();
        assert_eq!(workspaces(&server), (1, 3));
        assert_eq!(focused(&server), Some(3));
        shell.shell().activate_workspace(u32::MAX);
        shell.roundtrip();
        assert_eq!(workspaces(&server), (2, 3), "the empty one at the end");
    });
}

/// Quick settings' Layout is per workspace (owner, 2026-12-19): the switch floats only
/// the shown workspace's windows and sets only its mode (new windows there follow it);
/// the event follows the shown workspace; float all by its keybind leaves the mode; a
/// new workspace starts in the default mode (the setting), which a change reaches only
/// on the unused workspace at the end, unless its mode was chosen.
#[test]
fn the_layout_switch_is_per_workspace() {
    use crate::layout::Mode;
    use crate::tests::sash_client::shell::sash_shell_v1::Layout;
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _ws = windows(&socket, &server, 2);
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
            h.chord(&[ALT, TWO]);
            // Float all by its keybind, on workspace 2 only: its mode stays.
            h.chord(&[ALT, SHIFT, F]);
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Tiled);
        });
        shell.roundtrip();
        assert_eq!(shell.events.shell.layouts.last(), Some(&Layout::Tiled));
        shell.shell().set_layout(Layout::Floating);
        shell.roundtrip();
        assert_eq!(shell.events.shell.layouts.last(), Some(&Layout::Floating));
        server.on_server(|h| {
            assert_eq!(h.mode_of(2), Some(Mode::Floating));
            let layout = &h.server.state.windows.layout;
            let one = layout
                .layout_of(WindowId(1))
                .and_then(|l| l.mode(WindowId(1)));
            assert_eq!(one, Some(Mode::Tiled), "workspace 1's window untouched");
            let first = layout.get(0).expect("workspace 1");
            assert_eq!(first.default_mode(), Mode::Tiled, "workspace 1's mode");
            assert_eq!(h.server.state.settings.values.default_mode, Mode::Tiled);
        });
        // A new window on workspace 2 floats.
        let mut more = TestClient::connect(&socket);
        let _three = more.map_window();
        more.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.mode_of(3), Some(Mode::Floating));
            h.chord(&[ALT, ONE]);
        });
        shell.roundtrip();
        assert_eq!(
            shell.events.shell.layouts.last(),
            Some(&Layout::Tiled),
            "the switch shows workspace 1's mode"
        );
        // A new window on workspace 1 tiles.
        // A client of its own: window 3's configures (suspended now) would be counted.
        let mut fourth = TestClient::connect(&socket);
        let _four = fourth.map_window();
        fourth.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.mode_of(4), Some(Mode::Tiled));
            assert_eq!(
                workspace_mode(h, 1),
                Some(Mode::Floating),
                "2 keeps its own"
            );
            // The empty workspace at the end (3) starts in the default mode.
            h.chord(&[ALT, THREE]);
            assert_eq!(h.server.state.windows.layout.active(), 2);
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Tiled);
            // Settings' default mode reaches this unused workspace, not the others.
            h.server.state.set_default_mode_setting(Mode::Floating);
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Floating);
            assert_eq!(workspace_mode(h, 0), Some(Mode::Tiled));
            assert_eq!(workspace_mode(h, 1), Some(Mode::Floating));
        });
        shell.roundtrip();
        assert_eq!(shell.events.shell.layouts.last(), Some(&Layout::Floating));
        // Chosen with the switch, the empty workspace keeps its mode against Settings.
        shell.shell().set_layout(Layout::Tiled);
        shell.roundtrip();
        server.on_server(|h| {
            h.server.state.set_default_mode_setting(Mode::Tiled);
            h.server.state.set_default_mode_setting(Mode::Floating);
            assert_eq!(h.server.state.windows.layout.default_mode(), Mode::Tiled);
        });
        let mut fifth = TestClient::connect(&socket);
        let _five = fifth.map_window();
        fifth.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.mode_of(5), Some(Mode::Tiled), "the chosen mode");
            let layout = &h.server.state.windows.layout;
            let last = layout.get(layout.count() - 1).expect("the empty one");
            assert!(last.is_empty());
            assert_eq!(last.default_mode(), Mode::Floating, "starts in the setting");
        });
    });
}

/// A workspace's own mode (by index), if it exists.
fn workspace_mode(h: &Harness, index: usize) -> Option<crate::layout::Mode> {
    h.server
        .state
        .windows
        .layout
        .get(index)
        .map(|l| l.default_mode())
}

/// Super+Tab held: after the quick tap the shell shows the switcher on the next
/// workspace (the screen's shape, held); Tab, Shift+Tab and the arrows move and wrap
/// over every card; a letter reaches nobody; letting go of Super switches.
#[test]
fn super_tab_held_shows_the_cards_and_letting_go_switches() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut ws = windows(&socket, &server, 2);
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
        });
        assert_eq!(workspaces(&server), (0, 3));
        server.on_server(|h| {
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            assert!(h.server.state.workspace_switcher.is_held());
            h.server.state.workspace_switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.ws_shown.is_empty());
        assert_eq!(shell.events.shell.ws_shown[0], (1, 800, 600, 1));
        server.on_server(|h| {
            h.chord(&[TAB]); // 2 (the empty one)
            h.chord(&[TAB]); // wraps to 0
            h.chord(&[SHIFT, TAB]); // 2
            h.chord(&[LEFT]); // 1
            h.chord(&[M]);
            assert_eq!(h.keyboard_focus(), Some(1), "nothing changes while held");
        });
        shell.dispatch_until("four moves", |e| e.shell.ws_selects.len() == 4);
        assert_eq!(shell.events.shell.ws_selects, [2, 0, 2, 1]);
        server.on_server(|h| {
            h.key(SUPER, KeyState::Released);
            assert!(!h.server.state.workspace_switcher.is_held());
            assert_eq!(h.server.state.windows.layout.active(), 1);
            assert_eq!(h.keyboard_focus(), Some(2));
        });
        shell.dispatch_until("hidden", |e| e.shell.ws_hides == 1);
        let (c1, _) = &mut ws[0];
        c1.roundtrip();
        assert!(!c1.events.keys_pressed.contains(&M), "M reached the app");
    });
}

/// A tap of Super+Tab switches to the next workspace and shows nothing; Esc cancels;
/// the nested stand-in, mod+Ctrl+Tab, ends when mod (Alt) is let go.
#[test]
fn a_tap_switches_escape_cancels_and_the_stand_in_holds_on_mod() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _ws = windows(&socket, &server, 2);
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
            // The tap: workspace 2.
            h.chord(&[SUPER, TAB]);
            assert_eq!(h.server.state.windows.layout.active(), 1);
            // Esc: nothing changes, and letting go afterwards does nothing.
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            h.chord(&[ESC]);
            assert!(h.server.state.workspace_switcher.open.is_none());
            h.key(SUPER, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 1);
            // The stand-in, back: Alt+Ctrl+Shift+Tab, Ctrl let go first, then Alt.
            h.key(ALT, KeyState::Pressed);
            h.key(CTRL, KeyState::Pressed);
            h.chord(&[SHIFT, TAB]);
            h.key(CTRL, KeyState::Released);
            assert!(
                h.server.state.workspace_switcher.is_held(),
                "Alt still held"
            );
            h.key(ALT, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 0);
            assert_eq!(h.keyboard_focus(), Some(1));
        });
        shell.roundtrip();
        assert!(shell.events.shell.ws_shown.is_empty(), "taps show nothing");
        assert_eq!(shell.events.shell.ws_hides, 0);
    });
}

/// mod+1 to mod+9 show the switcher for a moment on the new workspace (not held: keys
/// reach the app), and it goes by itself; Super+Tab during it holds it.
#[test]
fn mod_n_shows_a_glimpse_that_takes_nothing() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut ws = windows(&socket, &server, 2);
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
            h.chord(&[ALT, TWO]);
            let open = h.server.state.workspace_switcher.open.as_ref();
            assert!(open.is_some_and(|o| o.hold.is_none() && o.index == 1));
            // A letter reaches the app.
            h.chord(&[M]);
        });
        shell.dispatch_until("a glimpse", |e| !e.shell.ws_shown.is_empty());
        assert_eq!(shell.events.shell.ws_shown[0], (1, 800, 600, 0));
        let (c2, _) = &mut ws[1];
        c2.dispatch_until("M reached the app", |e| e.keys_pressed.contains(&M));
        server.on_server(|h| {
            h.server.state.workspace_glimpse_end_now();
            assert!(h.server.state.workspace_switcher.open.is_none());
        });
        shell.dispatch_until("gone", |e| e.shell.ws_hides == 1);
        // Another glimpse, then Super+Tab holds it (shown at once, held).
        server.on_server(|h| {
            h.chord(&[ALT, ONE]);
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            assert!(h.server.state.workspace_switcher.is_held());
            // The glimpse's end does not close a held switcher.
            h.server.state.workspace_glimpse_end_now();
            assert!(h.server.state.workspace_switcher.is_held());
        });
        shell.dispatch_until("held", |e| e.shell.ws_shown.iter().any(|s| s.3 == 1));
        assert_eq!(shell.events.shell.ws_shown.last(), Some(&(1, 800, 600, 1)));
        server.on_server(|h| {
            h.key(SUPER, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 1);
        });
    });
}

/// The cards' rectangles are kept (on the shell's own layer surface, while it shows);
/// pointing selects, a click switches; a press off the panel reaches nothing. Then the
/// cards draw (one frame with the previews through the GPU-less path is not checked;
/// see the golden in look.rs).
#[test]
fn pointing_selects_a_card_and_a_click_switches() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let mut ws = windows(&socket, &server, 2);
        server.on_server(|h| {
            h.server.state.focus_window(WindowId(2));
            h.chord(&[ALT, SHIFT, TWO]);
        });
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (300, 100),
            KeyboardInteractivity::None,
        ));
        let rects: Vec<u8> = [10, 10, 80, 60, 110, 10, 80, 60, 210, 10, 80, 60]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        // Before it shows: ignored.
        shell
            .shell()
            .set_workspace_previews(&panel.surface, rects.clone());
        shell.shell().workspace_switcher_choose(1);
        shell.roundtrip();
        assert_eq!(workspaces(&server), (0, 3));
        server.on_server(|h| {
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.workspace_switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.ws_shown.is_empty());
        shell.shell().set_workspace_previews(&panel.surface, rects);
        shell.shell().workspace_switcher_point(2);
        // Out of the list: ignored.
        shell.shell().workspace_switcher_point(7);
        shell.dispatch_until("pointing selects", |e| e.shell.ws_selects == [2]);
        server.on_server(|h| {
            assert_eq!(
                h.server
                    .state
                    .workspace_switcher
                    .open
                    .as_ref()
                    .map(|o| o.index),
                Some(2)
            );
            // A press off the panel (over a window) reaches nothing.
            h.pointer_to(20.0, 20.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.button(BTN_LEFT, ButtonState::Released);
            assert!(h.server.state.workspace_switcher.is_held());
        });
        let (c1, _) = &mut ws[0];
        c1.roundtrip();
        assert!(
            c1.events.buttons_pressed.is_empty(),
            "the press reached a window"
        );
        shell.shell().workspace_switcher_choose(1);
        shell.dispatch_until("hidden", |e| e.shell.ws_hides == 1);
        server.on_server(|h| {
            assert!(h.server.state.workspace_switcher.open.is_none());
            assert_eq!(h.server.state.windows.layout.active(), 1);
            assert_eq!(h.keyboard_focus(), Some(2));
            // Letting go of Super afterwards changes nothing.
            h.key(SUPER, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 1);
        });
    });
}

/// The session locking cancels a held switcher.
#[test]
fn the_lock_cancels_the_switcher() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let stream = shell_client(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        let _ws = windows(&socket, &server, 1);
        server.on_server(|h| {
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            assert!(h.server.state.workspace_switcher.is_held());
        });
        let _lock = shell.lock();
        server.on_server(|h| {
            assert!(h.server.state.workspace_switcher.open.is_none());
            h.key(SUPER, KeyState::Released);
            assert_eq!(h.server.state.windows.layout.active(), 0);
        });
    });
}

mod fuzz {
    //! The server side of sash_shell_v1's version 16 requests in any order, with any
    //! arguments (CLAUDE.md: native protocols' server sides are fuzzed), mixed with the
    //! keys that open, step and close the switcher: sash-wm never panics, never drops
    //! the shell, the workspaces keep every invariant, the switcher's selection stays
    //! on a workspace that exists, and the shell's last `workspaces` is the truth.

    use proptest::prelude::*;

    use super::*;

    #[derive(Clone, Debug)]
    enum Step {
        Activate(u32),
        /// A window by number (3: an identifier nobody has), to an index.
        Move(usize, u32),
        Point(u32),
        Choose(u32),
        /// The previews: raw bytes (any length), on the panel or on a surface that is
        /// no layer surface.
        Previews(Vec<u8>, bool),
        SuperTab(bool),
        LetGo,
        ModNumber(u32),
        Reveal,
        GlimpseEnd,
        Roundtrip,
    }

    fn index() -> impl Strategy<Value = u32> {
        prop_oneof![0..6u32, Just(u32::MAX), Just(u32::from(u16::MAX) + 1)]
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            index().prop_map(Step::Activate),
            ((0..4usize), index()).prop_map(|(w, i)| Step::Move(w, i)),
            index().prop_map(Step::Point),
            index().prop_map(Step::Choose),
            (proptest::collection::vec(any::<u8>(), 0..80), any::<bool>())
                .prop_map(|(b, own)| Step::Previews(b, own)),
            any::<bool>().prop_map(Step::SuperTab),
            Just(Step::LetGo),
            (0..10u32).prop_map(Step::ModNumber),
            Just(Step::Reveal),
            Just(Step::GlimpseEnd),
            Just(Step::Roundtrip),
        ]
    }

    /// mod+1 to mod+9: the evdev codes of 1 to 9 follow each other.
    const NUMBERS: [u32; 9] = [ONE, TWO, THREE, 5, 6, 7, 8, 9, 10];

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn any_workspace_requests_in_any_order(steps in proptest::collection::vec(step(), 1..40)) {
            let mut harness = Harness::new();
            let socket = harness.socket_path();
            let stream = shell_client(&mut harness);
            harness.run_with_remote(move |server| {
                let mut shell = client(stream);
                let _ws = windows(&socket, &server, 3);
                let panel = shell.map_layer(&LayerSpec::centered(
                    Layer::Overlay,
                    (300, 100),
                    KeyboardInteractivity::None,
                ));
                let qh = shell.qh();
                let bare = shell
                    .events
                    .compositor
                    .as_ref()
                    .expect("wl_compositor")
                    .create_surface(&qh, ());
                shell.roundtrip();
                let ids: Vec<String> = ["one", "two", "three"]
                    .iter()
                    .map(|t| shell.events.shell.identifier(t).expect("listed"))
                    .collect();
                let mut held = false;
                for step in steps {
                    match step {
                        Step::Activate(i) => shell.shell().activate_workspace(i),
                        Step::Move(w, i) => {
                            let id = ids.get(w).cloned().unwrap_or_else(|| "nobody".into());
                            shell.shell().move_to_workspace(id, i);
                        }
                        Step::Point(i) => shell.shell().workspace_switcher_point(i),
                        Step::Choose(i) => shell.shell().workspace_switcher_choose(i),
                        Step::Previews(bytes, own) => {
                            let surface = if own { &panel.surface } else { &bare };
                            shell.shell().set_workspace_previews(surface, bytes);
                        }
                        Step::SuperTab(shift) => {
                            server.on_server(move |h| {
                                if !held {
                                    h.key(SUPER, KeyState::Pressed);
                                }
                                if shift {
                                    h.chord(&[SHIFT, TAB]);
                                } else {
                                    h.chord(&[TAB]);
                                }
                            });
                            held = true;
                        }
                        Step::LetGo => {
                            if held {
                                server.on_server(|h| h.key(SUPER, KeyState::Released));
                                held = false;
                            }
                        }
                        Step::ModNumber(n) => {
                            if !held {
                                let key = NUMBERS[n as usize % 9];
                                server.on_server(move |h| h.chord(&[ALT, key]));
                            }
                        }
                        Step::Reveal => server.on_server(|h| {
                            h.server.state.workspace_switcher_reveal_now();
                        }),
                        Step::GlimpseEnd => server.on_server(|h| {
                            h.server.state.workspace_glimpse_end_now();
                        }),
                        Step::Roundtrip => shell.roundtrip(),
                    }
                    server.on_server(|h| {
                        let ws = &h.server.state.windows.layout;
                        ws.check_invariants();
                        let count = ws.count();
                        assert!(ws.active() < count);
                        if let Some(open) = &h.server.state.workspace_switcher.open {
                            assert!(open.index < count, "{} of {count}", open.index);
                            if let Some((_, rects)) = &open.previews {
                                assert!(rects.len() <= count);
                            }
                        }
                    });
                }
                if held {
                    server.on_server(|h| h.key(SUPER, KeyState::Released));
                }
                shell.roundtrip();
                let (active, count) = workspaces(&server);
                assert_eq!(
                    shell.events.shell.workspaces.last(),
                    Some(&(count as u32, active as u32)),
                    "the shell's last word is the truth"
                );
            });
        }
    }
}
