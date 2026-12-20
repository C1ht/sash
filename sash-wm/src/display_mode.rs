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

/// Applies a change to the display on a connector (its output's name, "HDMI-A-1") and
/// returns the mode in use there afterwards (None: nothing changed).
pub type SetMode = Box<dyn FnMut(&mut Sash, &str, Change) -> Option<ModeName>>;

/// The keys sent for each display (multi-monitor M2.4; docs/multi-monitor-plan.md,
/// section 2.3), as `monitor.<connector>.<field>`: the meanings of the plain keys of
/// the same names (`mode` the kept choice, `connector` the connector's kind, `number`
/// the display's number as Identify shows it). Settings sets `.try` (a mode or
/// "automatic", like `monitor.try`), `.scale` and `.transform`; the rest are sent only.
pub const PER_OUTPUT: [&str; 9] = [
    "modes",
    "current",
    "recommended",
    "mode",
    "scale",
    "transform",
    "connector",
    "size_mm",
    "number",
];

/// The connected displays' connectors in arrangement order, joined by commas (sent
/// only; M2.4).
pub const MONITORS_KEY: &str = "monitors";

/// Whether `name` (an output's name: a connector such as "HDMI-A-1", or "headless")
/// can be part of a key: short ASCII letters, digits and '-' (never '.' or '=').
pub fn connector_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= CONNECTOR_LEN
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// "monitor.<connector>.<field>" split into its connector and field, for the fields
/// sent (PER_OUTPUT) and "try".
pub fn per_output_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("monitor.")?;
    let (connector, field) = rest.rsplit_once('.')?;
    (connector_name_ok(connector) && (PER_OUTPUT.contains(&field) || field == "try"))
        .then_some((connector, field))
}

/// One display's modes as its backend reports them (M2.4: one per output, keyed by
/// the output's name).
#[derive(Clone, Debug, Default)]
pub struct OutputModes {
    /// The output's name ("HDMI-A-1"; "headless" and "winit" in tests and nested).
    pub name: String,
    /// Empty: the mode cannot be changed here (nested).
    pub modes: Vec<ModeName>,
    pub current: Option<ModeName>,
    pub recommended: Option<ModeName>,
    /// The connector's kind ("DP"; empty: not known, as nested).
    pub connector: String,
    /// The panel's physical size in millimetres (None: unknown or a placeholder).
    pub size_mm: Option<(u32, u32)>,
    /// Its values are kept per connector (real displays; plan 2.3: nothing is saved
    /// for nested and headless outputs).
    pub saved: bool,
}

/// One display's part of a trial.
#[derive(Clone, Debug, PartialEq)]
struct TrialPart {
    /// The output's name.
    output: String,
    /// The mode in use before the first try, and the choice saved when kept (None: no
    /// mode is on trial).
    mode: Option<(ModeName, Choice)>,
    /// The scale in use before the first try (None: no scale is on trial); the scale
    /// in use is the one saved when kept.
    scale: Option<f64>,
    /// The transform in use before the first try (None: no transform is on trial); the
    /// transform in use is the one saved when kept.
    transform: Option<Transform>,
}

impl TrialPart {
    fn is_empty(&self) -> bool {
        self.mode.is_none() && self.scale.is_none() && self.transform.is_none()
    }
}

/// Modes, scales and transforms on trial: one trial at a time, which can cover several
/// displays; kept or reverted together.
#[derive(Clone, Debug, PartialEq)]
struct Trial {
    parts: Vec<TrialPart>,
    generation: u64,
}

impl Trial {
    fn part(&self, output: &str) -> Option<&TrialPart> {
        self.parts.iter().find(|p| p.output == output)
    }
}

/// The displays' modes and the trial.
pub struct Monitor {
    outputs: Vec<OutputModes>,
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
            outputs: Vec::new(),
            set_mode: None,
            trial_length: TRIAL,
            trial: None,
            generation: 0,
        }
    }
}

impl Monitor {
    /// What the backend reported for output `name`.
    pub fn output(&self, name: &str) -> Option<&OutputModes> {
        self.outputs.iter().find(|o| o.name == name)
    }

    fn entry(&mut self, name: &str) -> &mut OutputModes {
        let at = match self.outputs.iter().position(|o| o.name == name) {
            Some(at) => at,
            None => {
                self.outputs.push(OutputModes {
                    name: name.to_owned(),
                    ..Default::default()
                });
                self.outputs.len() - 1
            }
        };
        &mut self.outputs[at]
    }

