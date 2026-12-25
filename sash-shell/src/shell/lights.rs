// SPDX-License-Identifier: Apache-2.0

//! The displays' brightness, the shell's side (owner, 2026-12-20;
//! docs/brightness-investigation.md). sash-wm keeps `monitor.<connector>.brightness`
//! and `.brightness_via` for every display. The shell drives what it can itself:
//! external monitors over DDC/CI (system/displays.rs, on the "sash-ddc" threads) and a
//! laptop panel through logind (system/brightness.rs, on the system thread), and says
//! so (`brightness_via` "ddc" or "backlight"; "software" hands a display back). For
//! those, a value from sash-wm (Settings, or the shell's own echo) that differs from
//! the one last written is written to the monitor; a value read from the monitor is
//! set as the key, so Settings follows. Every other display with a gamma ramp is
//! dimmed by sash-wm: the shell only sets the key.
//!
//! Quick settings' bar is the display of the dock it opened from; the arrow lists the
//! others. The brightness keys move every display by 5%, keeping their differences;
//! the indicator shows the value of the display it is shown on.

use std::sync::Arc;

use sash_ui::app::Ctl;

use super::Shell;
use crate::system::displays::{Displays, LightEvent};

/// The DDC/CI threads' wake (an event is waiting).
pub(super) const LIGHTS_WAKE: u64 = 48;
/// The floor and the step (as sash-wm's brightness.rs).
pub const MIN_PERCENT: u8 = 5;
pub const STEP: u8 = 5;

/// Starts the DDC/CI threads with the shell's wake (main.rs: the real buses; tests: a
/// stand-in, or none).
pub type DisplaysFactory = Box<dyn FnOnce(Arc<dyn Fn() + Send + Sync>) -> Displays>;

/// How the shell drives a display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    Ddc,
    Backlight,
}

impl Drive {
    fn text(self) -> &'static str {
        match self {
            Drive::Ddc => "ddc",
            Drive::Backlight => "backlight",
        }
    }
}

#[derive(Default)]
pub(super) struct Lights {
    pub factory: Option<DisplaysFactory>,
    pub ddc: Option<Displays>,
    /// The connectors sash-wm last listed.
    monitors: Vec<String>,
    /// The displays this shell drives, and the value last written or read (percent).
    driven: Vec<(String, Drive, Option<u8>)>,
    /// What the user just set, shown until sash-wm says the same.
    shown: Vec<(String, u8)>,
}

/// To a value sash-wm takes: the nearest step, never under the floor.
pub fn to_step(percent: u8) -> u8 {
    let p = percent.min(100);
    (((u16::from(p) + u16::from(STEP) / 2) / u16::from(STEP)) as u8 * STEP).max(MIN_PERCENT)
}

/// A laptop's own panel (a backlight, through logind).
fn internal(connector: &str) -> bool {
    ["eDP", "LVDS", "DSI"]
        .iter()
        .any(|kind| connector.starts_with(kind))
}

impl Shell {
    /// sash-wm listed the displays: brightness goes by display.
    pub(super) fn lights_known(&self) -> bool {
        !self.lights.monitors.is_empty()
    }

    /// The indicator with the brightness of the display it shows on (not while quick
    /// settings, whose own bar moved, or the lock screen is up).
    pub(super) fn show_light_osd(&mut self, percent: u8, ctl: &mut Ctl) {
        let quick_open = self
            .popover
            .as_ref()
            .is_some_and(|p| p.kind == crate::popover::Kind::QuickSettings);
        if !quick_open && self.lock.surface.is_none() {
            self.show_osd(crate::osd::Kind::Brightness, percent, false, ctl);
        }
    }

    /// The indicator's bar: the display it shows on.
    pub(super) fn set_active_light(&mut self, percent: u8, ctl: &mut Ctl) {
        if let Some(c) = self.active_connector() {
            self.set_light(&c, percent, ctl);
        }
    }

    /// The DDC/CI threads (main.rs only; tests give a stand-in or none).
    pub fn with_displays(mut self, factory: Option<DisplaysFactory>) -> Self {
        self.lights.factory = factory;
        self
    }

    /// Starts the DDC/CI threads (at `start`).
    pub(super) fn start_lights(&mut self, ctl: &mut Ctl) {
        if let Some(factory) = self.lights.factory.take() {
            let waker = ctl.waker();
            let ddc = factory(Arc::new(move || waker.wake(LIGHTS_WAKE)));
            // The settings may have come first.
            if self.lights_known() {
                ddc.connectors(self.lights.monitors.clone());
            }
            self.lights.ddc = Some(ddc);
        }
    }

