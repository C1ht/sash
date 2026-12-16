// SPDX-License-Identifier: Apache-2.0

//! The settings (CLAUDE.md, "Settings and configuration"; docs/plan.md, "Usable
//! desktop", decision 2): sash-wm owns them, keeps them in its own state file and
//! offers them through sash_settings_v1 (protocols/sash-settings-v1.xml) to the shell
//! (reads) and the Settings app (reads and writes).
//!
//! Only settings sash-wm honours are here (no dead controls): appearance, accent, the
//! inactive dim and window animations (effect toggles), the default mode, focus follows cursor, the dock's
//! position and the wallpaper (the shell applies those two), and the input group:
//! keyboard layout and variant, key repeat, cursor size, pointer speed, natural
//! scrolling and tap-to-click (the last three on real devices, DRM), night light
//! (night_light.rs; DRM only) and the power times (idle.rs).
//!
//! The state file: `$XDG_STATE_HOME/sash/settings` (default `~/.local/state/sash/`),
//! "key=value" lines, mode 0600 in a 0700 directory, written through a temporary file
//! and a rename; anything that does not parse is ignored line by line (defaults
//! stand). Nothing else reads or writes it: it is compositor state, not a user config
//! file.

use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use sash_theme::{Accent, Appearance};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, backend::ClientId,
};

use crate::{
    layout::Mode,
    sash_protocols::settings::sash_settings_v1::{self, Refusal, SashSettingsV1},
    state::Sash,
    trust::Role,
};

/// The file is never read past this size.
const MAX_FILE: u64 = 64 * 1024;
/// Key repeat delays (ms) and rates (per second) offered: pickers, never free text.
pub const REPEAT_DELAYS: [u32; 5] = [250, 400, 600, 800, 1000];
pub const REPEAT_RATES: [u32; 4] = [15, 25, 40, 60];
/// Cursor sizes (docs/design.md: medium 24, large 36, extra large 48).
pub const CURSOR_SIZES: [u32; 3] = [24, 36, 48];
/// Blur strengths in logical pixels (owner, 2026-12-12: the Settings mockup's slider
/// "Blur strength 55 px"; its stops are the design's Fibonacci scale).
pub const BLUR_STRENGTHS: [u32; 5] = [13, 21, 34, 55, 89];
/// Interface font sizes (owner, 2026-12-12: "Interface font Manrope, 13 px"; the sizes
/// M14 compared by eye).
pub const FONT_SIZES: [u32; 3] = [13, 14, 15];
/// Pointer speeds in quarters of libinput's range (-1 to 1).
pub const SPEEDS: std::ops::RangeInclusive<i8> = -4..=4;

