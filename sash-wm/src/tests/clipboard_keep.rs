// SPDX-License-Identifier: Apache-2.0

//! The clipboard keeper (data_device/keeper.rs; owner, 2026-12-20): a copy survives its
//! app quitting, within its rules (types, caps, deadlines, the rate, the lock), and the
//! event loop never waits on a source or a reader. Real clients on the headless
//! harness (output 800x600, modifier Alt).

use std::{
    io::{PipeReader, Read},
    rc::Weak,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use wayland_client::Proxy;

use super::{
    client::{TestClient, data::Serve},
    harness::{Harness, Remote},
};
use crate::data_device::keeper::{IMAGE_CAP, Kept, MAX_SERVES, PASSWORD_HINT, TEXT_CAP};

const TEXT: &str = "text/plain;charset=utf-8";

fn read_all(mut reader: PipeReader) -> Vec<u8> {
    let mut out = Vec::new();
    reader.read_to_end(&mut out).expect("read the pipe");
    out
}

/// Two windows with data devices; the second (the copier) focused.
fn two_clients(socket: &std::path::Path) -> (TestClient, TestClient) {
    let mut c1 = TestClient::connect(socket);
    c1.data_device();
    let _w1 = c1.map_window();
    let mut c2 = TestClient::connect(socket);
    c2.data_device();
    let _w2 = c2.map_window();
    c1.roundtrip();
    c2.roundtrip();
    (c1, c2)
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let _ = tx.send(f(h));
    });
    rx.recv().unwrap()
}

/// Steps the server until the copy in progress is kept (or the read ended without it).
fn wait_read_done(server: &Remote) -> bool {
    ask(server, |h| {
        h.run_until("the keeper's read", |h| {
            !h.server.state.clipboard.keeper.reading()
        });
        h.server.state.clipboard.keeper.standby().is_some()
    })
}

/// The copying client quits; the server has seen it go.
fn quit(server: &Remote, c: TestClient) {
    drop(c);
    server.on_server(|h| {
        h.run_until("the source gone", |h| {
            h.server.state.clipboard.wayland_selection().is_none()
        });
    });
}

/// Pastes `mime` from the current selection offer of `c` (served by sash-wm's copy).
fn paste_kept(c: &mut TestClient, mime: &str) -> Vec<u8> {
    c.roundtrip();
    let offer = c.events.data.selection_offer().expect("a selection offer");
    let reader = c.receive(&offer, mime);
    read_all(reader)
}

fn offered(c: &TestClient) -> Vec<String> {
    let offer = c.events.data.selection_offer().expect("a selection offer");
    c.events.data.offers[&offer.id()].mimes.clone()
}

/// Times server steps (each `h.step()`) until `done` holds.
fn timed_until(
    server: &Remote,
    steps: &Arc<Mutex<Vec<Duration>>>,
    done: impl Fn(&mut Harness) -> bool + Send + Sync + 'static,
) {
    let done = Arc::new(done);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < deadline, "timed out");
        let steps = steps.clone();
        let done = done.clone();
        if ask(server, move |h| {
            let t = Instant::now();
            h.step();
            steps.lock().unwrap().push(t.elapsed());
            done(h)
        }) {
            return;
        }
    }
}

fn report(what: &str, steps: &Arc<Mutex<Vec<Duration>>>) -> Duration {
    let mut steps = steps.lock().unwrap().clone();
    steps.sort();
    let max = *steps.last().unwrap();
    let p50 = steps[steps.len() / 2];
    let p99 = steps[(steps.len() * 99 / 100).min(steps.len() - 1)];
    println!(
        "{what}: {} event loop iterations, p50 {p50:?}, p99 {p99:?}, max {max:?}",
        steps.len()
    );
    max
}

/// Copy text, the copying app quits, another app pastes the same bytes under both text
/// names the source offered (rich text is not kept).
#[test]
fn copied_text_survives_its_app_quitting() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        c2.copy(&["text/html", TEXT, "text/plain"], b"kept words".to_vec());
        assert!(wait_read_done(&server), "kept");
        c2.join_writers();
        quit(&server, c2);
        assert!(ask(&server, |h| h
            .server
            .state
            .clipboard
            .has_kept_selection()));
        c1.roundtrip();
        assert_eq!(offered(&c1), [TEXT, "text/plain"], "only the text names");
        assert_eq!(paste_kept(&mut c1, TEXT), b"kept words");
        assert_eq!(paste_kept(&mut c1, "text/plain"), b"kept words");
        // A name it is not offered under reads nothing.
        assert!(paste_kept(&mut c1, "text/html").is_empty());
    });
}

