// SPDX-License-Identifier: Apache-2.0

//! The Text Editor in sash-wm (owner, 2026-12-14; CLAUDE.md "Text Editor"): Sash's bar
//! (owner, 2026-12-18; integrated decorations stay for a first-party app that asks), and
//! sash_text_editor_v1 (only the shell and Files send; paths wait for the editor and
//! are passed on unchanged).

use wayland_client::Connection;
use wayland_protocols::xdg::decoration::zv1::client::zxdg_toplevel_decoration_v1::Mode as DecorationMode;

use super::{
    client::TestClient,
    decorations::size,
    harness::{
        Harness,
        keys::{ALT, F},
    },
};
use crate::{
    layout::{WindowId, decor::Decoration},
    text_editor::{MAX_PATH, MAX_WAITING},
    trust::Role,
};

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// A first-party client asking for client-side decorations draws its own top row: it
/// is told client-side, gets no bar (floating too), and keeps the outline, the
/// rounding and the resize zones (it is still drawn as server-side). Its own maximize
/// works while tiled, and its own minimize minimizes. An ordinary client asking the
/// same is still answered server-side (decorations.rs).
#[test]
fn a_first_party_window_draws_its_own_top_row() {
    let mut harness = Harness::new();
    let files = privileged(&mut harness, Role::Files);
    harness.run_with_remote(move |server| {
        let mut c = client(files);
        let w = c.create_window_without_commit();
        let decoration = c.decorate(&w, Some(DecorationMode::ClientSide));
        w.surface.commit();
        c.dispatch_until("initial configure", |e| e.configures > 0);
        c.ack_and_commit(&w);
        assert_eq!(
            c.decoration_modes(&decoration),
            [DecorationMode::ClientSide]
        );
        let tiled = size(&c, &w);
        server.on_server(|h| {
            let layout = &h.server.state.windows.layout;
            assert!(layout.is_integrated(WindowId(1)));
            assert!(
                h.server
                    .state
                    .windows
                    .by_id(WindowId(1))
                    .is_some_and(|m| m.server_side)
            );
        });
        // Floating: no bar, so the client keeps the whole rectangle less the outline.
        server.on_server(|h| h.chord(&[ALT, F]));
        c.roundtrip();
        c.ack_and_commit(&w);
        let floating = size(&c, &w);
        assert_eq!(floating, tiled, "no bar while floating");
        server.on_server(|h| {
            let decoration = h.server.state.windows.layout.decoration(WindowId(1));
            assert_eq!(decoration, Decoration::BORDER, "the outline only");
            h.chord(&[ALT, F]);
        });
        c.roundtrip();
        c.ack_and_commit(&w);
        // Its own maximize, while tiled (an ordinary client's is refused there).
        w.toplevel.set_maximized();
        c.roundtrip();
        assert!(c.config(&w).is_some_and(|k| k.maximized), "maximized");
        w.toplevel.unset_maximized();
        c.roundtrip();
        assert!(c.config(&w).is_some_and(|k| !k.maximized));
        // Its own minimize.
        w.toplevel.set_minimized();
        c.roundtrip();
        server.on_server(|h| {
            assert!(h.server.state.windows.layout.is_minimized(WindowId(1)));
        });
    });
}

/// An ordinary client's minimize request is still ignored (only the integrated top row
/// has a minimize button of its own).
#[test]
fn an_ordinary_clients_minimize_is_ignored() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let w = c.create_window();
        w.toplevel.set_minimized();
        c.roundtrip();
        server.on_server(|h| {
            assert!(!h.server.state.windows.layout.is_minimized(WindowId(1)));
        });
    });
}

