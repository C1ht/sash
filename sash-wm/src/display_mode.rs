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

/// The keys sent besides the stored settings and each display's keys, in order (M4.1:
/// the plain `monitor.*` alias of the primary is gone; `monitor.trial` stays single:
/// one trial at a time).
pub const KEYS: [&str; 2] = ["monitor.trial", PRIMARY_KEY];

/// The primary display (multi-monitor M4.1): a connected output's name, sent and set by
/// Settings.
pub const PRIMARY_KEY: &str = "monitors.primary";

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
/// The number sent with `monitor.identify` (each monitor shows its own number; the
/// shell takes it from sash_shell_output_v1).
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
/// section 2.3), as `monitor.<connector>.<field>`: `modes` (offered, "WxH@mHz" joined
/// by commas; empty when the backend cannot change the mode, as nested), `current`,
/// `recommended` (the M9 rule's choice), `mode` (the kept choice: "automatic" or a
/// mode), `scale`, `transform`, `connector` (the connector's kind: "DP", "HDMI-A"...),
/// `size_mm` (the panel's size, "WxH" millimetres), `number` (as Identify shows it),
/// and from M4.1 `position` (its origin in the arrangement, "x,y" logical), `logical`
/// (its logical size, "WxH"), `default_mode` (the mode its new workspaces start in) and
/// `dock_position` (the dock's side on it, never a side another display touches);
/// from 2026-12-20 `brightness` and `brightness_via` (brightness.rs, set through
/// `Sash::brightness_request`, never here).
/// Settings sets `.try` (a mode or "automatic"), `.scale`, `.transform`, `.position`,
/// `.default_mode` and `.dock_position`; the rest are sent only.
pub const PER_OUTPUT: [&str; 15] = [
    "modes",
    "current",
    "recommended",
    "mode",
    "scale",
    "transform",
    "connector",
    "size_mm",
    "number",
    "position",
    "logical",
    "default_mode",
    "dock_position",
    crate::brightness::FIELD,
    crate::brightness::VIA_FIELD,
];

/// The per-display fields that move when the arrangement changes (M4.1).
const ARRANGEMENT_FIELDS: [&str; 4] = ["position", "logical", "dock_position", "number"];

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

/// One display's own choices for the session (M4.1), besides the kept ones: the mode
/// its new workspaces start in and the dock's side (None: the global setting).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Overrides {
    pub default_mode: Option<crate::layout::Mode>,
    pub dock: Option<crate::settings::DockPosition>,
}

/// The displays' modes and the trial.
pub struct Monitor {
    outputs: Vec<OutputModes>,
    /// Each display's own default mode and dock side for the session, by output name.
    pub overrides: Vec<(String, Overrides)>,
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
            overrides: Vec::new(),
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

