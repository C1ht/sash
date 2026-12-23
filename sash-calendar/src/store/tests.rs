// SPDX-License-Identifier: Apache-2.0

//! The calendars' files and every change to them, in scratch folders with a fixed zone
//! and time (never the real home).

use super::*;
use proptest::prelude::*;

pub struct Scratch(pub PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-calendar-store-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn here() -> Here {
    Here::named("Europe/Copenhagen").expect("tzdata")
}

fn d(m: u32, day: u32) -> Date {
    Date::new(2026, m, day).unwrap()
}

const NOW: i64 = 1_794_058_320;

fn draft(calendar: &Rc<str>, name: &str, start: Wall, minutes: i64) -> Draft {
    Draft {
        calendar: calendar.clone(),
        name: name.into(),
        place: String::new(),
        notes: String::new(),
        all_day: false,
        start,
        end: start.plus(minutes),
        rule: None,
    }
}

fn memory() -> (Store, Rc<str>) {
    let mut s = Store::open(None, here());
    let id = s.add_calendar("Personal", CalendarColor::Teal).unwrap();
    (s, id)
}

fn starts(s: &Store, from: Date, to: Date) -> Vec<(Date, i64)> {
    s.occurrences(from, to)
        .iter()
        .map(|o| (o.start.date(), o.start.minute()))
        .collect()
}

fn file(events: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Made up\r\n{events}END:VCALENDAR\r\n")
}

fn event(lines: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:a@example.org\r\nSUMMARY:Tea\r\n{lines}\r\nEND:VEVENT\r\n")
}

/// A store over one file with this text.
fn from_text(tag: &str, text: &str) -> (Scratch, Store) {
    let dir = Scratch::new(tag);
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(dir.0.join("one.ics"), text).unwrap();
    let store = Store::open(Some(dir.0.clone()), here());
    (dir, store)
}

#[test]
fn what_is_added_is_there_after_opening_again() {
    let dir = Scratch::new("again");
    let mut s = Store::open(Some(dir.0.clone()), here());
    assert!(s.calendars.is_empty());
    let home = s
        .add_calendar("Home; sweet, home", CalendarColor::Amber)
        .unwrap();
    let work = s.add_calendar("Work", CalendarColor::Violet).unwrap();
    let mut e = draft(&home, "Tea, and\ncake", d(11, 7).at(870), 90);
    e.place = "East gate".into();
    e.notes = "Bring:\ncups; æøå 🍰".into();
    e.rule = Rule::parse("FREQ=WEEKLY;COUNT=3");
    s.add(&e, NOW).unwrap();
    s.show_calendar(&work, false).unwrap();
    s.use_calendar(&work).unwrap();
    drop(s);

    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir.0), 0o700);
    let files: Vec<PathBuf> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 2, "two calendars and nothing left over");
    assert!(files.iter().all(|f| mode(f) == 0o600));

    let s = Store::open(Some(dir.0.clone()), here());
    let names: Vec<&str> = s.calendars.iter().map(|c| c.name.as_str()).collect();
    assert!(names == ["Home; sweet, home", "Work"]);
    assert_eq!(s.calendars[0].color, CalendarColor::Amber);
    assert!(s.calendars[0].shown && !s.calendars[1].shown);
    assert!(s.default_calendar().unwrap().id == work);
    let all = s.occurrences(d(11, 1), d(12, 31));
    assert_eq!(all.len(), 3);
    assert!(all[0].event.name == "Tea, and\ncake" && all[0].event.notes == e.notes);
    assert!(s.draft(&all[0]) == e);
}

