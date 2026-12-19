// SPDX-License-Identifier: Apache-2.0

//! Choosing the monitor's mode (step S3; CLAUDE.md, "A comprehensive Settings": the M9
//! rule "mode selection, no setting" is lifted under "monitors"). One monitor.
//!
//! Over sash_settings_v1 (keys, version 1 unchanged): sash-wm sends `monitor.modes`
//! (the offered modes, "WxH@mHz" joined by commas; empty when the backend cannot change
//! the mode, as nested), `monitor.current`, `monitor.recommended` (the M9 rule's
//! choice), `monitor.trial` ("on" while a new mode waits to be kept) and `monitor.mode`
//! (the kept choice: "automatic" or a mode), `monitor.connector` (the kernel's short
//! name of the connector's kind: "DP", "HDMI-A", "eDP"...; empty nested) and
//! `monitor.size_mm` (the panel's physical size, "WxH" in millimetres; empty when
//! unknown or a placeholder). Settings sets `monitor.try` (a mode or "automatic") and
//! `monitor.trial` ("keep" or "revert").
//!
//! Identify (Settings > Displays): Settings sets `monitor.identify`; sash-wm stores
//! nothing and sends `monitor.identify` with the display's number ("1") to every bound
//! object once, so the shell shows the number on the screen for a moment. It is never
//! sent at bind (only on the request), so nothing shows at login.
//!
//! A tried mode is validated by the backend (a TEST_ONLY commit, as at startup) before
//! anything changes; refused, nothing changes. Then it is on trial: unless kept within
//! 15 s (a constant), sash-wm goes back to the mode in use before by itself, with or
//! without Settings still running. Only a kept choice is saved, so a crash during a
//! trial never starts the next session in it. A second try during a trial still goes
//! back to the mode kept before the first.
//!
//! The scale (Scale S3): sash-wm sends `monitor.scale` (the scale in use: "1", "1.25",
//! "1.5", "1.75" or "2"); Settings sets it to one of those. A new scale applies at once
//! (set_output_scale: the layout, every client's preferred scale, the cursor) and goes
//! on the same trial as a mode: `monitor.trial` "on", kept or reverted the same way, by
//! itself after 15 s. One trial covers both: a mode and a scale tried together are kept
//! or reverted together. Only a kept scale is saved (`monitor.scale` in the state file).
//!
//! The orientation (owner, 2026-12-19): sash-wm sends `monitor.transform` (the
//! transform in use: "normal", "90", "180" or "270"); Settings sets it to one of those.
//! Like the scale, a new transform applies at once (set_output_transform: the layout on
//! the swapped logical size, wl_output.transform, the frame turned by the backend) and
//! joins the same trial; only a kept transform is saved (`monitor.transform`).

use std::time::Duration;

use smithay::{
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::Transform,
};

use crate::{
    sash_protocols::settings::sash_settings_v1::{Refusal, SashSettingsV1},
    state::Sash,
};

/// How long a new mode waits to be kept (owner: 15 s).
pub const TRIAL: Duration = Duration::from_secs(15);
/// At most this many modes are offered (the rest, the smallest, are left out).
pub const MAX_MODES: usize = 64;

/// The keys sent besides the stored settings, in order.
pub const KEYS: [&str; 9] = [
    "monitor.modes",
    "monitor.current",
    "monitor.recommended",
    "monitor.trial",
    "monitor.mode",
    "monitor.connector",
    "monitor.size_mm",
    SCALE_KEY,
    TRANSFORM_KEY,
];

/// The scale in use (sent) and the scale asked for (set by Settings).
pub const SCALE_KEY: &str = "monitor.scale";

/// A scale's text (`monitor.scale`), one of output::SCALES; None for any other text.
pub fn parse_scale(text: &str) -> Option<f64> {
    SCALE_TEXTS
        .iter()
        .position(|t| *t == text)
        .map(|i| crate::output::SCALES[i])
}

/// The text of one of output::SCALES ("1" for any other value).
pub fn scale_text(scale: f64) -> &'static str {
    crate::output::SCALES
        .iter()
        .position(|s| *s == scale)
        .map_or(SCALE_TEXTS[0], |i| SCALE_TEXTS[i])
}

/// The texts of output::SCALES, in its order.
const SCALE_TEXTS: [&str; 5] = ["1", "1.25", "1.5", "1.75", "2"];

/// The transform in use (sent) and the transform asked for (set by Settings).
pub const TRANSFORM_KEY: &str = "monitor.transform";

