// SPDX-License-Identifier: Apache-2.0

//! Debug recording end to end (feature `debug-record`): what a bundle contains after
//! real input on the headless harness (modifier Alt).

use std::{fs, path::Path, time::Instant};

use smithay::backend::input::KeyState;

use super::{client::TestClient, harness::Harness};
use crate::record::{self, Config, Recorder};

/// Evdev codes.
const KEY_H: u32 = 35;
const KEY_U: u32 = 22;
const KEY_N: u32 = 49;
const KEY_T: u32 = 20;
const KEY_E: u32 = 18;
const KEY_R: u32 = 19;
const KEY_2: u32 = 3;
const KEY_ENTER: u32 = 28;
const KEY_F11: u32 = 87;
const KEY_ALT: u32 = 56;
const KEY_F: u32 = 33;

fn files_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn type_keys(h: &mut Harness, keys: &[u32]) {
    for &key in keys {
        h.key(key, KeyState::Pressed);
        h.key(key, KeyState::Released);
    }
}

/// "hunter2" typed into a focused window, then mod+F11: the bundle has the key
/// events, but no file contains the text, nor any of its letters as a key name.
#[test]
fn a_typed_password_never_reaches_a_bundle() {
    // Not named after the password: the directory's name is in the log.
    let dir = record::tests::scratch_dir("typed-password");
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let bundle_dir = dir.clone();
    harness.run_with_remote(move |server| {
        server.on_server(move |h| {
            let config = Config {
                dir: bundle_dir,
                session: false,
                keys_full: false,
                screenshots_full: false,
            };
            h.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
        });
        let mut c = TestClient::connect(&socket);
        let w = c.map_window();
        server.on_server(|h| {
            // A layout operation: mod+F floats the window (a chord: recorded by name).
            h.chord(&[KEY_ALT, KEY_F]);
        });
        // The client answers the configure with a commit.
        c.roundtrip();
        c.ack_and_commit(&w);
        c.roundtrip();
        server.on_server(|h| {
            type_keys(
                h,
                &[KEY_H, KEY_U, KEY_N, KEY_T, KEY_E, KEY_R, KEY_2, KEY_ENTER],
            );
            // mod+F11 marks the bug; the bundle is written right away here (no frame
            // comes in the headless harness, which has no renderer).
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
        c.roundtrip();
        // The client got the typed keys, but neither F11 nor its release.
        assert_eq!(
            c.events.keys_pressed,
            vec![
                KEY_ALT, KEY_H, KEY_U, KEY_N, KEY_T, KEY_E, KEY_R, KEY_2, KEY_ENTER, KEY_ALT
            ],
            "mod+F and mod+F11 are not delivered"
        );
    });

    let bundles: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("bundle-")
        })
        .collect();
    assert_eq!(bundles.len(), 1, "one bundle");
    let mut files = Vec::new();
    files_under(&bundles[0], &mut files);
    let mut all = String::new();
    for file in &files {
        all.push_str(&String::from_utf8_lossy(&fs::read(file).unwrap()));
    }
    assert!(!all.contains("hunter2"), "the password is in the bundle");
    for letter in ["h", "u", "n", "t", "e", "r", "2"] {
        assert!(
            !all.contains(&format!(r#""key":"{letter}""#)),
            "key {letter} recorded by name"
        );
    }
    // The pictures: window outlines only. Every pixel of every screenshot is one of
    // the outline palette's colours, so nothing a client drew (or showed as text) is
    // in them.
    let pictures: Vec<_> = files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "png"))
        .collect();
    assert!(!pictures.is_empty(), "the hotkey takes a screenshot");
    for picture in &pictures {
        let decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(picture).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        for px in pixels[..info.buffer_size()].chunks(4) {
            assert!(
                record::outline::PALETTE.contains(&[px[0], px[1], px[2], px[3]]),
                "{} has a colour outside the outline palette: {px:?}",
                picture.display()
            );
        }
    }
    let events = fs::read_to_string(bundles[0].join("events.jsonl")).unwrap();
    let printable = events.matches(r#""key":"printable""#).count();
    assert_eq!(printable, 14, "7 presses and 7 releases, as \"printable\"");
    assert!(
        events.contains(r#""key":"Return""#),
        "non-printing keys by name"
    );
    assert!(events.contains(r#""key":"F11""#) && events.contains(r#""kind":"mark""#));
    assert!(
        events.contains(r#""kind":"layout","op":"keybind ToggleFloating""#),
        "the layout operation with its cause"
    );
    assert!(events.contains(r#""key":"f""#), "a chord by name");
    assert!(events.contains(r#""kind":"keybind","action":"ToggleFloating""#));
    assert!(events.contains(r#""kind":"configure""#) && events.contains(r#""kind":"commit""#));
    assert!(
        events.contains(r#""kind":"focus","from":null,"to":1"#),
        "{events}"
    );
    assert!(events.contains(r#""kind":"layout","op":"open window""#));
    assert!(events.contains(r#""kind":"map","window":1"#));
    let state = fs::read_to_string(bundles[0].join("state.json")).unwrap();
    assert!(
        state.contains(r#""tree":"#) && state.contains(r#""focus":1"#),
        "{state}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Without SASH_DEBUG_RECORD nothing is recorded and mod+F11 is an ordinary key.
#[test]
fn without_the_variable_nothing_records() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let _w = c.map_window();
        server.on_server(|h| {
            assert!(h.server.state.recorder.is_none());
            h.chord(&[KEY_ALT, KEY_F11]);
        });
        c.roundtrip();
        assert_eq!(c.events.keys_pressed, vec![KEY_ALT, KEY_F11]);
    });
}

/// The frame requests caused by pointer motion are counted (merged ones once).
#[test]
fn pointer_frame_requests_are_counted() {
    let dir = record::tests::scratch_dir("pointer-frames");
    let mut harness = Harness::new();
    let config = Config {
        dir: dir.clone(),
        session: false,
        keys_full: false,
        screenshots_full: false,
    };
    harness.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
    harness.server.state.draws_named_cursor = true;
    for _ in 0..5 {
        harness.step();
    }
    let requests = |h: &Harness| {
        let r = h.server.state.recorder.as_ref().unwrap();
        r.counters.pointer_frame_requests.get()
    };
    assert_eq!(requests(&harness), 0, "no motion, no request");
    for i in 0..50 {
        harness.pointer_to(100.0 + i as f64, 100.0);
    }
    assert_eq!(requests(&harness), 1, "merged until the frame starts");
    harness.step();
    harness.pointer_to(300.0, 300.0);
    assert_eq!(requests(&harness), 2);
    let _ = fs::remove_dir_all(&dir);
}

/// mod+F11 when the bundle cannot be written (the directory went away): nothing
/// panics, the failure is logged, and the next press works once the directory is back.
#[test]
fn a_bundle_that_cannot_be_written_is_reported_and_the_hotkey_still_works() {
    let dir = record::tests::scratch_dir("unwritable");
    let mut harness = Harness::new();
    let config = Config {
        dir: dir.clone(),
        session: false,
        keys_full: false,
        screenshots_full: false,
    };
    harness.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
    fs::remove_dir_all(&dir).unwrap();
    harness.chord(&[KEY_ALT, KEY_F11]);
    record::flush_bundle(&mut harness.server.state);
    assert!(!dir.exists(), "nothing written");
    record::prepare_dir(&dir).unwrap();
    harness.chord(&[KEY_ALT, KEY_F11]);
    record::flush_bundle(&mut harness.server.state);
    let bundles = fs::read_dir(&dir).unwrap().count();
    assert_eq!(bundles, 1, "the next press writes a bundle");
    let _ = fs::remove_dir_all(&dir);
}

/// Clipboard and drag-and-drop data never reach a bundle (owner, M10): a marker in a
/// copied payload and in a MIME type name, copied, pasted, dragged and dropped with
/// every log line captured at trace level, is in no bundle file (events, state, log,
/// screenshots); the recorder still saw that a selection and a drop happened.
#[test]
fn clipboard_and_drag_data_never_reach_a_bundle() {
    use std::io::Read;

    use smithay::backend::input::ButtonState;
    use wayland_client::protocol::wl_data_device_manager::DndAction;

    use crate::seat::BTN_LEFT;

    const MIME: &str = "x-sash/MIME-MARKER-91c4";
    const PAYLOAD: &[u8] = b"PAYLOAD-MARKER-91c4";
    const KEPT_TEXT: &[u8] = b"KEPT-TEXT-MARKER-91c4";
    const KEPT_IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nKEPT-IMAGE-MARKER-91c4";
    // One global subscriber for the test binary (a thread-local one misses callsites
    // other tests hit first); in tests it writes only to the recording thread's log.
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("clipboard-marker");
    let mut harness = Harness::new();
    let config = Config {
        dir: dir.clone(),
        session: false,
        keys_full: false,
        screenshots_full: false,
    };
    harness.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        c1.data_device();
        let w1 = c1.map_window();
        c1.copy(&[MIME, "text/plain"], PAYLOAD.to_vec());
        let mut c2 = TestClient::connect(&socket);
        c2.data_device();
        let _w2 = c2.map_window();
        // Paste in c2 (focused).
        let offer = c2.events.data.selection_offer().unwrap();
        let mut reader = c2.receive(&offer, MIME);
        c2.roundtrip();
        c1.roundtrip();
        let mut got = Vec::new();
        reader.read_to_end(&mut got).unwrap();
        assert_eq!(got, PAYLOAD);
        // Drag from c1 to c2 and drop.
        server.on_server(|h| {
            h.pointer_to(100.0, 100.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
        });
        c1.roundtrip();
        let serial = c1.events.button_serial.unwrap();
        let source = c1.new_source(&[MIME], PAYLOAD.to_vec(), Some(DndAction::Copy));
        c1.start_drag(Some(&source), &w1.surface, None, serial);
        server.on_server(|h| h.pointer_to(600.0, 300.0));
        c2.roundtrip();
        let drag = c2.events.data.drag_offer().unwrap();
        drag.accept(0, Some(MIME.into()));
        drag.set_actions(DndAction::Copy, DndAction::Copy);
        c2.roundtrip();
        server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
        c2.roundtrip();
        let mut reader = c2.receive(&drag, MIME);
        c2.roundtrip();
        c1.roundtrip();
        let mut got = Vec::new();
        reader.read_to_end(&mut got).unwrap();
        assert_eq!(got, PAYLOAD);
        drag.finish();
        c2.roundtrip();
        c1.join_writers();
        // The clipboard keeper (owner, 2026-12-20): a text and an image with markers,
        // kept, their app quits, pasted from sash-wm's copy.
        for (mime, payload) in [
            ("text/plain;charset=utf-8", KEPT_TEXT),
            ("image/png", KEPT_IMAGE),
        ] {
            let mut c3 = TestClient::connect(&socket);
            c3.data_device();
            let _w3 = c3.map_window();
            c3.roundtrip();
            c3.copy(&[mime], payload.to_vec());
            server.on_server(|h| {
                h.run_until("the copy kept", |h| {
                    !h.server.state.clipboard.keeper.reading()
                });
            });
            c3.join_writers();
            drop(c3);
            server.on_server(|h| {
                h.run_until("the kept copy as the selection", |h| {
                    h.server.state.clipboard.has_kept_selection()
                });
            });
            // A new window (focused when it maps) pastes.
            let mut c4 = TestClient::connect(&socket);
            c4.data_device();
            let _w4 = c4.map_window();
            c4.roundtrip();
            let offer = c4.events.data.selection_offer().expect("the kept copy");
            let mut reader = c4.receive(&offer, mime);
            let mut got = Vec::new();
            reader.read_to_end(&mut got).unwrap();
            assert_eq!(got, payload, "pasted from the kept copy");
        }
        server.on_server(|h| {
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(files.iter().any(|f| f.ends_with("log.txt")));
    assert!(
        files
            .iter()
            .any(|f| f.extension().is_some_and(|e| e == "png"))
    );
    let mut events = String::new();
    for file in &files {
        let bytes = fs::read(file).unwrap();
        for marker in [&b"MARKER-91c4"[..], b"x-sash/", b"text/plain"] {
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker),
                "{} contains {:?}",
                file.display(),
                String::from_utf8_lossy(marker)
            );
        }
        if file.ends_with("events.jsonl") {
            events = String::from_utf8_lossy(&bytes).into_owned();
        }
        if file.ends_with("log.txt") {
            let log = String::from_utf8_lossy(&bytes);
            assert!(log.contains("debug hotkey"), "the log was captured");
        }
    }
    for kind in ["selection_set", "dnd_start", "dnd_drop", "selection_kept"] {
        assert!(
            events.contains(&format!(r#""kind":"{kind}""#)),
            "{kind} recorded"
        );
    }
    // The keeper's events carry a reason word and nothing else (no type, size or bytes).
    for line in events
        .lines()
        .filter(|l| l.contains("selection_kept") || l.contains("selection_not_kept"))
    {
        let rest = line
            .split(',')
            .filter(|f| !f.contains("\"t_us\"") && !f.contains("\"kind\""))
            .collect::<Vec<_>>();
        assert_eq!(rest.len(), 1, "one field besides time and kind: {line}");
        assert!(rest[0].starts_with(r#""reason":""#), "{line}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Window titles and app ids are untrusted client text (owner, M14): none of it reaches
/// a bundle, its screenshots or the log, whatever the client sets and changes, also
/// while the title is drawn in a bar (owner, M15).
#[test]
fn titles_and_app_ids_never_reach_a_bundle() {
    const TITLE: &str = "TITLE-MARKER-7f3a";
    const APP_ID: &str = "APPID-MARKER-7f3a";
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("title-marker");
    let mut harness = Harness::new();
    let config = Config {
        dir: dir.clone(),
        session: false,
        keys_full: false,
        screenshots_full: false,
    };
    harness.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let w = c.create_window_without_commit();
        // Server-side decorations: the window gets a bar with its title when floating.
        let _decoration = c.decorate(&w, None);
        w.toplevel.set_title(TITLE.into());
        w.toplevel.set_app_id(APP_ID.into());
        w.surface.commit();
        let seen = c.events.configures;
        c.dispatch_until("configure", |e| e.configures > seen);
        c.ack_and_commit(&w);
        for i in 0..5 {
            w.toplevel.set_title(format!("{TITLE} {i}"));
            w.toplevel.set_app_id(format!("{APP_ID}.{i}"));
            w.surface.commit();
            c.roundtrip();
        }
        // A second window floats and snaps (layout changes take screenshots).
        let mut d = TestClient::connect(&socket);
        let w2 = d.create_window_without_commit();
        w2.toplevel.set_title(TITLE.into());
        w2.surface.commit();
        let seen = d.events.configures;
        d.dispatch_until("configure", |e| e.configures > seen);
        d.ack_and_commit(&w2);
        server.on_server(|h| {
            // Focus the titled window and float it: its bar shows the title.
            h.server.state.focus_window(crate::layout::WindowId(1));
            h.chord(&[KEY_ALT, KEY_F]);
            let drawn = h.server.state.titles.draws.get();
            h.run_until("the title drawn in the bar", |h| {
                h.server.state.request_redraw();
                h.server.state.titles.draws.get() > drawn
            });
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("log.txt")),
        "the log was written"
    );
    assert!(
        files
            .iter()
            .any(|f| f.extension().is_some_and(|e| e == "png")),
        "screenshots were written"
    );
    for file in &files {
        let bytes = fs::read(file).unwrap();
        for marker in [&b"MARKER-7f3a"[..], b"TITLE-", b"APPID-"] {
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker),
                "{} contains {:?}",
                file.display(),
                String::from_utf8_lossy(marker)
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Notifications are untrusted client text (CLAUDE.md, "Notifications"): the summary,
/// body, app name, action labels and keys reach no bundle, screenshot or log line,
/// while their banners show on the real shell's layer surfaces.
#[test]
fn notification_text_never_reaches_a_bundle() {
    use sash_shell::{
        apps::Apps,
        notifications::{Request, server::Notifications},
        shell::Shell,
    };
    use sash_ui::app::Runtime;
    use std::time::Duration;
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("notify-marker");
    let mut harness = Harness::new();
    let config = Config {
        dir: dir.clone(),
        session: false,
        keys_full: false,
        screenshots_full: false,
    };
    harness.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let (n, feed) = Notifications::for_tests();
        let shell = Shell::new(Apps::from_entries(Vec::new()), None).with_notifications(Some(n));
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        for i in 0..3 {
            feed.notify(
                0,
                Request {
                    // Each its own app: from one app they would pile on one toast.
                    app_name: format!("APP-NOTE-MARKER-5e2d {i}"),
                    app_icon: "ICON-NOTE-MARKER-5e2d".into(),
                    summary: format!("SUMMARY-NOTE-MARKER-5e2d {i}"),
                    body: "BODY-NOTE-MARKER-5e2d ".repeat(20),
                    actions: vec![
                        "KEY-NOTE-MARKER-5e2d".into(),
                        "LABEL-NOTE-MARKER-5e2d".into(),
                    ],
                    hints: Default::default(),
                    expire_timeout: 0,
                },
            );
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            rt.dispatch(Some(Duration::from_millis(2))).expect("shell");
            let mapped = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = mapped.clone();
            server.on_server(move |h| {
                h.step();
                let n = h
                    .server
                    .state
                    .layers
                    .entries
                    .iter()
                    .filter(|e| e.namespace == "notification" && e.mapped.is_some())
                    .count();
                seen.store(n, std::sync::atomic::Ordering::Relaxed);
            });
            if mapped.load(std::sync::atomic::Ordering::Relaxed) == 3 {
                break;
            }
            assert!(Instant::now() < deadline, "the banners mapped");
        }
        server.on_server(|h| {
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("log.txt")),
        "the log was written"
    );
    // The banners were recorded (as layer events with their namespace only).
    assert!(
        files.iter().any(|f| {
            let bytes = fs::read(f).unwrap();
            bytes.windows(12).any(|w| w == b"notification")
        }),
        "the banners' layer events are in the bundle"
    );
    for file in &files {
        let bytes = fs::read(file).unwrap();
        for marker in [&b"MARKER-5e2d"[..], b"NOTE-MARKER"] {
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker),
                "{} contains {:?}",
                file.display(),
                String::from_utf8_lossy(marker)
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Keys typed while the session is locked (a password) are not recorded at all, not
/// even as "printable" with a time; with full key names on, still nothing.
#[test]
fn keys_typed_while_locked_are_not_recorded() {
    let dir = record::tests::scratch_dir("locked-keys");
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let bundle_dir = dir.clone();
    harness.run_with_remote(move |server| {
        server.on_server(move |h| {
            let config = Config {
                dir: bundle_dir,
                session: false,
                keys_full: true,
                screenshots_full: false,
            };
            h.server.state.recorder = Some(Recorder::new(config, Instant::now()).unwrap());
        });
        let mut locker = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        server.on_server(|h| type_keys(h, &[KEY_H, KEY_U, KEY_N, KEY_T, KEY_E, KEY_R, KEY_2]));
        lock.unlock_and_destroy();
        locker.roundtrip();
        server.on_server(|h| {
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let bundle = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("bundle-")
        })
        .expect("a bundle");
    let events = fs::read_to_string(bundle.join("events.jsonl")).unwrap();
    assert!(
        events.contains(r#""kind":"session_lock""#),
        "the lock is recorded"
    );
    let keys: Vec<&str> = events
        .lines()
        .filter(|l| l.contains(r#""kind":"key""#))
        .collect();
    // The bundle is written at the F11 press: Alt and F11 pressed, nothing typed.
    assert_eq!(keys.len(), 2, "only mod+F11: {keys:?}");
    assert!(
        keys.iter().all(|l| l.contains("Alt") || l.contains("F11")),
        "{keys:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A path sent to the Text Editor through sash-wm (CLAUDE.md "Text Editor": never
/// opened, logged or recorded) reaches no bundle file or log line, waiting or relayed.
#[test]
fn text_editor_paths_never_reach_a_bundle() {
    use crate::trust::Role;
    use wayland_client::Connection;
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("editor-marker");
    let mut harness = Harness::new();
    harness.server.state.recorder = Some(
        Recorder::new(
            Config {
                dir: dir.clone(),
                session: false,
                keys_full: false,
                screenshots_full: false,
            },
            Instant::now(),
        )
        .unwrap(),
    );
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let editor = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::TextEditor);
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::TextEditor));
    harness.run_with_remote(move |server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(shell).expect("connection"));
        shell.roundtrip();
        let object = shell.events.text_editor.object.clone().expect("bound");
        object.open("/home/someone/PATH-EDITOR-MARKER-91c4/notes.md".into());
        object.open("relative/PATH-EDITOR-MARKER-91c4".into());
        shell.roundtrip();
        let mut editor =
            TestClient::from_connection(Connection::from_socket(editor).expect("connection"));
        editor.roundtrip();
        editor.roundtrip();
        object.open("/tmp/PATH-EDITOR-MARKER-91c4/b.txt".into());
        shell.roundtrip();
        editor.roundtrip();
        assert_eq!(editor.events.text_editor.got.len(), 2, "relayed");
        server.on_server(|h| {
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("log.txt")),
        "the log was written"
    );
    for file in &files {
        let bytes = fs::read(file).unwrap();
        let marker = b"EDITOR-MARKER";
        assert!(
            !bytes.windows(marker.len()).any(|w| w == marker),
            "{} contains the path",
            file.display()
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A folder sent to Files through sash-wm (sash_files_v1, owner 2026-12-16: never
/// opened, logged or recorded) reaches no bundle file or log line, waiting, refused or
/// relayed.
#[test]
fn files_paths_never_reach_a_bundle() {
    use crate::trust::Role;
    use wayland_client::Connection;
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("files-marker");
    let mut harness = Harness::new();
    harness.server.state.recorder = Some(
        Recorder::new(
            Config {
                dir: dir.clone(),
                session: false,
                keys_full: false,
                screenshots_full: false,
            },
            Instant::now(),
        )
        .unwrap(),
    );
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    let files = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Files);
    harness
        .server
        .state
        .trust
        .running
        .push((u32::MAX, Role::Files));
    harness.run_with_remote(move |server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(shell).expect("connection"));
        shell.roundtrip();
        let object = shell.events.files.object.clone().expect("bound");
        object.open("/home/someone/PATH-FILES-MARKER-91c4/Projects".into());
        object.open("relative/PATH-FILES-MARKER-91c4".into());
        shell.roundtrip();
        let mut files_client =
            TestClient::from_connection(Connection::from_socket(files).expect("connection"));
        files_client.roundtrip();
        files_client.roundtrip();
        object.open("/tmp/PATH-FILES-MARKER-91c4/c".into());
        shell.roundtrip();
        files_client.roundtrip();
        assert_eq!(files_client.events.files.got.len(), 2, "relayed");
        server.on_server(|h| {
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("log.txt")),
        "the log was written"
    );
    for file in &files {
        let bytes = fs::read(file).unwrap();
        let marker = b"FILES-MARKER";
        assert!(
            !bytes.windows(marker.len()).any(|w| w == marker),
            "{} contains the path",
            file.display()
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Lock screen presets carry a picture's path (owner, 2026-12-15): set, refused and
/// sent back to the shell, it reaches no bundle file or log line.
#[test]
fn lock_preset_paths_never_reach_a_bundle() {
    use crate::trust::Role;
    use wayland_client::Connection;
    static LOG: std::sync::Once = std::sync::Once::new();
    LOG.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("sash_wm=trace,smithay=debug")
            .with_writer(record::LogWriter::default)
            .try_init();
    });
    let dir = record::tests::scratch_dir("lock-preset-marker");
    let mut harness = Harness::new();
    harness.server.state.recorder = Some(
        Recorder::new(
            Config {
                dir: dir.clone(),
                session: false,
                keys_full: false,
                screenshots_full: false,
            },
            Instant::now(),
        )
        .unwrap(),
    );
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let mut app =
            TestClient::from_connection(Connection::from_socket(settings).expect("connection"));
        app.roundtrip();
        let object = app.events.settings.object.clone().expect("bound");
        object.set(
            "lock.preset.2".into(),
            "widgets=music:1:0|desktop=off|wallpaper=/home/a/PRESET-MARKER-91c4/x.png".into(),
        );
        // Refused (a relative path): the value is not in the refusal or the log either.
        object.set(
            "lock.preset.3".into(),
            "wallpaper=PRESET-MARKER-91c4.png".into(),
        );
        object.set("lock.preset".into(), "2".into());
        app.roundtrip();
        app.roundtrip();
        server.on_server(|h| {
            assert!(
                h.server.state.settings.values.lock_presets[1].contains("PRESET-MARKER"),
                "kept"
            );
            assert!(
                h.server.state.settings.values.lock_presets[2].is_empty(),
                "refused"
            );
            h.chord(&[KEY_ALT, KEY_F11]);
            record::flush_bundle(&mut h.server.state);
        });
    });
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("log.txt")),
        "the log was written"
    );
    for file in &files {
        let bytes = fs::read(file).unwrap();
        let marker = b"PRESET-MARKER";
        assert!(
            !bytes.windows(marker.len()).any(|w| w == marker),
            "{} contains the path",
            file.display()
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