/// An event keeps its time on the clock across summer time, and its zone's own.
#[test]
fn repeats_keep_their_time_across_summer_time() {
    let (mut s, id) = memory();
    let mut e = draft(&id, "Tea", d(3, 27).at(540), 60);
    e.rule = Some(Rule::every(Freq::Daily, 1));
    s.add(&e, NOW).unwrap();
    assert_eq!(
        starts(&s, d(3, 28), d(3, 30)),
        [(d(3, 28), 540), (d(3, 29), 540), (d(3, 30), 540)]
    );
    // 09:00 in New York is 15:00 here, 14:00 in the weeks where only one has changed.
    let (_dir, s) = from_text(
        "zones",
        &file(&event(
            "DTSTART;TZID=America/New_York:20260301T090000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;COUNT=6",
        )),
    );
    let minutes: Vec<i64> = starts(&s, d(3, 1), d(4, 30))
        .iter()
        .map(|x| x.1 / 60)
        .collect();
    assert_eq!(minutes, [15, 14, 14, 14, 15, 15]);
}

#[test]
fn whole_days_utc_and_events_over_midnight() {
    let (_dir, s) = from_text(
        "kinds",
        &file(
            &[
                event("DTSTART;VALUE=DATE:20261105\r\nDTEND;VALUE=DATE:20261107"),
                event("DTSTART:20261110T230000Z\r\nDTEND:20261111T003000Z").replace("a@", "b@"),
                event("DTSTART;TZID=\"Nowhere at all\":20261112T090000").replace("a@", "c@"),
            ]
            .concat(),
        ),
    );
    let all = s.occurrences(d(11, 1), d(11, 30));
    assert_eq!(all.len(), 3);
    assert!(all[0].all_day && all[0].is_bar());
    assert_eq!(
        (all[0].start.date(), all[0].last_day()),
        (d(11, 5), d(11, 6))
    );
    assert_eq!(
        (all[1].start, all[1].end),
        (d(11, 11).at(0), d(11, 11).at(90))
    );
    assert_eq!(
        (all[2].start, all[2].end),
        (d(11, 12).at(540), d(11, 12).at(540))
    );
    // On the days it touches, not the one it ends at the start of.
    assert_eq!(s.occurrences(d(11, 6), d(11, 6)).len(), 1);
    assert_eq!(s.occurrences(d(11, 7), d(11, 7)).len(), 0);
}

#[test]
fn one_day_or_all_of_a_repeating_event() {
    let (mut s, id) = memory();
    let mut e = draft(&id, "Gym", d(11, 4).at(720), 90);
    e.rule = Rule::parse("FREQ=WEEKLY;BYDAY=WE");
    s.add(&e, NOW).unwrap();
    let week = |s: &Store, n: usize| s.occurrences(d(11, 1), d(11, 30))[n].clone();

    // One day moved: the others stay.
    let was = week(&s, 1);
    assert!(s.asks_which(&was.key));
    let mut to = s.draft(&was);
    to.start = d(11, 12).at(600);
    to.end = to.start.plus(90);
    let key = s.edit(&was, &to, Which::This, NOW).unwrap();
    let days = [
        (d(11, 4), 720),
        (d(11, 12), 600),
        (d(11, 18), 720),
        (d(11, 25), 720),
    ];
    assert_eq!(starts(&s, d(11, 1), d(11, 30)), days);
    assert_eq!(s.occurrence(&key).unwrap().start, d(11, 12).at(600));

    // All moved a day later and an hour on: the weekday moves, the changed day keeps
    // its own time.
    let was = week(&s, 2);
    let mut to = s.draft(&was);
    to.start = d(11, 19).at(780);
    to.end = to.start.plus(90);
    let key = s.edit(&was, &to, Which::All, NOW).unwrap();
    let days = [
        (d(11, 5), 780),
        (d(11, 12), 600),
        (d(11, 19), 780),
        (d(11, 26), 780),
    ];
    assert_eq!(starts(&s, d(11, 1), d(11, 30)), days);
    assert_eq!(s.occurrence(&key).unwrap().start, d(11, 19).at(780));

    // One day removed, then the changed one.
    s.remove(&key, Which::This).unwrap();
    let changed = week(&s, 1).key;
    s.remove(&changed, Which::This).unwrap();
    assert_eq!(
        starts(&s, d(11, 1), d(11, 30)),
        [(d(11, 5), 780), (d(11, 26), 780)]
    );

    // Every step back, in order.
    for n in [3, 4, 4, 4] {
        assert!(s.undo());
        assert_eq!(s.occurrences(d(11, 1), d(11, 30)).len(), n);
    }
    let first = week(&s, 0).key;
    s.remove(&first, Which::All).unwrap();
    assert!(s.occurrences(d(1, 1), d(12, 31)).is_empty());
}

