// SPDX-License-Identifier: Apache-2.0

//! Privileged clients end to end (M13a): real processes started by sash-wm's spawner
//! (this test binary again, running `helper_process`) and normal clients, against the
//! stand-in privileged global (`trust::stand_in`, ext_foreign_toplevel_list_v1).

use std::{
    ffi::OsString,
    io::Write,
    os::{fd::FromRawFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use wayland_client::Connection;

use smithay::backend::input::ButtonState;

use super::{client::TestClient, harness::Harness};
use crate::seat::BTN_LEFT;

const STAND_IN: &str = "ext_foreign_toplevel_list_v1";

/// What a helper process does (SASH_TRUST_HELPER).
pub(super) fn helper(mode: &str, out: &Path, harness: &Harness) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([
            "--exact",
            "tests::trust::helper_process",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
            "-q",
        ])
        .env("SASH_TRUST_HELPER", mode)
        .env("SASH_TRUST_OUT", out)
        .env("SASH_TRUST_DISPLAY", &harness.server.socket_name)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// A harness for tests that start real processes (each starts this test binary, twice
/// with a child): the full parallel run can hold a process start past the default
/// (seen in the check runs of P2 and W2). 90 s since 2026-12-17: at 30 s the Software and
/// Calculator cases (a parent and a child, each a start of this test binary) timed out
/// in most full runs while the real-shell tests beside them took over 60 s; alone they
/// take under 2 s.
pub(super) fn process_harness() -> Harness {
    let mut harness = Harness::new();
    harness.timeout = std::time::Duration::from_secs(90);
    harness
}

/// A fresh directory under the system temp directory, removed when dropped.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sash-trust-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        Self(dir)
    }

    pub(super) fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The interfaces a helper listed, once its file is complete (ends with "end").
fn read_list(path: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    (lines.last().map(String::as_str) == Some("end")).then(|| lines[..lines.len() - 1].to_vec())
}

pub(super) fn wait_for_list(h: &mut Harness, path: &Path) -> Vec<String> {
    let mut list = None;
    h.run_until("a helper's global list", |_| {
        list = read_list(path);
        list.is_some()
    });
    list.expect("listed")
}

fn write_list(out: &Path, client: &TestClient) {
    let mut file = std::fs::File::create(out).expect("helper output");
    for (_, interface) in &client.events.globals {
        writeln!(file, "{interface}").expect("write");
    }
    writeln!(file, "end").expect("write");
}

/// The helper, run as its own process by the tests below (ignored otherwise). It never
/// connects anywhere but the harness: to WAYLAND_SOCKET when it was started with one,
/// else to the harness's public socket only.
#[test]
#[ignore = "a helper process the trust tests start"]
fn helper_process() {
    let Some(mode) = std::env::var_os("SASH_TRUST_HELPER") else {
        return;
    };
    let out = PathBuf::from(std::env::var_os("SASH_TRUST_OUT").expect("SASH_TRUST_OUT"));
    let display = std::env::var_os("SASH_TRUST_DISPLAY").expect("SASH_TRUST_DISPLAY");
    let from_env = || {
        assert!(
            std::env::var_os("WAYLAND_SOCKET").is_some(),
            "started without a socket"
        );
        TestClient::from_connection(Connection::connect_to_env().expect("WAYLAND_SOCKET"))
    };
    match mode.to_str().expect("mode") {
        // Lists what a privileged connection sees, then exits.
        "spawned" => write_list(&out, &from_env()),
        // Lists, then starts a child that inherits everything an ordinary child
        // would (the environment, after the client library removed WAYLAND_SOCKET).
        "fork" => {
            let client = from_env();
            write_list(&out, &client);
            let mut child = Command::new(std::env::current_exe().expect("exe"));
            child
                .args(std::env::args_os().skip(1).collect::<Vec<OsString>>())
                .env("SASH_TRUST_HELPER", "child")
                .env("SASH_TRUST_OUT", out.with_extension("child"));
            let status = child.status().expect("child");
            assert!(status.success());
            drop(client);
        }
        // An ordinary child: connects the usual way (WAYLAND_DISPLAY, which must be the
        // harness's socket, never the host's).
        "child" => {
            assert!(
                std::env::var_os("WAYLAND_SOCKET").is_none(),
                "WAYLAND_SOCKET inherited"
            );
            assert_eq!(std::env::var_os("WAYLAND_DISPLAY"), Some(display));
            let client = TestClient::from_connection(Connection::connect_to_env().expect("env"));
            write_list(&out, &client);
        }
        // Connects, then dies without closing anything.
        "abort" => {
            let client = from_env();
            write_list(&out, &client);
            std::process::abort();
        }
        // Writes garbage on the privileged socket instead of the protocol.
        "garbage" => {
            let fd: i32 = std::env::var("WAYLAND_SOCKET")
                .expect("fd")
                .parse()
                .expect("fd");
            // Safety: the fd is the socket sash-wm passed and nothing else owns it.
            let mut stream = unsafe { UnixStream::from_raw_fd(fd) };
            let _ = stream.write_all(&[0xff; 64]);
            std::fs::write(&out, "end\n").expect("write");
        }
        // Passes its own connection's descriptor to wl_shm.create_pool.
        "own-fd-shm" => {
            let mut client = from_env();
            client.create_pool_from_own_connection();
            assert!(client.try_roundtrip().is_err(), "a socket was mapped");
            std::fs::write(&out, "end\n").expect("write");
        }
        // Passes its own connection's descriptor to wl_data_offer.receive, which sends
        // it on to the selection's source.
        "own-fd-receive" => {
            let mut client = from_env();
            client.data_device();
            let _window = client.map_window();
            client.dispatch_until("the selection", |e| e.data.selection_offer().is_some());
            let offer = client.events.data.selection_offer().expect("offer");
            client.receive_into_own_connection(&offer, "text/plain");
            std::fs::write(&out, "end\n").expect("write");
            // Wait until sash-wm ends the connection.
            while client.try_roundtrip().is_ok() {}
        }
        // sash-greeter's stand-in: says hello on the daemon's socket, then fails.
        "greeter" => {
            use crate::greeter::DAEMON_FD;
            let fd: i32 = std::env::var(DAEMON_FD).expect("fd").parse().expect("fd");
            // Safety: sash-wm passed this descriptor and nothing else owns it.
            let mut stream = unsafe { UnixStream::from_raw_fd(fd) };
            stream.write_all(b"hello").expect("the daemon's socket");
            std::process::exit(3);
        }
        // The same, but it ends only when the daemon's end closes.
        "greeter-waits" => {
            use std::io::Read;
            let fd: i32 = std::env::var(crate::greeter::DAEMON_FD)
                .expect("fd")
                .parse()
                .expect("fd");
            // Safety: as above.
            let mut stream = unsafe { UnixStream::from_raw_fd(fd) };
            std::fs::write(&out, "end\n").expect("write");
            let _ = stream.read(&mut [0; 1]);
            std::process::exit(1);
        }
        // Another program: lists the descriptors it got and the variable.
        "descriptors" => {
            let mut file = std::fs::File::create(&out).expect("helper output");
            for entry in std::fs::read_dir("/proc/self/fd").expect("fds").flatten() {
                if let Ok(target) = std::fs::read_link(entry.path()) {
                    writeln!(file, "{}", target.display()).expect("write");
                }
            }
            if std::env::var_os(crate::greeter::DAEMON_FD).is_some() {
                writeln!(file, "variable").expect("write");
            }
            writeln!(file, "end").expect("write");
        }
        // sash-wm's own start (main.rs), in greeter mode and outside it.
        "take-greeter" | "take-session" => {
            use crate::greeter::{DAEMON_FD, take_daemon_socket};
            let greeter = mode == "take-greeter";
            let taken = take_daemon_socket(greeter).expect("a valid descriptor");
            assert_eq!(taken.is_some(), greeter);
            assert!(
                std::env::var_os(DAEMON_FD).is_none(),
                "the variable is gone"
            );
            assert!(take_daemon_socket(greeter).expect("unset").is_none());
            std::fs::write(&out, "end\n").expect("write");
        }
        other => panic!("unknown helper mode {other}"),
    }
}

#[test]
fn a_normal_client_sees_no_privileged_global_and_a_guessed_bind_fails() {
    let mut harness = Harness::new();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_server| {
        let client = TestClient::connect(&socket);
        let visible: Vec<u32> = client.events.globals.iter().map(|(n, _)| *n).collect();
        assert!(!client.events.globals.is_empty());
        assert!(
            client.events.globals.iter().all(|(_, i)| i != STAND_IN),
            "{:?}",
            client.events.globals
        );
        // Guess every name that was not listed (the stand-in's is one of them): each
        // bind is refused and only that client is disconnected.
        let highest = visible.iter().copied().max().unwrap_or(0);
        for name in (1..=highest + 8).filter(|n| !visible.contains(n)) {
            let mut guesser = TestClient::connect(&socket);
            guesser.bind_guessed_stand_in(name);
            assert!(
                guesser.try_roundtrip().is_err(),
                "a bind of name {name} was accepted"
            );
        }
        // The server is fine: a new client connects and works.
        let mut after = TestClient::connect(&socket);
        let _ = after.map_window();
    });
}

