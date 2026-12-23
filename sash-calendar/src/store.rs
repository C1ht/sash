// SPDX-License-Identifier: Apache-2.0

//! The calendars kept on this computer: one iCalendar file each (`<id>.ics`, 0600, in
//! `$XDG_DATA_HOME/sash/calendar`, 0700). The file is the whole truth: a calendar's
//! name, colour and whether it shows are properties in it, and whatever other programs
//! or later steps put in it is written back unchanged.
//!
//! - Files are read with caps. One that is damaged or too large is listed as unreadable
//!   and never written, moved or removed.
//! - Every change is made here, in memory, and then written by the saver's own thread:
//!   a synced temporary file renamed over the old one, the newest text of a file
//!   winning. A calendar is never let grow past what would be read again.
//! - Another Calendar window may have written: `refresh` reads what changed on disk (the
//!   window calls it when it gets the keyboard), never while something waits to be
//!   written here.
//! - Undo puts whole calendars back as they were; they share what did not change. What
//!   a link brought meanwhile stays: undo never takes a calendar back to older events.
//! - A calendar that follows a link, and the Danish holidays, are read only: nothing
//!   here adds to them, changes or takes away their events. A link's address (it can
//!   hold a secret), when it was last synced and the server's marks are properties in
//!   its file (`X-SASH-LINK`, `-SYNCED`, `-ETAG`, `-MODIFIED`), the holidays only the
//!   line `X-SASH-HOLIDAYS:DK`: their days are worked out (`holidays`).
//!
//! Everything here is the user's text: no type that holds it has a Debug output.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

use sash_theme::CalendarColor;

use crate::{
    date::{Clock, DAY, Date, Here, Wall},
    holidays,
    ical::{self, Component, MAX_BYTES, Property, Time},
    link::{self, Marks},
    repeat::{Freq, Rule, Until},
};

/// Calendars at most.
pub const MAX_CALENDARS: usize = 34;
/// What a new or changed event may hold (characters).
pub const MAX_NAME: usize = 256;
pub const MAX_NOTES: usize = 4096;
/// The most work the repeats of a calendar by link may be (some 15 ms a look).
const MAX_WORK: usize = 2_000_000;
/// Changes that can be undone.
const UNDO_KEPT: usize = 34;

/// A moment as an event's file says it.
#[derive(Clone, PartialEq, Eq)]
pub enum When {
    Day(Date),
    /// At that time wherever one is.
    Wall(Wall),
    Utc(i64),
    /// On the named zone's clock.
    Zoned(String, Wall),
}

impl When {
    fn read(p: &Property) -> Option<When> {
        Self::read_value(p, p.value.trim())
    }

    fn read_value(p: &Property, value: &str) -> Option<When> {
        Some(match ical::parse_time(value)? {
            Time::Day(d) => When::Day(d),
            Time::Utc(u) => When::Utc(u),
            Time::Wall(w) => match p.param("TZID") {
                Some(tz) => When::Zoned(tz.to_owned(), w),
                None => When::Wall(w),
            },
        })
    }

    fn property(&self, name: &str) -> Property {
        let (params, time) = match self {
            When::Day(d) => (";VALUE=DATE".to_owned(), Time::Day(*d)),
            When::Wall(w) => (String::new(), Time::Wall(*w)),
            When::Utc(u) => (String::new(), Time::Utc(*u)),
            // A zone's name with anything but plain characters is quoted.
            When::Zoned(tz, w) => {
                let plain = tz
                    .chars()
                    .all(|c| c.is_alphanumeric() || "/_+-".contains(c));
                let q = if plain { "" } else { "\"" };
                (format!(";TZID={q}{tz}{q}"), Time::Wall(*w))
            }
        };
        Property {
            name: name.to_owned(),
            params,
            value: time.text(),
        }
    }

    /// The clock it is on; a zone not known here is read as this computer's.
    fn clock(&self, here: &Here) -> Clock {
        match self {
            When::Utc(_) => Clock::Fixed(0),
            When::Zoned(tz, _) if here.zone.as_deref() != Some(tz) => {
                Clock::named(tz).unwrap_or_else(|| here.clock.clone())
            }
            _ => here.clock.clone(),
        }
    }

    /// What its own clock shows.
    fn own(&self) -> Wall {
        match self {
            When::Day(d) => d.at(0),
            When::Wall(w) | When::Zoned(_, w) => *w,
            When::Utc(u) => Wall(*u),
        }
    }

    /// `own` on the same clock (a day for a day).
    fn with(&self, own: Wall) -> When {
        match self {
            When::Day(_) => When::Day(own.date()),
            When::Wall(_) => When::Wall(own),
            When::Utc(_) => When::Utc(own.0),
            When::Zoned(tz, _) => When::Zoned(tz.clone(), own),
        }
    }

    /// Seconds since 1970 (a day: its midnight as if in UTC, so days compare as days).
    fn instant(&self, here: &Here) -> i64 {
        match self {
            When::Day(d) => d.days() * DAY,
            When::Utc(u) => *u,
            _ => self.clock(here).utc(self.own()),
        }
    }

    /// What this computer's clock shows then.
    fn local(&self, here: &Here) -> Wall {
        match self {
            When::Day(d) => d.at(0),
            When::Wall(w) => *w,
            _ => here.clock.read(self.instant(here)),
        }
    }

    /// The moment this computer's clock shows `local`, said the way `self` says it.
    fn kept_like(&self, local: Wall, here: &Here) -> When {
        match self {
            When::Day(_) => When::Day(local.date()),
            When::Wall(_) => When::Wall(local),
            _ => {
                let utc = here.clock.utc(local);
                self.with(self.clock(here).read(utc))
            }
        }
    }

    fn is_day(&self) -> bool {
        matches!(self, When::Day(_))
    }
}

/// An event as its file has it, and what was read from it.
pub struct Event {
    pub uid: Rc<str>,
    pub name: String,
    pub place: String,
    pub notes: String,
    start: When,
    end: When,
    pub rule: Option<Rule>,
    /// It repeats by a rule Calendar cannot read: it shows once and keeps it.
    pub unknown_rule: bool,
    /// The days taken out of the repeats, and extra ones.
    except: Vec<When>,
    extra: Vec<When>,
    /// One repeat changed on its own: which one it was.
    instead_of: Option<When>,
    raw: Component,
}

