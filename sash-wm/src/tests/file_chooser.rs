// SPDX-License-Identifier: Apache-2.0

//! The file dialog in sash-wm (owner, 2026-12-17; docs/file-chooser-investigation.md,
//! step C1): the dialog role sees the settings and blur and nothing else privileged (a
//! guessed bind fails); sash_shell_v1.start_file_chooser (version 19) hands the shell's
//! socket on unread, is capped and refuses what is not a socket; a dialog window always
//! floats: centred on the output with no parent, over the window it imported, and it
//! stays floating when that parent goes; the real dialog (Files' chooser) imports its
//! parent, takes focus with the shell's token after typing and maps unfocused without
//! one. Nothing is spawned (`fake_starts`); folders are made-up ones under the
//! temporary directory.

use std::{
    io::{Read, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

use sash_files::chooser::{ChooserApp, wire};
use sash_ui::app::Runtime;
use smithay::{backend::input::KeyState, reexports::wayland_server::Resource};
use wayland_client::{Connection, Proxy};

use super::{
    client::TestClient,
    harness::{
        Harness, Remote,
        keys::{DOWN, ENTER},
    },
    sash_client::shell::sash_shell_v1::SashShellV1,
};
use crate::{file_chooser::MAX_CHOOSERS, layout::WindowId, trust::Role};

const KEY_A: u32 = 30;

fn privileged(harness: &mut Harness, role: Role) -> UnixStream {
    harness
        .server
        .state
        .privileged_connection_for_tests_as(role)
}

fn client(stream: UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

/// The dialog's window (the window of a client in the dialog role).
fn chooser_window(h: &Harness) -> Option<WindowId> {
    h.server
        .state
        .windows
        .all()
        .find(|m| {
            m.window
                .toplevel()
                .and_then(|t| t.wl_surface().client())
                .is_some_and(|c| crate::file_chooser::is_chooser(&c))
        })
        .map(|m| m.id)
}

fn on<T: Send + 'static>(server: &Remote, f: impl FnOnce(&mut Harness) -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().unwrap()
}

/// The dialog role sees the settings and blur; no shell protocol, layer-shell, window
/// list, capture, session lock or any app's relay. A guessed bind of the shell's
/// protocol or the window list fails and disconnects only that client.
#[test]
fn the_dialog_role_sees_only_the_settings_and_blur() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let shell = privileged(&mut harness, Role::Shell);
    let choosers: Vec<UnixStream> = (0..3)
        .map(|_| privileged(&mut harness, Role::FileChooser))
        .collect();
    harness.run_with_remote(move |_server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let mut choosers = choosers.into_iter();
        let mut chooser = client(choosers.next().unwrap());
        chooser.roundtrip();
        let seen: Vec<&str> = chooser
            .events
            .globals
            .iter()
            .map(|(_, i)| i.as_str())
            .collect();
        for wanted in ["sash_settings_v1", "sash_blur_v1"] {
            assert!(seen.contains(&wanted), "{wanted}: {seen:?}");
        }
        // Exactly an ordinary client's globals and those two.
        let ordinary = TestClient::connect(&socket);
        let mut expected: Vec<&str> = ordinary
            .events
            .globals
            .iter()
            .map(|(_, i)| i.as_str())
            .chain(["sash_settings_v1", "sash_blur_v1"])
            .collect();
        expected.sort_unstable();
        expected.dedup();
        let mut got = seen.clone();
        got.sort_unstable();
        got.dedup();
        assert_eq!(got, expected, "the dialog role's globals");
        for refused in [
            "sash_shell_v1",
            "zwlr_layer_shell_v1",
            "ext_foreign_toplevel_list_v1",
            "ext_session_lock_manager_v1",
            "ext_image_copy_capture_manager_v1",
            "sash_files_v1",
            "sash_text_editor_v1",
            "sash_gallery_v1",
            "sash_software_v1",
            "sash_system_monitor_v1",
        ] {
            assert!(!seen.contains(&refused), "{refused}: {seen:?}");
        }
        let name_of = |interface: &str| {
            shell
                .events
                .globals
                .iter()
                .find(|(_, i)| i == interface)
                .map(|(n, _)| *n)
                .expect("the shell sees it")
        };
        // The shell's own protocol, bound by its real name and interface.
        let mut guesser = client(choosers.next().unwrap());
        guesser.roundtrip();
        let qh = guesser.qh();
        let registry = guesser.events.registry.clone().expect("registry");
        let _: SashShellV1 = registry.bind(name_of("sash_shell_v1"), 1, &qh, ());
        assert!(guesser.try_roundtrip().is_err(), "sash_shell_v1 was bound");
        // The window list.
        let mut guesser = client(choosers.next().unwrap());
        guesser.roundtrip();
        guesser.bind_guessed_stand_in(name_of("ext_foreign_toplevel_list_v1"));
        assert!(
            guesser.try_roundtrip().is_err(),
            "the window list was bound"
        );
        // The others carry on.
        chooser.roundtrip();
        shell.roundtrip();
    });
}