/// The dock's edge (a setting the shell applies).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockPosition {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub appearance: Appearance,
    pub accent: Accent,
    pub dim: bool,
    /// Window motion, an effect toggle (owner, 2026-12-10: default on).
    pub animations: bool,
    pub default_mode: Mode,
    pub focus_follows_cursor: bool,
    pub dock_position: DockPosition,
    /// An absolute path to a PNG or SVG file, or empty for the stand-in.
    pub wallpaper: String,
    pub keyboard_layout: String,
    pub keyboard_variant: String,
    pub repeat_delay: u32,
    pub repeat_rate: u32,
    pub cursor_size: u32,
    pub pointer_speed: i8,
    pub natural_scrolling: bool,
    pub tap_to_click: bool,
    /// The glass effect, an effect toggle (owner, 2026-12-12): off draws the panels
    /// opaque.
    pub glass: bool,
    pub blur: u32,
    /// How see-through the glass is (`transparency`: low, medium, high; owner,
    /// 2026-12-15).
    pub transparency: sash_theme::Transparency,
    /// An icon theme's directory name under /usr/share/icons; empty: the system's
    /// (Adwaita, then hicolor).
    pub icon_theme: String,
    pub font_size: u32,
    /// The clock shows 24-hour time (owner, 2026-12-13: a new setting on the closed
    /// list; key `clock.24_hour`, on or off, default on: the clock as it was).
    pub clock_24_hour: bool,
    /// The kept monitor mode (display_mode.rs): "automatic" (the M9 rule) or
    /// "WxH@mHz". Changed only through a kept trial, never by a plain set.
    pub monitor_mode: String,
    /// Night light (owner, 2026-12-14; night_light.rs): off, on or scheduled, the
    /// schedule's ends in minutes after midnight, the warmth in kelvin.
    pub night_light: crate::night_light::Mode,
    pub night_light_from: u32,
    pub night_light_to: u32,
    pub night_light_warmth: u32,
    /// Software's ratings, reviews and screenshots (owner, 2026-12-14: key
    /// `software.online`, on or off, default on). Software applies it; sash-wm only
    /// keeps it.
    pub software_online: bool,
    /// The Calculator's currency rates (owner, 2026-12-15: key `calculator.online`,
    /// on or off, default on). The Calculator applies it; sash-wm only keeps it.
    pub calculator_online: bool,
    /// The desktop folder's items on the wallpaper (owner, 2026-12-15: key
    /// `desktop.icons`, on or off, default on). The shell applies it; sash-wm only
    /// keeps it (and gives the desktop the keyboard on mod+D only while it is on).
    pub desktop_icons: bool,
    /// The lock screen preset in use (1 to LOCK_PRESETS) and the presets
    /// (docs/lock-screen-customization-investigation.md; owner, 2026-12-15): each an
    /// empty value (no preset) or `lock_preset_value`'s form. The shell shows them,
    /// Settings writes them; sash-wm only checks them and never opens a path.
    pub lock_preset: u8,
    pub lock_presets: [String; LOCK_PRESETS],
    /// Power (owner, 2026-12-16; idle.rs): minutes of no input before the screen turns
    /// off, the session locks and the computer sleeps; None is "never".
    pub power_screen_off: Option<u32>,
    pub power_lock: Option<u32>,
    pub power_sleep: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::Automatic,
            accent: Accent::Teal,
            dim: true,
            animations: true,
            default_mode: Mode::Tiled,
            focus_follows_cursor: true,
            dock_position: DockPosition::Bottom,
            wallpaper: String::new(),
            // Empty: the XKB_DEFAULT_* environment (owner, after M8), else xkb's own.
            keyboard_layout: String::new(),
            keyboard_variant: String::new(),
            repeat_delay: 600,
            repeat_rate: 25,
            cursor_size: 24,
            pointer_speed: 0,
            natural_scrolling: false,
            tap_to_click: true,
            glass: true,
            blur: crate::blur::BLUR as u32,
            transparency: sash_theme::Transparency::Medium,
            icon_theme: String::new(),
            font_size: 13,
            clock_24_hour: true,
            night_light: crate::night_light::Mode::Off,
            night_light_from: crate::night_light::DEFAULT_FROM,
            night_light_to: crate::night_light::DEFAULT_TO,
            night_light_warmth: crate::night_light::DEFAULT_WARMTH,
            monitor_mode: "automatic".into(),
            software_online: true,
            calculator_online: true,
            desktop_icons: true,
            lock_preset: 1,
            lock_presets: std::array::from_fn(|i| {
                // The first preset is today's lock screen: the music card in the middle
                // of the row, the desktop's wallpaper.
                if i == 0 {
                    "widgets=music:2:2|desktop=on".into()
                } else {
                    String::new()
                }
            }),
            power_screen_off: Some(10),
            power_lock: Some(5),
            power_sleep: None,
        }
    }
}

/// Every key, in the order they are sent.
pub const KEYS: [&str; 41] = [
    "appearance",
    "accent",
    "effects.dim",
    "effects.animations",
    "default_mode",
    "focus_follows_cursor",
    "dock_position",
    "wallpaper",
    "keyboard.layout",
    "keyboard.variant",
    "keyboard.repeat_delay",
    "keyboard.repeat_rate",
    "cursor.size",
    "pointer.speed",
    "pointer.natural_scrolling",
    "pointer.tap_to_click",
    "effects.glass",
    "glass.blur",
    "transparency",
    "icon_theme",
    "font.size",
    "clock.24_hour",
    "night_light",
    "night_light.from",
    "night_light.to",
    "night_light.warmth",
    "software.online",
    "calculator.online",
    "desktop.icons",
    "lock.preset",
    "lock.preset.1",
    "lock.preset.2",
    "lock.preset.3",
    "lock.preset.4",
    "lock.preset.5",
    "lock.preset.6",
    "lock.preset.7",
    "lock.preset.8",
    "power.screen_off",
    "power.lock",
    "power.sleep",
];

/// The minutes offered for `power.screen_off` and `power.lock`, and for `power.sleep`
/// (owner, 2026-12-14 and 2026-12-16); "never" is the other choice of each. Pickers,
/// never free text.
pub const SCREEN_OFF_MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];
pub const LOCK_MINUTES: [u32; 6] = [1, 2, 5, 10, 15, 30];
pub const SLEEP_MINUTES: [u32; 4] = [15, 30, 60, 120];

/// A power time's value: "never" or the minutes.
fn minutes_text(minutes: Option<u32>) -> String {
    minutes.map_or_else(|| "never".into(), |m| m.to_string())
}

/// Reads "never" or one of `offered`'s minutes (no sign, no leading zero).
fn parse_minutes(value: &str, offered: &[u32]) -> Option<Option<u32>> {
    if value == "never" {
        return Some(None);
    }
    offered
        .iter()
        .copied()
        .find(|m| m.to_string() == value)
        .map(Some)
}