#[test]
fn a_spawned_client_sees_it_and_loses_it_when_its_connection_closes() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("spawned");
    let command = helper("spawned", &out, &harness);
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn");
    assert!(pid > 0);
    assert_eq!(
        harness.server.state.trust.open, 1,
        "privileged from the start"
    );
    let list = wait_for_list(&mut harness, &out);
    assert!(list.iter().any(|i| i == STAND_IN), "{list:?}");
    // The helper exits: its connection, and with it the privilege, is gone.
    harness.run_until("the privileged connection closes", |h| {
        h.server.state.trust.open == 0
    });
    // Restart: a new start gets a new privileged connection.
    let out2 = dir.file("restarted");
    let command = helper("spawned", &out2, &harness);
    harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("restart");
    let list = wait_for_list(&mut harness, &out2);
    assert!(list.iter().any(|i| i == STAND_IN), "{list:?}");
    harness.run_until("closed again", |h| h.server.state.trust.open == 0);
}

#[test]
fn a_spawned_clients_child_is_unprivileged() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("fork");
    let command = helper("fork", &out, &harness);
    harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn");
    let parent = wait_for_list(&mut harness, &out);
    let child = wait_for_list(&mut harness, &out.with_extension("child"));
    assert!(parent.iter().any(|i| i == STAND_IN), "{parent:?}");
    assert!(child.iter().all(|i| i != STAND_IN), "{child:?}");
    assert!(!child.is_empty(), "the child is a normal client");
    harness.run_until("the parent's connection closes", |h| {
        h.server.state.trust.open == 0
    });
}