/// Who sees sash_text_editor_v1: the shell, Files and the editor; not Settings, not
/// Software, not Gallery, not an ordinary client.
#[test]
fn only_the_shell_files_and_the_editor_see_the_protocol() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let streams: Vec<_> = [
        Role::Shell,
        Role::Files,
        Role::TextEditor,
        Role::Settings,
        Role::Software,
        Role::Gallery,
        Role::Calculator,
        Role::Calendar,
    ]
    .into_iter()
    .map(|r| (r, privileged(&mut harness, r)))
    .collect();
    harness.run_with_remote(move |_server| {
        for (role, stream) in streams {
            let mut c = client(stream);
            c.roundtrip();
            let sees = c.events.text_editor.object.is_some();
            let should = matches!(role, Role::Shell | Role::Files | Role::TextEditor);
            assert_eq!(sees, should, "{role:?}");
        }
        let mut c = TestClient::connect(&socket);
        c.roundtrip();
        assert!(c.events.text_editor.object.is_none(), "an ordinary client");
    });
}

/// Paths from the shell and Files wait for the editor (at most 16; a new document never
/// waits, the editor opens one when it starts) and reach it, in order, when it binds; then they go straight to it. A relative
/// path is refused; the editor's own requests do nothing. (A path over the cap cannot
/// be sent at all: a Wayland message is at most 4096 bytes.)
#[test]
fn paths_wait_for_the_editor_and_are_passed_on() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let files = privileged(&mut harness, Role::Files);
    let editor = privileged(&mut harness, Role::TextEditor);
    // As if the editor were starting (nothing is spawned in tests).
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::TextEditor));
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut files = client(files);
        shell.roundtrip();
        files.roundtrip();
        let to_shell = shell.events.text_editor.object.clone().expect("bound");
        let to_files = files.events.text_editor.object.clone().expect("bound");
        to_shell.start();
        to_shell.start();
        to_files.open("/home/someone/notes.md".into());
        to_files.open("notes.md".into());
        // One connection at a time: the order holds within a sender.
        shell.roundtrip();
        files.roundtrip();
        to_shell.open("/etc/hosts".into());
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.text_editor.waiting(), 2));
        // The editor binds: everything that waited, in order.
        let mut editor = client(editor);
        editor.roundtrip();
        editor.roundtrip();
        assert_eq!(
            editor.events.text_editor.got,
            [
                Some("/home/someone/notes.md".to_owned()),
                Some("/etc/hosts".to_owned())
            ]
        );
        server.on_server(|h| assert_eq!(h.server.state.text_editor.waiting(), 0));
        // Now straight to it.
        to_files.open("/tmp/b.txt".into());
        files.roundtrip();
        editor.roundtrip();
        assert_eq!(
            editor.events.text_editor.got.last(),
            Some(&Some("/tmp/b.txt".to_owned()))
        );
        // The editor's own requests do nothing.
        let own = editor.events.text_editor.object.clone().expect("bound");
        own.open("/tmp/c.txt".into());
        own.start();
        editor.roundtrip();
        editor.roundtrip();
        assert_eq!(editor.events.text_editor.got.len(), 3);
    });
}

/// At most 16 asks wait for the editor; the rest are dropped.
#[test]
fn at_most_sixteen_wait() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::TextEditor));
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.text_editor.object.clone().expect("bound");
        for i in 0..MAX_WAITING + 4 {
            object.open(format!("/tmp/{i}"));
        }
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.text_editor.waiting(), MAX_WAITING);
            // The editor's connection closing drops them.
            h.server.state.text_editor_gone();
            assert_eq!(h.server.state.text_editor.waiting(), 0);
        });
    });
}

/// With no editor installed, a path is not kept (the start failed).
#[test]
fn nothing_waits_when_the_editor_is_missing() {
    if crate::programs::find(crate::programs::Program::TextEditor).is_some() {
        eprintln!("skipped: the Text Editor is installed on this machine");
        return;
    }
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.text_editor.object.clone().expect("bound");
        object.open("/tmp/a".into());
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.text_editor.waiting(), 0));
    });
}

mod fuzz {
    //! The server side of sash_text_editor_v1 with any requests in any order, from
    //! every role (CLAUDE.md: native protocols' server sides are fuzzed): sash-wm never
    //! panics, never keeps more than 16, and the editor only ever gets what was asked
    //! with a valid path.

    use proptest::prelude::*;

    use super::*;

