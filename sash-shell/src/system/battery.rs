// SPDX-License-Identifier: Apache-2.0

//! The battery, for the dock's status button: read from the kernel's power supply
//! class (/sys/class/power_supply), read only, no D-Bus. A battery is a supply of
//! type "Battery" that powers the computer (scope not "Device", and not behind USB or an
//! input device: a mouse's or a headset's battery is not the computer's). Several batteries count as one: their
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

/// Whether `dir` is a battery that powers the computer: there, not marked as a device's
/// own, and (not every driver marks it) not under a USB port or an input device
/// (a component like "0005:046D:B023.0004") in the kernel's tree.
fn of_the_computer(dir: &Path) -> bool {
    if attribute(dir, "type").as_deref() != Some("Battery")
        || attribute(dir, "scope").as_deref() == Some("Device")
        || attribute(dir, "present").as_deref() == Some("0")
    {
        return false;
    }
    let hid = |name: &str| {
        name.split_once('.').is_some_and(|(id, _)| {
            let parts: Vec<&str> = id.split(':').collect();
            let hex = |p: &&str| p.len() == 4 && p.bytes().all(|b| b.is_ascii_hexdigit());
            parts.len() == 3 && parts.iter().all(hex)
        })
    };
    let usb = |name: &str| {
        name.strip_prefix("usb")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let Ok(place) = std::fs::canonicalize(dir) else {
        return false;
    };
    !place
        .iter()
        .filter_map(|c| c.to_str())
        .any(|c| hid(c) || usb(c))
}

/// The battery's level, when the kernel knows it.
fn level(dir: &Path) -> Option<u8> {
    let level: u8 = attribute(dir, "capacity")?.parse().ok()?;
    Some(level.min(100))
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
        if !of_the_computer(&dir) {
            continue;
        }
        let Some(level) = level(&dir) else {
            continue;
        };
        levels.push(u32::from(level));
        charging |= attribute(&dir, "status").as_deref() == Some("Charging");
    }
    if levels.is_empty() {
        return Power::Mains;
    }
    let percent = (levels.iter().sum::<u32>() / levels.len() as u32) as u8;
    Power::Battery { percent, charging }
}

/// What the computer runs from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Its batteries: one is being drained, none charges, nothing is plugged in.
    Draining,
    Charging,
    /// The wall, with no battery charging (full, held at a limit, or a charger too weak).
    Plugged,
    /// The kernel does not say: "Unknown" and "Not charging" with nothing plugged in (a
    /// moment after waking), or a battery whose level is not known.
    Unsure,
}

pub fn source(root: &Path) -> Source {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Source::Unsure;
    };
    let (mut draining, mut charging, mut plugged, mut unknown) = (false, false, false, false);
    for entry in entries.flatten().take(MAX_SUPPLIES) {
        let dir = entry.path();
        if of_the_computer(&dir) {
            unknown |= level(&dir).is_none();
            match attribute(&dir, "status").as_deref() {
                Some("Charging") => charging = true,
                Some("Discharging") => draining = true,
                _ => {}
            }
            continue;
        }
        // A charger: "Mains", "Wireless", or one of the USB kinds ("USB", "USB_PD").
        let charger = attribute(&dir, "type")
            .is_some_and(|t| t == "Mains" || t == "Wireless" || t.starts_with("USB"));
        plugged |= charger
            && attribute(&dir, "scope").as_deref() != Some("Device")
            && attribute(&dir, "online").is_some_and(|o| o != "0");
    }
    match (charging, plugged, draining && !unknown) {
        (true, ..) => Source::Charging,
        (_, true, _) => Source::Plugged,
        (_, _, true) => Source::Draining,
        _ => Source::Unsure,
    }
}