/// start_file_chooser hands the socket on as it came: bytes the shell wrote into its end
/// are all still there to read from the dialog's end (sash-wm read none). The dialog is
/// its own role (not one of Files' copies) and its X11 parent is kept. A descriptor
/// that is not a socket starts nothing; beyond MAX_CHOOSERS nothing starts and the
/// shell's end sees the end of the socket.
#[test]
fn start_file_chooser_hands_the_socket_on_unread_and_is_capped() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        assert!(shell.shell().version() >= 19);
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        ours.write_all(b"a request sash-wm never reads").unwrap();
        shell.shell().start_file_chooser(theirs.as_fd(), 0x1a0_0003);
        shell.roundtrip();
        drop(theirs);
        let (count, files, parent, passed) = on(&server, |h| {
            let state = &mut h.server.state;
            let pid = state
                .trust
                .running
                .iter()
                .find(|(_, r)| *r == Role::FileChooser)
                .map(|(p, _)| *p);
            (
                state.trust.instances(Role::FileChooser),
                state.trust.instances(Role::Files),
                pid.and_then(|p| state.file_chooser_parent_for_tests(p)),
                state.file_chooser.passed.pop(),
            )
        });
        assert_eq!((count, files), (1, 0), "a dialog, not a Files copy");
        // No X11 window has the keyboard: the X11 parent is not kept (owner,
        // 2026-12-18; an_x11_parent_is_kept_only_while_it_is_focused).
        assert_eq!(parent, None);
        let mut dialog = UnixStream::from(passed.expect("handed on"));
        dialog
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut got = vec![0u8; 29];
        dialog.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"a request sash-wm never reads");
        // Both ends talk directly.
        dialog.write_all(b"ok").unwrap();
        let mut back = [0u8; 2];
        ours.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ok");

        // Not a socket: nothing.
        let file = std::fs::File::open("/dev/null").unwrap();
        shell.shell().start_file_chooser(file.as_fd(), 0);
        shell.roundtrip();
        assert_eq!(
            on(&server, |h| h
                .server
                .state
                .trust
                .instances(Role::FileChooser)),
            1
        );

        // The cap; the refused one's shell end sees the end.
        let mut kept = Vec::new();
        for _ in 0..MAX_CHOOSERS + 2 {
            let (ours, theirs) = UnixStream::pair().unwrap();
            shell.shell().start_file_chooser(theirs.as_fd(), 0);
            kept.push(ours);
        }
        shell.roundtrip();
        let (count, held) = on(&server, |h| {
            let held = h.server.state.file_chooser.passed.len();
            (h.server.state.trust.instances(Role::FileChooser), held)
        });
        assert_eq!(count, MAX_CHOOSERS);
        assert_eq!(held, MAX_CHOOSERS - 1, "only the started ones were kept");
        let mut last = kept.pop().unwrap();
        last.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut byte = [0u8; 1];
        assert_eq!(last.read(&mut byte).unwrap(), 0, "refused: closed at once");
    });
}