/// A preset's value at most (a wallpaper path and the widgets; one settings event must
/// stay well under a Wayland message's 4096 bytes).
pub const LOCK_PRESET_BYTES: usize = 2048;
/// How many lock screen presets there are room for.
pub const LOCK_PRESETS: usize = 8;
/// The lock screen's widget row: cells, and a widget's sizes in cells.
pub const LOCK_CELLS: u8 = 6;
pub const LOCK_SIZES: std::ops::RangeInclusive<u8> = 1..=3;
/// The widget kinds a preset may hold (more come with their steps: K3 and K4).
pub const LOCK_WIDGETS: [&str; 3] = ["music", "calendar", "clock"];
/// A world clock's cities at most.
pub const LOCK_CITIES: usize = 3;

/// A time zone name as tzdata spells it ("Europe/Copenhagen"): 1 to 64 bytes of
/// `[A-Za-z0-9_+-/]`, no "..", no empty part. Never opened by sash-wm.
fn zone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'/'))
        && !name.contains("..")
        && name.split('/').all(|part| !part.is_empty())
}

/// A lock preset's value: empty, or fields `name=value` joined by `|`, each at most
/// once, in this order: `widgets` (`kind:size:cell` joined by `,`, the cells inside
/// the row and not overlapping), `desktop` (`on` or `off`: the preset also sets the
/// desktop wallpaper), then `wallpaper` (a wallpaper value; it takes the rest of the
/// line, so a path may hold any character `wallpaper` allows). Later fields (the
/// clock's style) go before `wallpaper`.
pub fn lock_preset_value(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.len() > LOCK_PRESET_BYTES || value.chars().any(char::is_control) {
        return false;
    }
    let (head, wallpaper) = match value.find("wallpaper=") {
        Some(0) => ("", Some(&value["wallpaper=".len()..])),
        Some(i) if value[..i].ends_with('|') => {
            (&value[..i - 1], Some(&value[i + "wallpaper=".len()..]))
        }
        Some(_) => return false,
        None => (value, None),
    };
    if wallpaper.is_some_and(|w| w.is_empty() || !wallpaper_value(w)) {
        return false;
    }
    let mut order = 0;
    for field in head.split('|').filter(|f| !f.is_empty() || head.is_empty()) {
        if field.is_empty() {
            continue;
        }
        let Some((name, v)) = field.split_once('=') else {
            return false;
        };
        let at = match name {
            "widgets" => 1,
            "desktop" => 2,
            _ => return false,
        };
        if at <= order {
            return false;
        }
        order = at;
        let ok = match name {
            "widgets" => lock_widgets(v),
            _ => parse_on_off(v).is_some(),
        };
        if !ok {
            return false;
        }
    }
    true
}

/// `kind:size:cell` widgets joined by `,` (empty: none); a world clock (`clock`) may add
/// `:zone;zone;zone`, its cities.
fn lock_widgets(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let mut taken = [false; LOCK_CELLS as usize];
    for widget in value.split(',') {
        let mut parts = widget.split(':');
        let (Some(kind), Some(size), Some(cell), cities, None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return false;
        };
        if let Some(cities) = cities {
            let n = cities.split(';').count();
            if kind != "clock" || n > LOCK_CITIES || !cities.split(';').all(zone_name) {
                return false;
            }
        }
        let (Ok(size), Ok(cell)) = (size.parse::<u8>(), cell.parse::<u8>()) else {
            return false;
        };
        if !LOCK_WIDGETS.contains(&kind)
            || !LOCK_SIZES.contains(&size)
            || cell.checked_add(size).is_none_or(|end| end > LOCK_CELLS)
        {
            return false;
        }
        for c in cell..cell + size {
            if std::mem::replace(&mut taken[c as usize], true) {
                return false;
            }
        }
    }
    true
}

/// Tests: how many keys a bind receives (the stored settings, the monitor's keys and
/// night_light.available).
#[cfg(test)]
pub const SENT_KEYS: usize = KEYS.len() + crate::display_mode::KEYS.len() + 1;

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

fn parse_on_off(value: &str) -> Option<bool> {
    match value {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// xkb layout or variant lists ("us", "us,dk", "intl"): short, a small alphabet.
fn xkb_name(value: &str, may_be_empty: bool) -> bool {
    (may_be_empty || !value.is_empty())
        && value.len() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ',' | '-'))
}

/// An icon theme's directory name: a name, never a path.
fn theme_name(value: &str) -> bool {
    value.len() <= 64
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
}

/// A wallpaper value: empty, or an absolute path without control characters ending
/// in .png, .jpg, .jpeg or .svg, in any case (the shell decodes it; sash-wm never
/// opens it).
fn wallpaper_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    value.is_empty()
        || (value.starts_with('/')
            && value.len() <= 4096
            && !value.chars().any(char::is_control)
            && [".png", ".jpg", ".jpeg", ".svg"]
                .iter()
                .any(|kind| lower.ends_with(kind)))
}