#[test]
fn an_event_that_stops_repeating_is_one_event() {
    let (mut s, id) = memory();
    let mut e = draft(&id, "Gym", d(11, 4).at(720), 60);
    e.rule = Some(Rule::every(Freq::Weekly, 1));
    s.add(&e, NOW).unwrap();
    let was = s.occurrences(d(11, 1), d(11, 30))[2].clone();
    let mut to = s.draft(&was);
    to.rule = None;
    s.edit(&was, &to, Which::All, NOW).unwrap();
    assert_eq!(starts(&s, d(11, 1), d(12, 31)), [(d(11, 4), 720)]);
}

#[test]
fn moving_to_another_calendar_takes_the_changed_days_along() {
    let (mut s, id) = memory();
    let other = s.add_calendar("Other", CalendarColor::Rose).unwrap();
    let mut e = draft(&id, "Gym", d(11, 4).at(720), 60);
    e.rule = Rule::parse("FREQ=WEEKLY;COUNT=3");
    s.add(&e, NOW).unwrap();
    let was = s.occurrences(d(11, 1), d(11, 30))[1].clone();
    let mut to = s.draft(&was);
    to.name = "Swim".into();
    s.edit(&was, &to, Which::This, NOW).unwrap();
    let was = s.occurrences(d(11, 1), d(11, 30))[0].clone();
    let mut to = s.draft(&was);
    to.calendar = other.clone();
    let key = s.edit(&was, &to, Which::All, NOW).unwrap();
    assert!(key.calendar == other);
    assert!(s.calendars[0].is_empty());
    let all = s.occurrences(d(11, 1), d(11, 30));
    assert_eq!(all.len(), 3);
    assert!(all[1].event.name == "Swim" && all[1].color == CalendarColor::Rose);
}

/// What Calendar does not know stays through a change: other programs' properties,
/// people, alarms, zones, a rule it cannot read.
#[test]
fn unknown_parts_outlive_a_change() {
    let odd = "ATTENDEE;CN=M:mailto:m@example.org\r\nX-ODD;P=1:kept\r\nRRULE:FREQ=DAILY;BYHOUR=9,10\r\n\
               BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM";
    let text = file(&format!(
        "X-HEAD:kept too\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nEND:VTIMEZONE\r\nBEGIN:VTODO\r\nUID:t\r\nEND:VTODO\r\n{}",
        event(&format!(
            "DTSTART:20261107T090000Z\r\nDTEND:20261107T100000Z\r\n{odd}"
        ))
    ));
    let (dir, mut s) = from_text("unknown", &text);
    let was = s.occurrences(d(11, 7), d(11, 7))[0].clone();
    assert!(was.event.unknown_rule);
    let mut to = s.draft(&was);
    to.name = "Coffee".into();
    s.edit(&was, &to, Which::This, NOW).unwrap();
    s.settle();
    let after = fs::read_to_string(dir.0.join("one.ics")).unwrap();
    for kept in odd.split("\r\n").chain([
        "X-HEAD:kept too",
        "TZID:X",
        "BEGIN:VTODO",
        "SUMMARY:Coffee",
        "DTSTART:20261107T090000Z",
    ]) {
        assert!(after.contains(kept), "{kept}");
    }
}