/// Files as a real process (CLAUDE.md, "Files"): started through spawn_privileged with
/// its role, it sees the settings and blur globals and nothing else privileged (no
/// layer-shell, no window list, no shell protocol); an app it starts sees neither.
#[test]
fn files_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::Files, "files");
}

/// Software as a real process (CLAUDE.md, "Software"): the same small role as Files.
#[test]
fn software_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::Software, "software");
}

/// Gallery as a real process (CLAUDE.md, "Gallery"): Files' small role (it may set the
/// wallpaper too: tests/gallery.rs).
#[test]
fn gallery_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::Gallery, "gallery");
}

/// The System monitor as a real process (CLAUDE.md, "System monitor"): Files' small
/// role, and its own sash_system_monitor_v1, which its apps do not get.
#[test]
fn the_system_monitor_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::SystemMonitor, "system-monitor");
}

/// The Calculator as a real process (owner, 2026-12-15): Files' small role.
#[test]
fn the_calculator_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::Calculator, "calculator");
}

/// Calendar as a real process (owner, 2026-12-22): Files' small role.
#[test]
fn calendar_started_for_real_reads_settings_and_its_apps_get_nothing() {
    first_party_app_for_real(crate::trust::Role::Calendar, "calendar");
}

fn first_party_app_for_real(role: crate::trust::Role, name: &str) {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file(name);
    let command = helper("fork", &out, &harness);
    harness
        .server
        .state
        .spawn_privileged(command, role)
        .expect("spawn");
    let files = wait_for_list(&mut harness, &out);
    let app = wait_for_list(&mut harness, &out.with_extension("child"));
    for wanted in ["sash_settings_v1", "sash_blur_v1"] {
        assert!(
            files.iter().any(|i| i == wanted),
            "Files: {wanted}: {files:?}"
        );
        assert!(
            app.iter().all(|i| i != wanted),
            "its app: {wanted}: {app:?}"
        );
    }
    for refused in [
        "zwlr_layer_shell_v1",
        "sash_shell_v1",
        "ext_foreign_toplevel_list_v1",
        STAND_IN,
    ] {
        assert!(
            files.iter().all(|i| i != refused),
            "Files: {refused}: {files:?}"
        );
        assert!(
            app.iter().all(|i| i != refused),
            "its app: {refused}: {app:?}"
        );
    }
    let monitor = "sash_system_monitor_v1";
    assert_eq!(
        files.iter().any(|i| i == monitor),
        role == crate::trust::Role::SystemMonitor,
        "{monitor}: {files:?}"
    );
    assert!(app.iter().all(|i| i != monitor), "its app: {app:?}");
    assert!(!app.is_empty(), "the app is a normal client");
    harness.run_until("the app's connection closes", |h| {
        h.server.state.trust.open == 0
    });
}