/// An image-only copy is kept as its one image type; a copy with text and an image
/// keeps the text only.
#[test]
fn an_image_is_kept_only_without_text() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        let picture: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
        c2.copy(&["image/tiff", "image/png", "image/jpeg"], picture.clone());
        assert!(wait_read_done(&server), "kept");
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        assert_eq!(offered(&c1), ["image/png"]);
        assert!(
            paste_kept(&mut c1, "image/png") == picture,
            "the same bytes"
        );

        let mut c3 = TestClient::connect(&socket);
        c3.data_device();
        let _w3 = c3.map_window();
        c3.roundtrip();
        c3.copy(&["image/png", "text/plain"], b"caption".to_vec());
        assert!(wait_read_done(&server), "kept");
        c3.join_writers();
        quit(&server, c3);
        c1.roundtrip();
        assert_eq!(offered(&c1), ["text/plain"]);
        assert_eq!(paste_kept(&mut c1, "text/plain"), b"caption");
    });
}

/// Never kept: a password-hinted copy, file lists and rich text alone. The source is
/// never asked (nothing read); the clipboard ends with the app, as before.
#[test]
fn hinted_copies_and_file_lists_are_never_kept() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        c1.data_device();
        let _w1 = c1.map_window();
        for mimes in [
            &[TEXT, "text/plain", PASSWORD_HINT][..],
            &["text/uri-list"],
            &["x-special/gnome-copied-files"],
            &["text/uri-list", "x-special/gnome-copied-files"],
            &["text/html"],
            &["image/svg+xml"],
        ] {
            let mut c = TestClient::connect(&socket);
            c.data_device();
            let _w = c.map_window();
            c.roundtrip();
            let before = ask(&server, |h| h.server.state.clipboard.keeper.reads_started);
            let source = c.copy(mimes, b"secret".to_vec());
            c.roundtrip();
            assert!(
                c.events.data.source(&source).sends.is_empty(),
                "{mimes:?}: never asked"
            );
            let after = ask(&server, |h| h.server.state.clipboard.keeper.reads_started);
            assert_eq!(before, after, "{mimes:?}: no read");
            quit(&server, c);
            c1.roundtrip();
            assert_eq!(
                c1.events.data.selection,
                Some(None),
                "{mimes:?}: ended with the app"
            );
            assert!(!ask(&server, |h| h
                .server
                .state
                .clipboard
                .has_kept_selection()));
        }
    });
}

/// Over the cap nothing is kept (never a cut copy); the source still serves its whole
/// copy while it lives; afterwards the clipboard ends with it. Exactly the cap is kept.
#[test]
fn a_copy_over_its_cap_is_not_kept() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        c2.copy(&[TEXT], vec![b'w'; TEXT_CAP + 1]);
        assert!(!wait_read_done(&server), "not kept");
        // The source still serves (c2 pastes its own copy).
        let offer = c2.events.data.selection_offer().unwrap();
        let reader = c2.receive(&offer, TEXT);
        c2.roundtrip();
        assert_eq!(
            read_all(reader).len(),
            TEXT_CAP + 1,
            "served whole by its source"
        );
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        assert_eq!(c1.events.data.selection, Some(None), "ended with the app");

        // Exactly the cap: kept.
        let mut c3 = TestClient::connect(&socket);
        c3.data_device();
        let _w3 = c3.map_window();
        c3.roundtrip();
        c3.copy(&[TEXT], vec![b'x'; TEXT_CAP]);
        assert!(wait_read_done(&server), "the cap itself is kept");
        c3.join_writers();
        quit(&server, c3);
        assert_eq!(paste_kept(&mut c1, TEXT).len(), TEXT_CAP);

        // An image over its cap, from a source writing forever: not kept.
        let mut c4 = TestClient::connect(&socket);
        c4.data_device();
        let _w4 = c4.map_window();
        c4.roundtrip();
        c4.copy_serving(&["image/png"], vec![7; 1024 * 1024], Serve::Endless);
        assert!(
            !wait_read_done(&server),
            "a source writing forever is cut at the cap"
        );
        c4.join_writers(); // its writer ends: the pipe was closed on it
        quit(&server, c4);
        c1.roundtrip();
        assert_eq!(c1.events.data.selection, Some(None));
    });
}

