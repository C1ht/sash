// SPDX-License-Identifier: Apache-2.0

//! What Software asks of the shell (owner, 2026-12-23), each an app id relayed by
//! sash-wm from Software only and looked up among the installed apps here:
//! - `dock.pin`: the app is pinned to the dock, as from its own menu.
//! - `software.finished`: its install ended after Software's window was closed; a
//!   notification says so, like any app's (Do not disturb applies; while the screen is
//!   locked it is kept, and only counted there). Open starts the app.
//!
//! And "Update apps by themselves" (`software.auto_update`, off at first): about once a
//! day, on Wi-Fi or a cable that is not metered, with no Software window open, the
//! shell starts Software without a window (sash_software::auto). Ids are client text:
//! never logged or recorded.

use std::{collections::HashMap, time::Duration};

use sash_ui::{app::Ctl, clock};

use super::Shell;
use crate::{
    apps,
    notifications::Note,
    recents,
    system::wifi::{Link, WifiState},
};

/// Between two runs, in seconds.
pub const DAY: i64 = 24 * 60 * 60;
/// The first run waits this long after the shell started (login is busy).
pub const SETTLED: Duration = Duration::from_secs(5 * 60);
/// When it last ran, in the shell's state folder: seconds since 1970.
pub const FILE: &str = "software-updated";
/// Software's window.
const SOFTWARE: &str = "sash-software";

#[derive(Default)]
pub(super) struct SoftwareSide {
    /// The notices shown: their app's desktop file id.
    notes: HashMap<u32, String>,
    /// Starts the update (main.rs; tests: a stand-in; None: never).
    starter: Option<Box<dyn Fn()>>,
    last: Option<i64>,
}

/// On Wi-Fi or a cable, and not one that counts its data.
pub fn on_free_network(state: Option<&WifiState>) -> bool {
    state.is_some_and(|s| {
        let cable = s.wired.as_ref().is_some_and(|w| w.link == Link::Connected);
        let wifi = s.wifi && s.enabled && s.link == Link::Connected;
        !s.metered && (cable || wifi)
    })
}

/// Whether a day has gone since `last` (a clock set back a day or more counts too).
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|last| now.abs_diff(last) >= DAY.unsigned_abs())
}

