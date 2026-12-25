// SPDX-License-Identifier: Apache-2.0

//! Keeps the dock's status button (crate::status) up to date: the network from the
//! Wi-Fi thread's state, the volume from the audio thread's levels, the battery from
//! the kernel's power supplies. A timer reads them while the shell runs: the volume
//! and the battery every STATUS_POLL, the network every second time (NetworkManager
//! is asked less often). The volume keys and quick settings update it at once.

use std::{path::PathBuf, time::Duration};

use sash_ui::app::Ctl;

use super::{Shell, SystemRequest, WifiRequest};
use crate::{
    status::{Network, Status, Volume},
    system::{
        battery,
        wifi::{Link, WifiState},
    },
};

pub(super) const STATUS_TIMER: u64 = 22;
/// How often the volume and the battery are read.
pub const STATUS_POLL: Duration = Duration::from_secs(5);

/// The network in use: the cable whenever one is in (even with Wi-Fi on), else Wi-Fi
/// at the strength of the network in use, else offline.
pub fn network_of(state: Option<&WifiState>) -> Network {
    let Some(state) = state else {
        return Network::Offline;
    };
    if state.wired.as_ref().is_some_and(|w| w.plugged) {
        return Network::Wired;
    }
    if !state.wifi || !state.enabled {
        return Network::Offline;
    }
    match state.link {
        Link::Connected => Network::Wifi(
            state
                .networks
                .iter()
                .find(|n| n.active)
                .map_or(0, |n| n.strength),
        ),
        Link::Connecting => Network::Connecting,
        Link::Disconnected | Link::Failed => Network::Offline,
    }
}

impl Shell {
    /// The power supplies to read for the battery (main gives the kernel's; tests
    /// give none and the button shows no battery).
    pub fn with_status_watch(mut self, power_supplies: Option<PathBuf>) -> Self {
        self.status_watch = power_supplies;
        self
    }

    /// Reads everything once and starts the timer (only with a status watch).
    pub(super) fn start_status(&mut self, ctl: &mut Ctl) {
        if self.status_watch.is_none() {
            return;
        }
        self.status_ticks = 0;
        self.status_timer(ctl);
    }

    pub(super) fn status_timer(&mut self, ctl: &mut Ctl) {
        if self.status_watch.is_none() {
            return;
        }
        if let Some(system) = &self.system {
            system.send(SystemRequest::ReadAudio);
            if self.status_ticks.is_multiple_of(2) {
                system.send(SystemRequest::Wifi(WifiRequest::Read));
            }
        }
        self.status_ticks = self.status_ticks.wrapping_add(1);
        self.sync_status(ctl);
        ctl.timer(STATUS_TIMER, STATUS_POLL);
    }

    /// What the button shows now.
    fn status_now(&self) -> Status {
        Status {
            network: network_of(self.wifi.as_ref()),
            volume: self.audio.0.map(|l| Volume {
                percent: l.percent,
                muted: l.muted,
            }),
            power: self
                .status_watch
                .as_deref()
                .map_or(Default::default(), battery::read),
        }
    }

    /// Shows the current state on the dock's button (drawn only if it changed).
    pub(super) fn sync_status(&mut self, ctl: &mut Ctl) {
        let status = self.status_now();
        self.check_battery(status.power, ctl);
        if status != self.dock().status() {
            for slot in &mut self.docks {
                slot.dock.set_status(status);
            }
            self.flush_dock(ctl);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::wifi::{Hotspot, Wired};

    fn state(wired: bool, link: Link, strength: u8) -> WifiState {
        WifiState {
            metered: false,
            wifi: true,
            address: None,
            wired: Some(Wired {
                link: Link::Connected,
                address: None,
                plugged: wired,
            }),
            enabled: true,
            hardware: true,
            link,
            networks: Vec::new(),
            bitrate: None,
            vpns: Vec::new(),
            hotspot: Hotspot::default(),
        }
        .with_active(strength)
    }

    trait Active {
        fn with_active(self, strength: u8) -> Self;
    }

    impl Active for WifiState {
        fn with_active(mut self, strength: u8) -> Self {
            self.networks.push(crate::system::wifi::Network {
                ssid: b"made-up".to_vec(),
                name: sash_text::ClientText::from("made-up"),
                strength,
                security: crate::system::wifi::Security::Open,
                saved: true,
                active: true,
            });
            self
        }
    }

    #[test]
    fn a_cable_wins_over_wifi() {
        assert_eq!(
            network_of(Some(&state(true, Link::Connected, 80))),
            Network::Wired
        );
        assert_eq!(
            network_of(Some(&state(false, Link::Connected, 80))),
            Network::Wifi(80)
        );
        assert_eq!(
            network_of(Some(&state(false, Link::Connecting, 80))),
            Network::Connecting
        );
        assert_eq!(
            network_of(Some(&state(false, Link::Disconnected, 80))),
            Network::Offline
        );
        assert_eq!(network_of(None), Network::Offline);
    }
}