/// The X11 parent the shell names is kept only when that X11 window is the focused
/// toplevel when the request arrives (owner, 2026-12-18); another X11 window, or a
/// Wayland window, focused: the dialog gets no parent. A real Xwayland (skipped, and
/// said so, where it is not installed); nothing is spawned (`fake_starts`).
#[test]
fn an_x11_parent_is_kept_only_while_it_is_focused() {
    use super::xwayland::{X, harness_with_xwayland, wait_for, x11_windows};
    use smithay::backend::input::ButtonState;
    let Some((mut harness, display)) =
        harness_with_xwayland("an_x11_parent_is_kept_only_while_it_is_focused")
    else {
        return;
    };
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let x = X::connect(&display);
        let first = x.window((0, 0, 300, 200), false);
        x.map(first);
        wait_for(&server, "the first window", |h| x11_windows(h).len() == 1);
        let second = x.window((0, 0, 300, 200), false);
        x.map(second);
        wait_for(&server, "the second window", |h| x11_windows(h).len() == 2);
        // A click gives the first window the keyboard.
        let first_id = on(&server, |h| {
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
        let start = |shell: &mut TestClient, xid: u32| {
            let (ours, theirs) = UnixStream::pair().unwrap();
            shell.shell().start_file_chooser(theirs.as_fd(), xid);
            shell.roundtrip();
            ours
        };
        // The unfocused one: no parent; the focused one: kept.
        let _a = start(&mut shell, second);
        let _b = start(&mut shell, first);
        let (parents, dialogs) = on(&server, |h| {
            (
                h.server.state.file_chooser_parents_for_tests(),
                h.server.state.trust.instances(Role::FileChooser),
            )
        });
        assert_eq!(dialogs, 2, "both dialogs start");
        assert_eq!(parents, vec![first], "only the focused window's id is kept");
        // A Wayland window takes the keyboard: no X11 window is a parent.
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        app.roundtrip();
        wait_for(&server, "the Wayland window", |h| {
            h.server
                .state
                .windows
                .all()
                .any(|m| m.mapped && !m.window.is_x11())
        });
        let wayland = on(&server, |h| {
            let id = h
                .server
                .state
                .windows
                .all()
                .find(|m| m.mapped && !m.window.is_x11())
                .map(|m| m.id)
                .expect("the Wayland window");
            let r = h.rect_of(id.0).expect("tile");
            h.pointer_to((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
            h.button(0x110, ButtonState::Pressed);
            h.button(0x110, ButtonState::Released);
            id
        });
        wait_for(&server, "the keyboard on the Wayland window", move |h| {
            h.keyboard_focus() == Some(wayland.0)
        });
        let _c = start(&mut shell, first);
        let parents = on(&server, |h| h.server.state.file_chooser_parents_for_tests());
        assert_eq!(parents, vec![first], "nothing new kept");
    });
}

/// While the session is locked (asked for, or confirmed) no dialog starts: the socket is
/// closed at once, so the shell's worker sees the end.
#[test]
fn no_dialog_starts_while_locked() {
    let mut harness = Harness::new();
    harness.server.state.trust.fake_starts = true;
    let shell = privileged(&mut harness, Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(shell);
        shell.roundtrip();
        let _lock = shell.lock();
        shell.roundtrip();
        assert!(on(&server, |h| h.server.state.session_lock.active()));
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        shell.shell().start_file_chooser(theirs.as_fd(), 0);
        shell.roundtrip();
        drop(theirs);
        let (count, held) = on(&server, |h| {
            (
                h.server.state.trust.instances(Role::FileChooser),
                h.server.state.file_chooser.passed.len(),
            )
        });
        assert_eq!((count, held), (0, 0), "nothing started while locked");
        ours.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut byte = [0u8; 1];
        assert_eq!(ours.read(&mut byte).unwrap(), 0, "refused: closed at once");
    });
}

/// A dialog window with no parent floats centred on the output, even in the tiled
/// default mode.
#[test]
fn a_dialog_window_without_a_parent_floats_centred() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let chooser = privileged(&mut harness, Role::FileChooser);
    harness.run_with_remote(move |server| {
        let mut app = TestClient::connect(&socket);
        let _w = app.map_window();
        app.roundtrip();
        let mut chooser = client(chooser);
        let _d = chooser.map_window();
        chooser.roundtrip();
        let (forced, rect) = on(&server, |h| {
            let id = chooser_window(h).expect("the dialog's window");
            let layout = &h.server.state.windows.layout;
            (layout.is_forced(id), layout.rect_of(id))
        });
        assert!(forced, "always floating");
        let r = rect.expect("placed");
        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
        assert!(
            (cx - 800).abs() <= 2 && (cy - 500).abs() <= 2,
            "centred: {r:?}"
        );
    });
}