    /// Whether output `name`'s values are kept per connector.
    pub fn is_saved(&self, name: &str) -> bool {
        self.output(name).is_some_and(|o| o.saved)
    }

    /// Marks output `name` as a real display whose values are kept per connector (the
    /// DRM backend, for every connector it drives).
    pub fn set_saved(&mut self, name: &str) {
        self.entry(name).saved = true;
    }

    /// Hotplug (M3): output `name` is gone; what its backend reported is forgotten and
    /// its part of a trial dropped (nothing to revert there).
    pub fn forget(&mut self, name: &str) {
        self.outputs.retain(|o| o.name != name);
        if let Some(trial) = &mut self.trial {
            trial.parts.retain(|p| p.output != name);
            if trial.parts.is_empty() {
                self.trial = None;
            }
        }
    }

    /// The mode a choice means on output `name`, if it is offered there.
    fn resolve(&self, name: &str, choice: Choice) -> Option<ModeName> {
        let output = self.output(name)?;
        let mode = match choice {
            Choice::Automatic => output.recommended?,
            Choice::Mode(m) => m,
        };
        output.modes.contains(&mode).then_some(mode)
    }

    fn trial_part(&self, name: &str) -> Option<&TrialPart> {
        self.trial.as_ref()?.part(name)
    }
}

/// The plain key a per-output field is the primary's alias of.
fn plain_key(field: &str) -> Option<&'static str> {
    KEYS.iter()
        .copied()
        .find(|k| k.strip_prefix("monitor.") == Some(field))
}

impl Sash {
    /// The primary's output name (empty before an output exists).
    fn primary_output_name(&self) -> String {
        self.windows
            .primary()
            .output
            .as_ref()
            .map(|o| o.name())
            .unwrap_or_default()
    }

    /// The index of the monitor whose output is `name`.
    fn monitor_named(&self, name: &str) -> Option<usize> {
        self.windows
            .monitors()
            .iter()
            .position(|m| m.output.as_ref().is_some_and(|o| o.name() == name))
    }

    /// The connected outputs' names in arrangement order.
    fn output_names(&self) -> Vec<String> {
        self.windows
            .monitors()
            .iter()
            .filter_map(|m| m.output.as_ref().map(|o| o.name()))
            .filter(|n| connector_name_ok(n))
            .collect()
    }

    /// The kept choice of output `name`: its own once kept per connector; the plain
    /// value for the primary (the alias, and before the migration); else automatic.
    pub fn kept_mode(&self, name: &str) -> String {
        if let Some(saved) = self.settings.values.monitor_output(name) {
            return saved.mode.clone();
        }
        if name == self.primary_output_name() || name.is_empty() {
            return self.settings.values.monitor_mode.clone();
        }
        "automatic".into()
    }

    /// The kept scale of output `name` (as `kept_mode`).
    pub fn kept_scale(&self, name: &str) -> f64 {
        let text = match self.settings.values.monitor_output(name) {
            Some(saved) => saved.scale.clone(),
            None if name == self.primary_output_name() || name.is_empty() => {
                self.settings.values.monitor_scale.clone()
            }
            None => return 1.0,
        };
        parse_scale(&text).unwrap_or(1.0)
    }

    /// The kept transform of output `name` (as `kept_mode`).
    pub fn kept_transform(&self, name: &str) -> Transform {
        let text = match self.settings.values.monitor_output(name) {
            Some(saved) => saved.transform.clone(),
            None if name == self.primary_output_name() || name.is_empty() => {
                self.settings.values.monitor_transform.clone()
            }
            None => return Transform::Normal,
        };
        parse_transform(&text).unwrap_or(Transform::Normal)
    }

    /// The first start with per-connector values (plan, section 2.3): the plain
    /// `monitor.mode`, `.scale` and `.transform` move to the primary's connector when
    /// it is a real display and nothing is kept per connector yet, so the display keeps
    /// its values. The plain ones stay as the primary's alias.
    pub fn migrate_monitor_values(&mut self) {
        let primary = self.primary_output_name();
        if !self.monitor.is_saved(&primary) || !self.settings.values.monitor_outputs.is_empty() {
            return;
        }
        let values = &self.settings.values;
        let saved = crate::settings::OutputSaved {
            mode: values.monitor_mode.clone(),
            scale: values.monitor_scale.clone(),
            transform: values.monitor_transform.clone(),
        };
        if saved == crate::settings::OutputSaved::default() {
            return;
        }
        tracing::info!(
            connector = primary,
            "the display's kept mode, scale and orientation move to its connector"
        );
        if let Some(entry) = self.settings.values.monitor_output_mut(&primary) {
            *entry = saved;
            self.save_settings();
        }
    }