impl Event {
    /// None without a start that can be read, or a name to know it by.
    fn read(raw: Component) -> Option<Event> {
        let uid = raw.get("UID")?.value.trim().to_owned();
        let start = When::read(raw.get("DTSTART")?)?;
        let end = raw.get("DTEND").and_then(When::read);
        let length = raw
            .get("DURATION")
            .and_then(|p| ical::parse_duration(p.value.trim()));
        let mut end = match (end, length) {
            (Some(end), _) if end.is_day() == start.is_day() => end,
            (_, Some(seconds)) => start.with(Wall(start.own().0.saturating_add(seconds.max(0)))),
            _ => start.clone(),
        };
        if let (When::Day(a), When::Day(b)) = (&start, &end)
            && b <= a
        {
            end = When::Day(a.plus(1));
        }
        let rule = raw.get("RRULE");
        let read = rule.and_then(|p| Rule::parse(p.value.trim()));
        let list = |name: &str| -> Vec<When> {
            raw.properties
                .iter()
                .filter(|p| p.name == name)
                .flat_map(|p| {
                    p.value
                        .split(',')
                        .filter_map(|v| When::read_value(p, v.trim()))
                })
                .collect()
        };
        Some(Event {
            uid: uid.into(),
            name: raw.text("SUMMARY"),
            place: raw.text("LOCATION"),
            notes: raw.text("DESCRIPTION"),
            unknown_rule: rule.is_some() && read.is_none(),
            rule: read,
            except: list("EXDATE"),
            extra: list("RDATE"),
            instead_of: raw.get("RECURRENCE-ID").and_then(When::read),
            start,
            end,
            raw,
        })
    }

    pub fn repeats(&self) -> bool {
        self.rule.is_some() || !self.extra.is_empty()
    }

    /// Its start day on its own clock (what its rule counts from).
    pub fn first_day(&self) -> Date {
        self.start.own().date()
    }
}

/// Which occurrence of which event: found again after a change elsewhere.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub calendar: Rc<str>,
    pub uid: Rc<str>,
    /// When the rule put it (seconds since 1970), wherever it was moved.
    pub at: i64,
}

/// An event on the days it is on, on this computer's clock.
#[derive(Clone)]
pub struct Occurrence {
    pub key: Key,
    pub event: Rc<Event>,
    pub color: CalendarColor,
    pub all_day: bool,
    pub start: Wall,
    /// Its end; for whole days the midnight after the last.
    pub end: Wall,
}

impl Occurrence {
    /// The last day it touches (one that ends at midnight does not touch the next).
    pub fn last_day(&self) -> Date {
        if self.end > self.start {
            Wall(self.end.0 - 1).date()
        } else {
            self.start.date()
        }
    }

    /// Drawn as a bar over whole days: all day, or a day long or longer.
    pub fn is_bar(&self) -> bool {
        self.all_day || self.end.0 - self.start.0 >= DAY
    }
}

/// An event as it is being made or changed.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    pub calendar: Rc<str>,
    pub name: String,
    pub place: String,
    pub notes: String,
    pub all_day: bool,
    pub start: Wall,
    pub end: Wall,
    pub rule: Option<Rule>,
}

/// A calendar followed by a link.
#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    /// It can hold a secret: shown only where the user edits it.
    pub address: String,
    /// When its events were last known to be the server's (seconds since 1970).
    pub synced: Option<i64>,
    pub marks: Marks,
}

/// Where a calendar's events come from.
#[derive(Clone, PartialEq, Eq)]
pub enum Source {
    /// Made here.
    Here,
    Link(Link),
    /// The Danish public holidays, worked out.
    Holidays,
}

#[derive(Clone)]
pub struct Calendar {
    pub id: Rc<str>,
    pub name: String,
    pub color: CalendarColor,
    pub shown: bool,
    /// New events go here.
    pub default: bool,
    order: i64,
    /// Its file could not be read: listed, never touched.
    pub unreadable: bool,
    pub source: Source,
    /// The file without its events.
    head: Component,
    events: Rc<Vec<Rc<Event>>>,
}

impl Calendar {
    fn read(id: Rc<str>, file: Option<Component>, place: usize) -> Calendar {
        let unreadable = file.is_none();
        let mut head = file.unwrap_or_else(|| Component::new("VCALENDAR"));
        let (mut events, mut rest) = (Vec::new(), Vec::new());
        for c in std::mem::take(&mut head.components) {
            // One that cannot be shown is kept with the rest.
            if c.name == "VEVENT"
                && c.get("UID").is_some()
                && c.get("DTSTART").and_then(When::read).is_some()
            {
                events.extend(Event::read(c).map(Rc::new));
            } else {
                rest.push(c);
            }
        }
        head.components = rest;
        let value = |name: &str| head.get(name).map(|p| p.value.trim());
        let source = if let Some(address) = value("X-SASH-LINK") {
            Source::Link(Link {
                address: address.to_owned(),
                synced: value("X-SASH-SYNCED").and_then(|v| v.parse().ok()),
                marks: Marks {
                    etag: value("X-SASH-ETAG").map(str::to_owned),
                    modified: value("X-SASH-MODIFIED").map(str::to_owned),
                },
            })
        } else if value("X-SASH-HOLIDAYS") == Some("DK") {
            events.clear();
            Source::Holidays
        } else {
            Source::Here
        };
        let name = [head.text("X-WR-CALNAME"), head.text("NAME")]
            .into_iter()
            .find(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Calendar".to_owned());
        Calendar {
            name,
            color: value("X-SASH-COLOR")
                .and_then(CalendarColor::from_key)
                .unwrap_or(CalendarColor::ALL[place % CalendarColor::ALL.len()]),
            shown: value("X-SASH-SHOWN") != Some("0"),
            default: value("X-SASH-NEW-EVENTS") == Some("1") && source == Source::Here,
            order: value("X-SASH-ORDER")
                .and_then(|v| v.parse().ok())
                .unwrap_or(i64::MAX),
            id,
            unreadable,
            source,
            head,
            events: Rc::new(events),
        }
    }

    pub fn len(&self) -> usize {
        self.events
            .iter()
            .filter(|e| e.instead_of.is_none())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Whether events can be added to it and changed.
    pub fn writable(&self) -> bool {
        !self.unreadable && self.source == Source::Here
    }

    pub fn link(&self) -> Option<&Link> {
        match &self.source {
            Source::Link(link) => Some(link),
            _ => None,
        }
    }

    fn text(&self) -> String {
        let mut head = self.head.clone();
        head.set_text("X-WR-CALNAME", &self.name);
        head.set(Property::new("X-SASH-COLOR", self.color.key()));
        head.set(Property::new(
            "X-SASH-SHOWN",
            if self.shown { "1" } else { "0" },
        ));
        head.set(Property::new("X-SASH-ORDER", self.order.to_string()));
        if self.default {
            head.set(Property::new("X-SASH-NEW-EVENTS", "1"));
        } else {
            head.remove("X-SASH-NEW-EVENTS");
        }
        match &self.source {
            Source::Here => {}
            Source::Holidays => head.set(Property::new("X-SASH-HOLIDAYS", "DK")),
            Source::Link(link) => {
                head.set(Property::new("X-SASH-LINK", &*link.address));
                for (name, value) in [
                    ("X-SASH-SYNCED", link.synced.map(|s| s.to_string())),
                    ("X-SASH-ETAG", link.marks.etag.clone()),
                    ("X-SASH-MODIFIED", link.marks.modified.clone()),
                ] {
                    match value {
                        Some(value) => head.set(Property::new(name, value)),
                        None => head.remove(name),
                    }
                }
            }
        }
        head.components
            .extend(self.events.iter().map(|e| e.raw.clone()));
        let mut out = String::new();
        head.write(&mut out);
        out
    }

    /// Nothing in it differs from `other` (cheap: what is shared is the same).
    fn same(&self, other: &Calendar) -> bool {
        Rc::ptr_eq(&self.events, &other.events)
            && self.name == other.name
            && self.color == other.color
            && self.shown == other.shown
            && self.default == other.default
            && self.order == other.order
            && self.source == other.source
    }
}

/// Which of a repeating event's days a change is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    This,
    All,
}

/// Why a change was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The calendar would be larger than what is read again.
    Full,
    /// The event or the calendar is not there any more, or cannot be changed.
    Gone,
}

