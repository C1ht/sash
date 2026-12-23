// SPDX-License-Identifier: Apache-2.0

//! The shared look, in folders of its own under the temporary folder (never
//! /var/lib/sash), with made-up settings.

use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use super::*;
use crate::{lock_presets::ClockPlace, login_background::own_uid};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sash-login-look-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn settings(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

const PRESET: &str = "places=calendar:left:0:0:2:2,clock:right:0:0:3:1:Asia/Tokyo;Europe/London\
                      |blur=34|clock=bottom-left|date=off|notifications=hidden\
                      |wallpaper=/home/someone/secret.png";

/// Everything shared comes back the same; the picture's path and what notifications
/// show are not in the file, nor is any setting that is not shared.
#[test]
fn a_look_goes_through_the_file() {
    let preset = Preset::parse(PRESET).expect("a preset");
    let look = LoginLook::of(
        &settings(&[
            ("appearance", "light"),
            ("clock.24_hour", "off"),
            ("font.size", "15"),
            ("effects.animations", "off"),
            ("night_light", "scheduled"),
            ("night_light.from", "20:30"),
            ("pointer.speed", "-3"),
            ("monitor.DP-1.scale", "1.5"),
            ("monitor.DP-1.position", "-2560,0"),
            ("monitor.DP-1.brightness", "40"),
            ("monitors.primary", "DP-1"),
            ("wallpaper", "/home/someone/secret.png"),
            ("notifications.apps", "secret=off"),
        ]),
        &preset,
    );
    let text = look.text();
    assert_eq!(LoginLook::parse(&text), look);
    for hidden in [
        "secret",
        "home",
        "notifications",
        "wallpaper",
        "blur",
        "brightness",
    ] {
        assert!(!text.contains(hidden), "{hidden} in the file");
    }
    assert_eq!(look.preset.placed, preset.placed);
    assert_eq!(look.preset.cities, preset.cities);
    assert_eq!(look.preset.clock, ClockPlace::BottomLeft);
    assert!(!look.preset.date);
    assert!(!look.is_24_hour() && !look.animations());
    assert_eq!(look.font_size(), 15);
    assert_eq!(look.get("monitor.DP-1.position"), Some("-2560,0"));
    // An old preset's row too.
    let row = Preset::parse("widgets=music:2:0,clock:2:2:Asia/Tokyo").expect("a row");
    let look = LoginLook::of(&HashMap::new(), &row);
    let read = LoginLook::parse(&look.text());
    assert_eq!(read, look);
    assert_eq!(read.preset.placed, None);
    assert_eq!(read.preset.widgets, row.widgets);
}

/// A line that does not read costs only itself.
#[test]
fn a_bad_value_falls_back_alone() {
    let good = "date=off\nclock.24_hour=off\n";
    for bad in [
        "clock=sideways",
        "date=off|wallpaper=/etc/passwd",
        "places=calendar:nowhere:0:0:2:2",
        "widgets=virus:1:0",
        "wallpaper=/etc/passwd",
        "font.size=99",
        "appearance=pink",
        "accent=nothing",
        "pointer.speed=5",
        "pointer.speed=+1",
        "cursor.size=4096",
        "night_light.from=24:00",
        "night_light.from=20:15",
        "night_light.from=+1:00",
        "keyboard.repeat_rate=0",
        "keyboard.layout=us",
        "monitor..scale=2",
        "monitor.DP 1.scale=2",
        "monitor.DP-1.scale=3",
        "monitor.DP-1.mode=1920x1080@60",
        "monitor.DP-1.position=1",
        "monitor.DP-1.position=1,",
        "monitor.DP-1.position=--1,0",
        "monitor.DP-1.position=1234567,0",
        "monitors.primary=../x",
        "monitors.primary=",
        "",
        "=",
        "no equals sign",
        "\u{0}\u{1}",
    ] {
        let read = LoginLook::parse(&format!("{bad}\n{good}"));
        // A bad line is left out whole; the good one after it counts.
        let want = LoginLook::parse(good);
        assert_eq!(read, want, "{bad:?}");
        assert!(!read.preset.date && !read.is_24_hour());
    }
    // The first of two counts, and only so many displays are kept.
    let twice = LoginLook::parse("font.size=14\nfont.size=15\n");
    assert_eq!(twice.font_size(), 14);
    let many: String = (0..100)
        .map(|i| format!("monitor.D-{i}.scale=2\n"))
        .collect();
    assert_eq!(LoginLook::parse(&many).settings.len(), MAX_CONNECTORS);
}

/// Every default of sash-wm's settings that is shared passes the check here.
#[test]
fn every_shared_key_has_values() {
    for (key, value) in [
        ("appearance", "automatic"),
        ("accent", "teal"),
        ("font.size", "13"),
        ("clock.24_hour", "on"),
        ("effects.animations", "on"),
        ("night_light", "off"),
        ("night_light.from", "20:00"),
        ("night_light.to", "07:00"),
        ("night_light.warmth", "4000"),
        ("cursor.size", "24"),
        ("pointer.speed", "0"),
        ("pointer.acceleration", "on"),
        ("pointer.natural_scrolling", "off"),
        ("pointer.tap_to_click", "on"),
        ("keyboard.repeat_delay", "600"),
        ("keyboard.repeat_rate", "25"),
        ("monitors.primary", "HDMI-A-1"),
        ("monitor.HDMI-A-1.scale", "1"),
        ("monitor.HDMI-A-1.transform", "normal"),
        ("monitor.HDMI-A-1.position", "0,0"),
    ] {
        assert!(shared_key(key) && valid(key, value), "{key}={value}");
    }
    for key in OWN_KEYS.iter().chain(&ASKED_KEYS) {
        assert!(!valid(key, "") && !valid(key, "\u{fffd}"), "{key}");
    }
}

#[test]
fn a_look_is_shared_found_and_taken_away() {
    let root = temp("share");
    let shared = root.join("greeter");
    fs::create_dir(&shared).unwrap();
    let uid = own_uid().unwrap();
    share(&shared, uid, "font.size=14\n").unwrap();
    assert_eq!(find(&shared, uid).expect("found").font_size(), 14);
    let file = shared.join(uid.to_string()).join(FILE);
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o644);
    share(&shared, uid, "").unwrap();
    assert!(!file.exists() && find(&shared, uid).is_none());
    share(&shared, uid, "").unwrap();
    // Nothing without the shared folder.
    share(&root.join("missing"), uid, "font.size=14\n").unwrap();
    assert!(!root.join("missing").exists());
    let _ = fs::remove_dir_all(&root);
}