impl Shell {
    /// How the update of closed apps is started (main.rs only: Software without a
    /// window; tests: a stand-in).
    pub fn with_auto_update(mut self, starter: Option<Box<dyn Fn()>>) -> Self {
        self.software.starter = starter;
        let path = self.state_dir.as_ref().map(|d| d.join(FILE));
        self.software.last = path
            .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= 64))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| t.trim().parse().ok());
        self
    }

    /// Every minute: the update, when it is due.
    pub(super) fn auto_update_tick(&mut self) {
        self.auto_update_at(clock::epoch_now(), self.epoch.elapsed());
    }

    /// The same at `now`, `up` after the shell started (tests: made-up times).
    pub fn auto_update_at(&mut self, now: i64, up: Duration) {
        let on = self
            .settings
            .get("software.auto_update")
            .is_some_and(|v| v == "on");
        if !on
            || up < SETTLED
            || !due(self.software.last, now)
            || !on_free_network(self.wifi.as_ref())
            || self.windows.values().any(|w| w.app_id == *SOFTWARE)
        {
            return;
        }
        let Some(starter) = &self.software.starter else {
            return;
        };
        self.software.last = Some(now);
        if let Some(dir) = &self.state_dir {
            self.saver.save(dir.join(FILE), format!("{now}\n"));
        }
        starter();
    }

    /// The installed app with this id: the list is read again first (it may have been
    /// installed a moment ago).
    fn flatpak_app(&mut self, id: &str, ctl: &mut Ctl) -> Option<usize> {
        self.rescan_apps(ctl);
        self.apps.by_id(&format!("{id}.desktop"))
    }

    pub(super) fn pin_from_software(&mut self, id: &str, ctl: &mut Ctl) {
        let Some(index) = self.flatpak_app(id, ctl) else {
            return;
        };
        self.apps.pin(index);
        self.pins_changed(0, ctl);
    }

    pub(super) fn software_finished(&mut self, id: &str, ctl: &mut Ctl) {
        let Some(index) = self.flatpak_app(id, ctl) else {
            return;
        };
        let entry = &self.apps.entries[index];
        let (name, entry_id) = (entry.name.clone(), entry.id.clone());
        let note_id = self.next_own_note();
        self.software.notes.insert(note_id, entry_id);
        let note = Note {
            default_action: true,
            // The app's own icon, found as every app's is, not a plate.
            plate: None,
            entry: Some(id.to_owned()),
            ..Note::own(
                note_id,
                "Software",
                name,
                "Installed and ready to open",
                sash_ui::Symbol::Download,
            )
        };
        let now = self.epoch.elapsed();
        self.center.add(note, now);
        self.apply_center(ctl);
    }

    pub(super) fn software_note(&self, id: u32) -> bool {
        self.software.notes.contains_key(&id)
    }

    /// Open on a notice: the app, with the press's token.
    pub(super) fn open_software_note(&mut self, id: u32, token: &str) {
        let Some(entry_id) = self.software.notes.remove(&id) else {
            return;
        };
        if let Some(entry) = self
            .apps
            .by_id(&entry_id)
            .and_then(|i| self.apps.entries.get(i))
        {
            apps::launch(entry, (!token.is_empty()).then_some(token));
            recents::note(&mut self.recents, &entry_id, recents::now());
            self.save_recents();
        }
    }

    pub(super) fn software_note_closed(&mut self, id: u32) {
        self.software.notes.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;

    fn wifi(link: Link, metered: bool) -> WifiState {
        WifiState {
            wifi: true,
            address: None,
            wired: None,
            enabled: true,
            hardware: true,
            link,
            networks: Vec::new(),
            bitrate: None,
            vpns: Vec::new(),
            hotspot: Default::default(),
            metered,
        }
    }

    #[test]
    fn a_free_network_is_wifi_or_a_cable_that_does_not_count() {
        assert!(!on_free_network(None));
        assert!(on_free_network(Some(&wifi(Link::Connected, false))));
        assert!(!on_free_network(Some(&wifi(Link::Connected, true))));
        assert!(!on_free_network(Some(&wifi(Link::Disconnected, false))));
        let off = WifiState {
            enabled: false,
            ..wifi(Link::Connected, false)
        };
        assert!(!on_free_network(Some(&off)));
        let cable = |link| WifiState {
            wired: Some(crate::system::wifi::Wired {
                link,
                address: None,
                plugged: true,
            }),
            ..off.clone()
        };
        assert!(on_free_network(Some(&cable(Link::Connected))));
        assert!(!on_free_network(Some(&cable(Link::Connecting))));
    }

    /// Once a day, only while the setting is on, never right after login; the time is
    /// kept, so a restarted shell does not run it again.
    #[test]
    fn closed_apps_update_once_a_day() {
        const NOW: i64 = 1_800_000_000;
        let dir = std::env::temp_dir().join(format!("sash-auto-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runs = Rc::new(Cell::new(0));
        let shell = |dir: &std::path::Path| {
            let count = runs.clone();
            let mut s = Shell::new(apps::Apps::from_entries(Vec::new()), Some(dir.into()))
                .with_auto_update(Some(Box::new(move || count.set(count.get() + 1))));
            s.wifi = Some(wifi(Link::Connected, false));
            s
        };
        let mut s = shell(&dir);
        s.auto_update_at(NOW, SETTLED);
        assert_eq!(runs.get(), 0, "no setting read yet: off");
        s.settings
            .insert("software.auto_update".into(), "on".into());
        s.auto_update_at(NOW, SETTLED - Duration::from_secs(1));
        assert_eq!(runs.get(), 0, "just logged in");
        s.wifi = Some(wifi(Link::Connected, true));
        s.auto_update_at(NOW, SETTLED);
        s.wifi = None;
        s.auto_update_at(NOW, SETTLED);
        assert_eq!(runs.get(), 0, "metered, then offline");
        s.wifi = Some(wifi(Link::Connected, false));
        s.auto_update_at(NOW, SETTLED);
        s.auto_update_at(NOW + DAY - 1, SETTLED);
        assert_eq!(runs.get(), 1, "once in a day");
        s.auto_update_at(NOW + DAY, SETTLED);
        assert_eq!(runs.get(), 2);
        // Written by the writer thread: another shell reads it.
        let kept = format!("{}\n", NOW + DAY);
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while std::fs::read_to_string(dir.join(FILE)).ok().as_deref() != Some(&kept) {
            assert!(std::time::Instant::now() < until, "saved");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut again = shell(&dir);
        again
            .settings
            .insert("software.auto_update".into(), "on".into());
        again.auto_update_at(NOW + DAY + 60, SETTLED);
        assert_eq!(runs.get(), 2, "a restarted shell remembers");
        // A clock a day or more behind the kept time: it runs again.
        again.auto_update_at(NOW - DAY, SETTLED);
        assert_eq!(runs.get(), 3);
        again
            .settings
            .insert("software.auto_update".into(), "off".into());
        again.auto_update_at(NOW + 9 * DAY, SETTLED);
        assert_eq!(runs.get(), 3, "off");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
