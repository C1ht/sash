// SPDX-License-Identifier: Apache-2.0

//! The login screen looks and behaves like the user's own lock screen (owner,
//! 2026-12-23). It runs as a user of its own, with no settings and no home to read, so
//! the shell keeps what the lock screen is drawn from and works by in one more file of
//! the folder it shares the picture in (crate::login_background):
//! `/var/lib/sash/greeter/<uid>/look`, a `key=value` a line:
//!
//! - the lock preset's `places` (or the old row's `widgets`) with the world clock's
//!   cities, `clock` and `date`, written as the preset writes them. Never its picture's
//!   path, its folder, or what notifications show;
//! - settings by their own keys (`shared_key`): the appearance (the stand-in picture's
//!   colours) and the accent (those and what the lock screen draws in it), the interface font's size, the 24-hour clock and animations,
//!   which the login screen applies to itself; night light, the cursor's size, the
//!   pointer, key repeat and per display its scale, orientation and place, which it asks
//!   sash-wm for.
//!
//! The file is another user's text to the login screen: it is taken by the picture's
//! rules (a folder and a regular file owned by that uid, writable by nobody else, no
//! links), read up to MAX_BYTES without ever waiting on it, and each line is checked by
//! itself: one that does not read leaves that value at its default and nothing else.
//! Nothing of it is logged.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use crate::{
    lock_presets::Preset,
    login_background::{own_folder, read, write},
};

/// The file's name in the user's folder.
pub const FILE: &str = "look";
/// The largest file read.
pub const MAX_BYTES: u64 = 8 * 1024;
/// At most this many displays' values are kept.
const MAX_CONNECTORS: usize = 16;
/// The preset's fields that are shared (its own names for them).
const PRESET_FIELDS: [&str; 4] = ["widgets", "places", "clock", "date"];

/// The setting that names the main display.
pub const PRIMARY: &str = "monitors.primary";

/// Settings the login screen applies to itself.
const OWN_KEYS: [&str; 4] = ["appearance", "accent", "font.size", "clock.24_hour"];
/// Settings the login screen asks sash-wm for (animations it also applies itself).
const ASKED_KEYS: [&str; 12] = [
    "effects.animations",
    "night_light",
    "night_light.from",
    "night_light.to",
    "night_light.warmth",
    "cursor.size",
    "pointer.speed",
    "pointer.acceleration",
    "pointer.natural_scrolling",
    "pointer.tap_to_click",
    "keyboard.repeat_delay",
    "keyboard.repeat_rate",
];
/// What is shared of each display.
const DISPLAY_FIELDS: [&str; 3] = ["scale", "transform", "position"];

/// `monitor.<connector>.<field>` for the shared fields: the connector and the field.
pub fn display_key(key: &str) -> Option<(&str, &str)> {
    let (connector, field) = key.strip_prefix("monitor.")?.rsplit_once('.')?;
    (connector_name(connector) && DISPLAY_FIELDS.contains(&field)).then_some((connector, field))
}

/// A connector's name as sash-wm writes it.
fn connector_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Whether the login screen asks sash-wm for `key` (besides the keyboard's layout).
pub fn asked_key(key: &str) -> bool {
    ASKED_KEYS.contains(&key) || key == PRIMARY || display_key(key).is_some()
}

fn shared_key(key: &str) -> bool {
    OWN_KEYS.contains(&key) || asked_key(key)
}

/// Whether `value` is one `key` can have (the settings' own values, sash-wm's
/// settings.rs; it checks again whatever it is asked for).
fn valid(key: &str, value: &str) -> bool {
    let one_of = |values: &[&str]| values.contains(&value);
    match key {
        "appearance" => one_of(&["automatic", "light", "dark"]),
        "accent" => sash_theme::Accent::from_key(value).is_some(),
        "font.size" => one_of(&["13", "14", "15"]),
        "clock.24_hour"
        | "effects.animations"
        | "pointer.acceleration"
        | "pointer.natural_scrolling"
        | "pointer.tap_to_click" => one_of(&["on", "off"]),
        "night_light" => one_of(&["off", "on", "scheduled"]),
        "night_light.from" | "night_light.to" => half_hour(value),
        "night_light.warmth" => one_of(&["4500", "4000", "3400"]),
        "cursor.size" => one_of(&["24", "36", "48"]),
        "pointer.speed" => one_of(&["-4", "-3", "-2", "-1", "0", "1", "2", "3", "4"]),
        "keyboard.repeat_delay" => one_of(&["250", "400", "600", "800", "1000"]),
        "keyboard.repeat_rate" => one_of(&["15", "25", "40", "60"]),
        PRIMARY => connector_name(value),
        _ => match display_key(key) {
            Some((_, "scale")) => one_of(&["1", "1.25", "1.5", "1.75", "2"]),
            Some((_, "transform")) => one_of(&["normal", "90", "180", "270"]),
            Some((_, "position")) => place(value),
            _ => false,
        },
    }
}

/// "HH:MM" on the hour or the half.
fn half_hour(value: &str) -> bool {
    value.len() == 5
        && value.split_once(':').is_some_and(|(h, m)| {
            h.len() == 2
                && h.bytes().all(|b| b.is_ascii_digit())
                && h.parse::<u8>().is_ok_and(|h| h < 24)
                && ["00", "30"].contains(&m)
        })
}

/// A display's place, "x,y" in whole logical pixels.
fn place(value: &str) -> bool {
    let number = |s: &str| {
        let digits = s.strip_prefix('-').unwrap_or(s);
        (1..=6).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
    };
    value
        .split_once(',')
        .is_some_and(|(x, y)| number(x) && number(y))
}

/// How a user's lock screen looks and behaves, as shared with the login screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoginLook {
    /// Only the widgets, the cities, the clock's place and the date.
    pub preset: Preset,
    /// Settings by key, each checked.
    settings: BTreeMap<String, String>,
}