    #[derive(Clone, Debug)]
    enum Step {
        Start(usize),
        Open(usize, String),
        Destroy(usize),
        Roundtrip,
    }

    fn path() -> impl Strategy<Value = String> {
        prop_oneof![
            "/[a-z/]{0,12}",
            "[a-z]{0,6}",
            Just(String::new()),
            Just(format!("/{}", "x".repeat(3000))),
            "\\PC{0,8}",
        ]
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            (0..4usize).prop_map(Step::Start),
            ((0..4usize), path()).prop_map(|(c, p)| Step::Open(c, p)),
            (0..4usize).prop_map(Step::Destroy),
            Just(Step::Roundtrip),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn any_requests_from_any_role(steps in proptest::collection::vec(step(), 1..40)) {
            let mut harness = Harness::new();
            let roles = [Role::Shell, Role::Files, Role::TextEditor, Role::Settings];
            let streams: Vec<_> = roles.iter().map(|r| privileged(&mut harness, *r)).collect();
            harness
                .server
                .state
                .trust
                .running
                .push((u32::MAX, Role::TextEditor));
            harness.run_with_remote(move |server| {
                let mut clients: Vec<TestClient> = streams.into_iter().map(client).collect();
                for c in &mut clients {
                    c.roundtrip();
                }
                let mut valid = 0usize;
                for step in steps {
                    match step {
                        Step::Start(i) => {
                            if let Some(o) = &clients[i].events.text_editor.object {
                                o.start();
                            }
                        }
                        Step::Open(i, p) => {
                            if let Some(o) = &clients[i].events.text_editor.object {
                                if i < 2 && p.starts_with('/') && p.len() <= MAX_PATH {
                                    valid += 1;
                                }
                                o.open(p);
                            }
                        }
                        Step::Destroy(i) => {
                            if let Some(o) = clients[i].events.text_editor.object.take() {
                                o.destroy();
                            }
                        }
                        Step::Roundtrip => {
                            for c in &mut clients {
                                c.roundtrip();
                            }
                        }
                    }
                }
                for c in &mut clients {
                    c.roundtrip();
                }
                server.on_server(|h| {
                    assert!(h.server.state.text_editor.waiting() <= MAX_WAITING);
                });
                // Every path the editor got was a valid one somebody sent.
                let got = clients[2]
                    .events
                    .text_editor
                    .got
                    .iter()
                    .flatten()
                    .count();
                assert!(got <= valid, "{got} > {valid}");
                for p in clients[2].events.text_editor.got.iter().flatten() {
                    assert!(p.starts_with('/') && p.len() <= MAX_PATH);
                }
            });
        }
    }
}