/// A dialog that imports the asking window's handle is its dialog (centred over it);
/// when the export goes (the parent closed), the dialog stays floating.
#[test]
fn an_imported_parent_and_a_parent_that_goes() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let chooser = privileged(&mut harness, Role::FileChooser);
    harness.run_with_remote(move |server| {
        let mut app = TestClient::connect(&socket);
        let parent = app.map_window();
        let (exported, handle) = app.export(&parent);
        let mut chooser = client(chooser);
        let dialog = chooser.create_window_without_commit();
        let imported = chooser.import(&handle);
        imported.set_parent_of(&dialog.surface);
        dialog.surface.commit();
        let seen = chooser.events.configures;
        chooser.dispatch_until("initial configure", |e| e.configures > seen);
        chooser.ack_and_commit(&dialog);
        let parent_surface = parent.surface.id().protocol_id();
        let (forced, parent_of, is_parent) = on(&server, move |h| {
            let id = chooser_window(h).expect("the dialog's window");
            let layout = &h.server.state.windows.layout;
            let p = layout.parent_of(id);
            let is_parent = p
                .and_then(|p| h.server.state.windows.by_id(p))
                .and_then(|m| {
                    m.window
                        .toplevel()
                        .map(|t| t.wl_surface().id().protocol_id())
                })
                == Some(parent_surface);
            (layout.is_forced(id), p, is_parent)
        });
        assert!(
            forced && parent_of.is_some() && is_parent,
            "a dialog of the app's window"
        );
        exported.destroy();
        app.roundtrip();
        chooser.roundtrip();
        let forced = on(&server, |h| {
            let id = chooser_window(h).expect("the dialog's window");
            h.server.state.windows.layout.is_forced(id)
        });
        assert!(forced, "still floating without its parent");
    });
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pump(rt: &mut Runtime<ChooserApp>, what: &str, done: impl Fn(&mut Runtime<ChooserApp>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        if !rt.dispatch(Some(Duration::from_millis(5))).expect("dialog") {
            break;
        }
    }
}

fn settle(rt: &mut Runtime<ChooserApp>) {
    for _ in 0..20 {
        if !rt.dispatch(Some(Duration::from_millis(5))).expect("dialog") {
            return;
        }
    }
}