/// Only the user's own regular file, writable by nobody else, of a bounded size.
#[test]
fn nothing_untrusted_is_read() {
    let root = temp("untrusted");
    let shared = root.join("greeter");
    fs::create_dir(&shared).unwrap();
    let uid = own_uid().unwrap();
    let mine = shared.join(uid.to_string());
    let file = mine.join(FILE);
    let good = "font.size=14\n";
    let again = || share(&shared, uid, good).unwrap();
    again();
    let mode = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
    mode(&file, 0o666);
    assert!(find(&shared, uid).is_none(), "others may write the file");
    mode(&file, 0o644);
    mode(&mine, 0o777);
    assert!(find(&shared, uid).is_none(), "others may write the folder");
    mode(&mine, 0o755);
    assert!(find(&shared, uid).is_some());
    // Another uid's folder that is ours.
    let other = uid.wrapping_add(1);
    fs::create_dir(shared.join(other.to_string())).unwrap();
    fs::copy(&file, shared.join(other.to_string()).join(FILE)).unwrap();
    assert!(find(&shared, other).is_none(), "not theirs");
    // A link, a pipe, not UTF-8, too large.
    let elsewhere = root.join("elsewhere");
    fs::write(&elsewhere, good).unwrap();
    fs::remove_file(&file).unwrap();
    symlink(&elsewhere, &file).unwrap();
    assert!(find(&shared, uid).is_none(), "a link");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(find(&shared, uid).is_none(), "a folder");
    fs::remove_dir(&file).unwrap();
    fs::write(&file, b"font.size=14\n\xff\n").unwrap();
    mode(&file, 0o644);
    assert!(find(&shared, uid).is_none(), "not text");
    fs::write(&file, good.repeat(1000)).unwrap();
    assert!(find(&shared, uid).is_none(), "too large");
    assert!(share(&shared, uid, &good.repeat(1000)).is_err());
    let _ = fs::remove_dir_all(&root);
}
