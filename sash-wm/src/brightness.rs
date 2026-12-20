// SPDX-License-Identifier: Apache-2.0

//! Monitor brightness (owner, 2026-12-20; docs/brightness-investigation.md). sash-wm
//! never talks to a monitor: the shell sets external monitors over DDC/CI and a laptop
//! panel through logind, and tells sash-wm so (`monitor.<connector>.brightness_via`,
//! "ddc" or "backlight"; "software" hands the display back). sash-wm keeps the keys:
//!
//! - `monitor.<connector>.brightness` (5 to 100 in steps of 5), set by Settings and
//!   the shell. For a display the shell drives it is relayed to every bound client and
//!   never stored (the monitor keeps its own value). For any other display that has a
//!   gamma ramp it is the software dimming: multiplied into the night-light ramp
//!   (`ramp_factor`), kept per connector in the state file across logins.
//! - `monitor.<connector>.brightness_via` (sent: ddc, backlight, software or none).
//! - `monitor.brightness_read` (Settings only): an event relayed once, never stored,
//!   asking the shell to read the monitors again (Settings > Displays opened).
//!
//! Software dimming is not a backlight change: black stays at the panel's black level.

use crate::state::Sash;

/// The lowest brightness offered (the panel never goes black; docs/design.md).
pub const MIN_PERCENT: u8 = 5;
/// The step every brightness moves by.
pub const STEP: u8 = 5;
/// Settings asks the shell to read the monitors again (relayed, never stored).
pub const READ_KEY: &str = "monitor.brightness_read";
/// The per-display fields.
pub const FIELD: &str = "brightness";
pub const VIA_FIELD: &str = "brightness_via";

/// Sets display `name`'s software brightness (100: none) on its gamma ramp. Some(true)
/// when the display can be dimmed, Some(false) when it cannot (no ramp, nested), None
/// when the backend could not answer now (it picks the value up itself).
pub type SetDim = Box<dyn FnMut(&str, u8) -> Option<bool>>;

/// How a display's brightness is changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The shell, over DDC/CI.
    Ddc,
    /// The shell, through logind (a laptop panel).
    Backlight,
    /// sash-wm's gamma ramp.
    Software,
    /// Nothing can change it (nested, no ramp).
    None,
}

impl Via {
    pub fn text(self) -> &'static str {
        match self {
            Via::Ddc => "ddc",
            Via::Backlight => "backlight",
            Via::Software => "software",
            Via::None => "none",
        }
    }
}

/// A value the shell may set as `brightness_via`: Some(Some(via)) claims the display,
/// Some(None) hands it back ("software").
fn parse_claim(text: &str) -> Option<Option<Via>> {
    match text {
        "ddc" => Some(Some(Via::Ddc)),
        "backlight" => Some(Some(Via::Backlight)),
        "software" => Some(None),
        _ => None,
    }
}

/// A brightness value: 5 to 100 in steps of 5, plain digits.
pub fn parse_percent(text: &str) -> Option<u8> {
    if text.is_empty() || text.len() > 3 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let p: u8 = text.parse().ok()?;
    ((MIN_PERCENT..=100).contains(&p) && p.is_multiple_of(STEP)).then_some(p)
}

/// The factor each encoded ramp value is multiplied by for a software brightness of
/// `percent` (owner, 2026-12-20): (p / 100)^(1 / 2.2), so the light is about p% of
/// full; never below MIN_PERCENT.
pub fn ramp_factor(percent: u8) -> f64 {
    let p = f64::from(percent.clamp(MIN_PERCENT, 100)) / 100.0;
    p.powf(1.0 / 2.2)
}

/// Whether `key` is one of the brightness keys a client may set.
pub fn is_key(key: &str) -> bool {
    key == READ_KEY
        || crate::display_mode::per_output_key(key)
            .is_some_and(|(_, field)| field == FIELD || field == VIA_FIELD)
}

/// sash-wm's side of the displays' brightness.
#[derive(Default)]
pub struct Brightness {
    /// The DRM backend's ramp (None nested and in tests without a stand-in).
    pub set: Option<SetDim>,
    /// The displays the shell drives (by connector; the session only).
    claims: Vec<(String, Via)>,
    /// The last value relayed for a display the shell drives (never stored).
    hardware: Vec<(String, u8)>,
    /// Software values of displays that are not kept per connector (nested split,
    /// tests); real displays keep theirs in the state file.
    session: Vec<(String, u8)>,
    /// Whether each display can be dimmed (its backend said so).
    capable: Vec<(String, bool)>,
}