/// A 32 MiB image (the image cap) is read and later served while the event loop keeps
/// running: its iterations are timed during both.
#[test]
fn a_32_mib_copy_is_kept_and_served_without_blocking() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let reading = Arc::new(Mutex::new(Vec::new()));
    let serving = Arc::new(Mutex::new(Vec::new()));
    let (r, s) = (reading.clone(), serving.clone());
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        let picture: Vec<u8> = (0..IMAGE_CAP).map(|i| (i % 251) as u8).collect();
        let started = Instant::now();
        c2.copy(&["image/png"], picture.clone());
        timed_until(&server, &r, |h| !h.server.state.clipboard.keeper.reading());
        println!("32 MiB read by the keeper in {:?}", started.elapsed());
        assert!(ask(&server, |h| h
            .server
            .state
            .clipboard
            .keeper
            .standby()
            .is_some()));
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        let offer = c1.events.data.selection_offer().expect("the kept copy");
        let reader = c1.receive(&offer, "image/png");
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let started = Instant::now();
        let read = std::thread::spawn(move || {
            let out = read_all(reader);
            finished.store(true, Ordering::SeqCst);
            out
        });
        let flag = done.clone();
        timed_until(&server, &s, move |_| flag.load(Ordering::SeqCst));
        let out = read.join().unwrap();
        println!("32 MiB served by the keeper in {:?}", started.elapsed());
        assert!(out == picture, "served intact");
    });
    let max_read = report("during the 32 MiB read", &reading);
    let max_serve = report("during the 32 MiB serve", &serving);
    assert!(
        max_read < Duration::from_millis(50),
        "blocked: {max_read:?}"
    );
    assert!(
        max_serve < Duration::from_millis(50),
        "blocked: {max_serve:?}"
    );
}

/// A source that never writes, and one that writes a little and never closes, give up
/// their keeping at the deadline; the event loop is never held.
#[test]
fn a_source_that_never_writes_or_never_closes_is_given_up() {
    let mut harness = Harness::new();
    harness.server.state.clipboard.keeper.read_deadline = Duration::from_millis(300);
    let socket = harness.socket_path();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let timed = steps.clone();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        for payload in [Vec::new(), b"half a".to_vec()] {
            let started = Instant::now();
            c2.copy_serving(&[TEXT], payload, Serve::Hold);
            timed_until(&server, &timed, |h| {
                !h.server.state.clipboard.keeper.reading()
            });
            let took = started.elapsed();
            assert!(
                took >= Duration::from_millis(290),
                "ended by the deadline: {took:?}"
            );
            assert!(ask(&server, |h| h
                .server
                .state
                .clipboard
                .keeper
                .standby()
                .is_none()));
        }
        quit(&server, c2);
        c1.roundtrip();
        assert_eq!(c1.events.data.selection, Some(None), "nothing kept");
    });
    let max = report("while sources never wrote or never closed", &steps);
    assert!(max < Duration::from_millis(50), "blocked: {max:?}");
}

/// A source that dies in the middle of its copy keeps nothing (a partial copy is never
/// kept).
#[test]
fn a_source_dying_mid_copy_keeps_nothing() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        c2.copy_serving(&[TEXT], b"the first half".to_vec(), Serve::Hold);
        assert!(ask(&server, |h| h.server.state.clipboard.keeper.reading()));
        // The pipe stays open until the disconnect is seen: its end of file must not
        // pass for a complete copy (a pipe closing with its client is a race).
        let held = c2.events.data.take_held();
        quit(&server, c2);
        assert!(ask(&server, |h| !h.server.state.clipboard.keeper.reading()));
        drop(held);
        c1.roundtrip();
        assert_eq!(c1.events.data.selection, Some(None), "nothing kept");
    });
}