/// The texts of output::TRANSFORMS, in its order.
const TRANSFORM_TEXTS: [&str; 4] = ["normal", "90", "180", "270"];

/// A transform's text (`monitor.transform`), one of output::TRANSFORMS; None for any
/// other text.
pub fn parse_transform(text: &str) -> Option<Transform> {
    TRANSFORM_TEXTS
        .iter()
        .position(|t| *t == text)
        .map(|i| crate::output::TRANSFORMS[i])
}

/// The text of one of output::TRANSFORMS ("normal" for any other value).
pub fn transform_text(transform: Transform) -> &'static str {
    crate::output::TRANSFORMS
        .iter()
        .position(|t| *t == transform)
        .map_or(TRANSFORM_TEXTS[0], |i| TRANSFORM_TEXTS[i])
}

/// Settings asks for the display's number on the screen (never stored, never sent at
/// bind).
pub const IDENTIFY: &str = "monitor.identify";
/// The number of the one display Sash drives.
pub const DISPLAY_NUMBER: &str = "1";
/// The longest connector name sent (the kernel's are short).
const CONNECTOR_LEN: usize = 16;

/// A mode as Settings sees it: its size and exact refresh rate in mHz.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModeName {
    pub width: u16,
    pub height: u16,
    pub mhz: u32,
}

impl ModeName {
    /// "5120x1440@239761".
    pub fn parse(text: &str) -> Option<Self> {
        let (size, mhz) = text.split_once('@')?;
        let (width, height) = size.split_once('x')?;
        let digits =
            |s: &str| !s.is_empty() && s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(width) || !digits(height) || !digits(mhz) {
            return None;
        }
        Some(Self {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            mhz: mhz.parse().ok()?,
        })
    }

    pub fn text(&self) -> String {
        format!("{}x{}@{}", self.width, self.height, self.mhz)
    }
}

/// What Settings asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The M9 selection rule.
    Automatic,
    Mode(ModeName),
}

impl Choice {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "automatic" => Some(Self::Automatic),
            _ => ModeName::parse(text).map(Self::Mode),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Self::Automatic => "automatic".into(),
            Self::Mode(m) => m.text(),
        }
    }
}

/// What the backend is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Use this mode if it passes its test commit; else change nothing.
    Try(ModeName),
    /// Go back to this mode; if it no longer passes, the M9 rule's candidates in order.
    /// While the session is paused or the display is off, it is applied when they
    /// come back.
    Revert(ModeName),
}

/// Applies a change and returns the mode in use afterwards (None: nothing changed).
pub type SetMode = Box<dyn FnMut(&mut Sash, Change) -> Option<ModeName>>;

/// A mode, a scale or both on trial.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Trial {
    /// The mode in use before the first try, and the choice saved when kept (None: no
    /// mode is on trial).
    mode: Option<(ModeName, Choice)>,
    /// The scale in use before the first try (None: no scale is on trial); the scale
    /// in use is the one saved when kept.
    scale: Option<f64>,
    /// The transform in use before the first try (None: no transform is on trial); the
    /// transform in use is the one saved when kept.
    transform: Option<Transform>,
    generation: u64,
}

/// The monitor's modes and the trial.
pub struct Monitor {
    /// Empty: the mode cannot be changed here (nested).
    pub modes: Vec<ModeName>,
    pub current: Option<ModeName>,
    pub recommended: Option<ModeName>,
    /// The connector's kind ("DP"; empty: not known, as nested).
    pub connector: String,
    /// The panel's physical size in millimetres (None: unknown or a placeholder).
    pub size_mm: Option<(u32, u32)>,
    /// Set by the DRM backend.
    pub set_mode: Option<SetMode>,
    /// TRIAL, shorter in tests.
    pub trial_length: Duration,
    trial: Option<Trial>,
    generation: u64,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            modes: Vec::new(),
            current: None,
            recommended: None,
            connector: String::new(),
            size_mm: None,
            set_mode: None,
            trial_length: TRIAL,
            trial: None,
            generation: 0,
        }
    }
}

impl Monitor {
    /// The mode a choice means here, if it is offered.
    fn resolve(&self, choice: Choice) -> Option<ModeName> {
        let mode = match choice {
            Choice::Automatic => self.recommended?,
            Choice::Mode(m) => m,
        };
        self.modes.contains(&mode).then_some(mode)
    }