/// A process running the very same program, connected through the public socket, and a
/// client claiming a first-party name, stay unprivileged: only the socket counts.
#[test]
fn claims_and_paths_give_no_privilege() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("public");
    let mut command = helper("child", &out, &harness);
    command.env("WAYLAND_DISPLAY", &harness.server.socket_name);
    let mut process = command.spawn().expect("start the same binary");
    let list = wait_for_list(&mut harness, &out);
    assert!(list.iter().all(|i| i != STAND_IN), "{list:?}");
    let _ = process.wait();
    let socket = harness.socket_path();
    harness.run_with_remote(move |_server| {
        let mut client = TestClient::connect(&socket);
        let w = client.create_window_without_commit();
        w.toplevel.set_app_id("sash-shell".into());
        w.toplevel.set_title("Settings (privileged)".into());
        w.surface.commit();
        client.roundtrip();
        let again = TestClient::connect(&socket);
        assert!(again.events.globals.iter().all(|(_, i)| i != STAND_IN));
        assert!(client.events.globals.iter().all(|(_, i)| i != STAND_IN));
    });
    assert_eq!(harness.server.state.trust.open, 0);
}

/// Failures: a program that does not exist, a client that dies, one that writes garbage
/// on its socket. Nothing is left behind and the server carries on.
#[test]
fn the_server_survives_every_failure() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let missing = Command::new("/nonexistent/sash-first-party-client");
    assert!(
        harness
            .server
            .state
            .spawn_privileged(missing, crate::trust::Role::Shell)
            .is_err()
    );
    assert_eq!(harness.server.state.trust.open, 0, "nothing added");
    for mode in ["abort", "garbage"] {
        let out = dir.file(mode);
        let command = helper(mode, &out, &harness);
        harness
            .server
            .state
            .spawn_privileged(command, crate::trust::Role::Shell)
            .expect("spawn");
        wait_for_list(&mut harness, &out);
        harness.run_until("its connection closes", |h| h.server.state.trust.open == 0);
    }
    let socket = harness.socket_path();
    harness.run_with_remote(move |_server| {
        let mut client = TestClient::connect(&socket);
        let _ = client.map_window();
    });
}

/// Privilege belongs to the descriptor, and sash-wm never turns a descriptor it
/// receives into a connection: a privileged client passing its own connection to
/// requests that take an fd adds no connection. Through wl_data_offer.receive the
/// descriptor reaches another client (the selection's source), which can then write
/// on the privileged connection: here garbage, which ends it (docs/trust.md).
#[test]
fn a_privileged_clients_own_descriptor_never_becomes_a_connection() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("shm");
    let command = helper("own-fd-shm", &out, &harness);
    harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn");
    wait_for_list(&mut harness, &out);
    harness.run_until("the privileged connection closes", |h| {
        h.server.state.trust.open == 0
    });
    assert_eq!(harness.server.connections.open(), 0, "no connection added");

    let out = dir.file("receive");
    let command = helper("own-fd-receive", &out, &harness);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut source = TestClient::connect(&socket);
        let _window = source.map_window();
        let copied = source.copy(&["text/plain"], b"not a wayland message".to_vec());
        server.on_server(move |h| {
            h.server
                .state
                .spawn_privileged(command, crate::trust::Role::Shell)
                .expect("spawn");
        });
        // Two send events: the clipboard keeper's own copy at the copy, then the
        // helper's receive.
        source.dispatch_until("the send event", |e| {
            e.data.source(&copied).sends.len() >= 2
        });
        source.join_writers();
        server.on_server(|h| {
            h.run_until("the privileged connection ends", |h| {
                h.server.state.trust.open == 0
            });
            assert_eq!(
                h.server.connections.open(),
                1,
                "only the source is connected"
            );
        });
    });
    wait_for_list(&mut harness, &out);
    harness.run_until("every connection closes", |h| {
        h.server.connections.open() == 0
    });
}

