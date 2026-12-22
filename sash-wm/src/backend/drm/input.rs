// SPDX-License-Identifier: Apache-2.0

//! Input devices on DRM (libinput): the pointer settings (settings.rs: pointer speed,
//! natural scrolling, tap-to-click; defaults tap on, natural off, libinput's default
//! speed) applied when a device appears and again to every device when they change.
//! Devices are tracked so a removal is noticed.

use std::collections::BTreeMap;

use crate::settings::InputSettings;

/// What the defaults need from a device; libinput's devices and test fakes.
pub trait InputDevice {
    fn sysname(&self) -> String;
    fn tap_finger_count(&self) -> u32;
    fn set_tap(&mut self, enabled: bool);
    fn has_natural_scroll(&self) -> bool;
    fn set_natural_scroll(&mut self, enabled: bool);
    fn has_pointer_speed(&self) -> bool;
    fn set_pointer_speed(&mut self, speed: f64);
    /// On: the device's own default profile; off: the flat one, where it has it.
    fn set_acceleration(&mut self, on: bool);
}

/// libinput's default pointer speed (-1 to 1).
pub const POINTER_SPEED: f64 = 0.0;

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            speed: POINTER_SPEED,
            acceleration: true,
            natural_scrolling: false,
            tap_to_click: true,
        }
    }
}

#[derive(Debug)]
pub struct Devices<D> {
    known: BTreeMap<String, D>,
    settings: InputSettings,
}

impl<D> Default for Devices<D> {
    fn default() -> Self {
        Self {
            known: BTreeMap::new(),
            settings: InputSettings::default(),
        }
    }
}

fn apply(device: &mut impl InputDevice, s: &InputSettings) {
    if device.tap_finger_count() > 0 {
        device.set_tap(s.tap_to_click);
    }
    if device.has_natural_scroll() {
        device.set_natural_scroll(s.natural_scrolling);
    }
    if device.has_pointer_speed() {
        device.set_pointer_speed(s.speed);
        // Mice only: a touchpad keeps its own curve.
        if device.tap_finger_count() == 0 {
            device.set_acceleration(s.acceleration);
        }
    }
}

impl<D: InputDevice + Clone> Devices<D> {
    /// A device appeared: apply the settings. Returns false if it was already known.
    pub fn added(&mut self, device: &mut D) -> bool {
        let name = device.sysname();
        if self.known.contains_key(&name) {
            return false;
        }
        apply(device, &self.settings);
        self.known.insert(name, device.clone());
        true
    }

    /// A device went away. Returns false if it was not known.
    pub fn removed(&mut self, device: &D) -> bool {
        self.known.remove(&device.sysname()).is_some()
    }

    /// New settings: applied to every device now and to the ones that come later.
    pub fn set(&mut self, settings: InputSettings) {
        self.settings = settings;
        for device in self.known.values_mut() {
            apply(device, &settings);
        }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.known.len()
    }
}

impl InputDevice for smithay::reexports::input::Device {
    fn sysname(&self) -> String {
        smithay::reexports::input::Device::sysname(self).to_string()
    }

    fn tap_finger_count(&self) -> u32 {
        self.config_tap_finger_count()
    }

    fn set_tap(&mut self, enabled: bool) {
        let _ = self.config_tap_set_enabled(enabled);
    }

    fn has_natural_scroll(&self) -> bool {
        self.config_scroll_has_natural_scroll()
    }

    fn set_natural_scroll(&mut self, enabled: bool) {
        let _ = self.config_scroll_set_natural_scroll_enabled(enabled);
    }

    fn has_pointer_speed(&self) -> bool {
        self.config_accel_is_available()
    }

    fn set_pointer_speed(&mut self, speed: f64) {
        let _ = self.config_accel_set_speed(speed);
    }