/// A new copy cancels the read in progress and drops the old copy (dropping zeroes it:
/// the buffer type's own test); a clear drops the kept copy too, and the kept copy
/// serving as the selection.
#[test]
fn replaced_and_cleared_copies_are_dropped() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        // A read in progress, cancelled by the next copy.
        c2.copy_serving(&[TEXT], b"slow".to_vec(), Serve::Hold);
        c2.copy(&[TEXT], b"first".to_vec());
        assert!(wait_read_done(&server));
        // Copied again: the first copy goes (Rc and Weak stay on the server thread).
        server.on_server(|h| {
            let kept = h.server.state.clipboard.keeper.standby().unwrap();
            assert_eq!(kept.buf.as_slice(), b"first");
            let weak = std::rc::Rc::downgrade(kept);
            THE_WEAK.with(|w| *w.borrow_mut() = Some(weak));
        });
        c2.copy(&[TEXT], b"second".to_vec());
        assert!(wait_read_done(&server));
        server.on_server(|h| {
            THE_WEAK.with(|w| {
                assert!(
                    w.borrow().as_ref().unwrap().upgrade().is_none(),
                    "dropped (zeroed)"
                );
            });
            let kept = h.server.state.clipboard.keeper.standby().unwrap();
            assert_eq!(kept.buf.as_slice(), b"second");
        });
        // A clear drops the standby.
        c2.clear_selection();
        server.on_server(|h| {
            assert!(h.server.state.clipboard.keeper.standby().is_none());
        });
        // Kept as the selection, then cleared by the focused client: gone.
        c2.copy(&[TEXT], b"third".to_vec());
        assert!(wait_read_done(&server));
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        assert!(ask(&server, |h| h
            .server
            .state
            .clipboard
            .has_kept_selection()));
        server.on_server(|h| {
            let (kept, _) = h.server.state.clipboard.kept_selection().unwrap();
            let weak = std::rc::Rc::downgrade(kept);
            THE_WEAK.with(|w| *w.borrow_mut() = Some(weak));
        });
        c1.clear_selection();
        server.on_server(|h| {
            assert!(!h.server.state.clipboard.has_kept_selection());
            THE_WEAK.with(|w| {
                assert!(
                    w.borrow().as_ref().unwrap().upgrade().is_none(),
                    "the kept copy was dropped (and so zeroed)"
                );
            });
        });
        assert_eq!(c1.events.data.selection, Some(None));
    });
}

thread_local! {
    static THE_WEAK: std::cell::RefCell<Option<Weak<Kept>>> = const { std::cell::RefCell::new(None) };
}

/// The rate: at most 16 copy-time reads a second per client (sash-wm's clock moved by
/// hand); a copy beyond it is not kept.
#[test]
fn copy_time_reads_are_rate_limited() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (_c1, mut c2) = two_clients(&socket);
        server.on_server(|h| h.server.state.clipboard.fake_now = Some(Duration::from_secs(10)));
        for i in 0..20u8 {
            c2.copy(&[TEXT], vec![i]);
        }
        let (started, refused) = ask(&server, |h| {
            let k = &h.server.state.clipboard.keeper;
            (k.reads_started, k.reads_refused)
        });
        assert_eq!((started, refused), (16, 4));
        // A second later reads start again.
        server.on_server(|h| h.server.state.clipboard.fake_now = Some(Duration::from_secs(11)));
        c2.copy(&[TEXT], b"later".to_vec());
        assert!(wait_read_done(&server));
        c2.join_writers();
    });
}

/// A client setting the selection as fast as it can (1000 copies) never stalls the
/// event loop, and at most 16 reads a second start.
#[test]
fn a_thousand_copies_a_second_do_not_stall_the_loop() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    let steps = Arc::new(Mutex::new(Vec::new()));
    let timed = steps.clone();
    harness.run_with_remote(move |server| {
        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let spam_socket = socket.clone();
        let started = Instant::now();
        let spammer = std::thread::spawn(move || {
            let mut c = TestClient::connect(&spam_socket);
            c.data_device();
            let _w = c.map_window();
            c.roundtrip();
            let begin = Instant::now();
            for i in 0..1000u32 {
                c.copy_no_wait(&[TEXT], i.to_le_bytes().to_vec());
                if i % 50 == 49 {
                    c.roundtrip();
                }
                // About 1000 a second.
                let due = begin + Duration::from_millis(u64::from(i + 1));
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            c.roundtrip();
            c.join_writers();
            finished.store(true, Ordering::SeqCst);
        });
        let flag = done.clone();
        timed_until(&server, &timed, move |_| flag.load(Ordering::SeqCst));
        spammer.join().unwrap();
        let secs = started.elapsed().as_secs_f64();
        let (reads, refused) = ask(&server, |h| {
            let k = &h.server.state.clipboard.keeper;
            (k.reads_started, k.reads_refused)
        });
        println!("1000 copies in {secs:.2} s: {reads} reads started, {refused} refused");
        assert!(
            reads as f64 <= 16.0 * (secs.ceil() + 1.0),
            "{reads} reads in {secs} s"
        );
        assert!(refused > 0);
    });
    let max = report("during 1000 copies a second", &steps);
    assert!(max < Duration::from_millis(50), "blocked: {max:?}");
}

