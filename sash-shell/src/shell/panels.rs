// SPDX-License-Identifier: Apache-2.0

//! What quick settings and the clock panel need from outside the shell's own state: the
//! battery's time left and the outputs' batteries, the calendars' events (read on a
//! thread while the clock panel is open), opening a notification in its app, and
//! Calendar at a day.

use std::{path::PathBuf, sync::mpsc::Receiver};

use sash_calendar::date::Date;
use sash_ui::app::Ctl;

use super::Shell;
use crate::{
    events::Events,
    popover::{self, QuickOutput},
    status::Power,
    system::{audio::Endpoint, battery},
};

/// Something a panel's thread read is there.
pub(super) const PANEL_WAKE: u64 = 0x5041_4e4c;

/// The day Calendar opens at (sash-wm passes it on; it is never kept).
pub(super) const CALENDAR_DAY: &str = "calendar.day";

#[derive(Default)]
pub(super) struct Panels {
    /// Where the calendars are kept (main: the user's; tests: none).
    pub calendars: Option<PathBuf>,
    pub events: Option<Events>,
    /// The battery's time left in minutes as last read, and a read under way.
    minutes: Option<u32>,
    reading: Option<Receiver<Option<u32>>>,
}

impl Shell {
    /// The folder of the user's calendars, for the clock panel (None: it shows none).
    pub fn with_calendars(mut self, dir: Option<PathBuf>) -> Self {
        self.panels.calendars = dir;
        self
    }

    /// The battery as quick settings' footer says it.
    pub(super) fn battery_words(&self) -> Option<String> {
        match self.dock().status().power {
            Power::Battery { percent, charging } => Some(popover::battery_text(
                percent,
                charging,
                self.panels.minutes,
            )),
            Power::Mains => None,
        }
    }

    /// Reads how long the battery lasts, off the main loop (quick settings opened).
    pub(super) fn read_battery_time(&mut self, ctl: &mut Ctl) {
        let Some(root) = self.status_watch.clone() else {
            return;
        };
        if !matches!(self.dock().status().power, Power::Battery { .. }) {
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        let waker = ctl.waker();
        let started = std::thread::Builder::new()
            .name("sash-battery".into())
            .spawn(move || {
                if send.send(battery::minutes_left(&root)).is_ok() {
                    waker.wake(PANEL_WAKE);
                }
            });
        self.panels.reading = started.is_ok().then_some(receive);
    }

    /// The outputs with the battery of each that is a connected Bluetooth device (known
    /// by its name, which is client text and compared only).
    pub(super) fn quick_outputs(&self, outputs: Vec<Endpoint>) -> Vec<QuickOutput> {
        outputs
            .into_iter()
            .map(|endpoint| {
                let battery = self.bluetooth.as_ref().and_then(|b| {
                    b.connected()
                        .find(|d| d.name.as_ref() == Some(&endpoint.name))
                        .and_then(|d| d.battery)
                });
                QuickOutput { endpoint, battery }
            })
            .collect()
    }

    /// The clock panel opened: the calendars are read on their own thread.
    pub(super) fn open_events(&mut self, ctl: &mut Ctl) {
        let waker = ctl.waker();
        self.panels.events = self.panels.calendars.clone().and_then(|dir| {
            Events::start(dir, sash_ui::clock::epoch_now(), move || {
                waker.wake(PANEL_WAKE)
            })
        });
    }

    /// Asks for the days the clock panel shows, when they changed.
    pub(super) fn ask_events(&mut self) {
        if let Some(events) = &mut self.panels.events
            && let Some(days) = self.popover.as_ref().and_then(|p| p.days_wanted())
        {
            events.want(days);
        }
    }

    /// A panel's thread read something.
    pub(super) fn panels_arrived(&mut self, ctl: &mut Ctl) {
        if let Some(minutes) = self.panels.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.panels.reading = None;
            self.panels.minutes = minutes;
            self.refresh_quick(ctl);
        }
        if let Some((days, events)) = self.panels.events.as_ref().and_then(Events::take) {
            if let Some(p) = &mut self.popover {
                p.set_events(days, events);
            }
            self.flush_popover(ctl);
        }
    }

    /// A notification clicked in the clock panel: its app gets the default action (with
    /// a token, as from its pop-up), or, when it offers none, comes forward or starts;
    /// the notification leaves the list.
    pub(super) fn open_note(&mut self, id: u32, ctl: &mut Ctl) {
        let Some(note) = self.center.note(id) else {
            return;
        };
        let entry = note.entry.clone();
        // Something under way with nothing to open stays: it is still counting.
        let under_way = note.value.is_some_and(|v| v < 100);
        if note.default_action {
            self.press_note(id, "default".to_owned(), self.popover_surface, ctl);
            self.close_popover(ctl);
            return;
        }
        let app = entry.as_deref().and_then(|e| self.apps.for_app_id(e));
        let Some(index) = app else {
            if !under_way {
                self.dismiss_note(id, ctl);
            }
            return;
        };
        let window = self
            .windows
            .values()
            .filter(|w| self.apps.for_app_id(&w.app_id) == Some(index))
            .max_by_key(|w| w.focused_at)
            .map(|w| w.identifier.clone());
        if !under_way {
            self.dismiss_note(id, ctl);
        }
        self.close_popover(ctl);
        match window {
            Some(identifier) => ctl.activate(&identifier),
            None => self.start_app(index, ctl),
        }
    }

    /// Opens Calendar at `day`: Sash's own is told the day (another calendar app has no
    /// way to be told one).
    pub(super) fn open_calendar_at(&mut self, day: Option<Date>, ctl: &mut Ctl) {
        let Some(index) = self.apps.calendar else {
            return;
        };
        if let Some(day) = day.filter(|_| self.apps.calendar_app == Some(index)) {
            let (y, m, d) = day.ymd();
            ctl.set_setting(CALENDAR_DAY, &format!("{y:04}-{m:02}-{d:02}"));
        }
        self.start_app(index, ctl);
    }
}
