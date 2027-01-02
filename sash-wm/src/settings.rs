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
//! stand). A file that cannot be read at all (too large, not text, not a regular file)
//! gives the defaults; it stays as it is until a setting changes, which replaces it. Nothing else reads or writes it: it is compositor state, not a user config
//! file.

use std::{
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use sash_theme::{Accent, Appearance};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, backend::ClientId,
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
/// Interface font sizes (owner, 2026-12-12: "Interface font DM Sans, 13 px"; the sizes
/// M14 compared by eye).
pub const FONT_SIZES: [u32; 3] = [13, 14, 15];
/// Pointer speeds in quarters of libinput's range (-1 to 1).
pub const SPEEDS: std::ops::RangeInclusive<i8> = -4..=4;
/// Scroll speed in percent (owner, 2026-12-19: "Scroll speed" in Keyboard and mouse):
/// every client's scrolling, wheel and touchpad, is scaled by it in sash-wm, Sash's own
/// apps and X11 apps included.
pub const SCROLL_SPEEDS: [u32; 6] = [50, 75, 100, 150, 200, 300];
/// The dock's icon sizes in logical pixels (owner, 2026-12-16: the Settings mockup's
/// slider "Icon size 55 px"; docs/design.md, "Dock", PROPOSAL): 34, 55 and 89 from the
/// Fibonacci scale, with 44 (the launcher glyph's size in the dock) and 72 (the clock's
/// width) between them. 55, today's size, is the default.
pub const DOCK_ICON_SIZES: [u32; 5] = [34, 44, 55, 72, 89];

/// What opens the launcher (`launcher.key`; owner, 2026-12-16: the Settings mockup's
/// "Open the launcher with"). Pickers, never free text. mod is Super on a real session
/// and Alt nested, as for every keybind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LauncherKey {
    /// mod+Space (the keybind table's row; the default, as before).
    #[default]
    SuperSpace,
    /// mod pressed and let go alone: no other key, button or scroll between.
    Super,
    /// Alt+F1 (Alt with neither Ctrl nor Super).
    AltF1,
}

impl LauncherKey {
    pub const ALL: [LauncherKey; 3] = [
        LauncherKey::SuperSpace,
        LauncherKey::Super,
        LauncherKey::AltF1,
    ];

    pub fn key(self) -> &'static str {
        match self {
            LauncherKey::SuperSpace => "super_space",
            LauncherKey::Super => "super",
            LauncherKey::AltF1 => "alt_f1",
        }
    }

    pub fn from_key(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == value)
    }
}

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
    /// Mouse acceleration (owner, 2026-12-22); off: libinput's flat profile.
    pub pointer_acceleration: bool,
    /// Percent, one of SCROLL_SPEEDS.
    pub scroll_speed: u32,
    /// Sash's own apps glide when they scroll (owner, 2026-12-26). Only they act on it:
    /// what clients are sent is the same either way.
    pub smooth_scrolling: bool,
    pub natural_scrolling: bool,
    pub tap_to_click: bool,
    /// The glass effect, an effect toggle (owner, 2026-12-12): off draws the panels
    /// opaque.
    pub glass: bool,
    pub blur: u32,
    /// How see-through the glass is (`transparency`: low, medium, high; owner,
    /// 2026-12-15).
    pub transparency: sash_theme::Transparency,
    /// The room between windows and around them, and how round they are (`windows.gaps`
    /// and `windows.corners`; owner, 2027-01-02): two settings, each none, small, normal
    /// or large, for every display.
    pub window_gaps: sash_theme::WindowGaps,
    pub window_corners: sash_theme::WindowCorners,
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
    /// The kept output scale (Scale S3): "1", "1.25", "1.5", "1.75" or "2" (default
    /// "1"). Changed only through a kept trial, never by a plain set.
    pub monitor_scale: String,
    /// The kept orientation (`monitor.transform`: normal, 90, 180, 270).
    pub monitor_transform: String,
    /// Multi-monitor M2.4 (docs/multi-monitor-plan.md, section 2.3): the kept mode,
    /// scale and orientation per connector (`monitor.<connector>.mode`, `.scale`,
    /// `.transform` in the state file), sorted by connector name, at most
    /// MAX_SAVED_OUTPUTS. Only real displays (DRM connectors) are kept; the plain
    /// `monitor.*` values above are the primary's when it is not a real display
    /// (since M4 they are no longer keys of the protocol), with the place
    /// (`.position`), `.default_mode` and `.dock_position` (M4).
    pub monitor_outputs: Vec<(String, OutputSaved)>,
    /// The display chosen as the primary (`monitors.primary`, multi-monitor M4.1): a
    /// connector name, empty for the first in connector order. Kept only for real
    /// displays.
    pub monitors_primary: String,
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
    /// Software's apps updated by themselves (owner, 2026-12-23: key
    /// `software.auto_update`, on or off, default off). The shell starts it; sash-wm
    /// only keeps it.
    pub software_auto_update: bool,
    /// "Keep the desktop smooth" (owner, 2026-12-23: key `session.keep_smooth`, on or
    /// off, default on): apps in groups of their own, kept out of the last tenth of the
    /// memory. The shell applies it; sash-wm starts its own programs by it (trust.rs).
    pub keep_smooth: bool,
    /// The Calculator's currency rates (owner, 2026-12-15: key `calculator.online`,
    /// on or off, default on). The Calculator applies it; sash-wm only keeps it.
    pub calculator_online: bool,
    /// Media covers from the internet (owner, 2026-12-16: key `media.online`, on or off,
    /// default on). The shell applies it; sash-wm only keeps it.
    pub media_online: bool,
    /// The desktop folder's items on the wallpaper (owner, 2026-12-15: key
    /// `desktop.icons`, on or off, default on). The shell applies it; sash-wm only
    /// keeps it (and gives the desktop the keyboard on mod+D only while it is on).
    pub desktop_icons: bool,
    /// A short sound when a toast comes in (owner, 2026-12-20: key
    /// `notifications.sounds`, on or off, default on). The shell plays it; sash-wm only
    /// keeps it.
    pub notification_sounds: bool,
    /// What apps may use through the portals (owner, 2026-12-16: keys
    /// `privacy.location`, `privacy.camera`, `privacy.microphone`, on or off, default
    /// on). The shell's portal Lockdown backend applies them (off disables that portal
    /// for every app); sash-wm only keeps them.
    pub privacy_location: bool,
    pub privacy_camera: bool,
    pub privacy_microphone: bool,
    /// Remember recently opened files (owner, 2026-12-16: key `privacy.recent_files`,
    /// on or off, default on). Off, the launcher and Files show no Recent; sash-wm only
    /// keeps it.
    pub privacy_recent_files: bool,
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
    /// The dock (owner, 2026-12-16; the shell applies them, sash-wm only keeps them):
    /// its icon size (one of DOCK_ICON_SIZES), whether it hides until the pointer
    /// reaches its edge, and whether it shows the tray.
    pub dock_icon_size: u32,
    pub dock_autohide: bool,
    pub dock_tray: bool,
    /// Whether the dock shows the workspaces' numbers (`dock.workspaces`; owner,
    /// 2026-12-23, design 76).
    pub dock_workspaces: bool,
    /// What opens the launcher (seat.rs applies it).
    pub launcher_key: LauncherKey,
    /// A rule per app for its notifications (owner, 2026-12-16: the Settings mockup's
    /// Notifications page): `notification_rules`' form, only the apps whose rule is not
    /// the default. The shell applies it; sash-wm only checks it.
    pub notification_apps: String,
    /// The screen reader (owner, 2026-12-20, "Accessibility": key
    /// `accessibility.screen_reader`, on or off, default off): sash-wm starts and stops
    /// /usr/bin/orca (screen_reader.rs).
    pub screen_reader: bool,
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
            pointer_acceleration: true,
            scroll_speed: 100,
            smooth_scrolling: true,
            natural_scrolling: false,
            tap_to_click: true,
            glass: true,
            blur: crate::blur::BLUR as u32,
            transparency: sash_theme::Transparency::Medium,
            window_gaps: sash_theme::WindowGaps::Normal,
            window_corners: sash_theme::WindowCorners::Normal,
            icon_theme: String::new(),
            font_size: 13,
            clock_24_hour: true,
            night_light: crate::night_light::Mode::Off,
            night_light_from: crate::night_light::DEFAULT_FROM,
            night_light_to: crate::night_light::DEFAULT_TO,
            night_light_warmth: crate::night_light::DEFAULT_WARMTH,
            monitor_mode: "automatic".into(),
            monitor_scale: "1".into(),
            monitor_transform: "normal".into(),
            monitor_outputs: Vec::new(),
            monitors_primary: String::new(),
            software_online: true,
            software_auto_update: false,
            keep_smooth: true,
            calculator_online: true,
            media_online: true,
            desktop_icons: true,
            notification_sounds: true,
            privacy_location: true,
            privacy_camera: true,
            privacy_microphone: true,
            privacy_recent_files: true,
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
            dock_icon_size: 55,
            dock_autohide: false,
            dock_tray: true,
            dock_workspaces: true,
            launcher_key: LauncherKey::SuperSpace,
            notification_apps: String::new(),
            screen_reader: false,
        }
    }
}