    fn value(&self, key: &str) -> String {
        let name = |m: Option<ModeName>| m.map(|m| m.text()).unwrap_or_default();
        match key {
            "monitor.modes" => self
                .modes
                .iter()
                .map(ModeName::text)
                .collect::<Vec<_>>()
                .join(","),
            "monitor.current" => name(self.current),
            "monitor.recommended" => name(self.recommended),
            "monitor.trial" => if self.trial.is_some() { "on" } else { "off" }.into(),
            "monitor.connector" => self.connector.clone(),
            "monitor.size_mm" => self
                .size_mm
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
}

impl Sash {
    /// The value of one of `KEYS`.
    pub fn monitor_value(&self, key: &str) -> String {
        match key {
            "monitor.mode" => self.settings.values.monitor_mode.clone(),
            SCALE_KEY => scale_text(self.scale_in_use()).into(),
            TRANSFORM_KEY => transform_text(self.output_transform()).into(),
            _ => self.monitor.value(key),
        }
    }

    /// What the backend offers and uses (DRM at startup and after a reconnect; nested:
    /// no modes, the window's size). Sent to Settings.
    pub fn set_monitor(
        &mut self,
        mut modes: Vec<ModeName>,
        current: Option<ModeName>,
        recommended: Option<ModeName>,
    ) {
        modes.truncate(MAX_MODES);
        let m = &mut self.monitor;
        if m.modes == modes && m.current == current && m.recommended == recommended {
            return;
        }
        m.modes = modes;
        m.current = current;
        m.recommended = recommended;
        self.send_monitor(&["monitor.modes", "monitor.current", "monitor.recommended"]);
    }

    /// The connector's kind and the panel's physical size (DRM, at startup and after a
    /// reconnect). A connector name that is not short ASCII is dropped; a size that is
    /// a placeholder is unknown. Sent to Settings when it changes.
    pub fn set_panel(&mut self, connector: &str, size_mm: (u32, u32)) {
        let connector = if connector.len() <= CONNECTOR_LEN
            && connector
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            connector.to_owned()
        } else {
            String::new()
        };
        let size_mm = crate::backend::drm::physical_size_known(size_mm).then_some(size_mm);
        let m = &mut self.monitor;
        if m.connector == connector && m.size_mm == size_mm {
            return;
        }
        m.connector = connector;
        m.size_mm = size_mm;
        self.send_monitor(&["monitor.connector", "monitor.size_mm"]);
    }

    /// Nested: no modes to choose, only the window's size.
    pub fn set_window_size(&mut self, width: i32, height: i32) {
        let name = ModeName {
            width: width.clamp(0, u16::MAX as i32) as u16,
            height: height.clamp(0, u16::MAX as i32) as u16,
            mhz: 0,
        };
        self.set_monitor(Vec::new(), Some(name), None);
    }

    fn send_monitor(&self, keys: &[&str]) {
        let pairs: Vec<(String, String)> = keys
            .iter()
            .map(|k| ((*k).to_owned(), self.monitor_value(k)))
            .collect();
        self.broadcast_settings(&pairs);
    }

    /// A set request for a `monitor.` key (only Settings gets here).
    pub fn monitor_request(&mut self, resource: &SashSettingsV1, key: &str, value: &str) {
        let refused = match key {
            "monitor.try" => match Choice::parse(value) {
                Some(choice) => self.try_mode(choice),
                None => Err(Refusal::InvalidValue),
            },
            SCALE_KEY => self.try_scale(value),
            TRANSFORM_KEY => self.try_transform(value),
            "monitor.trial" => match value {
                "keep" => {
                    self.keep_mode();
                    Ok(())
                }
                "revert" => {
                    self.revert_mode();
                    Ok(())
                }
                _ => Err(Refusal::InvalidValue),
            },
            // The display's number on the screen for a moment (the shell draws it).
            IDENTIFY => {
                tracing::info!("identify the display");
                self.broadcast_settings(&[(IDENTIFY.to_owned(), DISPLAY_NUMBER.to_owned())]);
                Ok(())
            }
            // Sent by sash-wm, never set.
            k if KEYS.contains(&k) => Err(Refusal::InvalidValue),
            _ => Err(Refusal::UnknownKey),
        };
        if let Err(reason) = refused {
            resource.refused(key.into(), reason);
        }
    }

    fn change_mode(&mut self, change: Change) -> Option<ModeName> {
        let mut set = self.monitor.set_mode.take()?;
        let now = set(self, change);
        self.monitor.set_mode = Some(set);
        now
    }

    fn try_mode(&mut self, choice: Choice) -> Result<(), Refusal> {
        let wanted = self.monitor.resolve(choice).ok_or(Refusal::InvalidValue)?;
        let current = self.monitor.current.ok_or(Refusal::InvalidValue)?;
        if self.monitor.set_mode.is_none() {
            return Err(Refusal::InvalidValue);
        }
        let on_trial = self.monitor.trial.and_then(|t| t.mode);
        match (on_trial, &mut self.monitor.trial) {
            // Nothing to see: the choice is kept at once (no risk).
            (None, _) if wanted == current => {
                self.save_monitor_choice(choice);
                return Ok(());
            }
            // Already on trial: only the choice changes.
            (Some((kept, _)), Some(trial)) if wanted == current => {
                trial.mode = Some((kept, choice));
                return Ok(());
            }
            _ => {}
        }
        let kept = on_trial.map_or(current, |(kept, _)| kept);
        if self.change_mode(Change::Try(wanted)) != Some(wanted) {
            tracing::info!(
                mode = wanted.text(),
                "the tried mode did not pass; nothing changed"
            );
            return Err(Refusal::InvalidValue);
        }
        self.monitor.current = Some(wanted);
        if wanted == kept {
            // Back where it was: nothing left to keep of the mode.
            self.save_monitor_choice(choice);
            self.end_trial_part(|t| t.mode = None);
            self.send_monitor(&["monitor.current", "monitor.trial"]);
            return Ok(());
        }
        tracing::info!(mode = wanted.text(), from = kept.text(), "mode on trial");
        self.start_trial(|t| t.mode = Some((kept, choice)))?;
        self.send_monitor(&["monitor.current", "monitor.trial"]);
        Ok(())
    }

    /// Puts a part (the mode, the scale or the transform) on trial: a new trial with a new 15 s, or
    /// the one running, whose time starts again. Refused (and every part reverted)
    /// when no timer can be armed.
    fn start_trial(&mut self, part: impl FnOnce(&mut Trial)) -> Result<(), Refusal> {
        self.monitor.generation += 1;
        let generation = self.monitor.generation;
        let mut trial = self.monitor.trial.unwrap_or(Trial {
            mode: None,
            scale: None,
            transform: None,
            generation,
        });
        trial.generation = generation;
        part(&mut trial);
        self.monitor.trial = Some(trial);
        let armed = self.loop_handle.insert_source(
            Timer::from_duration(self.monitor.trial_length),
            move |_, _, server| {
                if server.state.monitor.trial.map(|t| t.generation) == Some(generation) {
                    tracing::info!("the new mode was not kept in time; going back");
                    server.state.revert_mode();
                }
                TimeoutAction::Drop
            },
        );
        if armed.is_err() {
            // No timer, no trial: back at once.
            self.revert_mode();
            return Err(Refusal::InvalidValue);
        }
        Ok(())
    }

    /// A part of the trial went back where it was by itself: it is dropped, and the
    /// trial ends when nothing is left on it.
    fn end_trial_part(&mut self, part: impl FnOnce(&mut Trial)) {
        if let Some(trial) = &mut self.monitor.trial {
            part(trial);
            if trial.mode.is_none() && trial.scale.is_none() && trial.transform.is_none() {
                self.monitor.trial = None;
            }
        }
    }

    fn keep_mode(&mut self) {
        if let Some(trial) = self.monitor.trial.take() {
            tracing::info!("the new display settings are kept");
            if let Some((_, choice)) = trial.mode {
                self.save_monitor_choice(choice);
            }
            if trial.scale.is_some() {
                self.save_monitor_scale();
            }
            if trial.transform.is_some() {
                self.save_monitor_transform();
            }
            self.send_monitor(&["monitor.trial"]);
        }
    }

    /// Ends a trial by going back to the mode, the scale and the transform kept before
    /// it.
    pub fn revert_mode(&mut self) {
        let Some(trial) = self.monitor.trial.take() else {
            return;
        };
        if let Some((kept, _)) = trial.mode
            && let Some(now) = self.change_mode(Change::Revert(kept))
        {
            self.monitor.current = Some(now);
        }
        if let Some(scale) = trial.scale {
            self.set_output_scale(scale);
        }
        if let Some(transform) = trial.transform {
            self.set_output_transform(transform);
        }
        self.send_monitor(&["monitor.current", "monitor.trial", SCALE_KEY, TRANSFORM_KEY]);
    }

    /// The scale in use.
    fn scale_in_use(&self) -> f64 {
        self.output.as_ref().map_or(1.0, crate::output::scale_of)
    }

    /// Settings asks for a scale: applied at once, on trial unless it is the one in
    /// use (then only saved).
    fn try_scale(&mut self, value: &str) -> Result<(), Refusal> {
        let wanted = parse_scale(value).ok_or(Refusal::InvalidValue)?;
        if self.output.is_none() {
            return Err(Refusal::InvalidValue);
        }
        let current = self.scale_in_use();
        let on_trial = self.monitor.trial.and_then(|t| t.scale);
        if wanted == current {
            if on_trial.is_none() {
                self.save_monitor_scale();
            }
            return Ok(());
        }
        let kept = on_trial.unwrap_or(current);
        self.set_output_scale(wanted);
        tracing::info!(scale = wanted, from = kept, "scale on trial");
        if wanted == kept {
            // Back where it was: nothing left to keep of the scale.
            self.end_trial_part(|t| t.scale = None);
        } else {
            self.start_trial(|t| t.scale = Some(kept))?;
        }
        self.send_monitor(&[SCALE_KEY, "monitor.trial"]);
        Ok(())
    }

    /// Settings asks for a transform: applied at once, on trial unless it is the one in
    /// use (then only saved).
    fn try_transform(&mut self, value: &str) -> Result<(), Refusal> {
        let wanted = parse_transform(value).ok_or(Refusal::InvalidValue)?;
        if self.output.is_none() {
            return Err(Refusal::InvalidValue);
        }
        let current = self.output_transform();
        let on_trial = self.monitor.trial.and_then(|t| t.transform);
        if wanted == current {
            if on_trial.is_none() {
                self.save_monitor_transform();
            }
            return Ok(());
        }
        let kept = on_trial.unwrap_or(current);
        self.set_output_transform(wanted);
        tracing::info!(
            transform = transform_text(wanted),
            from = transform_text(kept),
            "orientation on trial"
        );
        if wanted == kept {
            // Back where it was: nothing left to keep of the transform.
            self.end_trial_part(|t| t.transform = None);
        } else {
            self.start_trial(|t| t.transform = Some(kept))?;
        }
        self.send_monitor(&[TRANSFORM_KEY, "monitor.trial"]);
        Ok(())
    }

    /// Saves the transform in use as the one to start at.
    fn save_monitor_transform(&mut self) {
        let text = transform_text(self.output_transform());
        if self.settings.values.monitor_transform == text {
            return;
        }
        self.settings.values.monitor_transform = text.into();
        self.save_settings();
    }

    /// Saves the scale in use as the one to start at.
    fn save_monitor_scale(&mut self) {
        let text = scale_text(self.scale_in_use());
        if self.settings.values.monitor_scale == text {
            return;
        }
        self.settings.values.monitor_scale = text.into();
        self.save_settings();
    }

    fn save_monitor_choice(&mut self, choice: Choice) {
        let text = choice.text();
        if self.settings.values.monitor_mode == text {
            return;
        }
        self.settings.values.monitor_mode = text;
        self.save_settings();
        self.send_monitor(&["monitor.mode"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_choices_parse_strictly() {
        let m = ModeName::parse("5120x1440@239761").unwrap();
        assert_eq!((m.width, m.height, m.mhz), (5120, 1440, 239_761));
        assert_eq!(m.text(), "5120x1440@239761");
        for bad in [
            "",
            "5120x1440",
            "5120x1440@",
            "x1440@60000",
            "5120x1440@60.0",
            "-1x2@3",
            "5120 x1440@60000",
            "99999x1@1",
            "1x1@99999999999",
            "automatic ",
        ] {
            assert_eq!(Choice::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Choice::parse("automatic"), Some(Choice::Automatic));
        for (text, transform) in TRANSFORM_TEXTS.iter().zip(crate::output::TRANSFORMS) {
            assert_eq!(parse_transform(text), Some(transform));
            assert_eq!(transform_text(transform), *text);
        }
        for bad in [
            "",
            "Normal",
            "0",
            "90 ",
            "-90",
            "360",
            "flipped",
            "flipped-90",
        ] {
            assert_eq!(parse_transform(bad), None, "{bad:?}");
        }
        assert_eq!(transform_text(Transform::Flipped90), "normal");
        assert_eq!(
            Choice::parse("1920x1080@60000"),
            Some(Choice::Mode(ModeName {
                width: 1920,
                height: 1080,
                mhz: 60_000
            }))
        );
    }
}
