// SPDX-License-Identifier: Apache-2.0

//! The battery, for the dock's status button: read from the kernel's power supply
//! class (/sys/class/power_supply), read only, no D-Bus. A battery is a supply of
//! type "Battery" that powers the computer (scope not "Device": a mouse's or a
//! headset's battery is not the computer's). Several batteries count as one: their
//! levels averaged, charging while any one charges. None: a computer with no
//! battery, which runs from the wall.

use std::path::Path;

use crate::status::Power;

/// The power supply class.
pub const SYSFS: &str = "/sys/class/power_supply";
/// Supplies looked at, at most (a laptop has one or two).
const MAX_SUPPLIES: usize = 16;
/// Bytes read from one attribute, at most.
const MAX_ATTRIBUTE: u64 = 64;

fn attribute(dir: &Path, name: &str) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(dir.join(name))
        .ok()?
        .take(MAX_ATTRIBUTE)
        .read_to_string(&mut text)
        .ok()?;
    Some(text.trim().to_owned())
}

/// The computer's power source as the supplies under `root` say.
pub fn read(root: &Path) -> Power {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Power::Mains;
    };
    let mut levels = Vec::new();
    let mut charging = false;
    for entry in entries.flatten().take(MAX_SUPPLIES) {
        let dir = entry.path();
        if attribute(&dir, "type").as_deref() != Some("Battery")
            || attribute(&dir, "scope").as_deref() == Some("Device")
            || attribute(&dir, "present").as_deref() == Some("0")
        {
            continue;
        }
        let Some(level) = attribute(&dir, "capacity").and_then(|c| c.parse::<u8>().ok()) else {
            continue;
        };
        levels.push(u32::from(level.min(100)));
        charging |= attribute(&dir, "status").as_deref() == Some("Charging");
    }
    if levels.is_empty() {
        return Power::Mains;
    }
    let percent = (levels.iter().sum::<u32>() / levels.len() as u32) as u8;
    Power::Battery { percent, charging }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(root: &Path, name: &str, attrs: &[(&str, &str)]) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for (k, v) in attrs {
            std::fs::write(dir.join(k), format!("{v}\n")).unwrap();
        }
    }

    fn root(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-battery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_desktop_runs_from_the_wall() {
        let r = root("desktop");
        supply(&r, "AC", &[("type", "Mains"), ("online", "1")]);
        // A wireless mouse's battery is not the computer's.
        supply(
            &r,
            "hidpp_battery_0",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "40")],
        );
        assert_eq!(read(&r), Power::Mains);
        assert_eq!(read(&r.join("missing")), Power::Mains);
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn a_laptop_shows_its_level_and_charging() {
        let r = root("laptop");
        supply(&r, "AC", &[("type", "Mains"), ("online", "1")]);
        supply(
            &r,
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "62"),
                ("status", "Discharging"),
            ],
        );
        assert_eq!(
            read(&r),
            Power::Battery {
                percent: 62,
                charging: false
            }
        );
        supply(
            &r,
            "BAT1",
            &[
                ("type", "Battery"),
                ("capacity", "80"),
                ("status", "Charging"),
            ],
        );
        assert_eq!(
            read(&r),
            Power::Battery {
                percent: 71,
                charging: true
            }
        );
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn nonsense_is_skipped() {
        let r = root("nonsense");
        supply(&r, "BAT0", &[("type", "Battery"), ("capacity", "lots")]);
        std::fs::write(r.join("BAT0/status"), vec![b'x'; 10_000]).unwrap();
        assert_eq!(read(&r), Power::Mains);
        let _ = std::fs::remove_dir_all(&r);
    }
}
