// SPDX-License-Identifier: Apache-2.0

//! Opening a folder in Files through sash-wm (owner, 2026-12-16; CLAUDE.md "Files"):
//! sash_files_v1 is seen by the shell, the Terminal and Files only; the first two send; a path
//! waits for Files (which is started) and reaches it when it binds; a running Files gets
//! it at once and navigates; a relative, empty or oversized path is refused. Made-up
//! folders under the temporary directory only.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use sash_files::app::{FilesApp, Place};
use sash_ui::app::Runtime;
use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{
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

/// As if Files were starting or running (nothing is spawned in tests: an installed
/// /usr/bin/sash-files is never started).
fn files_running(harness: &mut Harness) {
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Files));
}

/// Who sees sash_files_v1: the shell, Files and the Terminal; not Settings, Software, the Text
/// Editor, Gallery, the Calculator, Calendar or an ordinary client.
#[test]
fn only_the_shell_files_and_the_terminal_see_the_protocol() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let streams: Vec<_> = [
        Role::Shell,
        Role::Files,
        Role::Settings,
        Role::Software,
        Role::TextEditor,
        Role::Gallery,
        Role::SystemMonitor,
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
            let sees = c.events.files.object.is_some();
            let should = matches!(role, Role::Shell | Role::Files | Role::Terminal);
            assert_eq!(sees, should, "{role:?}");
        }
        let mut c = TestClient::connect(&socket);
        c.roundtrip();
        assert!(c.events.files.object.is_none(), "an ordinary client");
    });
}

/// Paths from the shell wait for Files (at most 16) and reach it, in order, when it
/// binds; then they go straight to it. Relative and empty paths are refused; Files'
/// own requests do nothing.
#[test]
fn folders_wait_for_files_and_are_passed_on() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let files = privileged(&mut harness, Role::Files);
    files_running(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        object.open("/home/someone/Projects".into());
        object.open("Projects".into());
        object.open(String::new());
        object.open("/home/someone/Desktop/notes".into());
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.files.waiting(), 2));
        let mut files = client(files);
        files.roundtrip();
        files.roundtrip();
        assert_eq!(
            files.events.files.got,
            ["/home/someone/Projects", "/home/someone/Desktop/notes"]
        );
        server.on_server(|h| assert_eq!(h.server.state.files.waiting(), 0));
        // Running: at once.
        object.open("/tmp".into());
        shell.roundtrip();
        files.roundtrip();
        assert_eq!(
            files.events.files.got.last().map(String::as_str),
            Some("/tmp")
        );
        // Files' own requests do nothing.
        let own = files.events.files.object.clone().expect("bound");
        own.open("/srv".into());
        files.roundtrip();
        files.roundtrip();
        assert_eq!(files.events.files.got.len(), 3);
        server.on_server(|h| assert_eq!(h.server.state.files.waiting(), 0));
    });
}

/// The Terminal opens a folder as the shell does; a window for a tab is Files' alone.
#[test]
fn the_terminal_opens_folders_too() {
    let mut harness = Harness::new();
    let terminal = privileged(&mut harness, Role::Terminal);
    files_running(&mut harness);
    harness.run_with_remote(move |server| {
        let mut terminal = client(terminal);
        terminal.roundtrip();
        let object = terminal.events.files.object.clone().expect("bound");
        object.open_window("/srv".into(), 0);
        object.open_window("/srv".into(), 1);
        object.open("srv".into());
        terminal.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.files.waiting(), 0));
        object.open("/srv".into());
        terminal.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.files.waiting(), 1));
    });
}

/// At most 16 folders wait; Files going away drops them.
#[test]
fn at_most_sixteen_folders_wait() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    files_running(&mut harness);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        for i in 0..MAX_WAITING + 4 {
            object.open(format!("/tmp/{i}"));
        }
        // A path over the cap cannot be sent (a Wayland message is at most 4096 bytes).
        const { assert!(MAX_PATH >= 4096) };
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.files.waiting(), MAX_WAITING);
            h.server.state.files_gone();
            assert_eq!(h.server.state.files.waiting(), 0);
        });
    });
}

/// With no Files installed where sash-wm looks, an open starts nothing and nothing
/// waits; the shell stays connected.
#[test]
fn nothing_waits_when_files_is_missing() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        object.open("/tmp".into());
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.files.waiting(), 0, "nothing waits");
            assert!(
                !h.server
                    .state
                    .trust
                    .running
                    .iter()
                    .any(|(_, r)| *r == Role::Files),
                "nothing started"
            );
        });
        shell.roundtrip();
    });
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The real Files on its role's connection: a folder the shell opens shows at once,
/// and a file opens its folder with it selected.
#[test]
fn the_real_files_goes_where_the_shell_says() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("sash-wm-files-open-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    let home = scratch.0.join("alex");
    let docs = home.join("Documents");
    let projects = home.join("Projects");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::write(docs.join("Notes.txt"), b"notes").unwrap();
    std::fs::write(docs.join("Other.txt"), b"other").unwrap();
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let stream = privileged(&mut harness, Role::Files);
    files_running(&mut harness);
    harness.run_with_remote(move |_server| {
        let app = FilesApp::new(Some(home.clone()), Place::Folder(home.clone()), None)
            .with_mime(sash_files::mime::Mime::default())
            // Never the owner's system bus (UDisks2).
            .with_drives(
                Box::new(sash_files::drives::NoDrives),
                sash_files::drives::POLL,
            );
        let mut rt = Runtime::connect(stream, app, |a, ctl| {
            a.launch = false;
            a.start(ctl);
        })
        .expect("Files");
        let pump = |rt: &mut Runtime<FilesApp>, what: &str, done: &dyn Fn(&FilesApp) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done(rt.app()) {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                rt.dispatch(Some(Duration::from_millis(5))).expect("files");
            }
        };
        pump(&mut rt, "the window", &|a| !a.loading);
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        object.open(projects.to_str().unwrap().into());
        shell.roundtrip();
        let want = Place::Folder(projects.clone());
        pump(&mut rt, "the folder", &|a| a.place == want);
        object.open(docs.join("Other.txt").to_str().unwrap().into());
        shell.roundtrip();
        let want = Place::Folder(docs.clone());
        pump(&mut rt, "the file's folder", &|a| {
            a.place == want && !a.loading && a.cursor.is_some()
        });
        let app = rt.app();
        let cursor = app.cursor.unwrap();
        assert_eq!(app.item_name(cursor).as_deref(), Some("Other.txt"));
    });
}
