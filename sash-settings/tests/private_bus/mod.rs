// SPDX-License-Identifier: Apache-2.0

//! A bus for tests, never the session's or the system's.

use std::time::{Duration, Instant};

/// A private dbus-daemon (its own socket in a scratch folder, nothing started by
/// activation), killed by the pid this test started.
pub struct PrivateBus {
    child: std::process::Child,
    dir: std::path::PathBuf,
    pub address: String,
}

impl PrivateBus {
    pub fn start(tag: &str) -> Option<Self> {
        let daemon = std::path::Path::new("/usr/bin/dbus-daemon");
        if !daemon.exists() {
            eprintln!("skipped: dbus-daemon not installed");
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("sash-settings-bus-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("bus");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>\n",
                socket.display()
            ),
        )
        .unwrap();
        let child = std::process::Command::new(daemon)
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--nosyslog"])
            .env_clear()
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            assert!(Instant::now() < deadline, "the private bus started");
            std::thread::sleep(Duration::from_millis(5));
        }
        Some(Self {
            child,
            dir,
            address: format!("unix:path={}", socket.display()),
        })
    }

    pub fn builder(&self) -> zbus::blocking::connection::Builder<'static> {
        zbus::blocking::connection::Builder::address(
            self.address.as_str().parse::<zbus::Address>().unwrap(),
        )
        .unwrap()
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