impl Settings {
    pub fn get(&self, key: &str) -> Option<String> {
        Some(match key {
            "appearance" => match self.appearance {
                Appearance::Automatic => "automatic",
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            }
            .into(),
            "accent" => self.accent.key().into(),
            "effects.dim" => on_off(self.dim),
            "effects.animations" => on_off(self.animations),
            "default_mode" => match self.default_mode {
                Mode::Tiled => "tiled",
                Mode::Floating => "floating",
            }
            .into(),
            "focus_follows_cursor" => on_off(self.focus_follows_cursor),
            "dock_position" => match self.dock_position {
                DockPosition::Bottom => "bottom",
                DockPosition::Left => "left",
                DockPosition::Right => "right",
            }
            .into(),
            "wallpaper" => self.wallpaper.clone(),
            "keyboard.layout" => self.keyboard_layout.clone(),
            "keyboard.variant" => self.keyboard_variant.clone(),
            "keyboard.repeat_delay" => self.repeat_delay.to_string(),
            "keyboard.repeat_rate" => self.repeat_rate.to_string(),
            "cursor.size" => self.cursor_size.to_string(),
            "pointer.speed" => self.pointer_speed.to_string(),
            "pointer.natural_scrolling" => on_off(self.natural_scrolling),
            "pointer.tap_to_click" => on_off(self.tap_to_click),
            "effects.glass" => on_off(self.glass),
            "glass.blur" => self.blur.to_string(),
            "transparency" => self.transparency.key().to_owned(),
            "icon_theme" => self.icon_theme.clone(),
            "font.size" => self.font_size.to_string(),
            "clock.24_hour" => on_off(self.clock_24_hour),
            "night_light" => self.night_light.key().into(),
            "night_light.from" => crate::night_light::time_text(self.night_light_from),
            "night_light.to" => crate::night_light::time_text(self.night_light_to),
            "night_light.warmth" => self.night_light_warmth.to_string(),
            "software.online" => on_off(self.software_online),
            "calculator.online" => on_off(self.calculator_online),
            "desktop.icons" => on_off(self.desktop_icons),
            "lock.preset" => self.lock_preset.to_string(),
            "power.screen_off" => minutes_text(self.power_screen_off),
            "power.lock" => minutes_text(self.power_lock),
            "power.sleep" => minutes_text(self.power_sleep),
            k if k.starts_with("lock.preset.") => {
                let n: usize = k["lock.preset.".len()..].parse().ok()?;
                self.lock_presets.get(n.checked_sub(1)?)?.clone()
            }
            _ => return None,
        })
    }