fn find<T: Copy>(list: &[(String, T)], name: &str) -> Option<T> {
    list.iter().find(|(n, _)| n == name).map(|(_, v)| *v)
}

fn put<T>(list: &mut Vec<(String, T)>, name: &str, value: T) {
    match list.iter_mut().find(|(n, _)| n == name) {
        Some(entry) => entry.1 = value,
        None => list.push((name.to_owned(), value)),
    }
}

fn drop_entry<T>(list: &mut Vec<(String, T)>, name: &str) {
    list.retain(|(n, _)| n != name);
}

impl Sash {
    /// How display `name`'s brightness is changed.
    pub fn brightness_via(&self, name: &str) -> Via {
        if let Some(via) = find(&self.brightness.claims, name) {
            return via;
        }
        match (
            self.brightness.set.is_some(),
            find(&self.brightness.capable, name),
        ) {
            (true, Some(true)) => Via::Software,
            _ => Via::None,
        }
    }

    /// The software brightness kept for display `name` (100 when none).
    pub fn software_brightness(&self, name: &str) -> u8 {
        if self.monitor.is_saved(name) {
            self.settings
                .values
                .monitor_output(name)
                .and_then(|s| parse_percent(&s.brightness))
                .unwrap_or(100)
        } else {
            find(&self.brightness.session, name).unwrap_or(100)
        }
    }

    /// What the ramp of display `name` should dim to (100 while the shell drives it).
    pub fn ramp_brightness(&self, name: &str) -> u8 {
        if find(&self.brightness.claims, name).is_some() {
            100
        } else {
            self.software_brightness(name)
        }
    }

    /// The `brightness` key's value of display `name` ("" while not known or none).
    pub fn brightness_text(&self, name: &str) -> String {
        match self.brightness_via(name) {
            Via::Ddc | Via::Backlight => find(&self.brightness.hardware, name)
                .map(|p| p.to_string())
                .unwrap_or_default(),
            Via::Software => self.software_brightness(name).to_string(),
            Via::None => String::new(),
        }
    }

    /// Hands display `name`'s ramp its brightness; learns whether it can be dimmed and
    /// tells the clients when that changed.
    pub fn apply_brightness(&mut self, name: &str) {
        let before = self.brightness_via(name);
        let percent = self.ramp_brightness(name);
        let answer = match self.brightness.set.as_mut() {
            Some(set) => set(name, percent),
            None => Some(false),
        };
        // Busy: the backend takes the value itself; a display it drives has a ramp.
        let capable = answer.unwrap_or(true);
        put(&mut self.brightness.capable, name, capable);
        if self.brightness_via(name) != before {
            self.send_brightness_keys(name);
        }
    }

    /// Every display's ramp (at startup, after the settings are read).
    pub fn apply_all_brightness(&mut self) {
        let names: Vec<String> = self
            .windows
            .monitors()
            .iter()
            .filter_map(|m| m.output.as_ref().map(|o| o.name()))
            .collect();
        for name in names {
            self.apply_brightness(&name);
        }
    }

    /// The shell's connection closed: what it drove is dimmed in software again until
    /// the next shell finds the monitors (it claims them anew).
    pub fn brightness_shell_gone(&mut self) {
        let names: Vec<String> = self
            .brightness
            .claims
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        self.brightness.claims.clear();
        self.brightness.hardware.clear();
        for name in names {
            self.apply_brightness(&name);
            self.send_brightness_keys(&name);
        }
    }

    /// Display `name` went away: what the shell claimed for it is forgotten (it finds
    /// the monitor again when it comes back).
    pub fn brightness_display_gone(&mut self, name: &str) {
        drop_entry(&mut self.brightness.claims, name);
        drop_entry(&mut self.brightness.hardware, name);
        drop_entry(&mut self.brightness.capable, name);
    }

    fn send_brightness_keys(&self, name: &str) {
        if !crate::display_mode::connector_name_ok(name) {
            return;
        }
        self.broadcast_settings(&[
            (
                format!("monitor.{name}.{VIA_FIELD}"),
                self.brightness_via(name).text().into(),
            ),
            (
                format!("monitor.{name}.{FIELD}"),
                self.brightness_text(name),
            ),
        ]);
    }