    /// Output `name`'s own choices (the defaults when none).
    pub fn overrides(&self, name: &str) -> Overrides {
        self.overrides
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, o)| *o)
            .unwrap_or_default()
    }

    fn overrides_mut(&mut self, name: &str) -> &mut Overrides {
        let at = match self.overrides.iter().position(|(n, _)| n == name) {
            Some(at) => at,
            None => {
                self.overrides.push((name.to_owned(), Overrides::default()));
                self.overrides.len() - 1
            }
        };
        &mut self.overrides[at].1
    }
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
    /// its values. The plain ones stay in the state file for the primary (a display
    /// that is not real); the protocol has no plain keys since M4.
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
            ..Default::default()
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

    /// The value of one of `KEYS`, of MONITORS_KEY, or of a per-output key.
    pub fn monitor_value(&self, key: &str) -> String {
        match key {
            MONITORS_KEY => self.output_names().join(","),
            PRIMARY_KEY => self.primary_output_name(),
            "monitor.trial" => if self.monitor.trial.is_some() {
                "on"
            } else {
                "off"
            }
            .into(),
            _ => match per_output_key(key) {
                Some((name, field)) => self.output_value(name, field),
                None => String::new(),
            },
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
            "position" => self
                .monitor_named(name)
                .map(|m| crate::monitors::position_text(self.windows.monitor(m).origin))
                .unwrap_or_default(),
            "logical" => self
                .monitor_named(name)
                .map(|m| {
                    let r = self.windows.monitor(m).global();
                    format!("{}x{}", r.w, r.h)
                })
                .unwrap_or_default(),
            "default_mode" => self
                .monitor_named(name)
                .map(|m| {
                    crate::settings::mode_text(self.windows.monitor(m).layout.new_mode()).into()
                })
                .unwrap_or_default(),
            "dock_position" => self
                .monitor_named(name)
                .map(|m| crate::settings::dock_position_text(self.dock_side(m)).into())
                .unwrap_or_default(),
            // brightness.rs (owner, 2026-12-20).
            crate::brightness::FIELD => self.brightness_text(name),
            crate::brightness::VIA_FIELD => self.brightness_via(name).text().into(),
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
    /// display's keys again (numbers change), and the primary.
    pub fn send_outputs_changed(&mut self) {
        let mut pairs = self.outputs_settings();
        for key in KEYS {
            pairs.push((key.to_owned(), self.monitor_value(key)));
        }
        self.broadcast_settings(&pairs);
    }

    /// The arrangement changed (an origin, a size or the primary; M4.1): every display's
    /// place, size, dock side and number, and the primary, to Settings and the shell
    /// (the docks follow `dock_position`).
    pub fn send_arrangement(&self) {
        let mut pairs = vec![(PRIMARY_KEY.to_owned(), self.primary_output_name())];
        for name in self.output_names() {
            for field in ARRANGEMENT_FIELDS {
                pairs.push((
                    format!("monitor.{name}.{field}"),
                    self.output_value(&name, field),
                ));
            }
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

    /// Sends these fields of output `name` (its per-output keys).
    fn send_output_keys(&self, name: &str, fields: &[&str]) {
        let mut pairs = Vec::new();
        if connector_name_ok(name) && self.monitor_named(name).is_some() {
            for field in fields {
                pairs.push((
                    format!("monitor.{name}.{field}"),
                    self.output_value(name, field),
                ));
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
        let refused = match key {
            PRIMARY_KEY => self.choose_primary(value),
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
                        "position" => self.choose_position(&name, value),
                        "default_mode" => self.choose_default_mode(&name, value),
                        "dock_position" => self.choose_dock_position(&name, value),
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
                ..Default::default()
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

/// The arrangement, the primary and each display's own default mode and dock side
/// (multi-monitor M4.1; docs/multi-monitor-plan.md, sections 2.3, 3.1 and 3.2, the
/// owner's answers 10 and 14). They apply at once, with no trial (nothing can go dark:
/// a display moved or a primary chosen is undone the same way), and are kept per
/// connector for real displays.
impl Sash {
    /// The dock's side on monitor `m`: its own choice, else the global setting, unless
    /// another display touches that side (answer 14: a dock only on an outer edge);
    /// then bottom, left or right, the first no display touches (bottom when every
    /// side is touched).
    pub fn dock_side(&self, m: usize) -> crate::settings::DockPosition {
        use crate::settings::DockPosition;
        let name = self
            .windows
            .monitors()
            .get(m)
            .and_then(|x| x.output.as_ref())
            .map(|o| o.name())
            .unwrap_or_default();
        let wanted = self
            .monitor
            .overrides(&name)
            .dock
            .unwrap_or(self.settings.values.dock_position);
        let free = |side| !self.dock_side_shared(m, side);
        if free(wanted) {
            return wanted;
        }
        [
            DockPosition::Bottom,
            DockPosition::Left,
            DockPosition::Right,
        ]
        .into_iter()
        .find(|s| free(*s))
        .unwrap_or(DockPosition::Bottom)
    }

    /// Whether another display touches monitor `m`'s `side` along an edge.
    pub fn dock_side_shared(&self, m: usize, side: crate::settings::DockPosition) -> bool {
        use crate::settings::DockPosition;
        let rects = self.windows.monitor_rects();
        let Some(r) = rects.get(m).copied() else {
            return false;
        };
        rects.iter().enumerate().any(|(i, o)| {
            i != m
                && crate::monitors::touching(r, *o)
                && match side {
                    DockPosition::Bottom => o.y == r.bottom(),
                    DockPosition::Left => o.right() == r.x,
                    DockPosition::Right => o.x == r.right(),
                }
        })
    }

    /// Settings chooses the primary: a connected display (`monitors.primary`). The
    /// banners, the tray, the desktop items, the old sash_shell_v1 events and the
    /// windows of a display that goes move to it; numbers stay.
    fn choose_primary(&mut self, value: &str) -> Result<(), Refusal> {
        if self.monitor_named(value).is_none() {
            return Err(Refusal::InvalidValue);
        }
        let name = value.to_owned();
        if self.monitor.is_saved(&name) && self.settings.values.monitors_primary != name {
            self.settings.values.monitors_primary = name.clone();
            self.save_settings();
        }
        if self.windows.set_primary_name(Some(name.clone())) {
            tracing::info!(connector = name, "the primary display changed");
            record!(self, "primary_changed", "connector" => name.clone());
            self.refresh_window_list();
            self.request_redraw();
        }
        self.send_arrangement();
        Ok(())
    }

    /// Settings moves display `name` to `value` ("x,y"): it goes as near there as the
    /// arrangement allows (touching another display, overlapping none; monitors.rs),
    /// the others stay, and the whole arrangement is kept as it then is.
    fn choose_position(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        let origin = crate::monitors::parse_position(value).ok_or(Refusal::InvalidValue)?;
        let m = self.monitor_named(name).ok_or(Refusal::InvalidValue)?;
        // Every display's place is chosen from now on: where they are, this one where
        // asked.
        for i in 0..self.windows.monitors().len() {
            let monitor = self.windows.monitor(i);
            if let Some(o) = monitor.output.as_ref() {
                let at = if i == m { origin } else { monitor.origin };
                self.windows.set_wanted_origin(&o.name(), Some(at));
            }
        }
        self.windows.rearrange_monitors_moving(Some(m));
        tracing::info!(connector = name, "display moved in the arrangement");
        record!(self, "monitor_moved", "connector" => name.to_owned());
        self.arrangement_applied(true);
        Ok(())
    }

    /// After origins changed: the Space, the pointer, the layout and Settings follow;
    /// `keep` also keeps every display's origin (per connector, real displays only).
    pub fn arrangement_applied(&mut self, keep: bool) {
        let placed: Vec<(String, (i32, i32))> = self
            .windows
            .monitors()
            .iter()
            .filter_map(|m| m.output.as_ref().map(|o| (o.name(), m.origin)))
            .collect();
        if keep {
            let before = self.settings.values.clone();
            for (name, origin) in &placed {
                // The session's wanted origins are the normalised ones.
                self.windows.set_wanted_origin(name, Some(*origin));
                if self.monitor.is_saved(name)
                    && let Some(saved) = self.settings.values.monitor_output_mut(name)
                {
                    saved.position = crate::monitors::position_text(*origin);
                }
            }
            if self.settings.values != before {
                self.save_settings();
            }
        }
        self.map_outputs();
        self.keep_pointer_on_output();
        self.arrange();
        self.space.refresh();
        self.send_arrangement();
        self.request_redraw();
    }

    /// Settings chooses the mode display `name`'s new workspaces start in (the
    /// per-monitor default mode; its unused empty workspace too, as the global one).
    fn choose_default_mode(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        let mode = crate::settings::parse_mode(value).ok_or(Refusal::InvalidValue)?;
        let m = self.monitor_named(name).ok_or(Refusal::InvalidValue)?;
        self.monitor.overrides_mut(name).default_mode = Some(mode);
        self.keep_saved(name, |s| s.default_mode = value.into());
        self.windows.monitor_mut(m).layout.set_new_mode(mode);
        self.refresh_window_list();
        self.send_output_keys(name, &["default_mode"]);
        Ok(())
    }

    /// Settings chooses the dock's side on display `name`; a side another display
    /// touches is refused (answer 14).
    fn choose_dock_position(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        let side = crate::settings::parse_dock_position(value).ok_or(Refusal::InvalidValue)?;
        let m = self.monitor_named(name).ok_or(Refusal::InvalidValue)?;
        if self.dock_side_shared(m, side) {
            return Err(Refusal::InvalidValue);
        }
        self.monitor.overrides_mut(name).dock = Some(side);
        self.keep_saved(name, |s| s.dock_position = value.into());
        self.send_output_keys(name, &["dock_position"]);
        self.request_redraw();
        Ok(())
    }

    /// Changes output `name`'s kept values when it is a real display; saved when they
    /// changed.
    fn keep_saved(&mut self, name: &str, set: impl FnOnce(&mut crate::settings::OutputSaved)) {
        if !self.monitor.is_saved(name) {
            return;
        }
        let before = self.settings.values.clone();
        if let Some(saved) = self.settings.values.monitor_output_mut(name) {
            set(saved);
        }
        if self.settings.values != before {
            self.save_settings();
        }
    }

    /// Settings set the global `default_mode` or `dock_position` (the Desktop and dock
    /// page: every display): each display's own choice of it is forgotten.
    pub fn forget_monitor_choices(&mut self, key: &str) {
        let default_mode = key == "default_mode";
        if !default_mode && key != "dock_position" {
            return;
        }
        for (_, o) in &mut self.monitor.overrides {
            if default_mode {
                o.default_mode = None;
            } else {
                o.dock = None;
            }
        }
        for (_, saved) in &mut self.settings.values.monitor_outputs {
            if default_mode {
                saved.default_mode.clear();
            } else {
                saved.dock_position.clear();
            }
        }
    }

    /// Every display's `default_mode` and `dock_position` keys (after the global ones
    /// changed).
    pub fn send_monitor_choices(&self) {
        let mut pairs = Vec::new();
        for name in self.output_names() {
            for field in ["default_mode", "dock_position"] {
                pairs.push((
                    format!("monitor.{name}.{field}"),
                    self.output_value(&name, field),
                ));
            }
        }
        self.broadcast_settings(&pairs);
    }

    /// The mode monitor `m`'s new workspaces start in: its own choice, else the
    /// global setting.
    pub fn default_mode_of(&self, m: usize) -> crate::layout::Mode {
        self.windows
            .monitors()
            .get(m)
            .and_then(|x| x.output.as_ref())
            .and_then(|o| self.monitor.overrides(&o.name()).default_mode)
            .unwrap_or(self.settings.values.default_mode)
    }

    /// The login screen (greeter.rs): every real display's scale, orientation and place
    /// and the primary, from the settings in memory, as one layout update and one
    /// configure per layer surface. The result is `apply_kept_monitor`'s, which a
    /// session applies one by one before any client connects.
    pub fn apply_kept_displays(&mut self) {
        for m in 0..self.windows.monitors().len() {
            let Some(output) = self.windows.monitor(m).output.clone() else {
                continue;
            };
            let name = output.name();
            if !self.monitor.is_saved(&name) {
                continue;
            }
            crate::output::set_scale(&output, crate::output::chosen_scale(self.kept_scale(&name)));
            crate::output::set_transform(&output, self.kept_transform(&name));
            let origin = self
                .settings
                .values
                .monitor_output(&name)
                .and_then(|saved| crate::monitors::parse_position(&saved.position));
            self.windows.set_wanted_origin(&name, origin);
            let size = crate::output::logical_size(&output);
            let local = crate::layout::Rect::new(0, 0, size.w, size.h);
            let monitor = self.windows.monitor_mut(m);
            monitor.arrangement = crate::layout::layers::arrange(local, &monitor.layer_surfaces);
            monitor
                .layout
                .set_geometry(local, monitor.arrangement.usable);
            monitor.local = local;
        }
        let primary = Some(self.settings.values.monitors_primary.clone()).filter(|p| !p.is_empty());
        self.windows.set_primary_name(primary);
        self.windows.rearrange_monitors();
        self.update_layers();
        // The Space, the pointer, the layout, the protocol's place keys, a redraw.
        self.arrangement_applied(false);
        self.reconstrain_popups(true);
        self.send_preferred_scale_to_all();
        // The cursor's images at the displays' scale.
        self.apply_setting("cursor.size");
        for name in self.output_names() {
            self.send_output_keys(&name, &["scale", "transform"]);
        }
    }

    /// A display's kept arrangement values (a real display at startup or plugged in):
    /// its origin, its own default mode and dock side; the primary when it is the one
    /// kept.
    pub fn apply_kept_arrangement_on(&mut self, m: usize) {
        let Some(name) = self.windows.monitor(m).output.as_ref().map(|o| o.name()) else {
            return;
        };
        if self.monitor.is_saved(&name)
            && let Some(saved) = self.settings.values.monitor_output(&name).cloned()
        {
            if let Some(origin) = crate::monitors::parse_position(&saved.position) {
                self.windows.set_wanted_origin(&name, Some(origin));
            }
            let o = self.monitor.overrides_mut(&name);
            o.default_mode = crate::settings::parse_mode(&saved.default_mode);
            o.dock = crate::settings::parse_dock_position(&saved.dock_position);
        }
        if self.settings.values.monitors_primary == name && self.monitor.is_saved(&name) {
            self.windows.set_primary_name(Some(name.clone()));
        }
        let mode = self.default_mode_of(m);
        self.windows.monitor_mut(m).layout.set_new_mode(mode);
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