/// The real Text Editor on its role's connection: it has Sash's bar like Files (owner,
/// 2026-12-18; the bar while floating, the outline while tiled), keys typed reach its
/// text, and a path the shell sends opens in it. A made-up file under the temporary
/// directory only.
#[test]
fn the_real_editor_has_sashs_bar_and_opens_what_the_shell_sends() {
    use std::time::{Duration, Instant};

    use sash_text_editor::app::EditorApp;
    use sash_ui::app::Runtime;
    use smithay::backend::input::KeyState;

    fn pump(rt: &mut Runtime<EditorApp>, what: &str, done: impl Fn(&Runtime<EditorApp>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(rt) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("the editor");
        }
    }

    let dir = std::env::temp_dir().join(format!("sash-wm-editor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.md");
    std::fs::write(&file, "# from disk\n").unwrap();
    let mut harness = Harness::new();
    let editor = privileged(&mut harness, Role::TextEditor);
    let shell = privileged(&mut harness, Role::Shell);
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::TextEditor));
    let path = file.to_string_lossy().into_owned();
    harness.run_with_remote(move |server| {
        let app = EditorApp::new(Vec::new(), Some(dir.clone()));
        let mut rt = Runtime::connect(editor, app, |a, ctl| a.start(ctl)).expect("the editor");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        let (tx, rx) = std::sync::mpsc::channel();
        server.on_server(move |h| {
            let layout = &h.server.state.windows.layout;
            let tiled = (
                layout.is_integrated(WindowId(1)),
                layout.decoration(WindowId(1)),
            );
            h.server
                .state
                .run_action(crate::keybinds::Action::ToggleFloating);
            let floating = h.server.state.windows.layout.decoration(WindowId(1));
            h.server
                .state
                .run_action(crate::keybinds::Action::ToggleFloating);
            tx.send((tiled, floating)).unwrap();
        });
        let ((integrated, tiled), floating) = rx.recv().unwrap();
        assert!(!integrated, "Sash's bar, not its own top row");
        assert_eq!(tiled, Decoration::BORDER, "the outline while tiled");
        assert_eq!(floating, Decoration::FULL, "the bar while floating");
        // Typed keys reach the text (the window has focus when it maps).
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("the editor");
        }
        const KEY_A: u32 = 30;
        server.on_server(|h| {
            h.key(KEY_A, KeyState::Pressed);
            h.key(KEY_A, KeyState::Released);
        });
        pump(&mut rt, "the typed key", |rt| {
            rt.app().texts_for_tests() == ["a\n"]
        });
        // The shell sends a path: a second window opens with the file (the first has
        // changes).
        let mut shell = client(shell);
        shell.roundtrip();
        shell
            .events
            .text_editor
            .object
            .clone()
            .expect("bound")
            .open(path);
        shell.roundtrip();
        pump(&mut rt, "the file", |rt| {
            rt.app().texts_for_tests() == ["a\n", "# from disk\n"]
        });
    });
    let _ = std::fs::remove_dir_all(
        std::env::temp_dir().join(format!("sash-wm-editor-{}", std::process::id())),
    );
}

/// Starting the editor from the shell opens one window, not two (the owner saw two,
/// 2026-12-15: the start was kept as a new document and opened a second window when
/// the editor bound). A file from Files while it starts goes into that window.
#[test]
fn starting_the_editor_opens_one_window() {
    use std::time::{Duration, Instant};

    use sash_text_editor::app::EditorApp;
    use sash_ui::app::Runtime;

    let dir = std::env::temp_dir().join(format!("sash-wm-editor-one-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("todo.txt");
    std::fs::write(&file, "milk\n").unwrap();
    for with_file in [false, true] {
        let mut harness = Harness::new();
        let shell = privileged(&mut harness, Role::Shell);
        let files = privileged(&mut harness, Role::Files);
        let editor = privileged(&mut harness, Role::TextEditor);
        harness
            .server
            .state
            .trust
            .running
            .push((u32::MAX, Role::TextEditor));
        let path = file.to_string_lossy().into_owned();
        let home = dir.clone();
        harness.run_with_remote(move |server| {
            let mut shell = client(shell);
            shell.roundtrip();
            // The dock's click: sash-wm starts the editor and keeps nothing for it.
            shell
                .events
                .text_editor
                .object
                .clone()
                .expect("bound")
                .start();
            shell.roundtrip();
            server.on_server(|h| assert_eq!(h.server.state.text_editor.waiting(), 0));
            if with_file {
                let mut files = client(files);
                files.roundtrip();
                files
                    .events
                    .text_editor
                    .object
                    .clone()
                    .expect("bound")
                    .open(path);
                files.roundtrip();
            }
            // The editor starts and binds.
            let app = EditorApp::new(Vec::new(), Some(home));
            let mut rt = Runtime::connect(editor, app, |a, ctl| a.start(ctl)).expect("the editor");
            let deadline = Instant::now() + Duration::from_millis(400);
            while Instant::now() < deadline {
                rt.dispatch(Some(Duration::from_millis(5)))
                    .expect("the editor");
            }
            let texts = rt.app().texts_for_tests();
            if with_file {
                assert_eq!(texts, ["milk\n"], "the file in the one window");
            } else {
                assert_eq!(texts, [""], "one empty window");
            }
            assert!(rt.size(2).is_none(), "no second window");
        });
    }
    let _ = std::fs::remove_dir_all(&dir);
}