    /// Sets `key` to `value` if both are valid.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), Refusal> {
        let invalid = Refusal::InvalidValue;
        match key {
            "appearance" => {
                self.appearance = match value {
                    "automatic" => Appearance::Automatic,
                    "light" => Appearance::Light,
                    "dark" => Appearance::Dark,
                    _ => return Err(invalid),
                }
            }
            "accent" => {
                self.accent = Accent::from_key(value).ok_or(invalid)?;
            }
            "effects.dim" => self.dim = parse_on_off(value).ok_or(invalid)?,
            "effects.animations" => self.animations = parse_on_off(value).ok_or(invalid)?,
            "default_mode" => {
                self.default_mode = match value {
                    "tiled" => Mode::Tiled,
                    "floating" => Mode::Floating,
                    _ => return Err(invalid),
                }
            }
            "focus_follows_cursor" => {
                self.focus_follows_cursor = parse_on_off(value).ok_or(invalid)?
            }
            "dock_position" => {
                self.dock_position = match value {
                    "bottom" => DockPosition::Bottom,
                    "left" => DockPosition::Left,
                    "right" => DockPosition::Right,
                    _ => return Err(invalid),
                }
            }
            "wallpaper" if wallpaper_value(value) => self.wallpaper = value.into(),
            "keyboard.layout" if xkb_name(value, true) => self.keyboard_layout = value.into(),
            "keyboard.variant" if xkb_name(value, true) => self.keyboard_variant = value.into(),
            "keyboard.repeat_delay" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !REPEAT_DELAYS.contains(&v) {
                    return Err(invalid);
                }
                self.repeat_delay = v;
            }
            "keyboard.repeat_rate" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !REPEAT_RATES.contains(&v) {
                    return Err(invalid);
                }
                self.repeat_rate = v;
            }
            "cursor.size" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !CURSOR_SIZES.contains(&v) {
                    return Err(invalid);
                }
                self.cursor_size = v;
            }
            "pointer.speed" => {
                let v: i8 = value.parse().map_err(|_| invalid)?;
                if !SPEEDS.contains(&v) {
                    return Err(invalid);
                }
                self.pointer_speed = v;
            }
            "pointer.natural_scrolling" => {
                self.natural_scrolling = parse_on_off(value).ok_or(invalid)?
            }
            "pointer.tap_to_click" => self.tap_to_click = parse_on_off(value).ok_or(invalid)?,
            "effects.glass" => self.glass = parse_on_off(value).ok_or(invalid)?,
            "glass.blur" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !BLUR_STRENGTHS.contains(&v) {
                    return Err(invalid);
                }
                self.blur = v;
            }
            "transparency" => {
                self.transparency = sash_theme::Transparency::parse(value).ok_or(invalid)?
            }
            "icon_theme" if theme_name(value) => self.icon_theme = value.into(),
            "clock.24_hour" => self.clock_24_hour = parse_on_off(value).ok_or(invalid)?,
            "software.online" => self.software_online = parse_on_off(value).ok_or(invalid)?,
            "calculator.online" => self.calculator_online = parse_on_off(value).ok_or(invalid)?,
            "desktop.icons" => self.desktop_icons = parse_on_off(value).ok_or(invalid)?,
            "power.screen_off" => {
                self.power_screen_off = parse_minutes(value, &SCREEN_OFF_MINUTES).ok_or(invalid)?
            }
            "power.lock" => self.power_lock = parse_minutes(value, &LOCK_MINUTES).ok_or(invalid)?,
            "power.sleep" => {
                self.power_sleep = parse_minutes(value, &SLEEP_MINUTES).ok_or(invalid)?
            }
            "lock.preset" => {
                let v: u8 = value.parse().map_err(|_| invalid)?;
                if !(1..=LOCK_PRESETS as u8).contains(&v) {
                    return Err(invalid);
                }
                self.lock_preset = v;
            }
            k if k.starts_with("lock.preset.") => {
                let slot = k["lock.preset.".len()..]
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=LOCK_PRESETS).contains(n))
                    .ok_or(Refusal::UnknownKey)?;
                if !lock_preset_value(value) {
                    return Err(invalid);
                }
                self.lock_presets[slot - 1] = value.into();
            }
            "night_light" => {
                self.night_light = crate::night_light::Mode::parse(value).ok_or(invalid)?
            }
            "night_light.from" => {
                self.night_light_from = crate::night_light::parse_time(value).ok_or(invalid)?
            }
            "night_light.to" => {
                self.night_light_to = crate::night_light::parse_time(value).ok_or(invalid)?
            }
            "night_light.warmth" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !crate::night_light::WARMTHS.contains(&v) {
                    return Err(invalid);
                }
                self.night_light_warmth = v;
            }
            "font.size" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !FONT_SIZES.contains(&v) {
                    return Err(invalid);
                }
                self.font_size = v;
            }
            "wallpaper" | "keyboard.layout" | "keyboard.variant" | "icon_theme" => {
                return Err(invalid);
            }
            _ => return Err(Refusal::UnknownKey),
        }
        Ok(())
    }

    /// Parses the state file: valid lines apply, the rest are ignored.
    pub fn parse(text: &str) -> Self {
        let mut settings = Settings::default();
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=') {
                let (key, value) = (key.trim(), value.trim());
                if key == "monitor.mode" {
                    if crate::display_mode::Choice::parse(value).is_some() {
                        settings.monitor_mode = value.into();
                    }
                    continue;
                }
                let _ = settings.set(key, value);
            }
        }
        settings
    }

    pub fn serialize(&self) -> String {
        let mut text: String = KEYS
            .iter()
            .filter_map(|k| self.get(k).map(|v| format!("{k}={v}\n")))
            .collect();
        text.push_str(&format!("monitor.mode={}\n", self.monitor_mode));
        text
    }
}

/// Where the state file lives.
pub fn state_path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(state.join("sash/settings"))
}