#[test]
fn damaged_and_huge_files_are_listed_and_left_alone() {
    let (dir, mut s) = from_text(
        "damaged",
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:cut of",
    );
    let huge = dir.0.join("two.ics");
    fs::File::create(&huge)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    std::os::unix::fs::symlink("/dev/zero", dir.0.join("three.ics")).unwrap();
    assert!(s.refresh());
    assert_eq!(s.calendars.len(), 2);
    assert!(s.calendars.iter().all(|c| c.unreadable));
    assert!(s.default_calendar().is_none());
    let id = s.calendars[0].id.clone();
    assert_eq!(
        s.rename_calendar(&id, "X", CalendarColor::Teal),
        Err(Refused::Gone)
    );
    assert_eq!(s.remove_calendar(&id), Err(Refused::Gone));
    assert!(s.add(&draft(&id, "X", d(11, 7).at(0), 60), NOW).is_err());
    let mine = s.add_calendar("Mine", CalendarColor::Teal).unwrap();
    s.use_calendar(&mine).unwrap();
    drop(s);
    assert!(
        fs::read_to_string(dir.0.join("one.ics"))
            .unwrap()
            .ends_with("cut of")
    );
    assert_eq!(fs::metadata(huge).unwrap().len(), MAX_BYTES as u64 + 1);
}

#[test]
fn a_change_that_would_not_be_read_again_is_refused() {
    let big = format!("X-BIG:{}\r\n", "x".repeat(MAX_BYTES - 1000));
    let (dir, mut s) = from_text("full", &file(&big));
    assert!(!s.calendars[0].unreadable);
    let id = s.calendars[0].id.clone();
    let before = fs::metadata(dir.0.join("one.ics")).unwrap().len();
    // Folding alone would take it over the limit.
    assert_eq!(
        s.add(&draft(&id, "X", d(11, 7).at(0), 60), NOW).err(),
        Some(Refused::Full)
    );
    assert!(s.calendars[0].is_empty() && !s.can_undo());
    s.settle();
    assert_eq!(fs::metadata(dir.0.join("one.ics")).unwrap().len(), before);
}

/// Two windows: what one wrote the other shows once it looks, and its own writes are
/// not read again.
#[test]
fn another_window_s_changes_are_read() {
    let dir = Scratch::new("two");
    let mut a = Store::open(Some(dir.0.clone()), here());
    let id = a.add_calendar("Shared", CalendarColor::Blue).unwrap();
    a.settle();
    assert!(!a.refresh());
    let mut b = Store::open(Some(dir.0.clone()), here());
    b.add(&draft(&id, "From b", d(11, 7).at(600), 60), NOW)
        .unwrap();
    b.settle();
    assert!(a.refresh());
    assert_eq!(a.occurrences(d(11, 7), d(11, 7)).len(), 1);
    assert!(!a.can_undo(), "undo would take b's event away");
    fs::remove_file(dir.0.join(format!("{id}.ics"))).unwrap();
    assert!(a.refresh() && a.calendars.is_empty());
}

#[test]
fn a_write_that_fails_is_told() {
    let dir = Scratch::new("fails");
    // A file where the folder should be.
    fs::write(&dir.0, "").unwrap();
    let mut s = Store::open(Some(dir.0.clone()), here());
    s.add_calendar("X", CalendarColor::Teal).unwrap();
    s.settle();
    assert!(s.take_failed() && !s.take_failed());
    drop(s);
    fs::remove_file(&dir.0).unwrap();
}

#[test]
fn removed_calendars_and_undo_on_disk() {
    let dir = Scratch::new("removed");
    let mut s = Store::open(Some(dir.0.clone()), here());
    let id = s.add_calendar("Gone", CalendarColor::Teal).unwrap();
    s.add(&draft(&id, "X", d(11, 7).at(0), 60), NOW).unwrap();
    let path = dir.0.join(format!("{id}.ics"));
    s.settle();
    let text = fs::read_to_string(&path).unwrap();
    s.remove_calendar(&id).unwrap();
    s.settle();
    assert!(!path.exists());
    assert!(s.undo());
    s.settle();
    assert!(fs::read_to_string(&path).unwrap() == text);
}