    fn light_key(connector: &str, field: &str) -> String {
        format!("monitor.{connector}.{field}")
    }

    /// How sash-wm says display `connector` is driven ("" until it says).
    fn light_via(&self, connector: &str) -> &str {
        self.settings
            .get(&Self::light_key(connector, "brightness_via"))
            .map_or("", String::as_str)
    }

    fn drive_of(&self, connector: &str) -> Option<Drive> {
        self.lights
            .driven
            .iter()
            .find(|(c, ..)| c == connector)
            .map(|(_, d, _)| *d)
    }

    /// Display `connector`'s brightness as shown (None: it cannot change, or not read).
    pub fn light_value(&self, connector: &str) -> Option<u8> {
        if !matches!(self.light_via(connector), "ddc" | "backlight" | "software") {
            return None;
        }
        if let Some((_, p)) = self.lights.shown.iter().find(|(c, _)| c == connector) {
            return Some(*p);
        }
        self.settings
            .get(&Self::light_key(connector, "brightness"))
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|p| (MIN_PERCENT..=100).contains(p))
    }

    /// The connector of dock `k`'s display (dock 0 of one monitor: the primary).
    pub(super) fn dock_connector(&self, k: usize) -> Option<String> {
        if let Some(output) = self.docks.get(k).and_then(|d| d.output)
            && let Some(o) = self.outputs.iter().find(|o| o.id == output)
            && !o.connector.is_empty()
        {
            return Some(o.connector.clone());
        }
        let primary = self
            .settings
            .get("monitors.primary")
            .filter(|p| !p.is_empty())
            .cloned();
        primary.or_else(|| self.lights.monitors.first().cloned())
    }

    /// The display the indicator shows on (the monitor with the last input).
    fn active_connector(&self) -> Option<String> {
        self.outputs
            .iter()
            .find(|o| o.active && !o.connector.is_empty())
            .map(|o| o.connector.clone())
            .or_else(|| self.dock_connector(self.dock_in_use))
    }

    /// Quick settings' bar and list: the dock's display, then the others that can
    /// change, by their numbers.
    pub(super) fn quick_lights(&self) -> (Option<u8>, Vec<crate::popover::QuickDisplay>) {
        let main = self.dock_connector(self.popover_dock);
        let value = main.as_deref().and_then(|c| self.light_value(c));
        let others = self
            .lights
            .monitors
            .iter()
            .filter(|c| Some(*c) != main.as_ref())
            .filter(|c| matches!(self.light_via(c), "ddc" | "backlight" | "software"))
            .map(|c| crate::popover::QuickDisplay {
                connector: c.clone(),
                label: self.display_label(c, main.as_deref()),
                percent: self.light_value(c),
            })
            .collect();
        (value, others)
    }

    /// A display's place and size in the arrangement ("x,y" and "WxH", sash-wm's).
    fn display_place(&self, connector: &str) -> Option<[i32; 4]> {
        let pair = |field: &str, by: char| {
            let (a, b) = self
                .settings
                .get(&Self::light_key(connector, field))?
                .split_once(by)?;
            Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?))
        };
        let ((x, y), (w, h)) = (pair("position", ',')?, pair("logical", 'x')?);
        Some([x, y, w, h])
    }

    /// Where a display is beside `from`.
    fn display_side(&self, connector: &str, from: &str) -> Option<&'static str> {
        let [x, y, w, h] = self.display_place(connector)?;
        let [fx, fy, fw, fh] = self.display_place(from)?;
        if x + w <= fx {
            Some("Left")
        } else if x >= fx + fw {
            Some("Right")
        } else if y + h <= fy {
            Some("Above")
        } else if y >= fy + fh {
            Some("Below")
        } else {
            None
        }
    }

    /// "Laptop screen", "Left, 27 inch" (where it is beside `from`, the panel's own, when
    /// no other display is on that side) or "Display 2, 27 inch"; never the monitor's own
    /// name.
    fn display_label(&self, connector: &str, from: Option<&str>) -> String {
        if internal(connector) {
            return "Laptop screen".to_owned();
        }
        let get = |field: &str| {
            self.settings
                .get(&Self::light_key(connector, field))
                .cloned()
                .unwrap_or_default()
        };
        let number = get("number");
        let side = from.and_then(|from| {
            let side = self.display_side(connector, from)?;
            let alone = self
                .lights
                .monitors
                .iter()
                .filter(|c| *c != connector && *c != from)
                .all(|c| self.display_side(c, from) != Some(side));
            alone.then_some(side)
        });
        let mut label = if let Some(side) = side {
            side.to_owned()
        } else if number.is_empty() {
            "Display".to_owned()
        } else {
            format!("Display {number}")
        };
        if let Some(inches) = crate::popover::diagonal_inches(&get("size_mm")) {
            label.push_str(&format!(", {inches} inch"));
        }
        label
    }

    /// After the settings arrived: the connected displays to the DDC/CI threads, and a
    /// value from sash-wm that the monitor does not have yet written to it.
    pub(super) fn sync_lights(&mut self) {
        let monitors: Vec<String> = self
            .settings
            .get("monitors")
            .map(|m| {
                m.split(',')
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if monitors != self.lights.monitors {
            self.lights.monitors = monitors.clone();
            self.lights.driven.retain(|(c, ..)| monitors.contains(c));
            if let Some(ddc) = &self.lights.ddc {
                ddc.connectors(monitors.clone());
            }
            // A laptop's panel: the system thread says whether it has a backlight.
            if monitors.iter().any(|c| internal(c))
                && let Some(system) = &self.system
            {
                system.send(crate::system::Request::ReadBrightness);
            }
        }
        // What sash-wm says now: the user's values shown until it agrees.
        let settings = &self.settings;
        self.lights.shown.retain(|(c, p)| {
            settings
                .get(&Self::light_key(c, "brightness"))
                .is_none_or(|v| v != &p.to_string())
        });
        // A value the user set and sash-wm has not echoed yet: older echoes from a drag
        // are not written back to the monitor.
        let pending: Vec<String> = self.lights.shown.iter().map(|(c, _)| c.clone()).collect();
        let mut writes = Vec::new();
        for (connector, drive, written) in &mut self.lights.driven {
            if pending.contains(connector) {
                continue;
            }
            let Some(value) = self
                .settings
                .get(&Self::light_key(connector, "brightness"))
                .and_then(|v| v.parse::<u8>().ok())
            else {
                continue;
            };
            if *written != Some(value) {
                *written = Some(value);
                writes.push((connector.clone(), *drive, value));
            }
        }
        for (connector, drive, value) in writes {
            self.write_light(&connector, drive, value);
        }
    }

    /// Writes to a monitor the shell drives.
    fn write_light(&mut self, connector: &str, drive: Drive, percent: u8) {
        match drive {
            Drive::Ddc => {
                if let Some(ddc) = &self.lights.ddc {
                    ddc.set(connector, percent);
                }
            }
            Drive::Backlight => {
                if let Some(system) = &self.system {
                    system.send(crate::system::Request::SetBrightness(percent));
                }
                self.brightness = Some(percent);
            }
        }
    }

    /// The shell takes display `connector` over (or hands it back with None).
    fn claim_light(
        &mut self,
        connector: &str,
        drive: Option<Drive>,
        percent: Option<u8>,
        ctl: &mut Ctl,
    ) {
        self.lights.driven.retain(|(c, ..)| c != connector);
        let via = match drive {
            Some(d) => {
                self.lights
                    .driven
                    .push((connector.to_owned(), d, percent.map(to_step)));
                d.text()
            }
            None => "software",
        };
        ctl.set_setting(&Self::light_key(connector, "brightness_via"), via);
        if let (Some(_), Some(p)) = (drive, percent) {
            ctl.set_setting(
                &Self::light_key(connector, "brightness"),
                &to_step(p).to_string(),
            );
        }
    }

    /// Events from the DDC/CI threads.
    pub(super) fn lights_arrived(&mut self, ctl: &mut Ctl) {
        let events = self
            .lights
            .ddc
            .as_ref()
            .map(Displays::events)
            .unwrap_or_default();
        if events.is_empty() {
            return;
        }
        for event in events {
            match event {
                LightEvent::Found { connector, percent } => {
                    if self.lights.monitors.contains(&connector) {
                        self.claim_light(&connector, Some(Drive::Ddc), Some(percent), ctl);
                    }
                }
                LightEvent::Value { connector, percent } => {
                    let p = to_step(percent);
                    if let Some(entry) = self
                        .lights
                        .driven
                        .iter_mut()
                        .find(|(c, d, _)| *c == connector && *d == Drive::Ddc)
                    {
                        entry.2 = Some(p);
                        ctl.set_setting(&Self::light_key(&connector, "brightness"), &p.to_string());
                    }
                }
                LightEvent::Lost { connector } => {
                    if self.drive_of(&connector) == Some(Drive::Ddc) {
                        self.claim_light(&connector, None, None, ctl);
                    } else if self.lights.monitors.contains(&connector)
                        && self.light_via(&connector) == "ddc"
                    {
                        // Claimed by an earlier shell: handed back.
                        ctl.set_setting(&Self::light_key(&connector, "brightness_via"), "software");
                    }
                }
            }
        }
        self.refresh_quick(ctl);
    }

    /// The system thread read the laptop panel's brightness (None: no backlight).
    pub(super) fn backlight_read(&mut self, percent: Option<u8>, ctl: &mut Ctl) {
        let Some(panel) = self.lights.monitors.iter().find(|c| internal(c)).cloned() else {
            return;
        };
        match (percent, self.drive_of(&panel)) {
            (Some(p), None) => self.claim_light(&panel, Some(Drive::Backlight), Some(p), ctl),
            (Some(p), Some(Drive::Backlight)) => {
                let p = to_step(p);
                if let Some(entry) = self.lights.driven.iter_mut().find(|(c, ..)| *c == panel) {
                    entry.2 = Some(p);
                }
                ctl.set_setting(&Self::light_key(&panel, "brightness"), &p.to_string());
            }
            _ => {}
        }
    }

    /// The user set display `connector`'s brightness (quick settings, the indicator,
    /// a key): written to the monitor the shell drives, or the key for sash-wm.
    pub(super) fn set_light(&mut self, connector: &str, percent: u8, ctl: &mut Ctl) {
        if self.light_value(connector).is_none() && !matches!(self.light_via(connector), "software")
        {
            return;
        }
        let p = to_step(percent);
        self.lights.shown.retain(|(c, _)| c != connector);
        self.lights.shown.push((connector.to_owned(), p));
        if let Some(drive) = self.drive_of(connector) {
            if let Some(entry) = self.lights.driven.iter_mut().find(|(c, ..)| c == connector) {
                entry.2 = Some(p);
            }
            self.write_light(connector, drive, p);
        }
        ctl.set_setting(&Self::light_key(connector, "brightness"), &p.to_string());
    }

    /// The brightness keys: every display that can change moves by `by` percent,
    /// each kept within 5 to 100 (their differences kept); the indicator shows the
    /// display it is on. Returns that display's new value.
    pub(super) fn step_lights(&mut self, by: i8, ctl: &mut Ctl) -> Option<u8> {
        let mut shown = None;
        let active = self.active_connector();
        for connector in self.lights.monitors.clone() {
            let Some(now) = self.light_value(&connector) else {
                continue;
            };
            let next = (i16::from(now) + i16::from(by)).clamp(i16::from(MIN_PERCENT), 100) as u8;
            if next != now {
                self.set_light(&connector, next, ctl);
            }
            if Some(&connector) == active.as_ref() || shown.is_none() {
                shown = Some(next);
            }
        }
        shown
    }

    /// A panel opened: the monitors the shell drives are read again (their own
    /// buttons may have changed them); never polled otherwise.
    pub(super) fn read_lights(&self) {
        if let Some(ddc) = &self.lights.ddc {
            ddc.read_all();
        }
        if let Some(system) = &self.system
            && self
                .lights
                .driven
                .iter()
                .any(|(_, d, _)| *d == Drive::Backlight)
        {
            system.send(crate::system::Request::ReadBrightness);
        }
    }

    /// Quick settings shows the new values.
    pub(super) fn refresh_quick(&mut self, ctl: &mut Ctl) {
        let quick = self.quick();
        if let Some(p) = &mut self.popover {
            p.set_quick(quick);
        }
        self.flush_popover(ctl);
    }

    /// Tests: the displays the shell drives.
    pub fn driven_lights_for_tests(&self) -> Vec<(String, &'static str, Option<u8>)> {
        self.lights
            .driven
            .iter()
            .map(|(c, d, p)| (c.clone(), d.text(), *p))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_go_to_the_nearest_step() {
        assert_eq!(to_step(0), 5);
        assert_eq!(to_step(37), 35);
        assert_eq!(to_step(38), 40);
        assert_eq!(to_step(100), 100);
        assert_eq!(to_step(255), 100);
        assert!(internal("eDP-1") && internal("LVDS-1") && !internal("HDMI-A-1"));
    }
}