/// The kept copy obeys the M10 reader limits: an unfocused client's offer reads
/// nothing; beyond MAX_SERVES readers at once the fd is closed at once; a reader that
/// never reads is cut at the serve deadline.
#[test]
fn the_kept_copy_keeps_the_reader_limits() {
    let mut harness = Harness::new();
    harness.server.state.clipboard.keeper.serve_deadline = Duration::from_millis(300);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        // Larger than a pipe: an unread reader keeps its serve busy.
        let big = vec![b'k'; 1024 * 1024];
        c2.copy(&[TEXT], big.clone());
        assert!(wait_read_done(&server));
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        let offer = c1.events.data.selection_offer().unwrap();
        let readers: Vec<PipeReader> = (0..MAX_SERVES).map(|_| c1.receive(&offer, TEXT)).collect();
        c1.roundtrip();
        assert_eq!(
            ask(&server, |h| h.server.state.clipboard.keeper.serves()),
            MAX_SERVES
        );
        let extra = c1.receive(&offer, TEXT);
        c1.roundtrip();
        assert!(
            read_all(extra).is_empty(),
            "beyond MAX_SERVES: end of file at once"
        );
        assert_eq!(
            ask(&server, |h| h.server.state.clipboard.keeper.serves_refused),
            1
        );
        // Nobody reads: cut at the deadline (the readers see a short copy).
        server.on_server(|h| {
            h.run_until("the serves cut", |h| {
                h.server.state.clipboard.keeper.serves() == 0
            });
        });
        for reader in readers {
            assert!(read_all(reader).len() < big.len(), "cut");
        }
        // A new client (focused) pastes; c1, now unfocused, reads nothing.
        let mut c3 = TestClient::connect(&socket);
        c3.data_device();
        let _w3 = c3.map_window();
        c3.roundtrip();
        assert_eq!(paste_kept(&mut c3, TEXT), big);
        let stale = c1.receive(&offer, TEXT);
        c1.roundtrip();
        assert!(read_all(stale).is_empty(), "no focus, nothing read");
    });
}

/// Locked: the kept copy stays but is offered to nobody; after unlocking the focused
/// client is offered it again.
#[test]
fn the_kept_copy_waits_out_the_lock() {
    use wayland_client::Connection;
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let (mut c1, mut c2) = two_clients(&socket);
        c2.copy(&[TEXT], b"locked away".to_vec());
        assert!(wait_read_done(&server));
        c2.join_writers();
        quit(&server, c2);
        c1.roundtrip();
        assert!(c1.events.data.selection_offer().is_some());
        let mut locker = TestClient::from_connection(Connection::from_socket(shell).unwrap());
        let _ = locker.data_device();
        locker.roundtrip();
        let lock = locker.lock();
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, 0xff10_2030);
        locker.roundtrip();
        c1.roundtrip();
        assert!(
            locker.events.data.selection_offer().is_none(),
            "the locker is offered nothing"
        );
        assert!(
            ask(&server, |h| h.server.state.clipboard.has_kept_selection()),
            "kept"
        );
        // c1's old offer reads nothing while locked.
        let offer = c1.events.data.selection_offer().unwrap();
        let reader = c1.receive(&offer, TEXT);
        c1.roundtrip();
        assert!(read_all(reader).is_empty(), "nothing read while locked");
        let before = c1.events.data.selection_events;
        lock.unlock_and_destroy();
        locker.roundtrip();
        c1.roundtrip();
        assert!(c1.events.data.selection_events > before, "offered again");
        assert_eq!(paste_kept(&mut c1, TEXT), b"locked away");
    });
}