#[test]
fn searching_past_and_future() {
    let (mut s, id) = memory();
    let mut e = draft(&id, "Gym", d(10, 1).at(720), 90);
    e.rule = Some(Rule::every(Freq::Weekly, 1));
    s.add(&e, NOW).unwrap();
    s.add(&draft(&id, "Tea with æbler", d(11, 7).at(870), 90), NOW)
        .unwrap();
    let now = d(11, 7).at(872);
    let (later, earlier) = s.search(" GYM ", now, 5);
    assert_eq!((later.len(), earlier.len()), (5, 5));
    assert_eq!(later[0].start.date(), d(11, 12));
    assert_eq!(earlier[0].start.date(), d(11, 5));
    // What is on now is not over.
    assert_eq!(s.search("ÆBLER", now, 5).0.len(), 1);
    assert_eq!(s.search("nothing", now, 5).0.len(), 0);
    assert_eq!(s.search("  ", now, 5).0.len(), 0);
}

#[test]
fn a_rule_moves_with_its_event() {
    let shift = |rule: &str, from: Date, to: Date| {
        shift_rule(
            &Rule::parse(rule).unwrap(),
            from,
            to,
            to.days() - from.days(),
        )
        .text()
    };
    assert_eq!(
        shift("FREQ=WEEKLY;BYDAY=TU,SU", d(11, 3), d(11, 4)),
        "FREQ=WEEKLY;BYDAY=WE,MO"
    );
    assert_eq!(
        shift("FREQ=MONTHLY;BYDAY=1SA", d(11, 7), d(11, 13)),
        "FREQ=MONTHLY;BYDAY=2FR"
    );
    assert_eq!(
        shift("FREQ=MONTHLY;BYDAY=-1MO", d(11, 30), d(11, 27)),
        "FREQ=MONTHLY;BYDAY=-1FR"
    );
    assert_eq!(
        shift("FREQ=MONTHLY;BYMONTHDAY=7", d(11, 7), d(11, 9)),
        "FREQ=MONTHLY;BYMONTHDAY=9"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// An event moved anywhere is where it was put, in summer and winter time, and one
    /// undo puts it back; its file text reads back to the same.
    #[test]
    fn moving_and_undoing(
        day in 0i64..365, minute in 0i64..96, minutes in 0i64..200,
        to_day in 0i64..365, to_minute in 0i64..96, all_day: bool,
    ) {
        let (mut s, id) = memory();
        let start = d(1, 1).plus(day).at(minute * 15);
        // The hour the clock skips cannot be shown.
        let skipped = |w: Wall| s.here.clock.read(s.here.clock.utc(w)) != w;
        let to = d(1, 1).plus(to_day).at(to_minute * 15);
        prop_assume!(!skipped(start) && !skipped(start.plus(minutes)) && !skipped(to) && !skipped(to.plus(minutes)));
        s.add(&draft(&id, "X", start, minutes), NOW).unwrap();
        let whole = |s: &Store| s.occurrences(Date::FIRST, Date::LAST);
        let was = whole(&s)[0].clone();
        prop_assert_eq!((was.start, was.end), (start, start.plus(minutes)));
        let mut next = s.draft(&was);
        next.start = to;
        next.end = to.plus(minutes);
        next.all_day = all_day;
        let key = s.edit(&was, &next, Which::This, NOW).unwrap();
        let now = s.occurrence(&key).expect("found by its new key");
        prop_assert_eq!(now.start, if all_day { to.date().at(0) } else { to });
        let text = s.calendars[0].text();
        let again = Calendar::read(id.clone(), ical::parse(text.as_bytes()).ok(), 0);
        prop_assert!(again.text() == text);
        prop_assert!(s.undo());
        prop_assert_eq!(whole(&s)[0].start, start);
    }
}