pub struct Store {
    dir: Option<PathBuf>,
    pub here: Here,
    pub calendars: Vec<Calendar>,
    undo: Vec<Vec<Calendar>>,
    saver: Option<Saver>,
}

/// 128 random bits as text: a calendar's file name, an event's UID.
fn random_name() -> String {
    let mut bytes = [0u8; 16];
    let read = fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if read.is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes = (nanos ^ (u128::from(std::process::id()) << 96)).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first `max` characters.
fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(i, _)| &text[..i])
}

impl Store {
    /// The calendars in `dir` (None: kept in memory only).
    pub fn open(dir: Option<PathBuf>, here: Here) -> Store {
        let saver = dir.as_ref().map(|_| Saver::start());
        let mut store = Store {
            dir,
            here,
            calendars: Vec::new(),
            undo: Vec::new(),
            saver,
        };
        store.read_all();
        store
    }

    /// Whether a write failed since this was asked last.
    pub fn take_failed(&self) -> bool {
        self.saver
            .as_ref()
            .is_some_and(|s| s.failed.swap(false, Ordering::Relaxed))
    }

    /// Calls `wake` when a write fails.
    pub fn on_failure(&mut self, wake: impl Fn() + Send + 'static) {
        if let Some(s) = &self.saver {
            *s.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(wake));
        }
    }

    /// Waits until everything is written (tests).
    pub fn settle(&self) {
        while self
            .saver
            .as_ref()
            .is_some_and(|s| s.waiting.load(Ordering::Acquire) > 0)
        {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn files(&self) -> Vec<(Rc<str>, PathBuf, Stamp)> {
        let Some(entries) = self.dir.as_ref().and_then(|d| fs::read_dir(d).ok()) else {
            return Vec::new();
        };
        let mut files: Vec<_> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name
                    .strip_suffix(".ics")
                    .filter(|i| !i.is_empty() && !i.starts_with('.'))?;
                let meta = fs::symlink_metadata(e.path())
                    .ok()
                    .filter(fs::Metadata::is_file)?;
                Some((Rc::<str>::from(id), e.path(), Stamp::of(&meta)))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files.truncate(MAX_CALENDARS);
        files
    }

    fn read_all(&mut self) {
        let files = self.files();
        self.calendars = files
            .iter()
            .enumerate()
            .map(|(i, (id, path, _))| Calendar::read(id.clone(), read_file(path), i))
            .collect();
        self.calendars
            .sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
        if let Some(s) = &self.saver {
            let mut known = s.stamps.lock().unwrap_or_else(|e| e.into_inner());
            *known = files
                .into_iter()
                .map(|(_, path, stamp)| (path, stamp))
                .collect();
        }
    }

    /// Reads the calendars again if another program or window changed a file. Whether
    /// anything did; what could be undone before is then no longer.
    pub fn refresh(&mut self) -> bool {
        let Some(s) = &self.saver else {
            return false;
        };
        if s.waiting.load(Ordering::Acquire) > 0 {
            return false;
        }
        let now: HashMap<PathBuf, Stamp> = self
            .files()
            .into_iter()
            .map(|(_, path, stamp)| (path, stamp))
            .collect();
        if *s.stamps.lock().unwrap_or_else(|e| e.into_inner()) == now {
            return false;
        }
        self.undo.clear();
        self.read_all();
        true
    }

    // ---- Changing ------------------------------------------------------------------

    /// Makes a change, writes the calendars it touched and remembers them for undo. A
    /// refused change leaves everything as it was.
    fn change<T>(
        &mut self,
        undoable: bool,
        change: impl FnOnce(&mut Self) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let before = self.calendars.clone();
        let done = change(self).and_then(|t| self.save_since(&before).map(|()| t));
        match done {
            Ok(_) if undoable => {
                self.undo.push(before);
                if self.undo.len() > UNDO_KEPT {
                    self.undo.remove(0);
                }
            }
            Ok(_) => {}
            Err(_) => self.calendars = before,
        }
        done
    }

    /// Writes what differs from `before`; nothing at all when one would be too large.
    fn save_since(&mut self, before: &[Calendar]) -> Result<(), Refused> {
        let mut writes = Vec::new();
        for c in self.calendars.iter().filter(|c| !c.unreadable) {
            if !before.iter().any(|b| b.id == c.id && b.same(c)) {
                let text = c.text();
                if text.len() > MAX_BYTES {
                    return Err(Refused::Full);
                }
                writes.push((c.id.clone(), Some(text)));
            }
        }
        for b in before {
            if !self.calendars.iter().any(|c| c.id == b.id) {
                writes.push((b.id.clone(), None));
            }
        }
        if let (Some(dir), Some(saver)) = (&self.dir, &self.saver) {
            for (id, text) in writes {
                saver.save(dir.join(format!("{id}.ics")), text);
            }
        }
        Ok(())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Takes the last change back.
    pub fn undo(&mut self) -> bool {
        let Some(mut old) = self.undo.pop() else {
            return false;
        };
        // A link's events are the server's: they stay the newest that came.
        for c in &mut old {
            let now = self.calendars.iter().find(|n| n.id == c.id);
            if let (Some(now), Some(was)) = (now, c.link())
                && let Some(link) = now.link().filter(|l| l.address == was.address)
            {
                if was.synced.is_none() && c.name == link::host(&was.address) {
                    c.name = now.name.clone();
                }
                c.source = Source::Link(link.clone());
                c.head = now.head.clone();
                c.events = now.events.clone();
            }
        }
        let now = std::mem::replace(&mut self.calendars, old);
        if self.save_since(&now).is_err() {
            self.calendars = now;
            return false;
        }
        true
    }

    fn calendar_mut(&mut self, id: &str) -> Result<&mut Calendar, Refused> {
        self.calendars
            .iter_mut()
            .find(|c| &*c.id == id && !c.unreadable)
            .ok_or(Refused::Gone)
    }

    /// One whose events can change.
    fn writable_mut(&mut self, id: &str) -> Result<&mut Calendar, Refused> {
        self.calendar_mut(id).and_then(|c| {
            if c.writable() {
                Ok(c)
            } else {
                Err(Refused::Gone)
            }
        })
    }

    pub fn calendar(&self, id: &str) -> Option<&Calendar> {
        self.calendars.iter().find(|c| &*c.id == id)
    }

    /// Where a new event goes: the one chosen for it, else the first that shows.
    pub fn default_calendar(&self) -> Option<&Calendar> {
        let mut usable = self.calendars.iter().filter(|c| c.writable());
        usable
            .clone()
            .find(|c| c.default)
            .or_else(|| usable.clone().find(|c| c.shown))
            .or_else(|| usable.next())
    }

    /// The colour the next calendar gets: the first not used.
    pub fn next_color(&self) -> CalendarColor {
        CalendarColor::ALL
            .into_iter()
            .find(|c| !self.calendars.iter().any(|k| k.color == *c))
            .unwrap_or(CalendarColor::ALL[self.calendars.len() % CalendarColor::ALL.len()])
    }

    pub fn add_calendar(&mut self, name: &str, color: CalendarColor) -> Result<Rc<str>, Refused> {
        self.add_from(name, color, Source::Here)
    }

    /// Follows the calendar at `address` (checked by `link::address`): empty until its
    /// first answer. With no name it gets its own then.
    pub fn add_link(
        &mut self,
        address: &str,
        name: &str,
        color: CalendarColor,
    ) -> Result<Rc<str>, Refused> {
        let name = if name.trim().is_empty() {
            link::host(address)
        } else {
            name.to_owned()
        };
        let source = Source::Link(Link {
            address: address.to_owned(),
            synced: None,
            marks: Marks::default(),
        });
        self.add_from(&name, color, source)
    }

    pub fn has_holidays(&self) -> bool {
        self.calendars.iter().any(|c| c.source == Source::Holidays)
    }

    pub fn add_holidays(&mut self) -> Result<Rc<str>, Refused> {
        self.add_from("Danish holidays", CalendarColor::Blue, Source::Holidays)
    }

    fn add_from(
        &mut self,
        name: &str,
        color: CalendarColor,
        source: Source,
    ) -> Result<Rc<str>, Refused> {
        if self.calendars.len() >= MAX_CALENDARS {
            return Err(Refused::Full);
        }
        let mut head = Component::new("VCALENDAR");
        head.set(Property::new("VERSION", "2.0"));
        head.set(Property::new("PRODID", "-//Sash//Calendar//EN"));
        let id: Rc<str> = random_name().into();
        let order = self
            .calendars
            .iter()
            .map(|c| c.order)
            .filter(|o| *o < i64::MAX)
            .max();
        let calendar = Calendar {
            id: id.clone(),
            name: cut(name.trim(), MAX_NAME).to_owned(),
            color,
            shown: true,
            default: source == Source::Here && self.default_calendar().is_none(),
            order: order.unwrap_or(0) + 1,
            unreadable: false,
            source,
            head,
            events: Rc::default(),
        };
        self.change(true, |s| {
            s.calendars.push(calendar);
            Ok(id)
        })
    }

    pub fn rename_calendar(
        &mut self,
        id: &str,
        name: &str,
        color: CalendarColor,
    ) -> Result<(), Refused> {
        self.change(true, |s| {
            let c = s.calendar_mut(id)?;
            if !name.trim().is_empty() {
                c.name = cut(name.trim(), MAX_NAME).to_owned();
            }
            c.color = color;
            Ok(())
        })
    }

    /// Follows another address from now on; its events stay until that one answers.
    pub fn change_address(&mut self, id: &str, address: &str) -> Result<(), Refused> {
        self.change(true, |s| match &mut s.calendar_mut(id)?.source {
            Source::Link(link) => {
                *link = Link {
                    address: address.to_owned(),
                    synced: None,
                    marks: Marks::default(),
                };
                Ok(())
            }
            _ => Err(Refused::Gone),
        })
    }

    /// The links whose copy is older than an hour at `now` (all of them: `all`).
    pub fn due(&self, now: i64, all: bool) -> Vec<link::Request> {
        let old = |l: &Link| {
            l.synced
                .is_none_or(|s| !(0..link::FRESH).contains(&(now - s)))
        };
        self.calendars
            .iter()
            .filter(|c| !c.unreadable)
            .filter_map(|c| Some((c, c.link()?)))
            .filter(|(_, l)| all || old(l))
            .map(|(c, l)| link::Request {
                id: c.id.to_string(),
                address: l.address.clone(),
                marks: l.marks.clone(),
            })
            .collect()
    }

    /// Takes what a link brought at `now`. A failure changes nothing: the last good
    /// copy stays. `None`: nobody waits for it any more (the calendar was removed, or
    /// follows another address).
    pub fn synced(&mut self, reply: link::Reply, now: i64) -> Option<Result<(), link::Trouble>> {
        let link = self.calendar(&reply.id)?.link()?.clone();
        if link.address != reply.address {
            return None;
        }
        let id = reply.id;
        let done = match reply.answer {
            link::Answer::Failed(why) => return Some(Err(why)),
            link::Answer::Same => self.change(false, |s| {
                if let Source::Link(l) = &mut s.calendar_mut(&id)?.source {
                    l.synced = Some(now);
                }
                Ok(())
            }),
            link::Answer::New { parts, name, marks } => self.change(false, |s| {
                let c = s.calendar_mut(&id)?;
                let mut file = Component::new("VCALENDAR");
                file.components = parts;
                let new = Calendar::read(c.id.clone(), Some(file), 0);
                c.head.components = new.head.components;
                c.events = new.events;
                let own = link.synced.is_none() && c.name == link::host(&link.address);
                if own && !name.trim().is_empty() {
                    c.name = cut(name.trim(), MAX_NAME).to_owned();
                }
                c.source = Source::Link(Link {
                    address: link.address,
                    synced: Some(now),
                    marks,
                });
                Ok(())
            }),
        };
        Some(done.map_err(|_| link::Trouble::TooLarge))
    }

    /// Shows or hides a calendar's events (its own switch turns it back: no undo).
    pub fn show_calendar(&mut self, id: &str, shown: bool) -> Result<(), Refused> {
        self.change(false, |s| {
            s.calendar_mut(id)?.shown = shown;
            Ok(())
        })
    }

    /// New events go to `id` from now on.
    pub fn use_calendar(&mut self, id: &str) -> Result<(), Refused> {
        self.change(false, |s| {
            s.writable_mut(id)?;
            for c in s.calendars.iter_mut().filter(|c| c.writable()) {
                c.default = &*c.id == id;
            }
            Ok(())
        })
    }

    pub fn remove_calendar(&mut self, id: &str) -> Result<(), Refused> {
        self.change(true, |s| {
            s.calendar_mut(id)?;
            s.calendars.retain(|c| &*c.id != id);
            Ok(())
        })
    }

    /// The part of `raw` a draft says, written into it.
    fn write_draft(raw: &mut Component, draft: &Draft, start: &When, end: &When, now: i64) {
        // What came longer from elsewhere is not cut by a change to something else.
        for (name, text, most) in [
            ("SUMMARY", draft.name.trim(), MAX_NAME),
            ("LOCATION", draft.place.trim(), MAX_NAME),
            ("DESCRIPTION", draft.notes.trim_end(), MAX_NOTES),
        ] {
            let had = raw.text(name).chars().count();
            raw.set_text(name, cut(text, most.max(had)));
        }
        raw.set(start.property("DTSTART"));
        raw.set(end.property("DTEND"));
        raw.remove("DURATION");
        let stamp = Time::Utc(now).text();
        raw.set(Property::new("DTSTAMP", stamp.clone()));
        raw.set(Property::new("LAST-MODIFIED", stamp));
    }

    fn next_sequence(raw: &mut Component) {
        let n: u32 = raw
            .get("SEQUENCE")
            .and_then(|p| p.value.trim().parse().ok())
            .unwrap_or(0);
        raw.set(Property::new("SEQUENCE", n.saturating_add(1).to_string()));
    }

    /// `draft`'s start and end, on the clock of `like` when it has one.
    fn times(&self, draft: &Draft, like: Option<&When>) -> (When, When) {
        if draft.all_day {
            let start = draft.start.date();
            // The midnight after the last day; at least one day.
            let end = Wall(draft.end.0 + DAY - 1).date().max(start.plus(1));
            return (When::Day(start), When::Day(end));
        }
        let clock = match (like, &self.here.zone) {
            (Some(w), _) if !w.is_day() => w.clone(),
            (_, Some(zone)) => When::Zoned(zone.clone(), draft.start),
            _ => When::Wall(draft.start),
        };
        let end = draft.end.max(draft.start);
        (
            clock.kept_like(draft.start, &self.here),
            clock.kept_like(end, &self.here),
        )
    }

    /// Adds an event. `now` is seconds since 1970.
    pub fn add(&mut self, draft: &Draft, now: i64) -> Result<Key, Refused> {
        let (start, end) = self.times(draft, None);
        let uid: Rc<str> = random_name().into();
        let mut raw = Component::new("VEVENT");
        raw.set(Property::new("UID", &*uid));
        raw.set(Property::new("CREATED", Time::Utc(now).text()));
        Self::write_draft(&mut raw, draft, &start, &end, now);
        if let Some(rule) = &draft.rule {
            raw.set(Property::new("RRULE", rule.text()));
        }
        let key = Key {
            calendar: draft.calendar.clone(),
            uid,
            at: start.instant(&self.here),
        };
        let event = Rc::new(Event::read(raw).ok_or(Refused::Gone)?);
        self.change(true, |s| {
            let c = s.writable_mut(&draft.calendar)?;
            Rc::make_mut(&mut c.events).push(event);
            Ok(key)
        })
    }

    /// The event `key` is of: the changed repeat itself, else the event that repeats.
    fn find(&self, key: &Key) -> Option<(usize, usize)> {
        let c = self
            .calendars
            .iter()
            .position(|c| c.id == key.calendar && !c.unreadable)?;
        let events = &self.calendars[c].events;
        let own = |e: &Rc<Event>| {
            e.uid == key.uid
                && e.instead_of
                    .as_ref()
                    .is_some_and(|w| w.instant(&self.here) == key.at)
        };
        events
            .iter()
            .position(own)
            .or_else(|| {
                events
                    .iter()
                    .position(|e| e.uid == key.uid && e.instead_of.is_none())
            })
            .map(|e| (c, e))
    }

    fn find_writable(&self, key: &Key) -> Option<(usize, usize)> {
        self.find(key)
            .filter(|&(c, _)| self.calendars[c].writable())
    }

    /// Whether the event `key` is of can be changed.
    pub fn can_change(&self, key: &Key) -> bool {
        self.calendar(&key.calendar).is_some_and(Calendar::writable)
    }

    fn main_of(&self, key: &Key) -> Option<(usize, usize)> {
        let c = self
            .calendars
            .iter()
            .position(|c| c.id == key.calendar && !c.unreadable)?;
        let events = &self.calendars[c].events;
        let e = events
            .iter()
            .position(|e| e.uid == key.uid && e.instead_of.is_none())?;
        Some((c, e))
    }

    /// Whether a change to `key` must say which days it is for.
    pub fn asks_which(&self, key: &Key) -> bool {
        self.main_of(key)
            .is_some_and(|(c, e)| self.calendars[c].events[e].repeats())
    }

    /// Changes an event to `draft` (its calendar too), or one day of it. `was` is the
    /// occurrence as it was shown.
    pub fn edit(
        &mut self,
        was: &Occurrence,
        draft: &Draft,
        which: Which,
        now: i64,
    ) -> Result<Key, Refused> {
        let (c, e) = self.find_writable(&was.key).ok_or(Refused::Gone)?;
        let event = self.calendars[c].events[e].clone();
        let one = event.instead_of.is_some() || !event.repeats();
        let here = self.here.clone();
        let mut key = was.key.clone();
        key.calendar = draft.calendar.clone();
        let moving = draft.calendar != was.key.calendar;
        let main = self.main_of(&was.key);
        self.change(true, |s| {
            if which == Which::This || (one && main.is_none_or(|(_, m)| m == e)) {
                let (start, end) = s.times(draft, Some(&event.start));
                let mut raw = event.raw.clone();
                Self::write_draft(&mut raw, draft, &start, &end, now);
                Self::next_sequence(&mut raw);
                let events = Rc::make_mut(&mut s.calendars[c].events);
                if one {
                    if event.instead_of.is_none() {
                        match &draft.rule {
                            Some(rule) => raw.set(Property::new("RRULE", rule.text())),
                            None if event.unknown_rule => {}
                            None => raw.remove("RRULE"),
                        }
                        key.at = start.instant(&here);
                    }
                    events[e] = Rc::new(Event::read(raw).ok_or(Refused::Gone)?);
                } else {
                    for name in ["RRULE", "EXDATE", "RDATE"] {
                        raw.remove(name);
                    }
                    // Which day it stands for, on the event's own clock.
                    let own = match &event.start {
                        When::Day(_) => Wall(key.at),
                        w => w.clock(&here).read(key.at),
                    };
                    raw.set(event.start.with(own).property("RECURRENCE-ID"));
                    events.push(Rc::new(Event::read(raw).ok_or(Refused::Gone)?));
                }
            } else {
                let (_, m) = main.ok_or(Refused::Gone)?;
                key.at = s.edit_all(c, m, was, draft, now)?;
            }
            if moving {
                // An event is in one calendar, its changed days with it.
                let (gone, kept): (Vec<_>, Vec<_>) = s.calendars[c]
                    .events
                    .iter()
                    .cloned()
                    .partition(|x| x.uid == event.uid);
                s.calendars[c].events = Rc::new(kept);
                Rc::make_mut(&mut s.writable_mut(&draft.calendar)?.events).extend(gone);
            }
            Ok(key)
        })
    }

    /// Changes every day of the event `m`; returns the shown day's new place.
    fn edit_all(
        &mut self,
        c: usize,
        m: usize,
        was: &Occurrence,
        draft: &Draft,
        now: i64,
    ) -> Result<i64, Refused> {
        let here = self.here.clone();
        let main = self.calendars[c].events[m].clone();
        // The whole event moves as far as the shown day was moved.
        let by = draft.start.0 - was.start.0;
        let first = main.start.local(&here);
        let shifted = |w: Wall| Wall(w.0 + by);
        let whole = Draft {
            start: shifted(first),
            end: Wall(shifted(first).0 + (draft.end.0 - draft.start.0)),
            ..draft.clone()
        };
        let (start, end) = self.times(&whole, Some(&main.start));
        let mut raw = main.raw.clone();
        Self::write_draft(&mut raw, draft, &start, &end, now);
        Self::next_sequence(&mut raw);
        let days = start.own().date().days() - main.start.own().date().days();
        match &draft.rule {
            Some(rule) if Some(rule) == main.rule.as_ref() => {
                let rule = shift_rule(rule, main.start.own().date(), start.own().date(), days);
                raw.set(Property::new("RRULE", until_as(rule, &start, &here).text()));
            }
            Some(rule) => raw.set(Property::new(
                "RRULE",
                until_as(rule.clone(), &start, &here).text(),
            )),
            None if main.unknown_rule => {}
            None => {
                raw.remove("RRULE");
                raw.remove("EXDATE");
                raw.remove("RDATE");
            }
        }
        // The days taken out or changed on their own move along.
        let moved = |w: &When| start.kept_like(shifted(w.local(&here)), &here);
        for (name, list) in [("EXDATE", &main.except), ("RDATE", &main.extra)] {
            if raw.get(name).is_some() {
                raw.remove(name);
                raw.properties
                    .extend(list.iter().map(|w| moved(w).property(name)));
            }
        }
        let stays = raw.get("RRULE").is_some() || raw.get("RDATE").is_some();
        let events = Rc::make_mut(&mut self.calendars[c].events);
        events[m] = Rc::new(Event::read(raw).ok_or(Refused::Gone)?);
        let mut kept = Vec::with_capacity(events.len());
        for e in events.drain(..) {
            let Some(day) = e.instead_of.as_ref().filter(|_| e.uid == main.uid) else {
                kept.push(e);
                continue;
            };
            // No longer repeating: the one event is left.
            if !stays {
                continue;
            }
            let mut raw = e.raw.clone();
            raw.set(moved(day).property("RECURRENCE-ID"));
            for (name, new, old) in [
                ("SUMMARY", &draft.name, &was.event.name),
                ("LOCATION", &draft.place, &was.event.place),
                ("DESCRIPTION", &draft.notes, &was.event.notes),
            ] {
                if new != old {
                    raw.set_text(name, new.trim_end());
                }
            }
            kept.extend(Event::read(raw).map(Rc::new));
        }
        *events = kept;
        if !stays {
            return Ok(start.instant(&here));
        }
        let old = match &main.start {
            When::Day(_) => When::Day(Wall(was.key.at).date()),
            w => w.with(w.clock(&here).read(was.key.at)),
        };
        Ok(moved(&old).instant(&here))
    }

    /// Removes an event, or one day of it.
    pub fn remove(&mut self, key: &Key, which: Which) -> Result<(), Refused> {
        let (c, e) = self.find_writable(key).ok_or(Refused::Gone)?;
        let here = self.here.clone();
        let main = self
            .main_of(key)
            .filter(|&(c, m)| self.calendars[c].events[m].repeats());
        self.change(true, |s| {
            let events = Rc::make_mut(&mut s.calendars[c].events);
            let (Some((_, m)), Which::This) = (main, which) else {
                events.retain(|x| x.uid != key.uid);
                return Ok(());
            };
            let old = events[m].clone();
            let own = match &old.start {
                When::Day(_) => Wall(key.at),
                w => w.clock(&here).read(key.at),
            };
            let mut raw = old.raw.clone();
            raw.properties.push(old.start.with(own).property("EXDATE"));
            events[m] = Rc::new(Event::read(raw).ok_or(Refused::Gone)?);
            if e != m {
                events.remove(e);
            }
            Ok(())
        })
    }

    /// `draft` as it would stand on the page, `like` the event it changes.
    pub fn preview(&self, draft: &Draft, like: Option<&Occurrence>) -> Option<Occurrence> {
        let (start, end) = self.times(draft, None);
        let mut raw = Component::new("VEVENT");
        raw.set(Property::new("UID", ""));
        Self::write_draft(&mut raw, draft, &start, &end, 0);
        Some(Occurrence {
            key: like.map_or_else(
                || Key {
                    calendar: draft.calendar.clone(),
                    uid: "".into(),
                    at: 0,
                },
                |o| o.key.clone(),
            ),
            event: Rc::new(Event::read(raw)?),
            color: self.calendar(&draft.calendar)?.color,
            all_day: draft.all_day,
            start: draft.start,
            end: draft.end,
        })
    }

    /// The event of `was` as a draft.
    pub fn draft(&self, was: &Occurrence) -> Draft {
        let rule = match self.main_of(&was.key) {
            Some((c, e)) => self.calendars[c].events[e].rule.clone(),
            None => None,
        };
        Draft {
            calendar: was.key.calendar.clone(),
            name: was.event.name.clone(),
            place: was.event.place.clone(),
            notes: was.event.notes.clone(),
            all_day: was.all_day,
            start: was.start,
            end: was.end,
            rule,
        }
    }

    // ---- Reading -------------------------------------------------------------------

    /// What is on the days from `from` to `to` (both in) in the calendars that show, in
    /// order: by start, the longer first.
    pub fn occurrences(&self, from: Date, to: Date) -> Vec<Occurrence> {
        let mut out = Vec::new();
        for c in self.calendars.iter().filter(|c| c.shown) {
            self.occurrences_of(c, from, to, |_| true, &mut out);
        }
        out.sort_by(|a, b| {
            (a.start, b.end, &a.event.name, &a.key.uid).cmp(&(
                b.start,
                a.end,
                &b.event.name,
                &b.key.uid,
            ))
        });
        out
    }

    fn occurrences_of(
        &self,
        c: &Calendar,
        from: Date,
        to: Date,
        wanted: impl Fn(&Event) -> bool,
        out: &mut Vec<Occurrence>,
    ) {
        if c.source == Source::Holidays {
            return holidays_of(c, from, to, wanted, out);
        }
        let here = &self.here;
        let changed: HashSet<(&str, i64)> = c
            .events
            .iter()
            .filter_map(|e| Some((&*e.uid, e.instead_of.as_ref()?.instant(here))))
            .collect();
        for e in c.events.iter().filter(|e| wanted(e)) {
            // On its own clock an event is within a day of where it is here.
            let length = (e.end.own().0 - e.start.own().0).max(0);
            let (first, last) = (from.plus(-2 - length / DAY), to.plus(2));
            let begins = e.start.own();
            if begins.date() > last {
                continue;
            }
            let mut starts: Vec<Wall> = match &e.rule {
                Some(rule) if e.instead_of.is_none() => rule
                    .dates(begins.date(), first, last, |d| match rule.until {
                        None => true,
                        Some(Until::Day(u)) => d <= u,
                        Some(Until::Wall(u)) => Wall(d.at(0).0 + begins.0.rem_euclid(DAY)) <= u,
                        Some(Until::Utc(u)) => match &e.start {
                            When::Day(_) => d <= Wall(u).date(),
                            s => {
                                s.with(Wall(d.at(0).0 + begins.0.rem_euclid(DAY)))
                                    .instant(here)
                                    <= u
                            }
                        },
                    })
                    .into_iter()
                    .map(|d| Wall(d.at(0).0 + begins.0.rem_euclid(DAY)))
                    .collect(),
                _ if begins.date() < first => continue,
                _ => vec![begins],
            };
            if e.instead_of.is_none() && !e.extra.is_empty() {
                starts.extend(
                    e.extra
                        .iter()
                        .map(|w| e.start.kept_like(w.local(here), here).own())
                        .filter(|w| (first..=last).contains(&w.date())),
                );
                starts.sort_unstable();
                starts.dedup();
            }
            let except: HashSet<i64> = e.except.iter().map(|w| w.instant(here)).collect();
            let except_days = e.except.iter().any(When::is_day) && !e.start.is_day();
            for own in starts {
                let start = e.start.with(own);
                let at = start.instant(here);
                let main = e.instead_of.is_none();
                if main
                    && (except.contains(&at)
                        || (except_days && e.except.contains(&When::Day(own.date())))
                        || (e.repeats() && changed.contains(&(&*e.uid, at))))
                {
                    continue;
                }
                let same_clock = std::mem::discriminant(&e.start) == std::mem::discriminant(&e.end)
                    && match (&e.start, &e.end) {
                        (When::Zoned(a, _), When::Zoned(b, _)) => a == b,
                        _ => true,
                    };
                let end = if same_clock {
                    e.end.with(Wall(own.0 + length)).local(here)
                } else {
                    let seconds = e.end.instant(here) - e.start.instant(here);
                    here.clock.read(at + seconds.max(0))
                };
                let start = start.local(here);
                let end = end.max(start);
                if start.date() > to
                    || (end.date() < from)
                    || (end <= from.at(0) && start < from.at(0))
                {
                    continue;
                }
                out.push(Occurrence {
                    key: Key {
                        calendar: c.id.clone(),
                        uid: e.uid.clone(),
                        at: e.instead_of.as_ref().map_or(at, |w| w.instant(here)),
                    },
                    event: e.clone(),
                    color: c.color,
                    all_day: e.start.is_day(),
                    start,
                    end,
                });
            }
        }
    }

    /// The occurrence `key` names, wherever it is now.
    pub fn occurrence(&self, key: &Key) -> Option<Occurrence> {
        if let Some(c) = self.calendar(&key.calendar)
            && c.source == Source::Holidays
        {
            let day = Wall(key.at).date();
            let mut out = Vec::new();
            holidays_of(c, day, day, |_| true, &mut out);
            return out.into_iter().find(|o| o.key == *key);
        }
        let (c, e) = self.find(key)?;
        let calendar = &self.calendars[c];
        let event = &calendar.events[e];
        let day = match &event.instead_of {
            Some(_) => event.start.local(&self.here).date(),
            None if event.start.is_day() => Wall(key.at).date(),
            None => self.here.clock.read(key.at).date(),
        };
        let mut out = Vec::new();
        self.occurrences_of(calendar, day, day, |x| x.uid == event.uid, &mut out);
        out.into_iter().find(|o| o.key == *key)
    }

    /// What of `query` was and is to come, a year and more each way for what repeats:
    /// (later, the soonest first; earlier, the latest first), at most `most` of each.
    pub fn search(
        &self,
        query: &str,
        now: Wall,
        most: usize,
    ) -> (Vec<Occurrence>, Vec<Occurrence>) {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Default::default();
        }
        let has = |e: &Event| {
            [&e.name, &e.place, &e.notes]
                .iter()
                .any(|t| t.to_lowercase().contains(&query))
        };
        let mut all = Vec::new();
        for c in self.calendars.iter().filter(|c| c.shown) {
            // The holidays come again every year.
            let every = c.source == Source::Holidays;
            if !every {
                let once = |e: &Event| has(e) && !e.repeats();
                self.occurrences_of(c, Date::FIRST, Date::LAST, once, &mut all);
            }
            let again = |e: &Event| has(e) && (every || e.repeats());
            let (from, to) = (now.date().plus(-400), now.date().plus(400));
            self.occurrences_of(c, from, to, again, &mut all);
        }
        all.sort_by_key(|o| (o.start, o.end));
        let over = |o: &Occurrence| {
            if o.end > o.start {
                o.end <= now
            } else {
                o.start < now
            }
        };
        let (mut earlier, mut later): (Vec<_>, Vec<_>) = all.into_iter().partition(over);
        earlier.reverse();
        earlier.truncate(most);
        later.truncate(most);
        (later, earlier)
    }
}

/// The holidays on the days from `from` to `to`, as events of `c`: their Danish name in
/// the notes, where a search finds it too.
fn holidays_of(
    c: &Calendar,
    from: Date,
    to: Date,
    wanted: impl Fn(&Event) -> bool,
    out: &mut Vec<Occurrence>,
) {
    for year in from.year().max(holidays::FIRST_YEAR)..=to.year() {
        for h in holidays::of_year(year) {
            if h.day < from || h.day > to {
                continue;
            }
            let mut raw = Component::new("VEVENT");
            raw.set(Property::new("UID", format!("holiday-{}", h.day.days())));
            raw.set(When::Day(h.day).property("DTSTART"));
            raw.set_text("SUMMARY", h.name);
            raw.set_text("DESCRIPTION", h.danish);
            let Some(event) = Event::read(raw).filter(|e| wanted(e)) else {
                continue;
            };
            out.push(Occurrence {
                key: Key {
                    calendar: c.id.clone(),
                    uid: event.uid.clone(),
                    at: h.day.at(0).0,
                },
                event: Rc::new(event),
                color: c.color,
                all_day: true,
                start: h.day.at(0),
                end: h.day.plus(1).at(0),
            });
        }
    }
}

/// Whether showing these events would keep the window busy: what comes from outside may
/// repeat a thousand events from long ago with a count, or each over years.
pub fn too_much_work(parts: &[Component]) -> bool {
    let mut work = 0;
    for event in parts.iter().filter(|c| c.name == "VEVENT") {
        // Those that happen once are only looked at.
        if event.get("RRULE").is_none() && event.get("RDATE").is_none() {
            continue;
        }
        let Some(e) = Event::read(event.clone()) else {
            continue;
        };
        // Each day of its length may be one more of it over any day shown.
        let days = (e.end.own().0 - e.start.own().0).max(0) / DAY;
        work += usize::try_from(days).unwrap_or(MAX_WORK).min(MAX_WORK) * 20;
        if let (Some(rule), Some(to)) = (&e.rule, Date::new(2100, 1, 1)) {
            work += rule.steps(e.first_day(), to, MAX_WORK);
        }
        if work > MAX_WORK {
            return true;
        }
    }
    false
}

/// `rule` for an event moved from the day `from` to `to`: the weekdays and days of the
/// month it names move with it.
fn shift_rule(rule: &Rule, from: Date, to: Date, days: i64) -> Rule {
    let mut rule = rule.clone();
    if days == 0 {
        return rule;
    }
    match rule.freq {
        Freq::Daily => {}
        Freq::Weekly => {
            for d in &mut rule.days {
                d.1 = (i64::from(d.1) + days).rem_euclid(7) as u8;
            }
        }
        Freq::Monthly | Freq::Yearly => {
            if rule.month_days == [from.day() as i8] {
                rule.month_days = vec![to.day() as i8];
            }
            if let [(nth, day)] = rule.days[..]
                && nth != 0
                && day == from.weekday()
            {
                rule.days = vec![(nth_weekday(to, nth < 0), to.weekday())];
            }
            if rule.months == [from.month() as u8] {
                rule.months = vec![to.month() as u8];
            }
        }
    }
    rule
}

/// Which one of its month's this weekday is (from the end: -1 the last).
pub fn nth_weekday(day: Date, from_end: bool) -> i16 {
    if from_end {
        -(((day.days_in_month() - day.day()) / 7) as i16) - 1
    } else {
        ((day.day() - 1) / 7) as i16 + 1
    }
}

/// RFC 5545: an UNTIL is a day for whole days, and in UTC for a time in a zone.
fn until_as(mut rule: Rule, start: &When, here: &Here) -> Rule {
    let day = match rule.until {
        None => return rule,
        Some(Until::Day(d)) => d,
        Some(Until::Wall(w)) => w.date(),
        Some(Until::Utc(u)) if start.is_day() => Wall(u).date(),
        Some(Until::Utc(_)) => return rule,
    };
    let last = Wall(day.at(0).0 + DAY - 1);
    rule.until = Some(match start {
        When::Day(_) => Until::Day(day),
        When::Wall(_) => Until::Wall(last),
        w => Until::Utc(w.clock(here).utc(last)),
    });
    rule
}

// ---- Files ---------------------------------------------------------------------------

/// Which writing of a file this is.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    inode: u64,
    len: u64,
    changed: (i64, i64),
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Self {
        Self {
            inode: meta.ino(),
            len: meta.len(),
            changed: (meta.mtime(), meta.mtime_nsec()),
        }
    }
}

