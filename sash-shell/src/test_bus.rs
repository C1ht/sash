// SPDX-License-Identifier: Apache-2.0

//! Tests only: a private bus for the D-Bus code (notifications, the tray). Tests never
//! reach the owner's session bus (CLAUDE.md, "Notifications").

use std::time::{Duration, Instant};

/// A private dbus-daemon (its own socket in a scratch directory, no real
/// service directories: nothing is ever started by activation; never the session's bus),
/// killed by the pid this test started.
pub struct PrivateBus {
    child: std::process::Child,
    dir: std::path::PathBuf,
    address: String,
}

impl PrivateBus {
    pub fn start() -> Option<Self> {
        Self::start_offering(&[])
    }

    /// As `start`, a bus that says it can start `names` by itself. (It cannot: the
    /// program for them only fails.)
    pub fn start_offering(names: &[&str]) -> Option<Self> {
        let daemon = std::path::Path::new("/usr/bin/dbus-daemon");
        if !daemon.exists() {
            eprintln!("skipped: dbus-daemon not installed");
            return None;
        }
        // A plain name: a D-Bus address would need anything else escaped.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sash-bus-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let services = dir.join("services");
        std::fs::create_dir_all(&services).unwrap();
        for name in names {
            let text = format!("[D-BUS Service]\nName={name}\nExec=/bin/false\n");
            std::fs::write(services.join(format!("{name}.service")), text).unwrap();
        }
        let socket = dir.join("bus");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen>\
                 <servicedir>{}</servicedir>\
                 <auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>\n",
                socket.display(),
                services.display()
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
        let address = format!("unix:path={}", socket.display());
        Some(Self {
            child,
            dir,
            address,
        })
    }

    /// The bus's address (for a program a test starts on it).
    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn builder(&self) -> zbus::blocking::connection::Builder<'static> {
        zbus::blocking::connection::Builder::address(
            self.address.as_str().parse::<zbus::Address>().unwrap(),
        )
        .unwrap()
    }

    pub fn connect(&self) -> zbus::blocking::Connection {
        self.builder()
            .method_timeout(Duration::from_secs(5))
            .build()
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
