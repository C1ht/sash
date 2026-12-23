// SPDX-License-Identifier: Apache-2.0

//! Gallery in sash-wm (owner, 2026-12-15; CLAUDE.md "Gallery"): its role (Files' small
//! role, and the one setting it may change, the wallpaper), sash_shell_v1.start_gallery,
//! and sash_gallery_v1 (only the shell and Files send; paths wait for Gallery and are
//! passed on unchanged).

use wayland_client::Connection;

use super::{client::TestClient, harness::Harness};
use crate::{
    text_editor::{MAX_PATH, MAX_WAITING},
    trust::Role,
};

const READ_ONLY: u32 = 2;

fn privileged(harness: &mut Harness, role: Role) -> std::os::unix::net::UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// Gallery sees the settings, blur and its own protocol, nothing else privileged; it
/// reads every setting and may change exactly one, the wallpaper (a picture's path, as
/// sash-wm validates it), and no other.
#[test]
fn gallery_reads_the_settings_and_may_set_only_the_wallpaper() {
    let mut harness = Harness::new();
    let connection = privileged(&mut harness, Role::Gallery);
    harness.run_with_remote(move |server| {
        let mut app = client(connection);
        let sees = |c: &TestClient, name: &str| c.events.globals.iter().any(|(_, i)| i == name);
        for name in ["sash_settings_v1", "sash_blur_v1", "sash_gallery_v1"] {
            assert!(sees(&app, name), "Gallery sees {name}");
        }
        for name in [
            "ext_foreign_toplevel_list_v1",
            "sash_shell_v1",
            "zwlr_layer_shell_v1",
            "sash_text_editor_v1",
            "ext_session_lock_manager_v1",
        ] {
            assert!(!sees(&app, name), "Gallery does not see {name}");
        }
        app.roundtrip();
        assert_eq!(app.events.settings.values.len(), crate::settings::SENT_KEYS);
        let object = app.events.settings.object.clone().unwrap();
        object.set("wallpaper".into(), "/home/someone/Pictures/lake.jpg".into());
        object.set("appearance".into(), "light".into());
        object.set("effects.dim".into(), "off".into());
        object.set("accent".into(), "blue".into());
        app.roundtrip();
        app.roundtrip();
        assert_eq!(
            app.events.settings.refused,
            vec![
                ("appearance".into(), READ_ONLY),
                ("effects.dim".into(), READ_ONLY),
                ("accent".into(), READ_ONLY)
            ]
        );
        assert_eq!(
            app.events
                .settings
                .values
                .get("wallpaper")
                .map(String::as_str),
            Some("/home/someone/Pictures/lake.jpg"),
            "the new wallpaper is sent back"
        );
        server.on_server(|h| {
            assert_eq!(
                h.server.state.settings.values.get("wallpaper").as_deref(),
                Some("/home/someone/Pictures/lake.jpg")
            );
            assert!(h.server.state.dim, "nothing else changed");
        });
    });
}

/// The wallpaper stays Settings' (and now Gallery's) alone: Files, Software, the
/// Text Editor, the Calculator and Calendar are still refused it.
#[test]
fn files_software_and_the_editor_may_not_set_the_wallpaper() {
    let mut harness = Harness::new();
    let streams: Vec<_> = [
        Role::Files,
        Role::Software,
        Role::TextEditor,
        Role::Calculator,
        Role::Calendar,
    ]
    .into_iter()
    .map(|r| (r, privileged(&mut harness, r)))
    .collect();
    harness.run_with_remote(move |server| {
        for (role, stream) in streams {
            let mut c = client(stream);
            c.roundtrip();
            let object = c.events.settings.object.clone().unwrap();
            object.set("wallpaper".into(), "/tmp/a.png".into());
            c.roundtrip();
            assert_eq!(
                c.events.settings.refused,
                vec![("wallpaper".into(), READ_ONLY)],
                "{role:?}"
            );
        }
        server.on_server(|h| {
            assert_ne!(
                h.server.state.settings.values.get("wallpaper").as_deref(),
                Some("/tmp/a.png")
            );
        });
    });
}