impl LoginLook {
    /// What is shared of the user's `settings` and the lock preset in use.
    pub fn of(settings: &HashMap<String, String>, preset: &Preset) -> Self {
        let mut look = Self {
            preset: Preset {
                widgets: preset.widgets.clone(),
                placed: preset.placed.clone(),
                cities: preset.cities.clone(),
                clock: preset.clock,
                date: preset.date,
                ..Preset::default()
            },
            settings: BTreeMap::new(),
        };
        let sorted: BTreeMap<_, _> = settings.iter().collect();
        for (key, value) in sorted {
            look.keep(key, value);
        }
        look
    }

    /// Keeps a setting that is shared, valid and not there yet.
    fn keep(&mut self, key: &str, value: &str) {
        if !shared_key(key) || !valid(key, value) || self.settings.contains_key(key) {
            return;
        }
        if let Some((connector, _)) = display_key(key) {
            let known: BTreeSet<&str> = self
                .settings
                .keys()
                .filter_map(|k| display_key(k))
                .map(|(c, _)| c)
                .collect();
            if known.len() >= MAX_CONNECTORS && !known.contains(connector) {
                return;
            }
        }
        self.settings.insert(key.to_owned(), value.to_owned());
    }

    /// A shared setting's value.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }

    /// Whether changes of view are animated.
    pub fn animations(&self) -> bool {
        self.get("effects.animations") != Some("off")
    }

    pub fn is_24_hour(&self) -> bool {
        self.get("clock.24_hour") != Some("off")
    }

    pub fn font_size(&self) -> u32 {
        self.get("font.size")
            .and_then(|v| v.parse().ok())
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE)
    }

    /// The theme the shell has with these settings (the stand-in picture's colours).
    pub fn theme(&self) -> sash_ui::theme::Theme {
        theme_of(self.get("appearance"), self.get("accent"))
    }

    /// The accent of the user's lock screen; none shared, or no such one: the default.
    pub fn accent(&self) -> sash_theme::Accent {
        accent_of(self.get("accent"))
    }

    /// The file's text; empty when there is nothing to share.
    pub fn text(&self) -> String {
        let value = self.preset.value();
        let mut out = String::new();
        for field in value.split('|') {
            if let Some((name, v)) = field.split_once('=')
                && PRESET_FIELDS.contains(&name)
                && !v.is_empty()
            {
                out.push_str(field);
                out.push('\n');
            }
        }
        for (key, value) in &self.settings {
            out.push_str(&format!("{key}={value}\n"));
        }
        out
    }

    /// Reads a file's text; what does not read is left out, line by line. The first of
    /// several lines for the same thing counts.
    pub fn parse(text: &str) -> Self {
        let mut look = Self::default();
        let mut seen = BTreeSet::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if !PRESET_FIELDS.contains(&key) {
                look.keep(key, value);
                continue;
            }
            // One field, read by the preset's own reader (a "|" would start another).
            if line.contains('|') || seen.contains(key) {
                continue;
            }
            let Some(read) = Preset::parse(line) else {
                continue;
            };
            seen.insert(key);
            match key {
                "clock" => look.preset.clock = read.clock,
                "date" => look.preset.date = read.date,
                // The places win over an old row, whichever comes first.
                "widgets" if look.preset.placed.is_some() => {}
                "widgets" => {
                    look.preset.widgets = read.widgets;
                    look.preset.cities = read.cities;
                }
                _ => {
                    look.preset.widgets = Vec::new();
                    look.preset.placed = read.placed;
                    look.preset.cities = read.cities;
                }
            }
        }
        look
    }
}

/// The theme for an appearance and an accent, as the settings say them. Automatic has
/// no source yet: dark (a known limit, CLAUDE.md M18b).
pub fn theme_of(appearance: Option<&str>, accent: Option<&str>) -> sash_ui::theme::Theme {
    let mode = match appearance {
        Some("light") => sash_theme::Mode::Light,
        _ => sash_theme::Mode::Dark,
    };
    sash_ui::theme::Theme::with(mode, accent_of(accent))
}

/// The accent as the setting says it.
pub fn accent_of(value: Option<&str>) -> sash_theme::Accent {
    value
        .and_then(sash_theme::Accent::from_key)
        .unwrap_or_default()
}

/// Shares `text` (a `LoginLook::text`) as `uid`'s; empty takes the file away. On a
/// thread of its own (it is synced); the newest of several is what stays.
pub fn share_later(dir: PathBuf, uid: u32, text: String) {
    static NEXT: Mutex<Option<String>> = Mutex::new(None);
    static WRITING: Mutex<()> = Mutex::new(());
    *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
    std::thread::spawn(move || {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let next = NEXT.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(text) = next
            && let Err(err) = share(&dir, uid, &text)
        {
            eprintln!(
                "sash-shell: the lock screen's look was not shared with the login screen ({})",
                err.kind()
            );
        }
    });
}

/// As `share_later`, now. Nothing without the shared folder.
pub fn share(dir: &Path, uid: u32, text: &str) -> io::Result<()> {
    let Some(mine) = own_folder(dir, uid)? else {
        return Ok(());
    };
    if text.is_empty() {
        return match fs::remove_file(mine.join(FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if text.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("too much to share"));
    }
    write(&mine, text.as_bytes(), FILE)
}

/// User `uid`'s look, by the shared picture's rules; None when there is none to trust.
pub fn find(dir: &Path, uid: u32) -> Option<LoginLook> {
    let bytes = read(dir, uid, FILE, MAX_BYTES)?;
    Some(LoginLook::parse(std::str::from_utf8(&bytes).ok()?))
}

#[cfg(test)]
mod tests;