/// Every key, in the order they are sent.
pub const KEYS: [&str; 61] = [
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
    "pointer.acceleration",
    "pointer.scroll_speed",
    "pointer.smooth_scrolling",
    "pointer.natural_scrolling",
    "pointer.tap_to_click",
    "effects.glass",
    "glass.blur",
    "transparency",
    "windows.gaps",
    "windows.corners",
    "icon_theme",
    "font.size",
    "clock.24_hour",
    "night_light",
    "night_light.from",
    "night_light.to",
    "night_light.warmth",
    "software.online",
    "software.auto_update",
    "session.keep_smooth",
    "calculator.online",
    "media.online",
    "desktop.icons",
    "notifications.sounds",
    "privacy.location",
    "privacy.camera",
    "privacy.microphone",
    "privacy.recent_files",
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
    "dock.icon_size",
    "dock.autohide",
    "dock.tray",
    "dock.workspaces",
    "launcher.key",
    "notifications.apps",
    "accessibility.screen_reader",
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
/// The three places' grids (cols, rows) and the sizes a widget may take there (cols,
/// rows; mockup 47): the centre holds one 2 x 1 widget, the sides 3 x 2 cells.
type LockPlace = (&'static str, (u8, u8), &'static [(u8, u8)]);
const LOCK_PLACES: [LockPlace; 3] = [
    ("left", (3, 2), &LOCK_SIDE_SIZES),
    ("centre", (2, 1), &[(2, 1)]),
    ("right", (3, 2), &LOCK_SIDE_SIZES),
];
const LOCK_SIDE_SIZES: [(u8, u8); 5] = [(1, 1), (2, 1), (3, 1), (1, 2), (2, 2)];
/// The lock screen picture's blur stops, px (mockup 46's slider).
const LOCK_BLUR: [&str; 5] = ["0", "13", "21", "34", "55"];
/// The plain colours a lock screen may show (sash_theme::LOCK_COLOUR_*).
const LOCK_COLOURS: [&str; 6] = ["dark", "graphite", "teal", "blue", "plum", "ember"];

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
/// once, in this order: `widgets` (the old row: `kind:size:cell` joined by `,`, the
/// cells inside the row and not overlapping) or `places` (`kind:place:col:row:cols:rows`
/// joined by `,`, inside their place and not overlapping), `desktop` (`on` or `off`: the
/// preset also sets the desktop wallpaper), `picture` (`folder` or `colour:<name>`),
/// `blur` (a stop, px), `clock` (`top`, `middle`, `bottom-left`), `date` (`on`, `off`),
/// `notifications` (`count`, `hidden`), then `wallpaper` (a wallpaper value, or with
/// `picture=folder` a folder's absolute path; it takes the rest of the line, so a path
/// may hold any character `wallpaper` allows). sash-wm never opens either path.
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
    let folder = head.split('|').any(|f| f == "picture=folder");
    let path_ok = |w: &str| {
        if folder {
            folder_value(w)
        } else {
            !w.is_empty() && wallpaper_value(w)
        }
    };
    if wallpaper.is_some_and(|w| !path_ok(w)) || (folder && wallpaper.is_none()) {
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
        let Some(at) = LOCK_FIELDS.iter().position(|f| *f == name) else {
            return false;
        };
        // `widgets` and `places` share a slot: one or the other.
        let at = at.max(1);
        if at <= order {
            return false;
        }
        order = at;
        let ok = match name {
            "widgets" => lock_widgets(v),
            "places" => lock_places(v),
            "picture" => {
                v == "folder"
                    || v.strip_prefix("colour:")
                        .is_some_and(|c| LOCK_COLOURS.contains(&c))
            }
            "blur" => LOCK_BLUR.contains(&v),
            "clock" => matches!(v, "top" | "middle" | "bottom-left"),
            "notifications" => matches!(v, "count" | "hidden"),
            _ => parse_on_off(v).is_some(),
        };
        if !ok {
            return false;
        }
    }
    true
}

/// A lock preset's fields in their order (`widgets` and `places` share the first slot).
const LOCK_FIELDS: [&str; 9] = [
    "widgets",
    "places",
    "desktop",
    "picture",
    "blur",
    "clock",
    "date",
    "notifications",
    "wallpaper",
];

/// A folder of lock screen pictures: an absolute path without control characters
/// (the shell lists it; sash-wm never opens it).
fn folder_value(value: &str) -> bool {
    value.starts_with('/') && value.len() <= 4096 && !value.chars().any(char::is_control)
}