/// Who sees sash_gallery_v1: the shell, Files and Gallery; not Settings, Software, the
/// Text Editor or an ordinary client.
#[test]
fn only_the_shell_files_and_gallery_see_the_protocol() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let streams: Vec<_> = [
        Role::Shell,
        Role::Files,
        Role::Gallery,
        Role::Settings,
        Role::Software,
        Role::TextEditor,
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
            let sees = c.events.gallery.object.is_some();
            let should = matches!(role, Role::Shell | Role::Files | Role::Gallery);
            assert_eq!(sees, should, "{role:?}");
        }
        let mut c = TestClient::connect(&socket);
        c.roundtrip();
        assert!(c.events.gallery.object.is_none(), "an ordinary client");
    });
}

/// Paths from the shell and Files wait for Gallery (at most 16) and reach it, in order,
/// when it binds; then they go straight to it. A relative path is refused; Gallery's
/// own requests do nothing.
#[test]
fn pictures_wait_for_gallery_and_are_passed_on() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    let files = privileged(&mut harness, Role::Files);
    let gallery = privileged(&mut harness, Role::Gallery);
    // As if Gallery were starting (nothing is spawned in tests).
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Gallery));
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        let mut files = client(files);
        shell.roundtrip();
        files.roundtrip();
        let to_shell = shell.events.gallery.object.clone().expect("bound");
        let to_files = files.events.gallery.object.clone().expect("bound");
        to_files.open("/home/someone/Pictures/a.jpg".into());
        to_files.open("a.jpg".into());
        to_files.open(String::new());
        files.roundtrip();
        to_shell.open("/home/someone/b.png".into());
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.gallery.waiting(), 2));
        let mut gallery = client(gallery);
        gallery.roundtrip();
        gallery.roundtrip();
        assert_eq!(
            gallery.events.gallery.got,
            ["/home/someone/Pictures/a.jpg", "/home/someone/b.png"]
        );
        server.on_server(|h| assert_eq!(h.server.state.gallery.waiting(), 0));
        to_files.open("/tmp/c.png".into());
        files.roundtrip();
        gallery.roundtrip();
        assert_eq!(
            gallery.events.gallery.got.last().map(String::as_str),
            Some("/tmp/c.png")
        );
        // Gallery's own requests do nothing.
        let own = gallery.events.gallery.object.clone().expect("bound");
        own.open("/tmp/d.png".into());
        gallery.roundtrip();
        gallery.roundtrip();
        assert_eq!(gallery.events.gallery.got.len(), 3);
    });
}

/// At most 16 pictures wait; Gallery going away drops them.
#[test]
fn at_most_sixteen_pictures_wait() {
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Gallery));
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let object = shell.events.gallery.object.clone().expect("bound");
        for i in 0..MAX_WAITING + 4 {
            object.open(format!("/tmp/{i}.png"));
        }
        // A path over the cap cannot be sent (a Wayland message is at most 4096 bytes);
        // one at the cap's edge is still a path.
        const { assert!(MAX_PATH >= 4096) };
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.gallery.waiting(), MAX_WAITING);
            h.server.state.gallery_gone();
            assert_eq!(h.server.state.gallery.waiting(), 0);
        });
    });
}

/// start_gallery (version 8) and a picture with no Gallery installed where sash-wm looks:
/// nothing is started, nothing waits, the shell stays connected; while Gallery runs a
/// second start starts nothing.
#[test]
fn start_gallery_starts_nothing_when_gallery_is_missing_or_running() {
    if crate::programs::find(crate::programs::Program::Gallery).is_some() {
        eprintln!("skipped: Gallery is installed on this machine");
        return;
    }
    let mut harness = Harness::new();
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let counts = std::sync::Arc::new(std::sync::Mutex::new((0, 0)));
        let c = counts.clone();
        server.on_server(move |h| {
            *c.lock().unwrap() = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
        });
        shell.shell().start_gallery();
        shell
            .events
            .gallery
            .object
            .clone()
            .expect("bound")
            .open("/tmp/a.png".into());
        shell.roundtrip();
        let c = counts.clone();
        server.on_server(move |h| {
            let before = *c.lock().unwrap();
            let now = (
                h.server.state.trust.open,
                h.server.state.trust.running.len(),
            );
            assert_eq!(before, now, "nothing started");
            assert_eq!(h.server.state.gallery.waiting(), 0, "nothing waits");
            h.server.state.trust.running.push((u32::MAX, Role::Gallery));
        });
        shell.shell().start_gallery();
        shell.roundtrip();
        server.on_server(move |h| {
            let before = *counts.lock().unwrap();
            assert_eq!(h.server.state.trust.running.len(), before.1 + 1);
            h.server.state.trust.running.pop();
        });
    });
}
