// SPDX-License-Identifier: Apache-2.0

//! Tests only: a stand-in program written as a shell script. Another test thread that
//! forks while the script is still open for writing keeps a copy of that descriptor
//! until its child runs exec, and running the script meanwhile fails with "Text file
//! busy" (ETXTBSY). `write` waits until the script runs: it answers `--sash-probe` with
//! nothing done (a line it adds after the shebang), so the real runs see only their
//! own arguments.

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Writes `body` (starting with its `#!/bin/sh` line) to `path`, mode 0700, and
/// returns once it can be run.
pub fn write(path: &Path, body: &str) {
    let (shebang, rest) = body.split_once('\n').expect("a shebang line");
    assert!(shebang.starts_with("#!"), "a shebang line");
    let body = format!("{shebang}\n[ \"$1\" = --sash-probe ] && exit 0\n{rest}");
    std::fs::write(path, body).expect("script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Command::new(path)
            .arg("--sash-probe")
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(s) if s.success() => return,
            Ok(_) => panic!("the stand-in's probe failed"),
            Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("the stand-in did not start: {e}"),
        }
    }
}