/// How long the batteries last at what is drawn now, in minutes: None while charging,
/// when nothing is drawn or the kernel does not say.
pub fn minutes_left(root: &Path) -> Option<u32> {
    /// More than two days is no answer (a computer that draws next to nothing).
    const MOST: u64 = 48 * 60;
    let mut left = 0u64;
    let mut drawn = 0u64;
    for entry in std::fs::read_dir(root).ok()?.flatten().take(MAX_SUPPLIES) {
        let dir = entry.path();
        if !of_the_computer(&dir) {
            continue;
        }
        let number = |name: &str| attribute(&dir, name)?.parse::<i64>().ok();
        let pair = |now: &str, rate: &str| Some((number(now)?, number(rate)?));
        // In microwatts and microwatt-hours, or in microamperes and -hours.
        let Some((has, uses)) =
            pair("energy_now", "power_now").or_else(|| pair("charge_now", "current_now"))
        else {
            continue;
        };
        left = left.saturating_add(has.max(0) as u64);
        if attribute(&dir, "status").as_deref() == Some("Discharging") {
            // Some drivers say what is drawn as a negative number.
            drawn = drawn.saturating_add(uses.unsigned_abs());
        }
    }
    let minutes = left.saturating_mul(60).checked_div(drawn)?;
    (minutes > 0 && minutes <= MOST).then_some(minutes as u32)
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
        assert_eq!(source(&r), Source::Plugged, "a charger too weak");
        supply(&r, "AC", &[("online", "0")]);
        assert_eq!(source(&r), Source::Draining);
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
        assert_eq!(source(&r), Source::Charging, "one is being charged");
        for status in ["Full", "Not charging", "Unknown"] {
            for name in ["BAT0", "BAT1"] {
                supply(&r, name, &[("type", "Battery"), ("status", status)]);
            }
            assert_eq!(source(&r), Source::Unsure, "{status}");
        }
        let _ = std::fs::remove_dir_all(&r);
    }

    /// A battery that is no computer's, or whose level is not known, drains nothing.
    #[test]
    fn only_the_computers_own_battery_counts() {
        let r = root("others");
        let low = [
            ("type", "Battery"),
            ("capacity", "1"),
            ("status", "Discharging"),
        ];
        supply(&r, "ups", &[("type", "UPS"), low[1], low[2]]);
        supply(&r, "mouse", &[low[0], low[1], low[2], ("scope", "Device")]);
        supply(&r, "gone", &[low[0], low[1], low[2], ("present", "0")]);
        // With no scope: known by where it is, as the kernel links it.
        let tree = root("others-tree");
        for (name, at) in [
            ("pad", "pci0/usb3/3-1/power_supply/pad"),
            (
                "pen",
                "i2c-1/0018:056A:5276.0001/power_supply/wacom_battery_0",
            ),
        ] {
            supply(&tree, at, &low);
            std::os::unix::fs::symlink(tree.join(at), r.join(name)).unwrap();
        }
        assert_eq!((read(&r), source(&r)), (Power::Mains, Source::Unsure));
        supply(&r, "BAT0", &low);
        assert_eq!(source(&r), Source::Draining);
        supply(&r, "BAT1", &[low[0], low[2]]);
        assert_eq!(source(&r), Source::Unsure, "one with no level");
        let _ = std::fs::remove_dir_all(&r);
        let _ = std::fs::remove_dir_all(&tree);
    }

    #[test]
    fn the_time_left_is_what_is_in_it_over_what_is_drawn() {
        let r = root("time");
        let battery = |status: &str, now: &str, rate: &str| {
            supply(
                &r,
                "BAT0",
                &[
                    ("type", "Battery"),
                    ("status", status),
                    ("energy_now", now),
                    ("power_now", rate),
                ],
            );
        };
        battery("Discharging", "36000000", "12000000");
        assert_eq!(minutes_left(&r), Some(180));
        battery("Discharging", "36000000", "-12000000");
        assert_eq!(minutes_left(&r), Some(180));
        for (status, now, rate) in [
            ("Charging", "36000000", "12000000"),
            ("Discharging", "36000000", "0"),
            ("Discharging", "36000000", "1"),
            ("Discharging", "lots", "12000000"),
            ("Discharging", "-5", "12000000"),
        ] {
            battery(status, now, rate);
            assert_eq!(minutes_left(&r), None, "{status} {now} {rate}");
        }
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