/// The executable cargo's JSON messages report for the binary target `name`.
fn built_executable(messages: &str, name: &str) -> Option<std::path::PathBuf> {
    let target = format!("\"name\":\"{name}\"");
    let line = messages
        .lines()
        .rfind(|l| l.contains("\"reason\":\"compiler-artifact\"") && l.contains(&target))?;
    let start = line.find("\"executable\":\"")? + "\"executable\":\"".len();
    let mut path = String::new();
    let mut chars = line[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(path.into()),
            '\\' => path.push(chars.next()?),
            c => path.push(c),
        }
    }
    None
}

/// The shell binary for this profile, built now; cargo says where it put it (the
/// directory layout differs between cargo versions).
fn shell_binary() -> PathBuf {
    let release = !cfg!(debug_assertions);
    let mut build = Command::new(env!("CARGO"));
    build
        .args([
            "build",
            "-q",
            "-p",
            "sash-shell",
            "--bin",
            "sash-shell",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml"));
    if release {
        build.arg("--release");
    }
    let output = build.output().expect("cargo build");
    assert!(output.status.success(), "sash-shell builds");
    let shell = built_executable(&String::from_utf8_lossy(&output.stdout), "sash-shell")
        .expect("cargo reports the sash-shell executable");
    assert!(shell.exists(), "{shell:?}");
    shell
}

/// Startup apps (owner, 2026-12-13): the real shell started with SASH_LOGIN=1 starts
/// the enabled autostart entries, unprivileged; one turned off, one for another
/// desktop and one hidden by the user's override never start. Every folder is a
/// scratch one (never the owner's ~/.config or /etc/xdg).
#[test]
fn the_real_shell_starts_the_autostart_entries_at_login_unprivileged() {
    let shell = shell_binary();
    let exe = std::env::current_exe().expect("the test binary");
    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("started");
    let user = dir.file("config/autostart");
    let system = dir.file("etc/autostart");
    std::fs::create_dir_all(&user).expect("user autostart");
    std::fs::create_dir_all(&system).expect("system autostart");
    std::fs::create_dir_all(dir.file("home")).expect("home");
    use std::os::unix::fs::PermissionsExt;
    let script = |name: &str, mode: &str, target: &Path| {
        let path = dir.file(name);
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nSASH_TRUST_HELPER={mode} SASH_TRUST_OUT='{}' SASH_TRUST_DISPLAY='{}' exec '{}' \
                 --exact tests::trust::helper_process --ignored --nocapture --test-threads=1 -q\n",
                target.display(),
                harness.server.socket_name.to_string_lossy(),
                exe.display()
            ),
        )
        .expect("script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    };
    let entry = |folder: &Path, name: &str, exec: &Path, extra: &str| {
        std::fs::write(
            folder.join(name),
            format!(
                "[Desktop Entry]\nType=Application\nName=Made-up\nExec={}\n{extra}",
                exec.display()
            ),
        )
        .expect("entry");
    };
    let started = script("started.sh", "child", &out);
    entry(&system, "started.desktop", &started, "");
    let never: Vec<PathBuf> = (0..3).map(|i| dir.file(&format!("never-{i}"))).collect();
    let never_scripts: Vec<PathBuf> = never
        .iter()
        .enumerate()
        .map(|(i, target)| script(&format!("never-{i}.sh"), "child", target))
        .collect();
    entry(&system, "off.desktop", &never_scripts[0], "Hidden=true\n");
    entry(
        &system,
        "elsewhere.desktop",
        &never_scripts[1],
        "OnlyShowIn=GNOME;\n",
    );
    entry(&system, "overridden.desktop", &never_scripts[2], "");
    std::fs::write(
        user.join("overridden.desktop"),
        "[Desktop Entry]\nHidden=true\n",
    )
    .expect("override");

    let mut command = Command::new(&shell);
    command
        .env_clear()
        .env("HOME", dir.file("home"))
        .env("XDG_CONFIG_HOME", dir.file("config"))
        .env("XDG_CONFIG_DIRS", dir.file("etc"))
        .env("XDG_DATA_HOME", dir.file("no-data-home"))
        .env("XDG_DATA_DIRS", dir.file("no-data"))
        .env("PATH", "/usr/bin:/bin")
        .env(crate::shell_process::LOGIN_VARIABLE, "1")
        .env(
            "XDG_RUNTIME_DIR",
            std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"),
        )
        // Never the owner's session bus (see the test above).
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        // Nor the owner's system bus (UDisks2, NetworkManager, BlueZ).
        .env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn the shell");
    let list = wait_for_list(&mut harness, &out);
    // The others had as long to start as the one that did.
    harness.run_until("the shell's dock", |h| {
        h.server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.namespace == "dock" && e.mapped.is_some())
    });
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    assert!(list.iter().any(|g| g == "wl_compositor"), "{list:?}");
    for privileged in ["zwlr_layer_shell_v1", "sash_shell_v1"] {
        assert!(
            !list.iter().any(|g| g == privileged),
            "{privileged}: {list:?}"
        );
    }
    for path in &never {
        assert!(!path.exists(), "{path:?} started");
    }
}

/// The required real-process test (owner, M17, E6): the real sash-shell binary started
/// through spawn_privileged gets the shell's globals (it maps its dock), and an app it
/// starts from the dock (a "terminal" entry running this test binary as the helper)
/// gets none of them: the environment is cleaned and the socket is close-on-exec.
#[test]
fn the_real_shell_gets_privilege_and_the_apps_it_starts_do_not() {
    let shell = shell_binary();
    let exe = std::env::current_exe().expect("the test binary");

    let dir = Scratch::new();
    let mut harness = process_harness();
    let out = dir.file("child");
    // The terminal entry runs a script that starts this binary's helper in "child"
    // mode (the shell gives apps a clean environment, so the script sets the helper's
    // variables itself).
    std::fs::create_dir_all(dir.file("home")).expect("home");
    let apps = dir.file("data/applications");
    std::fs::create_dir_all(&apps).expect("applications dir");
    let script = dir.file("child.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nSASH_TRUST_HELPER=child SASH_TRUST_OUT='{}' SASH_TRUST_DISPLAY='{}' exec '{}' \
             --exact tests::trust::helper_process --ignored --nocapture --test-threads=1 -q\n",
            out.display(),
            harness.server.socket_name.to_string_lossy(),
            exe.display()
        ),
    )
    .expect("script");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::write(
        apps.join("foot.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec={}\n",
            script.display()
        ),
    )
    .expect("entry");

    let mut command = Command::new(&shell);
    command
        .env_clear()
        .env("HOME", dir.file("home"))
        .env("XDG_DATA_HOME", dir.file("no-data-home"))
        .env("XDG_DATA_DIRS", dir.file("data"))
        .env("PATH", "/usr/bin:/bin")
        // As sash-wm's clean environment keeps it: the socket lives there.
        .env(
            "XDG_RUNTIME_DIR",
            std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"),
        )
        // Never the owner's session bus: the shell would become its notification
        // server (CLAUDE.md, "Notifications") and its portal backend. A bus that does
        // not exist.
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        // Nor the owner's system bus (UDisks2, NetworkManager, BlueZ).
        .env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn the shell");
    // The shell has layer-shell: its dock maps.
    harness.run_until("the shell's dock", |h| {
        h.server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.namespace == "dock" && e.mapped.is_some())
    });
    let dock = harness
        .server
        .state
        .layers
        .entries
        .iter()
        .find(|e| e.namespace == "dock")
        .expect("dock")
        .rect;
    // The pinned terminal: the second tile (after the launcher).
    let x = f64::from(dock.x + 21 + 55 + 8 + 27);
    let y = f64::from(dock.y + 21 + 27);
    harness.pointer_to(x, y);
    harness.run_until("the pointer on the dock", |_| true);
    harness.button(BTN_LEFT, ButtonState::Pressed);
    harness.button(BTN_LEFT, ButtonState::Released);
    harness.run_until("the launch's activation token", |h| {
        h.server.state.activation.tokens().count() > 0
    });
    let list = wait_for_list(&mut harness, &out);
    // Only what sash-wm recorded starting is killed: the shell's pid.
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    assert!(list.iter().any(|g| g == "wl_compositor"), "{list:?}");
    for privileged in [
        "zwlr_layer_shell_v1",
        "ext_foreign_toplevel_list_v1",
        "sash_shell_v1",
    ] {
        assert!(
            !list.iter().any(|g| g == privileged),
            "the app sees {privileged}: {list:?}"
        );
    }
}

