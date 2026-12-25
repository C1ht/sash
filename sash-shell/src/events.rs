// SPDX-License-Identifier: Apache-2.0

//! What is in the user's calendars, for the clock panel (docs/design.md, "CLOCK PANEL
//! (81)"): sash-calendar's own store, read on a thread of its own and only while the
//! panel is open. Nothing is ever written. Event names, places and notes are client
//! text: never logged, and no type here prints them.

use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
};

use sash_calendar::{
    date::{Date, Here},
    store::Store,
};
use sash_text::ClientText;

use crate::popover::DayEvent;

/// At most this many events are handed over (a full calendar has a few hundred in six
/// weeks).
const MOST: usize = 2048;

/// The days asked for: the six weeks shown, and the chosen day when it is elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Days {
    pub from: Date,
    pub to: Date,
    pub day: Option<Date>,
}

/// The thread that reads; it ends when this is dropped.
pub struct Events {
    ask: Sender<Days>,
    answers: Receiver<(Days, Vec<DayEvent>)>,
    asked: Option<Days>,
}

impl Events {
    /// Starts it for the calendars in `dir`; `wake` runs after each answer.
    pub fn start(dir: PathBuf, now: i64, wake: impl Fn() + Send + 'static) -> Option<Events> {
        let (ask, days) = channel::<Days>();
        let (answer, answers) = channel();
        std::thread::Builder::new()
            .name("sash-events".into())
            .spawn(move || {
                // Its store is only asked; it writes nothing by itself.
                let store = Store::open(Some(dir), Here::system(now));
                while let Ok(mut wanted) = days.recv() {
                    // Only the newest question counts.
                    while let Ok(newer) = days.try_recv() {
                        wanted = newer;
                    }
                    if answer.send((wanted, read(&store, wanted))).is_err() {
                        return;
                    }
                    wake();
                }
            })
            .ok()?;
        Some(Events {
            ask,
            answers,
            asked: None,
        })
    }

    /// Asks for `days` unless they were what was asked for last.
    pub fn want(&mut self, days: Days) {
        if self.asked != Some(days) && self.ask.send(days).is_ok() {
            self.asked = Some(days);
        }
    }

    /// The newest answer.
    pub fn take(&self) -> Option<(Days, Vec<DayEvent>)> {
        let mut last = None;
        loop {
            match self.answers.try_recv() {
                Ok(a) => last = Some(a),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return last,
            }
        }
    }
}

/// What the store has on `days`.
pub fn read(store: &Store, days: Days) -> Vec<DayEvent> {
    let (from, to) = (days.from, days.to);
    let mut found = store.occurrences(from, to);
    if let Some(day) = days.day.filter(|d| *d < from || *d > to) {
        // What reaches into the weeks shown is there already.
        found.extend(
            store
                .occurrences(day, day)
                .into_iter()
                .filter(|o| o.last_day() < from || o.start.date() > to),
        );
    }
    found.truncate(MOST);
    let mut events: Vec<DayEvent> = found
        .into_iter()
        .map(|o| {
            let notes = o.event.notes.lines().map(str::trim).find(|l| !l.is_empty());
            let detail = match o.event.place.trim() {
                "" => notes.unwrap_or_default(),
                place => place,
            };
            DayEvent {
                first: o.start.date(),
                last: o.last_day(),
                minute: (!o.all_day).then(|| o.start.minute()),
                name: ClientText::from(o.event.name.as_str()),
                detail: ClientText::from(detail),
            }
        })
        .collect();
    // All day first, then by the time.
    events.sort_by_key(|e| (e.first, e.minute));
    events
}

#[cfg(test)]
mod tests {
    use sash_calendar::store::Draft;

    use super::*;

    fn day(month: u32, day: u32) -> Date {
        Date::new(2026, month, day).unwrap()
    }

    fn draft(calendar: &std::rc::Rc<str>, name: &str, on: Date, minute: Option<i64>) -> Draft {
        let start = on.at(minute.unwrap_or(0));
        Draft {
            calendar: calendar.clone(),
            name: name.into(),
            place: String::new(),
            notes: "\n  Bring the pump \nand more".into(),
            all_day: minute.is_none(),
            start,
            end: minute.map_or(on.plus(1).at(0), |m| on.at(m + 60)),
            rule: None,
        }
    }

    /// All-day events first, then by the time; the place, else the first line of the
    /// notes; a chosen day outside the weeks shown comes along; nothing twice.
    #[test]
    fn the_days_asked_for_are_read() {
        let here = Here::named("Europe/Copenhagen").expect("the zone");
        let mut store = Store::open(None, here);
        let home = store
            .add_calendar("Home", sash_theme::CalendarColor::Teal)
            .ok()
            .unwrap();
        let mut add = |d: Draft| assert!(store.add(&d, 0).is_ok());
        add(draft(&home, "Dinner", day(11, 7), Some(1170)));
        add(draft(&home, "Bike", day(11, 7), Some(960)));
        add(draft(&home, "Holiday", day(11, 7), None));
        add(Draft {
            place: "Room 2".into(),
            ..draft(&home, "Later", day(12, 24), Some(600))
        });
        let mut days = Days {
            from: day(10, 26),
            to: day(12, 6),
            day: Some(day(11, 7)),
        };
        let found = read(&store, days);
        let minutes: Vec<_> = found.iter().map(|e| e.minute).collect();
        assert_eq!(minutes, [None, Some(960), Some(1170)]);
        assert!(found[1].detail == ClientText::from("Bring the pump"));
        assert_eq!((found[0].first, found[0].last), (day(11, 7), day(11, 7)));
        days.day = Some(day(12, 24));
        let found = read(&store, days);
        assert_eq!(found.len(), 4);
        assert!(found[3].detail == ClientText::from("Room 2"));
    }

    /// The thread answers, says so, and leaves the folder as it was (none is made).
    #[test]
    fn the_thread_reads_and_never_writes() {
        let dir = std::env::temp_dir().join(format!("sash-events-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (woke, wakes) = channel();
        let mut events = Events::start(dir.clone(), 0, move || {
            let _ = woke.send(());
        })
        .expect("a thread");
        let days = Days {
            from: day(10, 26),
            to: day(12, 6),
            day: None,
        };
        events.want(days);
        events.want(days);
        let long = std::time::Duration::from_secs(20);
        wakes.recv_timeout(long).expect("an answer");
        let (answered, found) = events.take().expect("the answer");
        assert_eq!(answered, days);
        assert!(found.is_empty());
        drop(events);
        assert!(
            wakes.recv_timeout(long).is_err(),
            "asked once, then it ended"
        );
        assert!(!dir.exists(), "nothing is made");
    }
}