/// `kind:place:col:row:cols:rows` widgets joined by `,` (empty: none), each a size its
/// place allows, inside the place and over no other; a world clock may add its cities
/// as in `lock_widgets`.
fn lock_places(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let mut taken: Vec<(&str, u8, u8)> = Vec::new();
    for widget in value.split(',') {
        let parts: Vec<&str> = widget.split(':').collect();
        if !(6..=7).contains(&parts.len()) || !LOCK_WIDGETS.contains(&parts[0]) {
            return false;
        }
        if let Some(cities) = parts.get(6) {
            let n = cities.split(';').count();
            if parts[0] != "clock" || n > LOCK_CITIES || !cities.split(';').all(zone_name) {
                return false;
            }
        }
        let Some(&(place, (gc, gr), sizes)) = LOCK_PLACES.iter().find(|p| p.0 == parts[1]) else {
            return false;
        };
        let mut n = parts[2..6].iter().map(|p| p.parse::<u8>().ok());
        let (Some(Some(col)), Some(Some(row)), Some(Some(cols)), Some(Some(rows))) =
            (n.next(), n.next(), n.next(), n.next())
        else {
            return false;
        };
        if !sizes.contains(&(cols, rows))
            || u16::from(col) + u16::from(cols) > u16::from(gc)
            || u16::from(row) + u16::from(rows) > u16::from(gr)
        {
            return false;
        }
        for c in col..col + cols {
            for r in row..row + rows {
                if taken.contains(&(place, c, r)) {
                    return false;
                }
                taken.push((place, c, r));
            }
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

/// The per-app notification rules (`notifications.apps`; owner, 2026-12-16): the value
/// at most (one settings event stays well under a Wayland message's 4096 bytes), the
/// apps at most, and an app id's length at most.
pub const NOTIFICATION_RULES_BYTES: usize = 2048;
pub const NOTIFICATION_APPS: usize = 34;
pub const NOTIFICATION_ID_BYTES: usize = 96;
/// The rules besides the default (banners, and the list): `panel` (kept in the list,
/// no banner) and `off` (neither). The default is never stored.
pub const NOTIFICATION_RULES: [&str; 2] = ["panel", "off"];

/// An app id as a desktop file names it without ".desktop" ("org.example.App"): 1 to
/// NOTIFICATION_ID_BYTES of `[A-Za-z0-9._-]`, starting with a letter or a digit.
fn notification_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= NOTIFICATION_ID_BYTES
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The per-app rules: empty, or `id=rule` joined by `,`, the ids in ascending byte
/// order (so each app once, and one spelling per set of rules), at most
/// NOTIFICATION_APPS, each rule one of NOTIFICATION_RULES.
pub fn notification_rules(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.len() > NOTIFICATION_RULES_BYTES {
        return false;
    }
    let mut last: Option<&str> = None;
    let mut count = 0;
    for entry in value.split(',') {
        let Some((id, rule)) = entry.split_once('=') else {
            return false;
        };
        if !notification_app_id(id)
            || !NOTIFICATION_RULES.contains(&rule)
            || last.is_some_and(|l| l >= id)
        {
            return false;
        }
        last = Some(id);
        count += 1;
        if count > NOTIFICATION_APPS {
            return false;
        }
    }
    true
}

/// Do not disturb (owner, 2026-12-16): session state the shell (quick settings) and
/// Settings set and both follow. sash-wm relays it like a setting but never stores it:
/// it is off when sash-wm starts (each login), as the shell's own state was.
pub const DND_KEY: &str = "notifications.dnd";

/// Tests: how many keys a bind receives (the stored settings, the monitor's keys,
/// night_light.available and accessibility.screen_reader.available).
#[cfg(test)]
pub const SENT_KEYS: usize =
    KEYS.len() + crate::display_mode::KEYS.len() + 1 + crate::display_mode::PER_OUTPUT.len() + 3;

/// "tiled" or "floating".
pub fn parse_mode(text: &str) -> Option<Mode> {
    match text {
        "tiled" => Some(Mode::Tiled),
        "floating" => Some(Mode::Floating),
        _ => None,
    }
}

pub fn mode_text(mode: Mode) -> &'static str {
    match mode {
        Mode::Tiled => "tiled",
        Mode::Floating => "floating",
    }
}

/// "bottom", "left" or "right".
pub fn parse_dock_position(text: &str) -> Option<DockPosition> {
    match text {
        "bottom" => Some(DockPosition::Bottom),
        "left" => Some(DockPosition::Left),
        "right" => Some(DockPosition::Right),
        _ => None,
    }
}

pub fn dock_position_text(side: DockPosition) -> &'static str {
    match side {
        DockPosition::Bottom => "bottom",
        DockPosition::Left => "left",
        DockPosition::Right => "right",
    }
}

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
            "dock_position" => dock_position_text(self.dock_position).into(),
            "wallpaper" => self.wallpaper.clone(),
            "keyboard.layout" => self.keyboard_layout.clone(),
            "keyboard.variant" => self.keyboard_variant.clone(),
            "keyboard.repeat_delay" => self.repeat_delay.to_string(),
            "keyboard.repeat_rate" => self.repeat_rate.to_string(),
            "cursor.size" => self.cursor_size.to_string(),
            "pointer.speed" => self.pointer_speed.to_string(),
            "pointer.acceleration" => on_off(self.pointer_acceleration),
            "pointer.scroll_speed" => self.scroll_speed.to_string(),
            "pointer.smooth_scrolling" => on_off(self.smooth_scrolling),
            "pointer.natural_scrolling" => on_off(self.natural_scrolling),
            "pointer.tap_to_click" => on_off(self.tap_to_click),
            "effects.glass" => on_off(self.glass),
            "glass.blur" => self.blur.to_string(),
            "transparency" => self.transparency.key().to_owned(),
            "windows.gaps" => self.window_gaps.key().to_owned(),
            "windows.corners" => self.window_corners.key().to_owned(),
            "icon_theme" => self.icon_theme.clone(),
            "font.size" => self.font_size.to_string(),
            "clock.24_hour" => on_off(self.clock_24_hour),
            "night_light" => self.night_light.key().into(),
            "night_light.from" => crate::night_light::time_text(self.night_light_from),
            "night_light.to" => crate::night_light::time_text(self.night_light_to),
            "night_light.warmth" => self.night_light_warmth.to_string(),
            "software.online" => on_off(self.software_online),
            "software.auto_update" => on_off(self.software_auto_update),
            "session.keep_smooth" => on_off(self.keep_smooth),
            "calculator.online" => on_off(self.calculator_online),
            "media.online" => on_off(self.media_online),
            "desktop.icons" => on_off(self.desktop_icons),
            "notifications.sounds" => on_off(self.notification_sounds),
            "privacy.location" => on_off(self.privacy_location),
            "privacy.camera" => on_off(self.privacy_camera),
            "privacy.microphone" => on_off(self.privacy_microphone),
            "privacy.recent_files" => on_off(self.privacy_recent_files),
            "lock.preset" => self.lock_preset.to_string(),
            "power.screen_off" => minutes_text(self.power_screen_off),
            "power.lock" => minutes_text(self.power_lock),
            "power.sleep" => minutes_text(self.power_sleep),
            "dock.icon_size" => self.dock_icon_size.to_string(),
            "dock.autohide" => on_off(self.dock_autohide),
            "dock.tray" => on_off(self.dock_tray),
            "dock.workspaces" => on_off(self.dock_workspaces),
            "launcher.key" => self.launcher_key.key().into(),
            "notifications.apps" => self.notification_apps.clone(),
            "accessibility.screen_reader" => on_off(self.screen_reader),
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
            "default_mode" => self.default_mode = parse_mode(value).ok_or(invalid)?,
            "focus_follows_cursor" => {
                self.focus_follows_cursor = parse_on_off(value).ok_or(invalid)?
            }
            "dock_position" => self.dock_position = parse_dock_position(value).ok_or(invalid)?,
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
            "pointer.acceleration" => {
                self.pointer_acceleration = parse_on_off(value).ok_or(invalid)?
            }
            "pointer.scroll_speed" => {
                let v: u32 = value.parse().map_err(|_| invalid)?;
                if !SCROLL_SPEEDS.contains(&v) {
                    return Err(invalid);
                }
                self.scroll_speed = v;
            }
            "pointer.smooth_scrolling" => {
                self.smooth_scrolling = parse_on_off(value).ok_or(invalid)?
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
            "windows.gaps" => {
                self.window_gaps = sash_theme::WindowGaps::parse(value).ok_or(invalid)?
            }
            "windows.corners" => {
                self.window_corners = sash_theme::WindowCorners::parse(value).ok_or(invalid)?
            }
            "icon_theme" if theme_name(value) => self.icon_theme = value.into(),
            "clock.24_hour" => self.clock_24_hour = parse_on_off(value).ok_or(invalid)?,
            "software.online" => self.software_online = parse_on_off(value).ok_or(invalid)?,
            "software.auto_update" => {
                self.software_auto_update = parse_on_off(value).ok_or(invalid)?
            }
            "session.keep_smooth" => self.keep_smooth = parse_on_off(value).ok_or(invalid)?,
            "calculator.online" => self.calculator_online = parse_on_off(value).ok_or(invalid)?,
            "media.online" => self.media_online = parse_on_off(value).ok_or(invalid)?,
            "desktop.icons" => self.desktop_icons = parse_on_off(value).ok_or(invalid)?,
            "notifications.sounds" => {
                self.notification_sounds = parse_on_off(value).ok_or(invalid)?
            }
            "accessibility.screen_reader" => {
                self.screen_reader = parse_on_off(value).ok_or(invalid)?
            }
            "privacy.location" => self.privacy_location = parse_on_off(value).ok_or(invalid)?,
            "privacy.camera" => self.privacy_camera = parse_on_off(value).ok_or(invalid)?,
            "privacy.microphone" => self.privacy_microphone = parse_on_off(value).ok_or(invalid)?,
            "privacy.recent_files" => {
                self.privacy_recent_files = parse_on_off(value).ok_or(invalid)?
            }
            "dock.icon_size" => {
                let size = value.parse::<u32>().map_err(|_| invalid)?;
                if !DOCK_ICON_SIZES.contains(&size) || value != size.to_string() {
                    return Err(invalid);
                }
                self.dock_icon_size = size;
            }
            "dock.autohide" => self.dock_autohide = parse_on_off(value).ok_or(invalid)?,
            "dock.tray" => self.dock_tray = parse_on_off(value).ok_or(invalid)?,
            "dock.workspaces" => self.dock_workspaces = parse_on_off(value).ok_or(invalid)?,
            "launcher.key" => self.launcher_key = LauncherKey::from_key(value).ok_or(invalid)?,
            "notifications.apps" if notification_rules(value) => {
                self.notification_apps = value.into()
            }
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
            "wallpaper" | "keyboard.layout" | "keyboard.variant" | "icon_theme"
            | "notifications.apps" => {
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
                if key == crate::display_mode::SCALE_KEY {
                    if crate::display_mode::parse_scale(value).is_some() {
                        settings.monitor_scale = value.into();
                    }
                    continue;
                }
                if key == crate::display_mode::TRANSFORM_KEY {
                    if crate::display_mode::parse_transform(value).is_some() {
                        settings.monitor_transform = value.into();
                    }
                    continue;
                }
                if key == crate::display_mode::PRIMARY_KEY {
                    if crate::display_mode::connector_name_ok(value) {
                        settings.monitors_primary = value.into();
                    }
                    continue;
                }
                if settings.parse_monitor_output(key, value) {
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
        text.push_str(&format!("monitor.scale={}\n", self.monitor_scale));
        text.push_str(&format!("monitor.transform={}\n", self.monitor_transform));
        for (connector, saved) in &self.monitor_outputs {
            text.push_str(&format!("monitor.{connector}.mode={}\n", saved.mode));
            text.push_str(&format!("monitor.{connector}.scale={}\n", saved.scale));
            text.push_str(&format!(
                "monitor.{connector}.transform={}\n",
                saved.transform
            ));
            for (field, value) in [
                ("position", &saved.position),
                ("default_mode", &saved.default_mode),
                ("dock_position", &saved.dock_position),
                (crate::brightness::FIELD, &saved.brightness),
            ] {
                if !value.is_empty() {
                    text.push_str(&format!("monitor.{connector}.{field}={value}\n"));
                }
            }
        }
        if !self.monitors_primary.is_empty() {
            text.push_str(&format!(
                "{}={}\n",
                crate::display_mode::PRIMARY_KEY,
                self.monitors_primary
            ));
        }
        text
    }
}

/// One display's kept values (`monitor.<connector>.*`, M2.4), as their texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputSaved {
    pub mode: String,
    pub scale: String,
    pub transform: String,
    /// Multi-monitor M4.1, each empty until chosen: the origin ("x,y", logical), the
    /// mode new workspaces start in ("tiled", "floating"; empty: `default_mode`) and
    /// the dock's side ("bottom", "left", "right"; empty: `dock_position`).
    pub position: String,
    pub default_mode: String,
    pub dock_position: String,
    /// The software brightness (brightness.rs; owner, 2026-12-20): "5" to "95"; empty
    /// for 100 or a display the shell drives (DDC/CI or a backlight keep their own).
    pub brightness: String,
}

impl Default for OutputSaved {
    fn default() -> Self {
        Self {
            mode: "automatic".into(),
            scale: "1".into(),
            transform: "normal".into(),
            position: String::new(),
            default_mode: String::new(),
            dock_position: String::new(),
            brightness: String::new(),
        }
    }
}

/// At most this many connectors' values are kept (the rest of the state file's lines
/// are ignored).
pub const MAX_SAVED_OUTPUTS: usize = 16;

impl Settings {
    /// The kept values of `connector`, if any.
    pub fn monitor_output(&self, connector: &str) -> Option<&OutputSaved> {
        self.monitor_outputs
            .iter()
            .find(|(c, _)| c == connector)
            .map(|(_, v)| v)
    }

    /// The kept values of `connector`, made (with the defaults) if there are none and
    /// there is room. None when MAX_SAVED_OUTPUTS are kept already.
    pub fn monitor_output_mut(&mut self, connector: &str) -> Option<&mut OutputSaved> {
        let at = match self
            .monitor_outputs
            .binary_search_by(|(c, _)| c.as_str().cmp(connector))
        {
            Ok(at) => at,
            Err(_) if self.monitor_outputs.len() >= MAX_SAVED_OUTPUTS => return None,
            Err(at) => {
                self.monitor_outputs
                    .insert(at, (connector.to_owned(), OutputSaved::default()));
                at
            }
        };
        Some(&mut self.monitor_outputs[at].1)
    }

    /// A `monitor.<connector>.<field>` line of the state file (M2.4): kept if the
    /// connector name and the value are valid.
    fn parse_monitor_output(&mut self, key: &str, value: &str) -> bool {
        let Some(rest) = key.strip_prefix("monitor.") else {
            return false;
        };
        let Some((connector, field)) = rest.rsplit_once('.') else {
            return false;
        };
        if !crate::display_mode::connector_name_ok(connector) {
            return false;
        }
        let valid = match field {
            "mode" => crate::display_mode::Choice::parse(value).is_some(),
            "scale" => crate::display_mode::parse_scale(value).is_some(),
            "transform" => crate::display_mode::parse_transform(value).is_some(),
            "position" => crate::monitors::parse_position(value).is_some(),
            "default_mode" => parse_mode(value).is_some(),
            "dock_position" => parse_dock_position(value).is_some(),
            crate::brightness::FIELD => {
                crate::brightness::parse_percent(value).is_some_and(|p| p < 100)
            }
            _ => return false,
        };
        if valid && let Some(saved) = self.monitor_output_mut(connector) {
            match field {
                "mode" => saved.mode = value.into(),
                "scale" => saved.scale = value.into(),
                "position" => saved.position = value.into(),
                "default_mode" => saved.default_mode = value.into(),
                "dock_position" => saved.dock_position = value.into(),
                crate::brightness::FIELD => saved.brightness = value.into(),
                _ => saved.transform = value.into(),
            }
        }
        true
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
    match crate::plain::read(path, MAX_FILE) {
        Ok(text) => Settings::parse(&text),
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("the settings file cannot be read: the defaults are used");
            }
            Settings::default()
        }
    }
}

pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    write_text(path, &settings.serialize())
}

/// Writes the state file through a temporary file, synced, then a rename.
fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(".settings.tmp");
    // Always a new file: one left there could be a pipe, and opening that would wait.
    let _ = std::fs::remove_file(&tmp);
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Writes the settings file on a thread of its own: the write is synced, and on a busy
/// disk a synced write on the main loop froze the whole screen (owner's log,
/// 2026-12-19: 3.5 s in the shell). Only the newest text waiting is written.
pub struct Writer {
    to_thread: Option<std::sync::mpsc::Sender<(PathBuf, String)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// At exit the last change waiting is still written.
impl Drop for Writer {
    fn drop(&mut self) {
        self.to_thread = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Writer {
    /// None when the thread cannot be started (then the file is written at once).
    pub fn start() -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel::<(PathBuf, String)>();
        let thread = std::thread::Builder::new()
            .name("settings-writer".into())
            .spawn(move || {
                while let Ok(mut next) = rx.recv() {
                    // A burst of changes: only the last one is written.
                    while let Ok(newer) = rx.try_recv() {
                        next = newer;
                    }
                    if let Err(err) = write_text(&next.0, &next.1) {
                        tracing::warn!(%err, "settings not saved");
                    }
                }
            })
            .ok()?;
        Some(Self {
            to_thread: Some(tx),
            thread: Some(thread),
        })
    }
}

/// The bound sash_settings_v1 objects and where the settings are kept.
#[derive(Default)]
pub struct SettingsState {
    pub values: Settings,
    /// None: not kept (the tests, unless they give a path).
    pub path: Option<PathBuf>,
    /// Do not disturb (DND_KEY): relayed, never stored.
    pub dnd: bool,
    /// The page the shell asked Settings for while that was starting (PAGE_KEY).
    page: Option<(String, std::time::Instant)>,
    /// The day the shell asked Calendar for while that was starting (DAY_KEY).
    day: Option<(String, std::time::Instant)>,
    bound: Vec<SashSettingsV1>,
    /// The keymap came from the settings at least once.
    keymap_set: bool,
    /// The writer thread (the real session; tests write at once).
    writer: Option<Writer>,
}

impl SettingsState {
    pub fn advertise(display: &DisplayHandle) {
        // Version 2 adds set_secure_input (the screen reader, A2).
        display.create_global::<Sash, SashSettingsV1, ()>(2, ());
    }
}

impl Sash {
    /// At startup: the kept settings, applied.
    pub fn load_settings(&mut self) {
        let path = state_path();
        let values = path.as_deref().map(load).unwrap_or_default();
        if path.is_some() && self.settings.writer.is_none() {
            self.settings.writer = Writer::start();
        }
        self.settings.path = path;
        self.settings.values = values;
        self.apply_every_setting();
        self.apply_kept_monitor();
        // Each display's software brightness on its ramp (brightness.rs).
        self.apply_all_brightness();
    }