/// The real dialog (Files' chooser) in the dialog role: with the app's handle it opens
/// as the app's dialog; typing into the app right before it maps does not keep it
/// unfocused when it has the shell's token; Down and Enter choose the file and the
/// answer is its file:// URI. Without a token, after typing, it maps unfocused.
#[test]
fn the_real_dialog_is_parented_and_takes_focus_only_with_a_token() {
    let scratch =
        Scratch(std::env::temp_dir().join(format!("sash-wm-chooser-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&scratch.0);
    let folder = scratch.0.join("Documents");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("Notes 1.txt"), b"notes").unwrap();
    for with_token in [true, false] {
        let mut harness = Harness::new();
        harness.server.state.set_layout_area((1600, 1000).into());
        // A long guard, so the run's timing cannot decide it.
        harness.server.state.focus.typing_guard = Duration::from_secs(60);
        let socket = harness.socket_path();
        let shell = privileged(&mut harness, Role::Shell);
        let stream = privileged(&mut harness, Role::FileChooser);
        let folder = folder.clone();
        harness.run_with_remote(move |server| {
            let mut shell = client(shell);
            shell.roundtrip();
            let mut app = TestClient::connect(&socket);
            let parent = app.map_window();
            let (_exported, handle) = app.export(&parent);
            app.roundtrip();
            let token = with_token.then(|| shell.activation_token(None));
            // Typing into the app (it has the keyboard).
            server.on_server(|h| {
                h.key(KEY_A, KeyState::Pressed);
                h.key(KEY_A, KeyState::Released);
            });
            let ask = wire::Ask {
                title: "Open a file".into(),
                modal: true,
                current_folder: Some(folder.as_os_str().as_encoded_bytes().to_vec()),
                parent: Some(handle),
                token,
                ..wire::Ask::default()
            };
            let mut rt = Runtime::connect(stream, ChooserApp::new(ask, None, None), |a, ctl| {
                a.start(ctl)
            })
            .expect("the dialog");
            pump(&mut rt, "the window", |rt| rt.size(1).is_some());
            settle(&mut rt);
            app.roundtrip();
            let (dialog, parent_id, focused) = on(&server, |h| {
                let id = chooser_window(h).expect("the dialog's window");
                let layout = &h.server.state.windows.layout;
                (id, layout.parent_of(id), layout.focused())
            });
            assert!(parent_id.is_some(), "a dialog of the app's window");
            if !with_token {
                assert_ne!(
                    focused,
                    Some(dialog),
                    "no token: mapped unfocused after typing"
                );
                return;
            }
            assert_eq!(focused, Some(dialog), "the shell's token gives it focus");
            // The folder is read off the UI thread: wait for it.
            pump(&mut rt, "the folder read", |rt| !rt.app().loading());
            assert_eq!(rt.app().names(), vec!["Notes 1.txt".to_owned()]);
            for key in [DOWN, ENTER] {
                server.on_server(move |h| {
                    h.key(key, KeyState::Pressed);
                    h.key(key, KeyState::Released);
                });
                settle(&mut rt);
            }
            let want = sash_files::uri::to_uri(&folder.join("Notes 1.txt"));
            match &rt.app().answered {
                Some(wire::Answer::Chosen { uris, .. }) => assert_eq!(uris, &vec![want]),
                other => panic!("no file chosen: {other:?}"),
            }
        });
    }
}

/// The real start path (CLOEXEC cleared, the number in SASH_FILE_CHOOSER_FD beside
/// WAYLAND_SOCKET, sash-wm's copy closed) with this test binary standing in for Files:
/// the stand-in takes the socket as the dialog does (sash_files::chooser::take_socket),
/// reads what the shell wrote, answers on it, and its Wayland connection is the dialog
/// role's.
#[test]
fn the_real_start_hands_the_socket_to_the_dialog() {
    let dir =
        Scratch(std::env::temp_dir().join(format!("sash-wm-chooser-spawn-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(&dir.0).unwrap();
    let out = dir.0.join("globals");
    let mut harness = Harness::new();
    // A process start can be slow in a full parallel run (as in tests::trust).
    harness.timeout = Duration::from_secs(90);
    let (mut ours, theirs) = UnixStream::pair().unwrap();
    ours.write_all(b"ping").unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([
            "--exact",
            "tests::file_chooser::dialog_stand_in_process",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
            "-q",
        ])
        .env("SASH_CHOOSER_STAND_IN_OUT", &out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    harness
        .server
        .state
        .spawn_file_chooser(command, theirs.into(), 0);
    harness.run_with_remote(move |_server| {
        ours.set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let mut back = [0u8; 4];
        ours.read_exact(&mut back).expect("the dialog answered");
        assert_eq!(&back, b"pong");
        let deadline = Instant::now() + Duration::from_secs(60);
        let list = loop {
            if let Ok(text) = std::fs::read_to_string(&out)
                && text.ends_with("end\n")
            {
                break text;
            }
            assert!(Instant::now() < deadline, "the stand-in wrote nothing");
            std::thread::sleep(Duration::from_millis(20));
        };
        let lines: Vec<&str> = list.lines().collect();
        assert!(lines.contains(&"sash_settings_v1"), "{lines:?}");
        assert!(!lines.contains(&"sash_shell_v1"), "{lines:?}");
    });
}

/// The stand-in dialog, run as its own process by the test above (ignored otherwise).
#[test]
#[ignore = "a helper process the file dialog test starts"]
fn dialog_stand_in_process() {
    let Some(out) = std::env::var_os("SASH_CHOOSER_STAND_IN_OUT") else {
        return;
    };
    let mut socket = sash_files::chooser::take_socket().expect("the socket");
    let mut got = [0u8; 4];
    socket.read_exact(&mut got).expect("read");
    assert_eq!(&got, b"ping");
    socket.write_all(b"pong").expect("write");
    assert!(std::env::var_os("WAYLAND_SOCKET").is_some(), "privileged");
    let client = TestClient::from_connection(Connection::connect_to_env().expect("socket"));
    let mut text = String::new();
    for (_, interface) in &client.events.globals {
        text.push_str(interface);
        text.push('\n');
    }
    text.push_str("end\n");
    std::fs::write(out, text).expect("write");
}