fn read_file(path: &Path) -> Option<Component> {
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    ical::parse(&bytes).ok()
}

/// Writes `text` over `path` whole or not at all.
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    let dir = path.parent().ok_or_else(bad)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(bad)?;
    let new = dir.join(format!(".{name}.{}", std::process::id()));
    let written = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut f| {
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(&new, path));
    if written.is_err() {
        let _ = fs::remove_file(&new);
        return written;
    }
    fs::File::open(dir)?.sync_all()
}

type Wake = Mutex<Option<Box<dyn Fn() + Send>>>;

/// The thread that writes; dropped, it finishes what waits.
struct Saver {
    send: Option<mpsc::Sender<(PathBuf, Option<String>)>>,
    waiting: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
    stamps: Arc<Mutex<HashMap<PathBuf, Stamp>>>,
    wake: Arc<Wake>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Saver {
    fn start() -> Self {
        let (send, receive) = mpsc::channel::<(PathBuf, Option<String>)>();
        let waiting = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let stamps = Arc::new(Mutex::new(HashMap::new()));
        let wake: Arc<Wake> = Arc::default();
        let (w, f, s, k) = (
            waiting.clone(),
            failed.clone(),
            stamps.clone(),
            wake.clone(),
        );
        let thread = std::thread::Builder::new()
            .name("calendar-writer".into())
            .spawn(move || {
                while let Ok((path, text)) = receive.recv() {
                    let mut newest = HashMap::from([(path, text)]);
                    let mut taken = 1;
                    for (path, text) in receive.try_iter() {
                        newest.insert(path, text);
                        taken += 1;
                    }
                    for (path, text) in newest {
                        let done = match text {
                            Some(text) => write_file(&path, &text),
                            None => fs::remove_file(&path),
                        };
                        let stamp = fs::symlink_metadata(&path).ok().map(|m| Stamp::of(&m));
                        let mut known = s.lock().unwrap_or_else(|e| e.into_inner());
                        match stamp {
                            Some(stamp) => known.insert(path, stamp),
                            None => known.remove(&path),
                        };
                        drop(known);
                        if done.is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
                            f.store(true, Ordering::Relaxed);
                            if let Some(wake) = &*k.lock().unwrap_or_else(|e| e.into_inner()) {
                                wake();
                            }
                        }
                    }
                    w.fetch_sub(taken, Ordering::Release);
                }
            })
            .ok();
        Self {
            send: thread.is_some().then_some(send),
            waiting,
            failed,
            stamps,
            wake,
            thread,
        }
    }

    fn save(&self, path: PathBuf, text: Option<String>) {
        self.waiting.fetch_add(1, Ordering::Release);
        let sent = self
            .send
            .as_ref()
            .is_some_and(|s| s.send((path, text)).is_ok());
        if !sent {
            self.waiting.fetch_sub(1, Ordering::Release);
            self.failed.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.send = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests;