    fn set_acceleration(&mut self, on: bool) {
        use smithay::reexports::input::AccelProfile;
        let profile = if on {
            self.config_accel_default_profile()
        } else {
            Some(AccelProfile::Flat)
        };
        if let Some(profile) = profile.filter(|p| self.config_accel_profiles().contains(p)) {
            let _ = self.config_accel_set_profile(profile);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Fake {
        name: &'static str,
        tap_fingers: u32,
        natural: Option<bool>,
        speed: Option<f64>,
        tap: Option<bool>,
        acceleration: Option<bool>,
    }

    impl InputDevice for Fake {
        fn sysname(&self) -> String {
            self.name.into()
        }
        fn tap_finger_count(&self) -> u32 {
            self.tap_fingers
        }
        fn set_tap(&mut self, enabled: bool) {
            self.tap = Some(enabled);
        }
        fn has_natural_scroll(&self) -> bool {
            self.natural.is_some()
        }
        fn set_natural_scroll(&mut self, enabled: bool) {
            self.natural = Some(enabled);
        }
        fn has_pointer_speed(&self) -> bool {
            self.speed.is_some()
        }
        fn set_pointer_speed(&mut self, speed: f64) {
            self.speed = Some(speed);
        }
        fn set_acceleration(&mut self, on: bool) {
            self.acceleration = Some(on);
        }
    }

    #[test]
    fn a_touchpad_gets_the_defaults() {
        let mut devices = Devices::default();
        let mut touchpad = Fake {
            name: "event7",
            tap_fingers: 3,
            natural: Some(true),
            speed: Some(0.7),
            ..Fake::default()
        };
        assert!(devices.added(&mut touchpad));
        assert_eq!(touchpad.tap, Some(true), "tap-to-click on");
        assert_eq!(touchpad.natural, Some(false), "natural scrolling off");
        assert_eq!(touchpad.speed, Some(POINTER_SPEED));
    }

    /// Mouse acceleration (owner, 2026-12-22): on by default, changed on every mouse
    /// and on those plugged in later, never on a touchpad.
    #[test]
    fn acceleration_is_for_mice_only() {
        let mouse = |name| Fake {
            name,
            speed: Some(0.0),
            ..Fake::default()
        };
        let mut touchpad = Fake {
            tap_fingers: 3,
            ..mouse("event7")
        };
        let mut devices = Devices::default();
        let mut first = mouse("event5");
        devices.added(&mut first);
        assert_eq!(first.acceleration, Some(true));
        devices.set(InputSettings {
            acceleration: false,
            ..InputSettings::default()
        });
        assert_eq!(devices.known["event5"].acceleration, Some(false));
        let mut later = mouse("event6");
        devices.added(&mut later);
        assert_eq!(later.acceleration, Some(false));
        devices.added(&mut touchpad);
        assert_eq!(touchpad.acceleration, None);
    }

    #[test]
    fn a_keyboard_is_left_alone() {
        let mut devices = Devices::default();
        let mut keyboard = Fake {
            name: "event3",
            ..Fake::default()
        };
        assert!(devices.added(&mut keyboard));
        assert_eq!(keyboard.tap, None);
        assert_eq!(keyboard.natural, None);
        assert_eq!(keyboard.speed, None);
    }

    #[test]
    fn add_and_remove() {
        let mut devices = Devices::default();
        let mut mouse = Fake {
            name: "event5",
            natural: Some(false),
            speed: Some(0.0),
            ..Fake::default()
        };
        let mut keyboard = Fake {
            name: "event3",
            ..Fake::default()
        };
        assert!(devices.added(&mut mouse));
        assert!(devices.added(&mut keyboard));
        assert!(!devices.added(&mut mouse), "already known");
        assert_eq!(devices.count(), 2);
        assert!(devices.removed(&mouse));
        assert!(!devices.removed(&mouse), "removed twice");
        assert_eq!(devices.count(), 1);
        // Plugged in again: the defaults are applied again.
        mouse.natural = Some(true);
        assert!(devices.added(&mut mouse));
        assert_eq!(mouse.natural, Some(false));
    }
}
