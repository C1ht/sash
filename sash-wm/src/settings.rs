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
//! scrolling and tap-to-click (the last three on real devices, DRM), and night light
//! (night_light.rs; DRM only).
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
            icon_theme: String::new(),
            font_size: 13,
            clock_24_hour: true,
            night_light: crate::night_light::Mode::Off,
            night_light_from: crate::night_light::DEFAULT_FROM,
            night_light_to: crate::night_light::DEFAULT_TO,
            night_light_warmth: crate::night_light::DEFAULT_WARMTH,
            monitor_mode: "automatic".into(),
            software_online: true,
        }
    }
}

/// Every key, in the order they are sent.
pub const KEYS: [&str; 26] = [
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
    "icon_theme",
    "font.size",
    "clock.24_hour",
    "night_light",
    "night_light.from",
    "night_light.to",
    "night_light.warmth",
    "software.online",
];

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
            "icon_theme" => self.icon_theme.clone(),
            "font.size" => self.font_size.to_string(),
            "clock.24_hour" => on_off(self.clock_24_hour),
            "night_light" => self.night_light.key().into(),
            "night_light.from" => crate::night_light::time_text(self.night_light_from),
            "night_light.to" => crate::night_light::time_text(self.night_light_to),
            "night_light.warmth" => self.night_light_warmth.to_string(),
            "software.online" => on_off(self.software_online),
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
            "icon_theme" if theme_name(value) => self.icon_theme = value.into(),
            "clock.24_hour" => self.clock_24_hour = parse_on_off(value).ok_or(invalid)?,
            "software.online" => self.software_online = parse_on_off(value).ok_or(invalid)?,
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
            "effects.glass" | "glass.blur" => self.request_redraw(),
            "night_light" | "night_light.from" | "night_light.to" | "night_light.warmth" => {
                // The ramp only: no frame is drawn for it.
                self.update_night_light();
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
/// settings' Dark mode, owner 2026-12-13); every other client none.
fn may_set(role: Option<Role>, key: &str) -> bool {
    match role {
        Some(Role::Settings) => true,
        Some(Role::Shell) => SHELL_KEYS.contains(&key),
        _ => false,
    }
}

/// The settings the shell may change.
const SHELL_KEYS: [&str; 1] = ["appearance"];

#[cfg(test)]
mod tests {
    use super::*;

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
