// SPDX-License-Identifier: Apache-2.0

//! Measurement only (ignored): the real Settings and Files binaries from
//! SASH_TIME_BIN, started on their privileged roles, timed from spawn to their window
//! in the layout. A made-up home and a bus that does not exist.

use std::{
    process::{Command, Stdio},
    time::Instant,
};

use super::harness::Harness;
use crate::trust::Role;

fn time(bin: &str, role: Role, runs: usize, files: usize) -> Vec<u128> {
    let root = std::env::temp_dir().join(format!("sash-startup-{}", std::process::id()));
    let file = |name: &str| root.join(name);
    let home = file("home");
    for d in ["Documents", "Downloads", "Pictures", "Music", "Desktop"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
        for i in 0..40 {
            std::fs::write(home.join(d).join(format!("Made up {i}.txt")), "x").unwrap();
        }
    }
    for i in 0..files {
        std::fs::write(home.join(format!("Made up file {i}.txt")), "x").unwrap();
    }
    let mut out = Vec::new();
    for _ in 0..runs {
        let mut harness = Harness::new();
        harness.timeout = std::time::Duration::from_secs(30);
        harness.server.state.set_layout_area((3440, 1440).into());
        let mut command = Command::new(bin);
        command
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", file("config"))
            .env("XDG_STATE_HOME", file("state"))
            .env("XDG_CACHE_HOME", file("cache"))
            .env("XDG_DATA_HOME", file("data-home"))
            .env("XDG_DATA_DIRS", "/usr/share")
            .env("PATH", "/usr/bin:/bin")
            .env(
                "XDG_RUNTIME_DIR",
                std::env::var_os("XDG_RUNTIME_DIR").unwrap(),
            )
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", file("no-bus").display()),
            )
            // Nor the owner's system bus (UDisks2, NetworkManager, BlueZ).
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", file("no-bus").display()),
            )
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        let start = Instant::now();
        let pid = harness
            .server
            .state
            .spawn_privileged(command, role)
            .expect("spawn");
        harness.run_until("the window", |h| {
            !h.server.state.windows.layout.windows().next().is_none()
        });
        out.push(start.elapsed().as_millis());
        let settle = Instant::now() + std::time::Duration::from_millis(1500);
        harness.run_until("a moment", |_| Instant::now() > settle);
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGTERM,
        );
    }
    let _ = std::fs::remove_dir_all(&root);
    out
}

#[test]
#[ignore]
fn settings_and_files_startup() {
    let dir = std::env::var("SASH_TIME_BIN").expect("SASH_TIME_BIN");
    let ms = time(&format!("{dir}/sash-settings"), Role::Settings, 3, 0);
    eprintln!("STARTUP sash-settings: {ms:?} ms");
    for files in [40, 400, 2000] {
        let ms = time(&format!("{dir}/sash-files"), Role::Files, 3, files);
        eprintln!("STARTUP sash-files, {files} files in the home folder: {ms:?} ms");
    }
}