/// The login screen as a real process (owner, 2026-12-16): in greeter mode a program
/// started with the greeter role sees layer-shell, and its exit with 0 comes back
/// through the real reaper (`Trust::exited`) and ends greeter mode, so sash-wm stops
/// for the session.
#[test]
fn a_real_greeter_exiting_with_0_ends_greeter_mode() {
    let dir = Scratch::new();
    let mut harness = process_harness();
    harness.server.state.enter_greeter_mode(None);
    let out = dir.file("greeter");
    let command = helper("spawned", &out, &harness);
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Greeter)
        .expect("spawn");
    harness.server.state.greeter.as_mut().unwrap().pid = Some(pid);
    let globals = wait_for_list(&mut harness, &out);
    assert!(
        globals.iter().any(|i| i == "zwlr_layer_shell_v1"),
        "{globals:?}"
    );
    harness.run_until("the greeter's exit is reported", |h| {
        h.server.state.greeter.as_ref().unwrap().done
    });
    assert!(harness.server.state.fatal.is_none());
}

/// Updating the shell in place (owner, 2026-12-16): the real sash-shell, started from a
/// copy in a scratch folder, exits by itself once a new file is renamed over its
/// program (as tools/install-sash.sh does), so sash-wm's restart starts the new one.
#[test]
fn the_real_shell_exits_when_its_program_is_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let built = shell_binary();
    let dir = Scratch::new();
    let bin = dir.file("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::create_dir_all(dir.file("home")).expect("home");
    let program = bin.join("sash-shell");
    std::fs::copy(&built, &program).expect("copy the shell");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut harness = process_harness();
    let mut command = Command::new(&program);
    command
        .env_clear()
        .env("HOME", dir.file("home"))
        .env("XDG_DATA_HOME", dir.file("no-data-home"))
        .env("XDG_DATA_DIRS", dir.file("no-data"))
        .env("XDG_CONFIG_HOME", dir.file("config"))
        .env("PATH", "/usr/bin:/bin")
        .env(
            "XDG_RUNTIME_DIR",
            std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"),
        )
        // Never the owner's buses (see the tests above).
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        .env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}", dir.file("no-bus").display()),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let pid = harness
        .server
        .state
        .spawn_privileged(command, crate::trust::Role::Shell)
        .expect("spawn the shell");
    let dock_mapped = |h: &mut Harness| {
        h.server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.namespace == "dock" && e.mapped.is_some())
    };
    harness.run_until("the shell's dock", dock_mapped);
    // A new program: complete under a temporary name, then one rename.
    let next = bin.join(".sash-shell.new");
    std::fs::copy(&built, &next).expect("copy the new shell");
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::rename(&next, &program).expect("rename over the old one");
    let asked = Instant::now();
    harness.run_until("the shell to exit for the new program", |h| {
        !h.server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.namespace == "dock")
    });
    let waited = asked.elapsed();
    // Only what sash-wm recorded starting is signalled, in case it is still going.
    let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid as i32),
        nix::sys::signal::Signal::SIGTERM,
    );
    assert!(
        waited >= SETTLE_FLOOR,
        "it waited for the file to settle: {waited:?}"
    );
}

/// The shell waits 2 s after the last change (sash-shell's update::SETTLE); a little
/// less, for timer slack.
const SETTLE_FLOOR: Duration = Duration::from_millis(1500);

/// A privileged program that exits while another process still holds its connection
/// (an app the shell autostarted before connecting inherited it; owner, 2026-12-17):
/// its connection is cut when the process exits, and the shell is restarted.
#[test]
fn a_privileged_program_that_exits_loses_its_connection_even_if_held() {
    let mut h = Harness::new();
    let pid = std::process::id();
    // Held open by "another process": this end is never closed or read.
    let held = h.server.state.privileged_connection_for_tests();
    h.server.state.shell_process.started(pid, Instant::now());
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.server.state.trust.open, 1, "connected");
    h.server.state.privileged_exited(pid);
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(h.server.state.trust.open, 0, "the connection was cut");
    assert_eq!(
        h.server.state.shell_process.pid, None,
        "a restart is on its way"
    );
    drop(held);
}
