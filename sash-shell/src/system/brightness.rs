// SPDX-License-Identifier: Apache-2.0

//! A laptop panel's brightness (docs/dbus-investigation.md): read from
//! /sys/class/backlight (world-readable), set through logind's
//! `Session.SetBrightness`, which lets the user's own active session change it
//! without polkit. External monitors (DDC/CI) are not covered: a desktop has no
//! backlight device, and then nothing here runs and no D-Bus connection is opened.
//!
//! The device entry is a name, never a path (checked like an icon name); files are
//! read with a size cap. The system bus connection is opened on the first change
//! only, with a per-call timeout. Never at 0: the lowest step is MIN_PERCENT, so the
//! panel never goes black.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

/// Where the kernel lists backlight devices.
pub const SYSFS: &str = "/sys/class/backlight";
/// The lowest brightness offered (a proposal, docs/design.md).
pub const MIN_PERCENT: u8 = 5;
/// A D-Bus call longer than this fails.
pub const TIMEOUT: Duration = Duration::from_secs(2);
const FILE_CAP: u64 = 32;

/// A backlight device: its directory, its name and its maximum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    dir: PathBuf,
    pub name: String,
    max: u32,
}

/// A device name the kernel would give: 1 to 64 of [A-Za-z0-9_.:-], not "." or "..".
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

fn read_small(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(FILE_CAP)
        .read_to_string(&mut text)
        .ok()?;
    Some(text.trim().to_owned())
}

/// The panel under `root` (SYSFS, or a fixture): by type, firmware before platform
/// before raw (the kernel's advice), then by name.
pub fn find(root: &Path) -> Option<Panel> {
    let mut found: Vec<(u8, Panel)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !valid_name(&name) {
                return None;
            }
            let dir = root.join(&name);
            let rank = match read_small(&dir.join("type"))?.as_str() {
                "firmware" => 0,
                "platform" => 1,
                "raw" => 2,
                _ => return None,
            };
            let max: u32 = read_small(&dir.join("max_brightness"))?.parse().ok()?;
            (max > 0).then_some((rank, Panel { dir, name, max }))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found.into_iter().next().map(|(_, p)| p)
}

impl Panel {
    /// The brightness now, in percent of the maximum.
    pub fn percent(&self) -> Option<u8> {
        let now: u32 = read_small(&self.dir.join("brightness"))?.parse().ok()?;
        Some((u64::from(now.min(self.max)) * 100 / u64::from(self.max)) as u8)
    }

    /// The raw value for `percent` (at least MIN_PERCENT, and at least 1).
    pub fn raw(&self, percent: u8) -> u32 {
        let p = u64::from(percent.clamp(MIN_PERCENT, 100));
        ((u64::from(self.max) * p).div_ceil(100) as u32).clamp(1, self.max)
    }
}

/// Where brightness comes from (logind, or a stand-in in tests).
pub trait Brightness: Send {
    fn get(&mut self) -> Option<u8>;
    fn set(&mut self, percent: u8) -> bool;
}

/// The panel, changed through logind.
pub struct Logind {
    panel: Panel,
    connection: Option<zbus::blocking::Connection>,
}

impl Logind {
    /// The machine's panel, if it has one (a desktop does not).
    pub fn system() -> Option<Self> {
        find(Path::new(SYSFS)).map(|panel| Self {
            panel,
            connection: None,
        })
    }

    /// Over a connection already made (tests: a stand-in logind).
    pub fn with_connection(panel: Panel, connection: zbus::blocking::Connection) -> Self {
        Self {
            panel,
            connection: Some(connection),
        }
    }

    fn connection(&mut self) -> Option<&zbus::blocking::Connection> {
        if self.connection.is_none() {
            self.connection = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(TIMEOUT).build())
                .ok();
        }
        self.connection.as_ref()
    }
}

impl Brightness for Logind {
    fn get(&mut self) -> Option<u8> {
        self.panel.percent()
    }

    fn set(&mut self, percent: u8) -> bool {
        let value = self.panel.raw(percent);
        let name = self.panel.name.clone();
        let Some(connection) = self.connection() else {
            return false;
        };
        connection
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1/session/auto",
                Some("org.freedesktop.login1.Session"),
                "SetBrightness",
                &("backlight", name.as_str(), value),
            )
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("sash-backlight-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn device(root: &Path, name: &str, kind: &str, max: &str, now: &str) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("type"), format!("{kind}\n")).unwrap();
        std::fs::write(d.join("max_brightness"), format!("{max}\n")).unwrap();
        std::fs::write(d.join("brightness"), format!("{now}\n")).unwrap();
    }

    #[test]
    fn the_panel_is_found_by_type_and_read() {
        let root = fixture("find");
        assert_eq!(find(&root), None, "a desktop: none");
        device(&root, "acpi_video0", "firmware", "15", "15");
        device(&root, "intel_backlight", "raw", "19200", "9600");
        device(&root, "zero", "platform", "0", "0");
        device(&root, "odd", "nonsense", "10", "5");
        std::fs::create_dir_all(root.join("bad name")).unwrap();
        let p = find(&root).unwrap();
        assert_eq!(p.name, "acpi_video0");
        std::fs::remove_dir_all(root.join("acpi_video0")).unwrap();
        let p = find(&root).unwrap();
        assert_eq!(p.name, "intel_backlight");
        assert_eq!(p.percent(), Some(50));
        assert_eq!(p.raw(100), 19200);
        assert_eq!(p.raw(0), 960, "never below 5%");
        // An oversized or garbage value is no panel.
        std::fs::write(
            root.join("intel_backlight/max_brightness"),
            "9".repeat(4096),
        )
        .unwrap();
        assert_eq!(find(&root), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_are_names() {
        for good in ["intel_backlight", "acpi_video0", "amdgpu_bl1", "nv:1-2.3"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", ".", "..", "../x", "a/b", "a b", "é", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    /// A stand-in logind, served over a socket pair (no bus, no daemon), gets
    /// SetBrightness with the subsystem, the device name and the raw value.
    #[test]
    fn set_brightness_reaches_logind() {
        use std::sync::{Arc, Mutex};
        struct Session(Arc<Mutex<Vec<(String, String, u32)>>>);
        #[zbus::interface(name = "org.freedesktop.login1.Session")]
        impl Session {
            fn set_brightness(&self, subsystem: String, name: String, value: u32) {
                self.0.lock().unwrap().push((subsystem, name, value));
            }
        }
        let root = fixture("logind");
        device(&root, "intel_backlight", "raw", "1000", "500");
        let panel = find(&root).unwrap();
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let guid = zbus::Guid::generate();
        let served = calls.clone();
        let server = std::thread::spawn(move || {
            zbus::blocking::connection::Builder::async_io_unix_stream(a)
                .server(guid)
                .unwrap()
                .p2p()
                .serve_at("/org/freedesktop/login1/session/auto", Session(served))
                .unwrap()
                .build()
                .unwrap()
        });
        let client = zbus::blocking::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .method_timeout(TIMEOUT)
            .build()
            .unwrap();
        let _server = server.join().unwrap();
        let mut logind = Logind::with_connection(panel, client);
        assert_eq!(logind.get(), Some(50));
        assert!(logind.set(30));
        assert!(logind.set(0));
        assert_eq!(
            *calls.lock().unwrap(),
            vec![
                ("backlight".to_owned(), "intel_backlight".to_owned(), 300),
                ("backlight".to_owned(), "intel_backlight".to_owned(), 50),
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