pub fn load(path: &Path) -> Settings {
    match std::fs::metadata(path) {
        Ok(m) if m.len() <= MAX_FILE => std::fs::read_to_string(path)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default(),
        _ => Settings::default(),
    }
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(".settings.tmp");
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(settings.serialize().as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// The bound sash_settings_v1 objects and where the settings are kept.
#[derive(Default)]
pub struct SettingsState {
    pub values: Settings,
    /// None: not kept (the tests, unless they give a path).
    pub path: Option<PathBuf>,
    bound: Vec<SashSettingsV1>,
}

impl SettingsState {
    pub fn advertise(display: &DisplayHandle) {
        display.create_global::<Sash, SashSettingsV1, ()>(1, ());
    }
}

impl Sash {
    /// At startup: the kept settings, applied.
    pub fn load_settings(&mut self) {
        let path = state_path();
        let values = path.as_deref().map(load).unwrap_or_default();
        self.settings.path = path;
        self.settings.values = values;
        for key in KEYS {
            self.apply_setting(key);
        }
    }

    /// Makes the compositor follow one setting.
    pub fn apply_setting(&mut self, key: &str) {
        let s = self.settings.values.clone();
        match key {
            "appearance" => self.appearance = s.appearance,
            "accent" => self.accent = s.accent,
            "effects.dim" => self.dim = s.dim,
            "effects.animations" => {
                self.motion.set_enabled(s.animations);
                if !s.animations {
                    self.ghosts.get_mut().clear();
                }
            }
            "default_mode" => self.windows.layout.set_default_mode(s.default_mode),
            "focus_follows_cursor" => self.focus.follows_pointer = s.focus_follows_cursor,
            "keyboard.layout" | "keyboard.variant" => self.apply_keymap(),
            "keyboard.repeat_delay" | "keyboard.repeat_rate" => {
                if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.change_repeat_info(s.repeat_rate as i32, s.repeat_delay as i32);
                }
            }
            "cursor.size" => {
                self.cursor_theme = crate::cursor_theme::CursorTheme::with_size(s.cursor_size);
            }
            "pointer.speed" | "pointer.natural_scrolling" | "pointer.tap_to_click" => {
                if let Some(apply) = self.input_settings.as_mut() {
                    apply(&crate::settings::InputSettings::from(&s));
                }
            }
            "effects.glass" | "glass.blur" | "transparency" => self.request_redraw(),
            "night_light" | "night_light.from" | "night_light.to" | "night_light.warmth" => {
                // The ramp only: no frame is drawn for it.
                self.update_night_light();
                return;
            }
            "power.screen_off" | "power.lock" | "power.sleep" => {
                // The idle clock's timer follows the new times; nothing is drawn.
                self.idle_settings_changed();
                return;
            }
            "font.size" => {
                crate::titles::set_font_px(s.font_size);
                self.titles.reshape_all();
                self.request_redraw();
            }
            // The shell applies these.
            _ => {}
        }
        self.request_redraw();
    }

    /// The keymap: the settings' layout and variant, else the XKB_DEFAULT_*
    /// environment. A keymap that does not compile keeps the old one.
    fn apply_keymap(&mut self) {
        let s = &self.settings.values;
        if s.keyboard_layout.is_empty() {
            return;
        }
        let (layout, variant) = (s.keyboard_layout.clone(), s.keyboard_variant.clone());
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let config = smithay::input::keyboard::XkbConfig {
            layout: &layout,
            variant: &variant,
            ..Default::default()
        };
        if let Err(err) = keyboard.set_xkb_config(self, config) {
            tracing::warn!(%err, "the keyboard layout setting did not compile; kept the old keymap");
        }
    }

    fn send_settings(&self, to: &SashSettingsV1) {
        for key in KEYS {
            if let Some(value) = self.settings.values.get(key) {
                to.setting(key.into(), value);
            }
        }
        for key in crate::display_mode::KEYS {
            to.setting(key.into(), self.monitor_value(key));
        }
        to.setting(
            crate::night_light::AVAILABLE_KEY.into(),
            crate::night_light::available_text(self.night_light.available),
        );
        to.done();
    }

    /// Sends these values to every bound object, then done.
    pub fn broadcast_settings(&self, pairs: &[(String, String)]) {
        if pairs.is_empty() {
            return;
        }
        for bound in &self.settings.bound {
            for (key, value) in pairs {
                bound.setting(key.clone(), value.clone());
            }
            bound.done();
        }
    }

    /// Writes the state file (if kept).
    pub fn save_settings(&self) {
        if let Some(path) = self.settings.path.as_deref()
            && let Err(err) = save(path, &self.settings.values)
        {
            tracing::warn!(%err, "settings not saved");
        }
    }
}

/// Applies the pointer settings to the input devices (set by the DRM backend).
pub type ApplyInput = Box<dyn FnMut(&InputSettings)>;

/// The pointer settings a device takes (DRM: libinput).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputSettings {
    /// -1 to 1.
    pub speed: f64,
    pub natural_scrolling: bool,
    pub tap_to_click: bool,
}

impl From<&Settings> for InputSettings {
    fn from(s: &Settings) -> Self {
        Self {
            speed: f64::from(s.pointer_speed) / 4.0,
            natural_scrolling: s.natural_scrolling,
            tap_to_click: s.tap_to_click,
        }
    }
}

impl GlobalDispatch<SashSettingsV1, ()> for Sash {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashSettingsV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let bound = data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
        state.send_settings(&bound);
        state.settings.bound.push(bound);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::first_party(&client)
    }
}

impl Dispatch<SashSettingsV1, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &SashSettingsV1,
        request: sash_settings_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            sash_settings_v1::Request::Destroy => {}
            sash_settings_v1::Request::Set { key, value } => {
                if !may_set(crate::trust::role_of(client), &key) {
                    resource.refused(key, Refusal::ReadOnly);
                    return;
                }
                // The monitor's mode goes through its trial (display_mode.rs).
                if key.starts_with("monitor.") {
                    state.monitor_request(resource, &key, &value);
                    return;
                }
                if let Err(reason) = state.settings.values.set(&key, &value) {
                    resource.refused(key, reason);
                    return;
                }
                tracing::info!(key, "setting changed");
                state.apply_setting(&key);
                state.save_settings();
                let value = state.settings.values.get(&key).unwrap_or_default();
                state.broadcast_settings(&[(key, value)]);
                // Theme changes redraw every bar.
                state.arrange();
            }
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &SashSettingsV1, _: &()) {
        state.settings.bound.retain(|b| b != resource);
    }
}

