// SPDX-License-Identifier: Apache-2.0

//! The Text Editor in sash-wm (owner, 2026-12-14; CLAUDE.md "Text Editor"): Sash's bar
//! (owner, 2026-12-18), and sash_text_editor_v1 (only the shell, Files and the Terminal send; paths wait for the editor and
//! are passed on unchanged).

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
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

/// Who sees sash_text_editor_v1: the shell, Files, the Terminal and the editor; not Settings, not
/// Software, not Gallery, not an ordinary client.
#[test]
fn only_the_shell_files_the_terminal_and_the_editor_see_the_protocol() {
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
        Role::Terminal,
    ]
    .into_iter()
    .map(|r| (r, privileged(&mut harness, r)))
    .collect();
    harness.run_with_remote(move |_server| {
        for (role, stream) in streams {
            let mut c = client(stream);
            c.roundtrip();
            let sees = c.events.text_editor.object.is_some();
            let should = matches!(
                role,
                Role::Shell | Role::Files | Role::Terminal | Role::TextEditor
            );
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

/// The Terminal opens a file at a line: kept until the editor binds, then at once; an
/// editor that knows only version 1 gets the file. The Terminal starts no empty document.
#[test]
fn the_terminal_opens_a_file_at_a_line() {
    for old in [false, true] {
        let mut harness = Harness::new();
        let terminal = privileged(&mut harness, Role::Terminal);
        let editor = privileged(&mut harness, Role::TextEditor);
        harness
            .server
            .state
            .trust
            .running
            .push((u32::MAX, Role::TextEditor));
        harness.run_with_remote(move |server| {
            let mut terminal = client(terminal);
            terminal.roundtrip();
            let to = terminal.events.text_editor.object.clone().expect("bound");
            to.open_at("/srv/grid.rs".into(), 57, 9);
            to.open_at("grid.rs".into(), 57, 9);
            to.open_at(String::new(), 1, 1);
            terminal.roundtrip();
            server.on_server(|h| assert_eq!(h.server.state.text_editor.waiting(), 1));
            let mut editor = if old {
                TestClient::with_old_editor(Connection::from_socket(editor).expect("connection"))
            } else {
                client(editor)
            };
            editor.roundtrip();
            editor.roundtrip();
            to.start();
            to.open_at("/srv/lib.rs".into(), 0, 0);
            to.open("/srv/main.rs".into());
            terminal.roundtrip();
            editor.roundtrip();
            let got = &editor.events.text_editor.got;
            let paths = ["/srv/grid.rs", "/srv/lib.rs", "/srv/main.rs"];
            assert_eq!(*got, paths.map(|p| Some(p.to_owned())));
            let at: &[(u32, u32)] = if old { &[] } else { &[(57, 9), (0, 0)] };
            assert_eq!(editor.events.text_editor.at, at);
            // The editor's own does nothing.
            let own = editor.events.text_editor.object.clone().expect("bound");
            if !old {
                own.open_at("/srv/own.rs".into(), 1, 1);
            }
            editor.roundtrip();
            editor.roundtrip();
            assert_eq!(editor.events.text_editor.got.len(), 3);
        });
    }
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
        OpenAt(usize, String, u32, u32),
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
            (0..5usize).prop_map(Step::Start),
            ((0..5usize), path()).prop_map(|(c, p)| Step::Open(c, p)),
            ((0..5usize), path(), any::<u32>(), any::<u32>())
                .prop_map(|(c, p, l, n)| Step::OpenAt(c, p, l, n)),
            (0..5usize).prop_map(Step::Destroy),
            Just(Step::Roundtrip),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn any_requests_from_any_role(steps in proptest::collection::vec(step(), 1..40)) {
            let mut harness = Harness::new();
            let roles = [
                Role::Shell,
                Role::Files,
                Role::TextEditor,
                Role::Settings,
                Role::Terminal,
            ];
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
                let sends = |i: usize| [0, 1, 4].contains(&i);
                for step in steps {
                    match step {
                        Step::Start(i) => {
                            if let Some(o) = &clients[i].events.text_editor.object {
                                o.start();
                            }
                        }
                        Step::Open(i, p) => {
                            if let Some(o) = &clients[i].events.text_editor.object {
                                if sends(i) && p.starts_with('/') && p.len() <= MAX_PATH {
                                    valid += 1;
                                }
                                o.open(p);
                            }
                        }
                        Step::OpenAt(i, p, line, column) => {
                            if let Some(o) = &clients[i].events.text_editor.object {
                                if sends(i) && p.starts_with('/') && p.len() <= MAX_PATH {
                                    valid += 1;
                                }
                                o.open_at(p, line, column);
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
            let tiled = layout.decoration(WindowId(1));
            h.server
                .state
                .run_action(crate::keybinds::Action::ToggleFloating);
            let floating = h.server.state.windows.layout.decoration(WindowId(1));
            h.server
                .state
                .run_action(crate::keybinds::Action::ToggleFloating);
            tx.send((tiled, floating)).unwrap();
        });
        let (tiled, floating) = rx.recv().unwrap();
        // It fills its bar: the row stays while tiled.
        let row = |d| Decoration { row: true, ..d };
        assert_eq!(tiled, row(Decoration::BORDER), "the outline while tiled");
        assert!(floating.bar, "the bar while floating");
        assert_eq!(floating.border, Decoration::FULL.border);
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
