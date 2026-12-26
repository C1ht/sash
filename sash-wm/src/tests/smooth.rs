// SPDX-License-Identifier: Apache-2.0

//! "Keep the desktop smooth" in sash-wm (owner, 2026-12-23): who may turn the switch, and
//! which of the programs sash-wm starts wait for a control group of their own
//! (sash_shell_v1 version 28; launch.rs). Nothing here touches a control group.

use std::{
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use wayland_client::Connection;

use super::{
    client::TestClient,
    harness::{Harness, Remote},
};
use crate::trust::Role;

fn client(stream: std::os::unix::net::UnixStream) -> TestClient {
    TestClient::from_connection(Connection::from_socket(stream).expect("connection"))
}

#[test]
fn only_settings_turns_the_switch() {
    const INVALID: u32 = 1;
    const READ_ONLY: u32 = 2;
    let key = "session.keep_smooth";
    let dir = std::env::temp_dir().join(format!("sash-smooth-test-{}", std::process::id()));
    let path = dir.join("sash/settings");
    let mut harness = Harness::new();
    harness.server.state.settings.path = Some(path.clone());
    let streams = [Role::Shell, Role::Settings, Role::Software]
        .map(|r| harness.server.state.privileged_connection_for_tests_as(r));
    harness.run_with_remote(move |_server| {
        let [mut shell, mut settings, mut software] = streams.map(client);
        for c in [&mut shell, &mut settings, &mut software] {
            c.roundtrip();
            assert_eq!(c.events.settings.values[key], "on", "on at first");
        }
        for c in [&mut shell, &mut software] {
            let object = c.events.settings.object.clone().unwrap();
            object.set(key.into(), "off".into());
            c.roundtrip();
            assert_eq!(c.events.settings.refused, [(key.to_owned(), READ_ONLY)]);
        }
        let object = settings.events.settings.object.clone().unwrap();
        object.set(key.into(), "sometimes".into());
        object.set(key.into(), "off".into());
        settings.roundtrip();
        shell.roundtrip();
        assert_eq!(
            settings.events.settings.refused,
            [(key.to_owned(), INVALID)]
        );
        assert_eq!(shell.events.settings.values[key], "off");
        let kept = std::fs::read_to_string(&path).expect("the state file");
        assert!(kept.contains("session.keep_smooth=off"));
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Starts a stand-in program with `role`; its pid.
fn start(server: &Remote, role: Role) -> u32 {
    let (to, from) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let mut command = Command::new("/bin/sleep");
        command.arg("30");
        let pid = h.server.state.spawn_privileged(command, role);
        to.send(pid.expect("started")).unwrap();
    });
    from.recv().unwrap()
}

fn pid_of(fd: &std::os::fd::OwnedFd) -> u32 {
    use std::os::fd::AsRawFd;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).unwrap();
    let pid = info.lines().find_map(|l| l.strip_prefix("Pid:"));
    pid.unwrap().trim().parse().unwrap()
}

fn end(pid: u32) {
    // The program this test started; sash-wm's thread reaps it.
    let pid = nix::unistd::Pid::from_raw(pid as i32);
    let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
}

/// Apps are told to the shell only while it said it places them and the switch is on;
/// the desktop's own programs never.
#[test]
fn apps_wait_for_a_group_only_when_the_shell_makes_them() {
    let mut harness = Harness::new();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let mut shell = client(stream);
        shell.roundtrip();
        let mut pids = vec![start(&server, Role::Files)];
        shell.roundtrip();
        assert!(shell.events.shell.apps_started.is_empty(), "not asked for");

        shell.shell().place_apps(1);
        shell.roundtrip();
        for role in [Role::Files, Role::Settings, Role::FileChooser] {
            pids.push(start(&server, role));
            shell.roundtrip();
            let told = shell.events.shell.apps_started.pop().expect("told");
            assert_eq!(pid_of(&told), *pids.last().unwrap());
        }
        pids.push(start(&server, Role::Shell));
        shell.roundtrip();
        assert!(
            shell.events.shell.apps_started.is_empty(),
            "never the shell"
        );

        server.on_server(|h| h.server.state.settings.values.keep_smooth = false);
        pids.push(start(&server, Role::Files));
        server.on_server(|h| h.server.state.settings.values.keep_smooth = true);
        shell.shell().place_apps(0);
        shell.roundtrip();
        pids.push(start(&server, Role::Files));
        shell.roundtrip();
        assert!(shell.events.shell.apps_started.is_empty());

        shell.shell().place_apps(1);
        shell.roundtrip();
        server.on_server(|h| {
            assert_eq!(h.server.state.apps_apart(), Some(crate::launch::HOLD));
        });
        // The user's systemd is slow: still told, but nothing waits.
        shell.shell().place_apps(2);
        shell.roundtrip();
        server.on_server(|h| assert_eq!(h.server.state.apps_apart(), Some(Duration::ZERO)));
        pids.push(start(&server, Role::Files));
        shell.roundtrip();
        assert_eq!(shell.events.shell.apps_started.len(), 1, "told");
        drop(shell);
        let gone = Arc::new(AtomicBool::new(false));
        let end_by = Instant::now() + Duration::from_secs(10);
        while !gone.load(Ordering::Acquire) {
            assert!(Instant::now() < end_by, "the shell's object is gone");
            let gone = gone.clone();
            server.on_server(move |h| {
                let left = h.server.state.trust.placed_by.is_none();
                gone.store(left, Ordering::Release);
            });
        }
        pids.into_iter().for_each(end);
    });
}

/// An app that cannot run closes its connection and leaves nothing behind, as one that
/// ended does.
#[test]
fn an_app_that_does_not_run_leaves_nothing_behind() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    let missing = Command::new("/nonexistent/sash-files");
    state
        .spawn_privileged(missing, Role::Files)
        .expect("forked");
    harness.run_until("it is gone", |h| {
        h.server.state.trust.open == 0 && h.server.state.trust.running.is_empty()
    });
}