/// Who may change a setting: Settings any; the shell only the appearance (quick
/// settings' Dark mode, owner 2026-12-13); Gallery only the wallpaper ("Set as
/// wallpaper", 2026-12-15); every other client none.
fn may_set(role: Option<Role>, key: &str) -> bool {
    match role {
        Some(Role::Settings) => true,
        Some(Role::Shell) => SHELL_KEYS.contains(&key),
        Some(Role::Gallery) => GALLERY_KEYS.contains(&key),
        _ => false,
    }
}

/// The settings the shell may change.
const SHELL_KEYS: [&str; 1] = ["appearance"];

/// The settings Gallery may change.
const GALLERY_KEYS: [&str; 1] = ["wallpaper"];

#[cfg(test)]
mod tests {
    use super::*;

    /// Transparency (owner, 2026-12-15): low, medium or high, medium by default.
    #[test]
    fn transparency_is_one_of_three() {
        let mut s = Settings::default();
        assert_eq!(s.get("transparency").as_deref(), Some("medium"));
        for good in ["low", "medium", "high"] {
            assert_eq!(s.set("transparency", good), Ok(()));
            assert_eq!(s.get("transparency").as_deref(), Some(good));
        }
        for bad in ["", "60", "Medium", "none", "high\n"] {
            assert_eq!(
                s.set("transparency", bad),
                Err(Refusal::InvalidValue),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn lock_presets_are_checked() {
        for good in [
            "",
            "widgets=music:2:2|desktop=on",
            "widgets=|desktop=off",
            "widgets=music:1:0,music:2:1,music:3:3",
            "widgets=calendar:1:0,clock:2:1:Europe/London;America/Argentina/Buenos_Aires",
            "widgets=clock:1:5",
            "desktop=on|wallpaper=/home/a/Pictures/a|b;c.jpg",
            "wallpaper=/usr/share/backgrounds/x.png",
            "widgets=music:1:5",
        ] {
            assert!(lock_preset_value(good), "{good}");
        }
        for bad in [
            "widgets=music:2:5",
            "widgets=music:4:0",
            "widgets=music:0:0",
            "widgets=music:2:0,music:1:1",
            "widgets=weather:1:0",
            "widgets=music:1:0:Europe/London",
            "widgets=clock:1:0:../../etc/passwd",
            "widgets=clock:1:0:/etc/passwd",
            "widgets=clock:1:0:a;b;c;d",
            "widgets=clock:1:0:",
            "widgets=clock:1:0:a b",
            "widgets=music:1",
            "widgets=music:1:0:9",
            "desktop=on|widgets=music:1:0",
            "desktop=maybe",
            "clock=bold",
            "widgets=music:1:0|wallpaper=relative.png",
            "widgets=music:1:0|wallpaper=",
            "widgets=music:1:0xwallpaper=/a.png",
            "widgets=music:1:0|desktop=on|desktop=off",
            "widgets=music:1:0\n",
        ] {
            let bad = bad.replace("\\n", "\n");
            assert!(!lock_preset_value(&bad), "{bad:?}");
        }
        let mut s = Settings::default();
        assert_eq!(s.set("lock.preset", "9"), Err(Refusal::InvalidValue));
        assert_eq!(s.set("lock.preset", "0"), Err(Refusal::InvalidValue));
        assert_eq!(s.set("lock.preset", "3"), Ok(()));
        assert_eq!(s.set("lock.preset.9", ""), Err(Refusal::UnknownKey));
        assert_eq!(s.set("lock.preset.0", ""), Err(Refusal::UnknownKey));
        assert_eq!(s.set("lock.preset.8", "widgets=music:3:3"), Ok(()));
        let long = format!("wallpaper=/{}.png", "a".repeat(LOCK_PRESET_BYTES));
        assert!(!lock_preset_value(&long), "over the cap");
        let again = Settings::parse(&s.serialize());
        assert_eq!(
            again.get("lock.preset.8").as_deref(),
            Some("widgets=music:3:3")
        );
        assert_eq!(again.get("lock.preset").as_deref(), Some("3"));
    }

    /// The shell's reading of a preset (sash_shell::lock_presets) and sash-wm's agree:
    /// whatever the shell writes is accepted, and whatever sash-wm accepts reads.
    #[test]
    fn lock_presets_read_the_same_in_the_shell() {
        use sash_shell::lock_presets::{Kind, Preset};
        let mut p = Preset::empty();
        assert!(lock_preset_value(&p.value()));
        for size in [3, 2, 1] {
            let mut q = p.clone();
            assert!(q.add(Kind::Music, size));
            assert!(lock_preset_value(&q.value()), "{}", q.value());
        }
        assert!(p.add(Kind::Music, 3));
        p.desktop = false;
        p.wallpaper = "/home/a/Pictures/x|y,z:w=1.jpeg".into();
        assert!(lock_preset_value(&p.value()));
        assert_eq!(Preset::parse(&p.value()).as_ref(), Some(&p));
        for value in [
            "widgets=music:2:2|desktop=on",
            "widgets=|desktop=off|wallpaper=/a.svg",
            "wallpaper=/b.PNG",
            "desktop=off",
            "widgets=music:1:0,music:1:1,music:1:2,music:1:3,music:1:4,music:1:5",
            "widgets=calendar:2:0,clock:3:2:Asia/Tokyo;Etc/GMT+1|desktop=on",
        ] {
            assert!(lock_preset_value(value), "{value}");
            assert!(Preset::parse(value).is_some(), "{value}");
        }
        let mut q = Preset::empty();
        assert!(q.add(Kind::WorldClock, 3));
        assert!(q.add(Kind::Calendar, 1));
        assert!(lock_preset_value(&q.value()), "{}", q.value());
        assert_eq!(Preset::parse(&q.value()).as_ref(), Some(&q));
        for value in [
            "widgets=music:1:255",
            "widgets=music:255:1",
            "widgets=music:2:5",
            "widgets=clock:1:0:../x",
            "widgets=calendar:1:0:Europe/London",
        ] {
            assert!(!lock_preset_value(value), "{value}");
            assert!(Preset::parse(value).is_none(), "{value}");
        }
    }

    #[test]
    fn every_key_round_trips_and_bad_values_are_refused() {
        let mut s = Settings::default();
        for key in KEYS {
            let value = s.get(key).expect("a value");
            assert_eq!(s.set(key, &value), Ok(()), "{key}");
        }
        assert_eq!(s.set("nonsense", "1"), Err(Refusal::UnknownKey));
        for (key, bad) in [
            ("appearance", "purple"),
            ("effects.dim", "yes"),
            ("effects.animations", "maybe"),
            ("keyboard.repeat_delay", "333"),
            ("cursor.size", "100"),
            ("pointer.speed", "9"),
            ("wallpaper", "relative/path.png"),
            ("wallpaper", "/etc/shadow"),
            ("wallpaper", "/home/a/picture.jpg.txt"),
            ("keyboard.layout", "us;rm -rf"),
            ("night_light", "auto"),
            ("night_light.from", "20:15"),
            ("night_light.to", "25:00"),
            ("night_light.warmth", "2700"),
            ("software.online", "1"),
            ("software.online", ""),
            ("calculator.online", "yes"),
            ("calculator.online", ""),
            ("desktop.icons", "yes"),
            ("desktop.icons", ""),
            ("power.screen_off", "3"),
            ("power.screen_off", "0"),
            ("power.screen_off", "010"),
            ("power.screen_off", "+10"),
            ("power.screen_off", "Never"),
            ("power.screen_off", ""),
            ("power.lock", "60"),
            ("power.lock", "-1"),
            ("power.sleep", "10"),
            ("power.sleep", "1"),
            ("power.sleep", "off"),
        ] {
            assert_eq!(s.set(key, bad), Err(Refusal::InvalidValue), "{key}={bad}");
        }
        assert_eq!(s, Settings::default(), "refusals change nothing");
        s.set("appearance", "light").unwrap();
        for good in ["/home/a/B.JPG", "/home/a/c.jpeg", "/home/a/d.PNG"] {
            s.set("wallpaper", good).unwrap();
        }
        s.set("wallpaper", "/usr/share/backgrounds/a.png").unwrap();
        s.set("keyboard.layout", "us,dk").unwrap();
        assert_eq!(Settings::parse(&s.serialize()), s);
        assert_eq!(
            Settings::parse("garbage\nappearance=light\ncursor.size=7\n=\n"),
            Settings {
                appearance: Appearance::Light,
                ..Settings::default()
            }
        );
    }

    /// Power (owner, 2026-12-16): screen off after 10 minutes, lock after 5, never
    /// sleep by default; every offered choice and "never" is taken and kept.
    #[test]
    fn power_times_are_pickers() {
        let mut s = Settings::default();
        assert_eq!(s.get("power.screen_off").as_deref(), Some("10"));
        assert_eq!(s.get("power.lock").as_deref(), Some("5"));
        assert_eq!(s.get("power.sleep").as_deref(), Some("never"));
        for (key, offered) in [
            ("power.screen_off", &SCREEN_OFF_MINUTES[..]),
            ("power.lock", &LOCK_MINUTES[..]),
            ("power.sleep", &SLEEP_MINUTES[..]),
        ] {
            let values = offered
                .iter()
                .map(u32::to_string)
                .chain(["never".to_owned()]);
            for value in values {
                assert_eq!(s.set(key, &value), Ok(()), "{key}={value}");
                assert_eq!(s.get(key).as_deref(), Some(value.as_str()));
                assert_eq!(Settings::parse(&s.serialize()).get(key), Some(value));
            }
        }
        assert_eq!(s.power_sleep, None);
        s.set("power.sleep", "120").unwrap();
        assert_eq!(s.power_sleep, Some(120));
    }

    #[test]
    fn the_file_is_0600() {
        let dir = std::env::temp_dir().join(format!("sash-settings-{}", std::process::id()));
        let path = dir.join("sash/settings");
        let s = Settings {
            dim: false,
            ..Settings::default()
        };
        save(&path, &s).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(load(&path), s);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