    /// Makes the compositor follow every setting as it is now.
    pub fn apply_every_setting(&mut self) {
        for key in KEYS {
            self.apply_setting(key);
        }
    }

    /// The kept scale (Scale S3; debug builds: SASH_DEBUG_SCALE wins) and the kept
    /// orientation, applied to the outputs: the primary's (the plain values, or its
    /// connector's once kept per connector, M2.4) and every display whose values are
    /// kept per connector. Other outputs (the nested split, test outputs) keep what
    /// their backend set. On the first start with per-connector values the plain ones
    /// move to the primary's connector (plan, section 2.3).
    pub fn apply_kept_monitor(&mut self) {
        self.migrate_monitor_values();
        for m in 0..self.windows.monitors().len() {
            self.apply_kept_monitor_on(m);
        }
        // The kept arrangement and primary (M4.1).
        for m in 0..self.windows.monitors().len() {
            self.apply_kept_arrangement_on(m);
        }
        if self.windows.rearrange_monitors() {
            self.arrangement_applied(false);
        }
    }

    /// Monitor `m`'s kept scale and orientation (`apply_kept_monitor`), if it is the
    /// primary or its values are kept (a display plugged in while running, M3).
    pub fn apply_kept_monitor_on(&mut self, m: usize) {
        let Some(name) = self.windows.monitor(m).output.as_ref().map(|o| o.name()) else {
            return;
        };
        if m != self.windows.primary_index() && !self.monitor.is_saved(&name) {
            return;
        }
        let scale = crate::output::chosen_scale(self.kept_scale(&name));
        self.set_monitor_scale(m, scale);
        let transform = self.kept_transform(&name);
        self.set_monitor_transform(m, transform);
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
            "default_mode" => {
                // The mode new workspaces start in (owner, 2026-12-19); the workspaces
                // in use keep theirs. The Layout switch shows the shown workspace's, which
                // changes only if it is the unused one at the end.
                // Every display without its own choice (M4.1).
                for m in 0..self.windows.monitors().len() {
                    let mode = self.default_mode_of(m);
                    self.windows.monitor_mut(m).layout.set_new_mode(mode);
                }
                let _ = s.default_mode;
                self.refresh_window_list();
            }
            "focus_follows_cursor" => self.focus.follows_pointer = s.focus_follows_cursor,
            "keyboard.layout" | "keyboard.variant" => self.apply_keymap(),
            "keyboard.repeat_delay" | "keyboard.repeat_rate" => {
                if let Some(keyboard) = self.seat.get_keyboard() {
                    keyboard.change_repeat_info(s.repeat_rate as i32, s.repeat_delay as i32);
                }
            }
            "cursor.size" => {
                self.cursor_theme =
                    crate::cursor_theme::CursorTheme::at_scale(s.cursor_size, self.output_scale());
            }
            "pointer.speed"
            | "pointer.acceleration"
            | "pointer.natural_scrolling"
            | "pointer.tap_to_click" => {
                if let Some(apply) = self.input_settings.as_mut() {
                    apply(&crate::settings::InputSettings::from(&s));
                }
            }
            "effects.glass" | "glass.blur" | "transparency" => self.request_redraw(),
            // The sizes reach the clients with the arrange that follows a change.
            "windows.gaps" | "windows.corners" => self.apply_window_look(),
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
            "accessibility.screen_reader" => {
                // Started or stopped; nothing is drawn.
                self.sync_screen_reader();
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
        // Never set: the environment's keymap is already in use. Set and then emptied
        // (the login screen's next user): back to it, as empty names mean it.
        if s.keyboard_layout.is_empty() && !self.settings.keymap_set {
            return;
        }
        self.settings.keymap_set = true;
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
            // The login screen: the old one is another user's; the system's instead, as
            // this user's session would start with.
            if self.greeter_mode()
                && let Err(err) = keyboard.set_xkb_config(self, Default::default())
            {
                tracing::warn!(%err, "the system's keyboard layout did not compile");
            }
        }
        self.emoji.keymap_changed();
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
        // Several displays (M2.4): the connectors, then each one's keys.
        for (key, value) in self.outputs_settings() {
            to.setting(key, value);
        }
        to.setting(
            crate::night_light::AVAILABLE_KEY.into(),
            crate::night_light::available_text(self.night_light.available),
        );
        to.setting(DND_KEY.into(), on_off(self.settings.dnd));
        to.setting(
            crate::screen_reader::AVAILABLE_KEY.into(),
            crate::screen_reader::available_text(self.screen_reader.available()).into(),
        );
        to.done();
    }

    /// The shell asked for a page of Settings: told now, or when it has started.
    fn open_settings_page(&mut self, page: String) {
        let mut told = false;
        for bound in &self.settings.bound {
            let settings = bound
                .client()
                .is_some_and(|c| crate::trust::role_of(&c) == Some(Role::Settings));
            if settings {
                bound.setting(PAGE_KEY.into(), page.clone());
                bound.done();
                told = true;
            }
        }
        self.settings.page = (!told).then(|| (page, std::time::Instant::now()));
    }

    /// The clock panel asked for a day of Calendar: the window used last is told (and
    /// brought forward), or the next one to start.
    fn open_calendar_day(&mut self, day: String) {
        let calendars: Vec<_> = self
            .settings
            .bound
            .iter()
            .filter(|b| {
                b.client()
                    .is_some_and(|c| crate::trust::role_of(&c) == Some(Role::Calendar))
            })
            .cloned()
            .collect();
        match self.relay_target(&calendars) {
            Some(bound) => {
                bound.setting(DAY_KEY.into(), day);
                bound.done();
                self.settings.day = None;
            }
            None => self.settings.day = Some((day, std::time::Instant::now())),
        }
    }