    /// The value of one of `KEYS` (the primary's), of MONITORS_KEY, or of a
    /// per-output key.
    pub fn monitor_value(&self, key: &str) -> String {
        match key {
            MONITORS_KEY => self.output_names().join(","),
            "monitor.trial" => if self.monitor.trial.is_some() {
                "on"
            } else {
                "off"
            }
            .into(),
            _ => {
                if let Some(field) = key.strip_prefix("monitor.").filter(|f| !f.contains('.')) {
                    return self.output_value(&self.primary_output_name(), field);
                }
                match per_output_key(key) {
                    Some((name, field)) => self.output_value(name, field),
                    None => String::new(),
                }
            }
        }
    }

    /// One field (PER_OUTPUT) of output `name`.
    fn output_value(&self, name: &str, field: &str) -> String {
        let mode_text = |m: Option<ModeName>| m.map(|m| m.text()).unwrap_or_default();
        let output = self.monitor.output(name);
        match field {
            "modes" => output
                .map(|o| {
                    o.modes
                        .iter()
                        .map(ModeName::text)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default(),
            "current" => mode_text(output.and_then(|o| o.current)),
            "recommended" => mode_text(output.and_then(|o| o.recommended)),
            "connector" => output.map(|o| o.connector.clone()).unwrap_or_default(),
            "size_mm" => output
                .and_then(|o| o.size_mm)
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_default(),
            "mode" => self.kept_mode(name),
            "scale" => scale_text(self.scale_in_use(name)).into(),
            "transform" => transform_text(self.transform_in_use(name)).into(),
            "number" => self
                .monitor_named(name)
                .map(|m| (m + 1).to_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// MONITORS_KEY and every connected display's keys (sent at bind and when a display
    /// comes or goes).
    pub fn outputs_settings(&self) -> Vec<(String, String)> {
        let mut pairs = vec![(MONITORS_KEY.to_owned(), self.monitor_value(MONITORS_KEY))];
        for name in self.output_names() {
            for field in PER_OUTPUT {
                pairs.push((
                    format!("monitor.{name}.{field}"),
                    self.output_value(&name, field),
                ));
            }
        }
        pairs
    }

    /// A display came or went (hotplug, M3): Settings gets the connectors and every
    /// display's keys again (numbers change), and the primary's plain keys.
    pub fn send_outputs_changed(&mut self) {
        let mut pairs = self.outputs_settings();
        for key in KEYS {
            pairs.push((key.to_owned(), self.monitor_value(key)));
        }
        self.broadcast_settings(&pairs);
    }

    /// What the backend offers and uses on the primary's output (nested; tests).
    pub fn set_monitor(
        &mut self,
        modes: Vec<ModeName>,
        current: Option<ModeName>,
        recommended: Option<ModeName>,
    ) {
        let name = self.primary_output_name();
        self.set_monitor_for(&name, modes, current, recommended);
    }

    /// What the backend offers and uses on output `name` (DRM at startup and after a
    /// reconnect; nested: no modes, the window's size). Sent to Settings.
    pub fn set_monitor_for(
        &mut self,
        name: &str,
        mut modes: Vec<ModeName>,
        current: Option<ModeName>,
        recommended: Option<ModeName>,
    ) {
        modes.truncate(MAX_MODES);
        let m = self.monitor.entry(name);
        if m.modes == modes && m.current == current && m.recommended == recommended {
            return;
        }
        m.modes = modes;
        m.current = current;
        m.recommended = recommended;
        self.send_output_keys(name, &["modes", "current", "recommended"]);
    }

    /// The primary's connector kind and panel size (tests).
    #[cfg(test)]
    pub fn set_panel(&mut self, connector: &str, size_mm: (u32, u32)) {
        let name = self.primary_output_name();
        self.set_panel_for(&name, connector, size_mm);
    }

    /// The connector's kind and the panel's physical size of output `name` (DRM, at
    /// startup and after a reconnect). A connector name that is not short ASCII is
    /// dropped; a size that is a placeholder is unknown. Sent to Settings when it
    /// changes.
    pub fn set_panel_for(&mut self, name: &str, connector: &str, size_mm: (u32, u32)) {
        let connector = if connector_name_ok(connector) {
            connector.to_owned()
        } else {
            String::new()
        };
        let size_mm = crate::backend::drm::physical_size_known(size_mm).then_some(size_mm);
        let m = self.monitor.entry(name);
        if m.connector == connector && m.size_mm == size_mm {
            return;
        }
        m.connector = connector;
        m.size_mm = size_mm;
        self.send_output_keys(name, &["connector", "size_mm"]);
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

    /// Sends these fields of output `name` (its per-output keys, and the plain keys too
    /// when it is the primary).
    fn send_output_keys(&self, name: &str, fields: &[&str]) {
        let primary = name == self.primary_output_name();
        let mut pairs = Vec::new();
        for field in fields {
            let value = self.output_value(name, field);
            if primary && let Some(plain) = plain_key(field) {
                pairs.push((plain.to_owned(), value.clone()));
            }
            if connector_name_ok(name) && self.monitor_named(name).is_some() {
                pairs.push((format!("monitor.{name}.{field}"), value));
            }
        }
        self.broadcast_settings(&pairs);
    }

    fn send_trial_state(&self) {
        self.broadcast_settings(&[(
            "monitor.trial".to_owned(),
            self.monitor_value("monitor.trial"),
        )]);
    }

    /// A set request for a `monitor.` key (only Settings gets here).
    pub fn monitor_request(&mut self, resource: &SashSettingsV1, key: &str, value: &str) {
        let primary = self.primary_output_name();
        let refused = match key {
            "monitor.try" => match Choice::parse(value) {
                Some(choice) => self.try_mode(&primary, choice),
                None => Err(Refusal::InvalidValue),
            },
            SCALE_KEY => self.try_scale(&primary, value),
            TRANSFORM_KEY => self.try_transform(&primary, value),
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
            k if KEYS.contains(&k) || k == MONITORS_KEY => Err(Refusal::InvalidValue),
            k => match per_output_key(k) {
                Some((name, field)) if self.monitor_named(name).is_some() => {
                    let name = name.to_owned();
                    match field {
                        "try" => match Choice::parse(value) {
                            Some(choice) => self.try_mode(&name, choice),
                            None => Err(Refusal::InvalidValue),
                        },
                        "scale" => self.try_scale(&name, value),
                        "transform" => self.try_transform(&name, value),
                        _ => Err(Refusal::InvalidValue),
                    }
                }
                _ => Err(Refusal::UnknownKey),
            },
        };
        if let Err(reason) = refused {
            resource.refused(key.into(), reason);
        }
    }

    fn change_mode(&mut self, name: &str, change: Change) -> Option<ModeName> {
        let mut set = self.monitor.set_mode.take()?;
        let now = set(self, name, change);
        self.monitor.set_mode = Some(set);
        now
    }

    fn try_mode(&mut self, name: &str, choice: Choice) -> Result<(), Refusal> {
        let wanted = self
            .monitor
            .resolve(name, choice)
            .ok_or(Refusal::InvalidValue)?;
        let current = self
            .monitor
            .output(name)
            .and_then(|o| o.current)
            .ok_or(Refusal::InvalidValue)?;
        if self.monitor.set_mode.is_none() {
            return Err(Refusal::InvalidValue);
        }
        let on_trial = self.monitor.trial_part(name).and_then(|p| p.mode);
        match on_trial {
            // Nothing to see: the choice is kept at once (no risk).
            None if wanted == current => {
                self.save_monitor_choice(name, choice);
                return Ok(());
            }
            // Already on trial: only the choice changes.
            Some((kept, _)) if wanted == current => {
                self.trial_part_mut(name, |p| p.mode = Some((kept, choice)));
                return Ok(());
            }
            _ => {}
        }
        let kept = on_trial.map_or(current, |(kept, _)| kept);
        if self.change_mode(name, Change::Try(wanted)) != Some(wanted) {
            tracing::info!(
                connector = name,
                mode = wanted.text(),
                "the tried mode did not pass; nothing changed"
            );
            return Err(Refusal::InvalidValue);
        }
        self.monitor.entry(name).current = Some(wanted);
        if wanted == kept {
            // Back where it was: nothing left to keep of the mode.
            self.save_monitor_choice(name, choice);
            self.end_trial_part(name, |p| p.mode = None);
            self.send_output_keys(name, &["current"]);
            self.send_trial_state();
            return Ok(());
        }
        tracing::info!(
            connector = name,
            mode = wanted.text(),
            from = kept.text(),
            "mode on trial"
        );
        self.start_trial(name, |p| p.mode = Some((kept, choice)))?;
        self.send_output_keys(name, &["current"]);
        self.send_trial_state();
        Ok(())
    }

    /// Changes output `name`'s part of the running trial, if any.
    fn trial_part_mut(&mut self, name: &str, part: impl FnOnce(&mut TrialPart)) {
        if let Some(p) = self
            .monitor
            .trial
            .as_mut()
            .and_then(|t| t.parts.iter_mut().find(|p| p.output == name))
        {
            part(p);
        }
    }

    /// Puts a part (the mode, the scale or the transform of output `name`) on trial: a
    /// new trial with a new 15 s, or the one running (which may cover other displays),
    /// whose time starts again. Refused (and every part reverted) when no timer can be
    /// armed.
    fn start_trial(
        &mut self,
        name: &str,
        part: impl FnOnce(&mut TrialPart),
    ) -> Result<(), Refusal> {
        self.monitor.generation += 1;
        let generation = self.monitor.generation;
        let mut trial = self.monitor.trial.take().unwrap_or(Trial {
            parts: Vec::new(),
            generation,
        });
        trial.generation = generation;
        let at = match trial.parts.iter().position(|p| p.output == name) {
            Some(at) => at,
            None => {
                trial.parts.push(TrialPart {
                    output: name.to_owned(),
                    mode: None,
                    scale: None,
                    transform: None,
                });
                trial.parts.len() - 1
            }
        };
        part(&mut trial.parts[at]);
        self.monitor.trial = Some(trial);
        let armed = self.loop_handle.insert_source(
            Timer::from_duration(self.monitor.trial_length),
            move |_, _, server| {
                if server.state.monitor.trial.as_ref().map(|t| t.generation) == Some(generation) {
                    tracing::info!("the new display settings were not kept in time; going back");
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
    fn end_trial_part(&mut self, name: &str, part: impl FnOnce(&mut TrialPart)) {
        if let Some(trial) = &mut self.monitor.trial {
            if let Some(p) = trial.parts.iter_mut().find(|p| p.output == name) {
                part(p);
            }
            trial.parts.retain(|p| !p.is_empty());
            if trial.parts.is_empty() {
                self.monitor.trial = None;
            }
        }
    }

    fn keep_mode(&mut self) {
        if let Some(trial) = self.monitor.trial.take() {
            tracing::info!("the new display settings are kept");
            for part in &trial.parts {
                if let Some((_, choice)) = part.mode {
                    self.save_monitor_choice(&part.output, choice);
                }
                if part.scale.is_some() {
                    self.save_monitor_scale(&part.output);
                }
                if part.transform.is_some() {
                    self.save_monitor_transform(&part.output);
                }
            }
            self.send_trial_state();
        }
    }

    /// Ends a trial by going back to the modes, the scales and the transforms kept
    /// before it, on every display it covers.
    pub fn revert_mode(&mut self) {
        let Some(trial) = self.monitor.trial.take() else {
            return;
        };
        for part in &trial.parts {
            let name = part.output.as_str();
            if let Some((kept, _)) = part.mode
                && let Some(now) = self.change_mode(name, Change::Revert(kept))
            {
                self.monitor.entry(name).current = Some(now);
            }
            let m = self.monitor_named(name);
            if let (Some(scale), Some(m)) = (part.scale, m) {
                self.set_monitor_scale(m, scale);
            }
            if let (Some(transform), Some(m)) = (part.transform, m) {
                self.set_monitor_transform(m, transform);
            }
            self.send_output_keys(name, &["current", "scale", "transform"]);
        }
        self.send_trial_state();
    }

    /// The scale in use on output `name` (1 without it).
    fn scale_in_use(&self, name: &str) -> f64 {
        self.monitor_named(name)
            .and_then(|m| self.windows.monitor(m).output.as_ref())
            .map_or(1.0, crate::output::scale_of)
    }

    /// The transform in use on output `name` (normal without it).
    fn transform_in_use(&self, name: &str) -> Transform {
        self.monitor_named(name)
            .and_then(|m| self.windows.monitor(m).output.as_ref())
            .map_or(Transform::Normal, crate::output::transform_of)
    }

    /// Settings asks for a scale on output `name`: applied at once, on trial unless it
    /// is the one in use (then only saved).
    fn try_scale(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        let wanted = parse_scale(value).ok_or(Refusal::InvalidValue)?;
        let m = self.monitor_named(name).ok_or(Refusal::InvalidValue)?;
        let current = self.scale_in_use(name);
        let on_trial = self.monitor.trial_part(name).and_then(|p| p.scale);
        if wanted == current {
            if on_trial.is_none() {
                self.save_monitor_scale(name);
            }
            return Ok(());
        }
        let kept = on_trial.unwrap_or(current);
        self.set_monitor_scale(m, wanted);
        tracing::info!(
            connector = name,
            scale = wanted,
            from = kept,
            "scale on trial"
        );
        if wanted == kept {
            // Back where it was: nothing left to keep of the scale.
            self.end_trial_part(name, |p| p.scale = None);
        } else {
            self.start_trial(name, |p| p.scale = Some(kept))?;
        }
        self.send_output_keys(name, &["scale"]);
        self.send_trial_state();
        Ok(())
    }

    /// Settings asks for a transform on output `name`: applied at once, on trial unless
    /// it is the one in use (then only saved).
    fn try_transform(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        let wanted = parse_transform(value).ok_or(Refusal::InvalidValue)?;
        let m = self.monitor_named(name).ok_or(Refusal::InvalidValue)?;
        let current = self.transform_in_use(name);
        let on_trial = self.monitor.trial_part(name).and_then(|p| p.transform);
        if wanted == current {
            if on_trial.is_none() {
                self.save_monitor_transform(name);
            }
            return Ok(());
        }
        let kept = on_trial.unwrap_or(current);
        self.set_monitor_transform(m, wanted);
        tracing::info!(
            connector = name,
            transform = transform_text(wanted),
            from = transform_text(kept),
            "orientation on trial"
        );
        if wanted == kept {
            // Back where it was: nothing left to keep of the transform.
            self.end_trial_part(name, |p| p.transform = None);
        } else {
            self.start_trial(name, |p| p.transform = Some(kept))?;
        }
        self.send_output_keys(name, &["transform"]);
        self.send_trial_state();
        Ok(())
    }

    /// Keeps one value of output `name`: per connector for a real display, and as the
    /// plain value (the alias) when it is the primary. Nothing is kept for another
    /// output (nested split, tests). Saved when it changed.
    fn keep_value(&mut self, name: &str, set: impl Fn(&mut crate::settings::OutputSaved)) {
        let before = self.settings.values.clone();
        if self.monitor.is_saved(name)
            && let Some(saved) = self.settings.values.monitor_output_mut(name)
        {
            set(saved);
        }
        if name == self.primary_output_name() {
            let values = &mut self.settings.values;
            let mut plain = crate::settings::OutputSaved {
                mode: values.monitor_mode.clone(),
                scale: values.monitor_scale.clone(),
                transform: values.monitor_transform.clone(),
            };
            set(&mut plain);
            values.monitor_mode = plain.mode;
            values.monitor_scale = plain.scale;
            values.monitor_transform = plain.transform;
        }
        if self.settings.values != before {
            self.save_settings();
        }
    }

    /// Saves the transform in use on output `name` as the one to start at.
    fn save_monitor_transform(&mut self, name: &str) {
        let text = transform_text(self.transform_in_use(name));
        self.keep_value(name, |s| s.transform = text.into());
    }

    /// Saves the scale in use on output `name` as the one to start at.
    fn save_monitor_scale(&mut self, name: &str) {
        let text = scale_text(self.scale_in_use(name));
        self.keep_value(name, |s| s.scale = text.into());
    }

    fn save_monitor_choice(&mut self, name: &str, choice: Choice) {
        let text = choice.text();
        let before = self.kept_mode(name);
        self.keep_value(name, |s| s.mode = text.clone());
        if self.kept_mode(name) != before {
            self.send_output_keys(name, &["mode"]);
        }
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