    /// A set request for a brightness key (`is_key`) from a client with `role`.
    pub fn brightness_request(
        &mut self,
        role: Option<crate::trust::Role>,
        key: &str,
        value: &str,
    ) -> Result<(), crate::sash_protocols::settings::sash_settings_v1::Refusal> {
        use crate::{sash_protocols::settings::sash_settings_v1::Refusal, trust::Role};
        if key == READ_KEY {
            if role != Some(Role::Settings) {
                return Err(Refusal::ReadOnly);
            }
            // An event for the shell; never stored.
            self.broadcast_settings(&[(READ_KEY.to_owned(), "1".to_owned())]);
            return Ok(());
        }
        let Some((name, field)) = crate::display_mode::per_output_key(key) else {
            return Err(Refusal::UnknownKey);
        };
        let name = name.to_owned();
        if self.monitor_index(&name).is_none() {
            return Err(Refusal::UnknownKey);
        }
        if field == VIA_FIELD {
            if role != Some(Role::Shell) {
                return Err(Refusal::ReadOnly);
            }
            let claim = parse_claim(value).ok_or(Refusal::InvalidValue)?;
            match claim {
                Some(via) => put(&mut self.brightness.claims, &name, via),
                None => {
                    drop_entry(&mut self.brightness.claims, &name);
                    drop_entry(&mut self.brightness.hardware, &name);
                }
            }
            tracing::info!(connector = name, via = value, "brightness changed by");
            self.apply_brightness(&name);
            self.send_brightness_keys(&name);
            return Ok(());
        }
        let percent = parse_percent(value).ok_or(Refusal::InvalidValue)?;
        match self.brightness_via(&name) {
            Via::Ddc | Via::Backlight => {
                // Relayed: the shell writes it to the monitor; never stored.
                put(&mut self.brightness.hardware, &name, percent);
            }
            Via::Software => {
                if self.monitor.is_saved(&name) {
                    let before = self.settings.values.clone();
                    if let Some(saved) = self.settings.values.monitor_output_mut(&name) {
                        saved.brightness = if percent == 100 {
                            String::new()
                        } else {
                            percent.to_string()
                        };
                    }
                    if self.settings.values != before {
                        self.save_settings();
                    }
                } else {
                    put(&mut self.brightness.session, &name, percent);
                }
                self.apply_brightness(&name);
            }
            Via::None => return Err(Refusal::InvalidValue),
        }
        self.broadcast_settings(&[(key.to_owned(), percent.to_string())]);
        Ok(())
    }

    fn monitor_index(&self, name: &str) -> Option<usize> {
        self.windows
            .monitors()
            .iter()
            .position(|m| m.output.as_ref().is_some_and(|o| o.name() == name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_five_to_a_hundred_in_fives() {
        for good in ["5", "10", "55", "100"] {
            assert!(parse_percent(good).is_some(), "{good}");
        }
        for bad in ["", "0", "4", "7", "101", "105", "050x", " 50", "-5", "1000"] {
            assert_eq!(parse_percent(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_factor_gives_about_that_much_light() {
        assert_eq!(ramp_factor(100), 1.0);
        for p in (5..=100).step_by(5) {
            let light = ramp_factor(p).powf(2.2);
            assert!((light - f64::from(p) / 100.0).abs() < 1e-9, "{p}");
        }
        assert_eq!(
            ramp_factor(0),
            ramp_factor(MIN_PERCENT),
            "never below the floor"
        );
        assert!(ramp_factor(5) > 0.25 && ramp_factor(5) < 0.26);
    }

    #[test]
    fn only_the_brightness_keys_are_its() {
        assert!(is_key("monitor.DP-1.brightness"));
        assert!(is_key("monitor.HDMI-A-1.brightness_via"));
        assert!(is_key(READ_KEY));
        assert!(!is_key("monitor.DP-1.scale"));
        assert!(!is_key("monitor.bad name.brightness"));
        assert_eq!(parse_claim("ddc"), Some(Some(Via::Ddc)));
        assert_eq!(parse_claim("software"), Some(None));
        assert_eq!(parse_claim("none"), None, "only sash-wm says none");
    }
}
