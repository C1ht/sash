// SPDX-License-Identifier: Apache-2.0

//! The terminal keybind (terminal.rs): Sash's own Terminal, and another terminal whenever
//! ours cannot be had. Nothing is spawned: `fake_starts` records the starts, and the other
//! terminal is recorded in `terminals_spawned`. No shell is connected in these tests: the
//! keybind needs none.
//!
//! And its window as a real process, sealed, with a fixed /bin/sh script for a shell
//! (sash-terminal/examples/measured.rs): never the user's.

use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ALT, ENTER},
    },
    trust::Scratch,
};
use crate::trust::{MAX_INSTANCES, Role};

fn ours(h: &Harness) -> usize {
    h.server.state.trust.instances(Role::Terminal)
}

fn others(h: &Harness) -> usize {
    h.server.state.terminals_spawned.borrow().len()
}

fn last_pid(h: &Harness) -> u32 {
    h.server.state.trust.running.last().expect("started").0
}

fn installed() -> Harness {
    let mut h = Harness::new();
    h.server.state.trust.fake_starts = true;
    h
}

/// Every press opens a Terminal, up to the cap; beyond it the other terminal, so the key
/// never does nothing.
#[test]
fn the_keybind_opens_a_terminal_each_time() {
    let mut h = installed();
    for n in 1..=MAX_INSTANCES {
        h.chord(&[ALT, ENTER]);
        assert_eq!((ours(&h), others(&h)), (n, 0));
    }
    h.chord(&[ALT, ENTER]);
    assert_eq!((ours(&h), others(&h)), (MAX_INSTANCES, 1));
}

/// Not installed (or not root's): the other terminal at once.
#[test]
fn a_missing_terminal_is_replaced_at_once() {
    let mut h = Harness::new();
    h.server.state.trust.none_installed = true;
    h.chord(&[ALT, ENTER]);
    assert_eq!((ours(&h), others(&h)), (0, 1));
}

/// It ends before a window shows, or with an error: the other terminal, once.
#[test]
fn a_terminal_that_fails_is_replaced_once() {
    for success in [true, false] {
        let mut h = installed();
        h.chord(&[ALT, ENTER]);
        let pid = last_pid(&h);
        h.server.state.terminal_ended(pid + 1, false);
        assert_eq!(others(&h), 0, "somebody else's end");
        h.server.state.terminal_ended(pid, success);
        assert_eq!(others(&h), 1);
        h.server.state.terminal_ended(pid, success);
        h.server.state.terminal_late(pid);
        assert_eq!(others(&h), 1, "once");
    }
}

/// It hangs without a window: the other terminal after the wait.
#[test]
fn a_terminal_that_shows_nothing_is_replaced_after_the_wait() {
    let mut h = installed();
    h.chord(&[ALT, ENTER]);
    let pid = last_pid(&h);
    h.server.state.terminal_late(pid);
    assert_eq!(others(&h), 1);
}

/// Its window showed: the wait ends nothing, and closing it starts nothing; only a crash
/// does.
#[test]
fn a_terminal_that_showed_is_not_replaced_when_it_is_closed() {
    for (success, want) in [(true, 0), (false, 1)] {
        let mut h = installed();
        let stream = h
            .server
            .state
            .privileged_connection_for_tests_as(Role::Terminal);
        h.chord(&[ALT, ENTER]);
        // Its client is this process.
        let pid = std::process::id();
        h.server.state.trust.terminals[0].become_for_tests(pid);
        h.run_with_remote(move |server| {
            let mut c =
                TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
            let _w = c.map_window();
            c.roundtrip();
            server.on_server(move |h| {
                h.server.state.terminal_late(pid);
                assert_eq!(others(h), 0, "its window shows");
                h.server.state.terminal_ended(pid, success);
                assert_eq!(others(h), want);
            });
        });
    }
}

/// Runs the window tiled on an output of `size` with `script` as its shell until it is idle;
/// what it wrote down.
fn real(size: (i32, i32), scale: f64, script: &str) -> String {
    let dir = Scratch::new();
    let mut h = Harness::new_with_outputs(&[("test", size, scale)]);
    h.timeout = std::time::Duration::from_secs(180);
    let (file, report) = (dir.file("script"), dir.file("home/report"));
    std::fs::write(&file, script).expect("the script");
    let mut command = super::sealed::terminal(&dir, &h);
    command.arg(&file).arg(&report);
    let spawned = h.server.state.spawn_privileged(command, Role::Terminal);
    spawned.expect("it starts");
    let mut shown = false;
    h.run_until("the window has shown and ended", |h| {
        shown |= h.mapped_windows() == 1;
        shown && h.server.state.trust.open == 0
    });
    std::fs::read_to_string(&report).expect("a report")
}

/// The real program shows its window, runs its shell in a terminal, draws what is printed
/// and then nothing at all.
#[test]
fn the_real_window_runs_a_shell_and_then_rests() {
    let said = real(
        (828, 572),
        1.0,
        "tty > tty; stty size > size; for i in 1 2 3 4 5 6 7 8 9; do echo $i; sleep 0.05; done; \
         exec sleep 600",
    );
    // A tile on this output is the size the window opens with, its row there too.
    assert!(said.starts_with("826x570 px, 100x30 cells"), "{said}");
}

/// By hand, in a release build: the numbers of docs/plan.md ("Terminal, step 1").
#[test]
#[ignore = "measures, by hand in a release build"]
fn the_real_window_measured() {
    /// Every cell another character and, every eighth, another colour, in turns.
    const EVERYTHING: &str = r#"
        sleep 0.5; set -- $(stty size); stty -echo
        awk -v l=$1 -v c=$2 'BEGIN { for (f = 0; f < 4; f++) { n = "f" f; printf "\033[H" > n
            for (y = 0; y < l; y++) { if (y) printf "\r\n" > n
                for (x = 0; x < c; x++) {
                    if (x % 8 == 0) printf "\033[3%dm", (x / 8 + y + f) % 7 + 1 > n
                    printf "%c", 33 + (x * 7 + y * 13 + f * 31) % 94 > n } } } }'
        i=0; while [ $i -lt 400 ]; do cat f$((i % 4)); i=$((i + 1)); sleep 0.012; done
        exec sleep 600"#;
    /// A few letters at a time on one line, as when typing.
    const TYPING: &str = r#"
        sleep 0.5; i=0
        while [ $i -lt 400 ]; do printf 'x %d ' $i; [ $((i % 9)) = 0 ] && printf '\r'
            i=$((i + 1)); sleep 0.01; done
        exec sleep 600"#;
    /// Lines run past, as a build prints them.
    const FLOOD: &str = r#"
        sleep 0.5; stty -echo
        awk 'BEGIN { for (i = 0; i < 400000; i++)
            printf "\033[32m   Compiling\033[0m something v0.%d.0 (/usr/src/something-%d)\n", i, i }'
        exec sleep 600"#;
    for (name, script) in [
        ("typing", TYPING),
        ("everything", EVERYTHING),
        ("flood", FLOOD),
    ] {
        for (size, scale) in [
            ((828, 572), 1.0),
            ((2560, 1440), 1.0),
            ((2560, 1440), 2.0),
            ((5120, 1440), 1.0),
        ] {
            println!(
                "{name}, scale {scale}: {}",
                real(size, scale, script).trim()
            );
        }
    }
}
