// SPDX-License-Identifier: Apache-2.0

//! Measurement only (ignored): the real Settings and Files binaries from
//! SASH_TIME_BIN, started on their privileged roles, timed from spawn to their window
//! in the layout. A made-up home and a bus that does not exist.

use std::{path::Path, process::Stdio, time::Instant};

use super::{harness::Harness, trust::Scratch};
use crate::trust::Role;

fn time(bin: &str, role: Role, runs: usize, files: usize) -> Vec<u128> {
    let root = Scratch::new();
    let home = root.file("home");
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
        let mut command = super::sealed::sealed(Path::new(bin), &root, &harness);
        command
            .env("XDG_DATA_DIRS", "/usr/share")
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