    /// Software's word for the shell (an app to pin, an app that is ready): passed on to
    /// the shell only, never kept, logged or recorded.
    fn tell_shell(&self, key: String, value: String) {
        for bound in &self.settings.bound {
            let shell = bound
                .client()
                .is_some_and(|c| crate::trust::role_of(&c) == Some(Role::Shell));
            if shell {
                bound.setting(key.clone(), value.clone());
                bound.done();
            }
        }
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

    /// Sets the default mode (the mode new workspaces start in; owner, 2026-12-19) as
    /// Settings would: kept, applied, and sent to every bound client (Settings shows it
    /// live). The debug toggle comes here; quick settings' Layout switch does not (it
    /// changes the shown workspace only). Nothing more happens if it is already `mode`.
    pub fn set_default_mode_setting(&mut self, mode: Mode) {
        let changed = self.settings.values.default_mode != mode;
        self.settings.values.default_mode = mode;
        self.forget_monitor_choices("default_mode");
        // Applied even when the kept value is the same: the layout's may differ (a
        // test or the debug toggle set it directly).
        self.apply_setting("default_mode");
        if !changed {
            return;
        }
        tracing::info!(key = "default_mode", "setting changed");
        self.save_settings();
        let value = self.settings.values.get("default_mode").unwrap_or_default();
        self.broadcast_settings(&[("default_mode".into(), value)]);
        self.send_monitor_choices();
    }

    /// Writes the state file (if kept).
    pub fn save_settings(&self) {
        let Some(path) = self.settings.path.as_deref() else {
            return;
        };
        if let Some(tx) = self
            .settings
            .writer
            .as_ref()
            .and_then(|w| w.to_thread.as_ref())
        {
            let job = (path.to_path_buf(), self.settings.values.serialize());
            if tx.send(job).is_ok() {
                return;
            }
        }
        if let Err(err) = save(path, &self.settings.values) {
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
    /// Mice only; off: the flat profile.
    pub acceleration: bool,
    pub natural_scrolling: bool,
    pub tap_to_click: bool,
}

impl From<&Settings> for InputSettings {
    fn from(s: &Settings) -> Self {
        Self {
            speed: f64::from(s.pointer_speed) / 4.0,
            acceleration: s.pointer_acceleration,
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
        if crate::trust::role_of(client) == Some(Role::Settings)
            && let Some((page, asked)) = state.settings.page.take()
            && asked.elapsed() < PAGE_WAIT
        {
            bound.setting(PAGE_KEY.into(), page);
            bound.done();
        }
        if crate::trust::role_of(client) == Some(Role::Calendar)
            && let Some((day, asked)) = state.settings.day.take()
            && asked.elapsed() < PAGE_WAIT
        {
            bound.setting(DAY_KEY.into(), day);
            bound.done();
        }
        state.settings.bound.push(bound);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::settings_allowed(&client)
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
            sash_settings_v1::Request::SetSecureInput { on } => {
                state.set_secure_input(client.id(), on != 0);
            }
            sash_settings_v1::Request::Set { key, value } => {
                if !may_set(crate::trust::role_of(client), &key) {
                    resource.refused(key, Refusal::ReadOnly);
                    return;
                }
                // The login screen's: applied together, never on trial, never saved.
                if crate::trust::role_of(client) == Some(Role::Greeter) {
                    if let Err(reason) = state.greeter_set(&key, &value) {
                        resource.refused(key, reason);
                    }
                    return;
                }
                // Do not disturb: relayed to every bound client, never stored.
                if key == DND_KEY {
                    match parse_on_off(&value) {
                        Some(on) => {
                            state.settings.dnd = on;
                            state.broadcast_settings(&[(key, value)]);
                        }
                        None => resource.refused(key, Refusal::InvalidValue),
                    }
                    return;
                }
                // The page Settings opens at: for Settings only, never stored; nothing
                // is opened while locked.
                if key == PAGE_KEY {
                    if crate::trust::role_of(client) != Some(Role::Shell)
                        || state.session_lock.active()
                    {
                        resource.refused(key, Refusal::ReadOnly);
                    } else if !PAGES.contains(&value.as_str()) && value != WALLPAPER_PLACE {
                        resource.refused(key, Refusal::InvalidValue);
                    } else {
                        state.open_settings_page(value);
                    }
                    return;
                }
                // The day Calendar opens at: for Calendar only, never stored or logged;
                // nothing is opened while locked.
                if key == DAY_KEY {
                    if crate::trust::role_of(client) != Some(Role::Shell)
                        || state.session_lock.active()
                    {
                        resource.refused(key, Refusal::ReadOnly);
                    } else if !valid_day(&value) {
                        resource.refused(key, Refusal::InvalidValue);
                    } else {
                        state.open_calendar_day(value);
                    }
                    return;
                }
                // An app for the shell, named by Software: relayed, never stored.
                if SOFTWARE_RELAYS.contains(&key.as_str()) {
                    if crate::trust::role_of(client) != Some(Role::Software) {
                        resource.refused(key, Refusal::ReadOnly);
                    } else if !crate::software::valid_app_id(&value) {
                        resource.refused(key, Refusal::InvalidValue);
                    } else {
                        state.tell_shell(key, value);
                    }
                    return;
                }
                // Brightness (brightness.rs): relayed for the displays the shell
                // drives, the software dimming for the rest.
                if crate::brightness::is_key(&key) {
                    if let Err(reason) =
                        state.brightness_request(crate::trust::role_of(client), &key, &value)
                    {
                        resource.refused(key, reason);
                    }
                    return;
                }
                // The monitor's mode goes through its trial (display_mode.rs).
                if key.starts_with("monitor.")
                    || key == crate::display_mode::MONITORS_KEY
                    || key == crate::display_mode::PRIMARY_KEY
                {
                    state.monitor_request(resource, &key, &value);
                    return;
                }
                if let Err(reason) = state.settings.values.set(&key, &value) {
                    resource.refused(key, reason);
                    return;
                }
                tracing::info!(key, "setting changed");
                // The global default mode and dock side are every display's (M4.1).
                state.forget_monitor_choices(&key);
                state.apply_setting(&key);
                state.save_settings();
                let value = state.settings.values.get(&key).unwrap_or_default();
                let every_display = key == "default_mode" || key == "dock_position";
                // Whether the screen reader is there is checked again as it is turned on.
                let mut pairs = vec![(key.clone(), value)];
                if key == "accessibility.screen_reader" {
                    pairs.push((
                        crate::screen_reader::AVAILABLE_KEY.into(),
                        crate::screen_reader::available_text(state.screen_reader.available())
                            .into(),
                    ));
                }
                state.broadcast_settings(&pairs);
                if every_display {
                    state.send_monitor_choices();
                    state.request_redraw();
                }
                // Theme changes redraw every bar.
                state.arrange();
            }
        }
    }

    fn destroyed(state: &mut Self, client: ClientId, resource: &SashSettingsV1, _: &()) {
        state.settings.bound.retain(|b| b != resource);
        // A secure-input flag goes with the client's last object.
        if !state
            .settings
            .bound
            .iter()
            .any(|b| b.client().is_some_and(|c| c.id() == client))
        {
            state.set_secure_input(client, false);
        }
    }
}

/// Who may change a setting: Settings any; the shell only the appearance (quick
/// settings' Dark mode, owner 2026-12-13), Do not disturb (2026-12-16) and the dock's own
/// (design 76, 2026-12-23); Gallery only the wallpaper ("Set as
/// wallpaper", 2026-12-15); every other client none.
fn may_set(role: Option<Role>, key: &str) -> bool {
    match role {
        Some(Role::Settings) => true,
        // The shell drives monitors' brightness (brightness.rs checks which key).
        Some(Role::Shell) => {
            SHELL_KEYS.contains(&key)
                || (key.starts_with("monitor.") && key.ends_with(".dock_position"))
                || (crate::brightness::is_key(key) && key != crate::brightness::READ_KEY)
        }
        // The chosen user's (greeter.rs); nothing is saved in greeter mode.
        Some(Role::Greeter) => crate::greeter::may_set(key),
        Some(Role::Gallery) => GALLERY_KEYS.contains(&key),
        Some(Role::Software) => key == AUTO_UPDATE_KEY || SOFTWARE_RELAYS.contains(&key),
        _ => false,
    }
}

/// The settings the shell may change: the last four in the dock's own menu (design 76),
/// with a display's own dock side.
const SHELL_KEYS: [&str; 8] = [
    "appearance",
    DND_KEY,
    PAGE_KEY,
    DAY_KEY,
    "dock_position",
    "dock.icon_size",
    "dock.autohide",
    "dock.workspaces",
];

/// The page the shell asks Settings to open at (owner, 2026-12-22, the menu on your
/// name; 2026-12-23, the launcher's search): a request relayed to Settings, not a
/// setting.
const PAGE_KEY: &str = "settings.page";
/// The pages it may name, every page of Settings; anything else is refused. The
/// launcher's list and Settings' own have the same names
/// (tests::settings_page::the_three_lists_are_the_same).
pub const PAGES: [&str; 18] = [
    "network",
    "bluetooth",
    "displays",
    "power",
    "sound",
    "appearance",
    "lock-screen",
    "desktop",
    "notifications",
    "apps",
    "users",
    "privacy",
    "keyboard",
    "accessibility",
    "date-time",
    "storage",
    "updates",
    "about",
];
/// Where the wallpaper is chosen, a part of the Appearance page: the one place besides
/// the pages the shell may name (the desktop's menu; 2026-12-25).
pub const WALLPAPER_PLACE: &str = "wallpaper";
/// The day the clock panel asks Calendar to open at (design 81): a request relayed to
/// Calendar, not a setting.
const DAY_KEY: &str = "calendar.day";

/// A day of the calendar as YYYY-MM-DD, nothing else.
fn valid_day(value: &str) -> bool {
    let b = value.as_bytes();
    let digits = |r: std::ops::Range<usize>| {
        b[r].iter().try_fold(0u32, |n, c| {
            c.is_ascii_digit().then(|| n * 10 + u32::from(c - b'0'))
        })
    };
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Some(y), Some(m), Some(d)) = (digits(0..4), digits(5..7), digits(8..10)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    y > 0 && (1..=days).contains(&d)
}

/// How long Settings (or Calendar) has to start for a page or a day asked for.
const PAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(13);

/// The setting Software may change (the switch on its Updates page).
const AUTO_UPDATE_KEY: &str = "software.auto_update";
/// What Software asks of the shell, each with an app id (owner, 2026-12-23): pin it to
/// the dock; say that it is installed, when Software's window was closed before the
/// download ended. Requests relayed to the shell, not settings.
const SOFTWARE_RELAYS: [&str; 2] = ["dock.pin", "software.finished"];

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

    /// Window gaps and corners (owner, 2027-01-02): four values each, normal by default,
    /// kept apart from each other and through the state file.
    #[test]
    fn window_gaps_and_corners_are_one_of_four() {
        let mut s = Settings::default();
        for (key, other) in [
            ("windows.gaps", "windows.corners"),
            ("windows.corners", "windows.gaps"),
        ] {
            assert!(KEYS.contains(&key));
            assert_eq!(s.get(key).as_deref(), Some("normal"));
            for good in ["none", "small", "large", "normal"] {
                assert_eq!(s.set(key, good), Ok(()));
                assert_eq!(s.get(key).as_deref(), Some(good));
                assert_eq!(s.get(other).as_deref(), Some("normal"), "{other} stays");
                let kept = s.serialize();
                assert!(kept.contains(&format!("{key}={good}\n")), "{kept}");
                assert_eq!(Settings::parse(&kept), s);
            }
            for bad in ["", "Large", "13", "normal ", "medium", "0"] {
                assert_eq!(s.set(key, bad), Err(Refusal::InvalidValue), "{key}={bad:?}");
            }
            assert_eq!(s, Settings::default(), "refusals change nothing");
            // A value this Sash does not know falls back to the default.
            assert_eq!(Settings::parse(&format!("{key}=huge\n")), s);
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
            // The places, the picture, the clock (mockups 46 and 47).
            "places=|desktop=on",
            "places=music:centre:0:0:2:1,calendar:left:1:0:2:2,clock:right:0:1:3:1:Asia/Tokyo",
            "places=music:left:0:0:1:2,calendar:left:1:1:1:1|desktop=off",
            "places=|desktop=on|picture=colour:teal|wallpaper=/kept.jpg",
            "places=|picture=folder|wallpaper=/home/a/Pictures/Lock folder",
            "widgets=music:2:2|desktop=on|blur=34|clock=bottom-left|date=off|notifications=hidden",
            "clock=middle|wallpaper=/a.png",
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
            "widgets=music:2:2|places=music:centre:0:0:2:1",
            "places=|widgets=music:2:2",
            "places=music:middle:0:0:2:1",
            "places=music:centre:0:0:1:1",
            "places=music:centre:1:0:2:1",
            "places=music:left:2:0:2:1",
            "places=music:left:0:1:1:2",
            "places=music:left:0:0:3:2",
            "places=music:left:0:0:1:1,calendar:left:0:0:2:1",
            "places=music:left:0:0:1",
            "places=music:left:0:0:1:1:9",
            "places=weather:left:0:0:1:1",
            "places=clock:left:0:0:1:1:../x",
            "places=music:left:-1:0:1:1",
            "picture=colour:red",
            "picture=own|wallpaper=/a.png",
            "picture=desktop",
            "picture=folder",
            "picture=folder|wallpaper=relative",
            "blur=12",
            "blur=034",
            "clock=bottom",
            "date=maybe",
            "notifications=full",
            "blur=13|picture=colour:teal",
            "clock=top|clock=top",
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
        // The places' editor and the look: whatever it writes is accepted and reads back.
        use sash_shell::lock_presets::{ClockPlace, Notices, Place, Source, Span, Swatch};
        let mut r = Preset::empty();
        r.reset();
        assert!(lock_preset_value(&r.value()), "{}", r.value());
        r.add_at(Kind::Calendar, Place::Left, 1, 0, Span { cols: 2, rows: 2 })
            .expect("room");
        r.add_at(
            Kind::WorldClock,
            Place::Right,
            0,
            1,
            Span { cols: 3, rows: 1 },
        )
        .expect("room");
        r.cities = vec!["Asia/Tokyo".into()];
        r.blur = 55;
        r.clock = ClockPlace::BottomLeft;
        r.date = false;
        r.notices = Notices::Hidden;
        for source in [
            Source::Colour(Swatch::Ember),
            Source::Folder,
            Source::Desktop,
        ] {
            r.source = source;
            r.folder = "/home/a/Pictures/Lock".into();
            r.wallpaper = "/home/a/x.png".into();
            assert!(lock_preset_value(&r.value()), "{}", r.value());
            assert!(Preset::parse(&r.value()).is_some(), "{}", r.value());
        }
        for value in [
            "places=calendar:left:1:0:2:2,music:centre:0:0:2:1|desktop=on|blur=21",
            "places=|picture=folder|wallpaper=/p",
            "widgets=music:2:2|clock=middle|notifications=hidden",
        ] {
            assert!(lock_preset_value(value), "{value}");
            assert!(Preset::parse(value).is_some(), "{value}");
        }
        for value in [
            "widgets=music:1:255",
            "widgets=music:255:1",
            "widgets=music:2:5",
            "widgets=clock:1:0:../x",
            "widgets=calendar:1:0:Europe/London",
            "places=music:left:0:0:2:2,clock:left:1:1:1:1",
            "places=music:right:0:0:3:2",
            "picture=colour:pink",
            "blur=8",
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
            ("software.auto_update", "yes"),
            ("software.auto_update", ""),
            ("session.keep_smooth", "yes"),
            ("session.keep_smooth", ""),
            ("calculator.online", "yes"),
            ("calculator.online", ""),
            ("media.online", "yes"),
            ("media.online", ""),
            ("desktop.icons", "yes"),
            ("desktop.icons", ""),
            ("notifications.sounds", "yes"),
            ("notifications.sounds", ""),
            ("privacy.location", "yes"),
            ("privacy.location", ""),
            ("privacy.camera", "true"),
            ("privacy.camera", "ON"),
            ("privacy.microphone", "1"),
            ("privacy.microphone", ""),
            ("privacy.recent_files", "no"),
            ("privacy.recent_files", ""),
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
            ("dock.icon_size", "56"),
            ("dock.icon_size", "055"),
            ("dock.icon_size", "+55"),
            ("dock.icon_size", "55px"),
            ("dock.icon_size", ""),
            ("dock.autohide", "yes"),
            ("dock.autohide", ""),
            ("dock.tray", "true"),
            ("dock.tray", ""),
            ("dock.workspaces", "yes"),
            ("dock.workspaces", ""),
            ("launcher.key", "Super"),
            ("launcher.key", "super+space"),
            ("launcher.key", "ctrl_escape"),
            ("launcher.key", ""),
            ("accessibility.screen_reader", "yes"),
            ("accessibility.screen_reader", "On"),
            ("accessibility.screen_reader", ""),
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

    /// The dock and the launcher key (owner, 2026-12-16): today's dock and mod+Space by
    /// default; every offered value is taken and kept.
    #[test]
    fn dock_settings_and_the_launcher_key_are_pickers() {
        let mut s = Settings::default();
        assert_eq!(s.get("dock.icon_size").as_deref(), Some("55"));
        assert_eq!(s.get("dock.autohide").as_deref(), Some("off"));
        assert_eq!(s.get("dock.tray").as_deref(), Some("on"));
        assert_eq!(s.get("dock.workspaces").as_deref(), Some("on"));
        assert_eq!(s.get("launcher.key").as_deref(), Some("super_space"));
        let sizes = DOCK_ICON_SIZES.map(|n| n.to_string());
        let keys = LauncherKey::ALL.map(|k| k.key().to_owned());
        let on_off = ["on".to_owned(), "off".to_owned()];
        for (key, values) in [
            ("dock.icon_size", &sizes[..]),
            ("dock.autohide", &on_off[..]),
            ("dock.tray", &on_off[..]),
            ("dock.workspaces", &on_off[..]),
            ("launcher.key", &keys[..]),
        ] {
            for value in values {
                assert_eq!(s.set(key, value), Ok(()), "{key}={value}");
                assert_eq!(s.get(key).as_deref(), Some(value.as_str()));
                assert_eq!(
                    Settings::parse(&s.serialize()).get(key).as_ref(),
                    Some(value)
                );
            }
        }
        assert_eq!(s.dock_icon_size, 89);
        // The shell offers the same sizes (it reads any other as the default).
        assert_eq!(
            DOCK_ICON_SIZES.map(|n| n as i32),
            sash_shell::dock::ICON_SIZES
        );
        assert!(!s.dock_autohide && !s.dock_tray && !s.dock_workspaces);
        assert_eq!(s.launcher_key, LauncherKey::AltF1);
        // Settings changes them; the shell those its dock's own menu has (design 76).
        for (key, shell) in [
            ("dock_position", true),
            ("monitor.DP-1.dock_position", true),
            ("dock.icon_size", true),
            ("dock.autohide", true),
            ("dock.workspaces", true),
            ("dock.tray", false),
            ("launcher.key", false),
            ("monitor.DP-1.position", false),
            ("monitor.DP-1.scale", false),
            ("monitor.DP-1.default_mode", false),
            ("monitors.primary", false),
        ] {
            assert!(may_set(Some(Role::Settings), key));
            assert_eq!(may_set(Some(Role::Shell), key), shell, "{key}");
            for other in [
                None,
                Some(Role::Gallery),
                Some(Role::Software),
                Some(Role::Files),
            ] {
                assert!(!may_set(other, key), "{key}");
            }
        }
    }

    /// Software may change only its own switch and name an app to the shell; the shell
    /// changes neither (owner, 2026-12-23).
    #[test]
    fn who_may_set_what_software_uses() {
        assert!(!Settings::default().software_auto_update, "off at first");
        for key in ["software.auto_update", "dock.pin", "software.finished"] {
            assert!(may_set(Some(Role::Software), key), "{key}");
            assert!(!may_set(Some(Role::Shell), key), "{key}");
            assert!(!may_set(Some(Role::Files), key), "{key}");
            assert!(!may_set(None, key), "{key}");
        }
        for key in ["software.online", "appearance", "notifications.dnd"] {
            assert!(!may_set(Some(Role::Software), key), "{key}");
        }
    }

    /// The per-app notification rules (owner, 2026-12-16): ascending ids, each once, a
    /// strict alphabet, two rules, capped in apps, id length and bytes; kept in the file.
    #[test]
    fn notification_rules_are_checked() {
        for good in [
            "",
            "com.discordapp.Discord=panel",
            "a=off,b=panel,org.telegram.desktop=off",
            "9app=off,A-b_c.d=panel",
        ] {
            assert!(notification_rules(good), "{good}");
        }
        for bad in [
            "b=off,a=off",
            "a=off,a=panel",
            "a=banner",
            "a=",
            "=off",
            "a",
            "a=off,",
            ",a=off",
            ".a=off",
            "-a=off",
            "a b=off",
            "a/b=off",
            "../a=off",
            "a=off\nb=off",
            "a=off;b=off",
            "a=off=off",
            "a=OFF",
        ] {
            let bad = bad.replace("\\n", "\n");
            assert!(!notification_rules(&bad), "{bad:?}");
        }
        let long_id = format!("{}=off", "a".repeat(NOTIFICATION_ID_BYTES + 1));
        assert!(!notification_rules(&long_id), "an id over its cap");
        let at_cap = format!("{}=off", "a".repeat(NOTIFICATION_ID_BYTES));
        assert!(notification_rules(&at_cap));
        let many = |n: usize| {
            (0..n)
                .map(|i| format!("app{i:03}=off"))
                .collect::<Vec<_>>()
                .join(",")
        };
        assert!(notification_rules(&many(NOTIFICATION_APPS)));
        assert!(
            !notification_rules(&many(NOTIFICATION_APPS + 1)),
            "too many apps"
        );
        let bytes = (0..20)
            .map(|i| format!("{}{i:02}=panel", "b".repeat(NOTIFICATION_ID_BYTES - 2)))
            .collect::<Vec<_>>()
            .join(",");
        assert!(bytes.len() > NOTIFICATION_RULES_BYTES);
        assert!(!notification_rules(&bytes), "over the byte cap");
        let mut s = Settings::default();
        assert_eq!(s.get("notifications.apps").as_deref(), Some(""));
        assert_eq!(
            s.set("notifications.apps", "b=panel,a=off"),
            Err(Refusal::InvalidValue)
        );
        assert_eq!(s.set("notifications.apps", "a=off,b=panel"), Ok(()));
        let again = Settings::parse(&s.serialize());
        assert_eq!(
            again.get("notifications.apps").as_deref(),
            Some("a=off,b=panel")
        );
        assert!(may_set(Some(Role::Settings), "notifications.apps"));
        assert!(!may_set(Some(Role::Shell), "notifications.apps"));
        assert!(!may_set(None, "notifications.apps"));
    }

    /// Do not disturb is relayed, never stored: not a setting of the file, settable by
    /// Settings and the shell only.
    #[test]
    fn do_not_disturb_is_never_stored() {
        let mut s = Settings::default();
        assert_eq!(s.set(DND_KEY, "on"), Err(Refusal::UnknownKey));
        assert!(!s.serialize().contains(DND_KEY));
        let read = Settings::parse(&format!("{DND_KEY}=on\n"));
        assert_eq!(read, Settings::default());
        assert!(may_set(Some(Role::Settings), DND_KEY));
        assert!(may_set(Some(Role::Shell), DND_KEY));
        assert!(!may_set(Some(Role::Gallery), DND_KEY));
        assert!(!may_set(None, DND_KEY));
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

    /// Whatever has the settings file's name, reading it never waits, gives the
    /// defaults and changes nothing; the next save puts a plain file there, also when
    /// the temporary file's name is taken by a pipe.
    #[test]
    fn a_settings_file_that_is_no_file_is_the_defaults_and_never_waited_for() {
        use std::os::unix::fs::{FileTypeExt, symlink};
        let dir = std::env::temp_dir().join(format!("sash-settings-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        let pipe = |name: &str| {
            nix::unistd::mkfifo(&dir.join(name), nix::sys::stat::Mode::S_IRWXU).unwrap();
        };
        let kept = Settings {
            dim: false,
            ..Settings::default()
        };
        pipe("pipe");
        pipe(".settings.tmp");
        symlink("pipe", dir.join("to-pipe")).unwrap();
        symlink("/dev/zero", dir.join("to-device")).unwrap();
        symlink("nothing", dir.join("to-nothing")).unwrap();
        std::fs::write(dir.join("large"), " ".repeat(MAX_FILE as usize + 1)).unwrap();
        std::fs::write(dir.join("not-text"), b"effects.dim=off\n\xff").unwrap();
        std::fs::write(dir.join("real"), kept.serialize()).unwrap();
        symlink("real", dir.join("link")).unwrap();
        let at = dir.clone();
        crate::plain::in_time("the settings file", move || {
            for name in [
                "pipe",
                "to-pipe",
                "to-device",
                "to-nothing",
                "folder",
                "large",
                "not-text",
                "none",
            ] {
                assert_eq!(load(&at.join(name)), Settings::default(), "{name}");
            }
            // A link to a real one still works.
            assert_eq!(load(&at.join("link")), kept);
            // Reading left it alone; a changed setting replaces it.
            let pipe = at.join("pipe");
            assert!(std::fs::metadata(&pipe).unwrap().file_type().is_fifo());
            save(&pipe, &kept).unwrap();
            assert!(std::fs::symlink_metadata(&pipe).unwrap().is_file());
            assert_eq!(load(&pipe), kept);
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The writer thread keeps the main loop off the disk; the newest text wins and
    /// what waits is written before it goes away (sash-wm's exit).
    #[test]
    fn the_writer_thread_writes_the_newest_settings_at_the_latest_on_exit() {
        let dir = std::env::temp_dir().join(format!("sash-settings-writer-{}", std::process::id()));
        let path = dir.join("sash/settings");
        let writer = Writer::start().expect("a thread");
        let tx = writer.to_thread.as_ref().unwrap();
        for dim in [true, false, true, false] {
            let s = Settings {
                dim,
                ..Settings::default()
            };
            tx.send((path.clone(), s.serialize())).unwrap();
        }
        drop(writer);
        let last = Settings {
            dim: false,
            ..Settings::default()
        };
        assert_eq!(load(&path), last);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
