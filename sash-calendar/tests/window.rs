// SPDX-License-Identifier: Apache-2.0

//! Calendar's window as drawn and driven (CPU, no compositor): goldens of every page and
//! card (dark; some light, narrow and small; SASH_UI_BLESS=1 writes them, each looked at
//! before it is kept), every control named, reached with Tab and fully shown at small
//! sizes, making, moving and changing events by mouse and by keyboard, undo, and the
//! calendars. Everything is made up, in memory or under the temporary directory, at a
//! fixed time in a fixed zone; nothing reads the machine's calendars.

use std::path::PathBuf;

use sash_calendar::{
    app::{CalendarApp, MIN_WINDOW, View},
    date::{Date, Here, Wall},
    repeat::Rule,
    store::Draft,
};
use sash_theme::CalendarColor;
use sash_ui::{Canvas, Input, Key, Modifiers, NodeId, Pointer, Rect, Text, icon::IconLoader};

const SIZE: (i32, i32) = (1500, 1000);

fn day(month: u32, day: u32) -> Date {
    Date::new(2026, month, day).unwrap()
}

/// Saturday 7 November 2026, 14:32.
fn now(here: &Here) -> i64 {
    here.clock.utc(day(11, 7).at(14 * 60 + 32))
}

fn here() -> Here {
    Here::named("Europe/Copenhagen").expect("the zone")
}

fn loader() -> IconLoader {
    // A theme that is not there: nothing is read from the machine's.
    IconLoader::new(
        vec![PathBuf::from("/nonexistent/sash-calendar")],
        Vec::new(),
        "hicolor",
        false,
    )
}

fn empty() -> CalendarApp {
    let here = here();
    let now = now(&here);
    CalendarApp::new(None, here, Some(now)).with_loader(loader())
}

/// Three calendars; the first gets new events.
fn calendars() -> CalendarApp {
    let mut a = empty();
    let s = a.store_mut();
    for (name, color) in [
        ("Personal", CalendarColor::Teal),
        ("Work", CalendarColor::Blue),
        ("Family", CalendarColor::Rose),
    ] {
        s.add_calendar(name, color).ok().unwrap();
    }
    a.rebuild();
    a
}

fn at(d: Date, h: i64, m: i64) -> Wall {
    d.at(h * 60 + m)
}

fn put(a: &mut CalendarApp, calendar: usize, name: &str, place: &str, start: Wall, end: Wall) {
    put_with(a, calendar, name, place, start, end, None);
}

fn put_with(
    a: &mut CalendarApp,
    calendar: usize,
    name: &str,
    place: &str,
    start: Wall,
    end: Wall,
    rule: Option<&str>,
) {
    let all_day = start.minute() == 0 && end.minute() == 0;
    let s = a.store_mut();
    let calendar = s.calendars[calendar].id.clone();
    let draft = Draft {
        calendar,
        name: name.into(),
        place: place.into(),
        notes: if name == "Portfolio review" {
            "Bring the printed sheets and the small lamp.\nMaya brings the frames.".into()
        } else {
            String::new()
        },
        all_day,
        start,
        end,
        rule: rule.map(|r| Rule::parse(r).unwrap()),
    };
    s.add(&draft, 0).ok().unwrap();
}

/// A full week around the day, and more in the month.
fn week() -> CalendarApp {
    let mut a = calendars();
    let d = |n| day(11, n);
    put(&mut a, 1, "Stand-up", "", at(d(2), 9, 0), at(d(2), 9, 15));
    put(
        &mut a,
        1,
        "Plan the quarter",
        "Room 4",
        at(d(2), 10, 0),
        at(d(2), 12, 0),
    );
    put_with(
        &mut a,
        0,
        "Gym",
        "The hall",
        at(d(3), 17, 0),
        at(d(3), 18, 0),
        Some("FREQ=WEEKLY;BYDAY=TU,TH"),
    );
    put(
        &mut a,
        1,
        "Interview",
        "Room 2",
        at(d(4), 13, 0),
        at(d(4), 14, 0),
    );
    put(
        &mut a,
        2,
        "Dentist with Ida",
        "Nørregade 12",
        at(d(4), 13, 30),
        at(d(4), 14, 15),
    );
    put(&mut a, 1, "Lisbon", "", at(d(5), 0, 0), at(d(7), 0, 0));
    put(
        &mut a,
        2,
        "Ida's birthday",
        "",
        at(d(8), 0, 0),
        at(d(9), 0, 0),
    );
    put(&mut a, 0, "Breakfast", "", at(d(7), 9, 0), at(d(7), 9, 40));
    put(
        &mut a,
        0,
        "Portfolio review",
        "The studio",
        at(d(7), 14, 30),
        at(d(7), 16, 0),
    );
    put(
        &mut a,
        1,
        "Call with Tom",
        "",
        at(d(7), 15, 0),
        at(d(7), 15, 45),
    );
    put(
        &mut a,
        2,
        "Dinner with Maya",
        "Kitchen",
        at(d(8), 17, 30),
        at(d(8), 19, 0),
    );
    for h in 9..15 {
        put(
            &mut a,
            h as usize % 3,
            "Workshop",
            "",
            at(d(18), h, 0),
            at(d(18), h, 45),
        );
    }
    a.rebuild();
    a
}

fn render(a: &mut CalendarApp, size: (i32, i32), scale: f32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    );
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    a.ui.draw(&mut canvas);
    (pixels, w, h)
}

fn golden(a: &mut CalendarApp, size: (i32, i32), name: &str) {
    assert!(a.ui.layout_issues().is_empty(), "{name}: the layout");
    let (pixels, w, h) = render(a, size, 1.0);
    compare(name, &pixels, w, h);
}

fn compare(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(pixels)
            .expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let (mut off, mut worst) = (0usize, 0u8);
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

fn send(a: &mut CalendarApp, input: Input) {
    a.input_for_tests(input);
}

fn key(a: &mut CalendarApp, k: Key) {
    send(a, Input::Key(k));
}

fn alt(a: &mut CalendarApp, shift: bool, k: Key) {
    let mods = |alt, shift| {
        Input::Modifiers(Modifiers {
            ctrl: false,
            shift,
            alt,
        })
    };
    send(a, mods(true, shift));
    key(a, k);
    send(a, mods(false, false));
}

fn type_text(a: &mut CalendarApp, text: &str) {
    for c in text.chars() {
        send(a, Input::Text(c.to_string()));
    }
}

fn motion(a: &mut CalendarApp, x: f64, y: f64) {
    send(a, Input::Pointer(Pointer::Motion { x, y }));
}

fn down(a: &mut CalendarApp, x: f64, y: f64) {
    motion(a, x, y);
    send(a, Input::Pointer(Pointer::Press { x, y }));
}

fn up(a: &mut CalendarApp, x: f64, y: f64) {
    send(a, Input::Pointer(Pointer::Release { x, y }));
}

fn node(a: &CalendarApp, name: &str) -> NodeId {
    a.control(name)
        .unwrap_or_else(|| panic!("a control named {name}"))
}

fn rect(a: &CalendarApp, name: &str) -> Rect {
    a.ui.tree().get(node(a, name)).unwrap().rect()
}

fn click(a: &mut CalendarApp, name: &str) {
    let r = rect(a, name);
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    down(a, x, y);
    up(a, x, y);
}

fn focus(a: &mut CalendarApp, name: &str) {
    let n = node(a, name);
    a.ui.set_focus(Some(n));
}

/// (name, start, end) of what is on a day, by time.
fn on(a: &mut CalendarApp, d: Date) -> Vec<(String, Wall, Wall)> {
    a.store_mut()
        .occurrences(d, d)
        .into_iter()
        .map(|o| (o.event.name.clone(), o.start, o.end))
        .collect()
}

const REVIEW: &str = "Portfolio review, Today, 14:30 to 16:00, Personal";

#[test]
fn goldens_of_the_pages() {
    for theme in ["dark", "light"] {
        let mut a = week();
        a.set_value_for_tests("appearance", theme);
        golden(&mut a, SIZE, &format!("week-{theme}"));
        for (view, name) in [
            (View::Day, "day"),
            (View::Month, "month"),
            (View::Schedule, "schedule"),
            (View::Year, "year"),
            (View::Calendars, "calendars"),
        ] {
            a.show(view, day(11, 7));
            golden(&mut a, SIZE, &format!("{name}-{theme}"));
        }
        focus(&mut a, "Search");
        type_text(&mut a, "gym");
        a.ui.set_focus(None);
        golden(&mut a, SIZE, &format!("search-{theme}"));
        let mut a = empty();
        a.set_value_for_tests("appearance", theme);
        golden(&mut a, SIZE, &format!("first-start-{theme}"));
    }
}

#[test]
fn goldens_of_the_cards() {
    let mut a = week();
    click(&mut a, REVIEW);
    golden(&mut a, SIZE, "details");
    key(&mut a, Key::Escape);
    a.show(View::Day, day(11, 7));
    click(&mut a, REVIEW);
    golden(&mut a, SIZE, "day-details");

    let mut a = week();
    send(&mut a, Input::Shortcut('n'));
    type_text(&mut a, "Dinner with Tom Sunday at 20:00 every 2 weeks");
    golden(&mut a, SIZE, "new-event");
    click(&mut a, "More options");
    golden(&mut a, SIZE, "editor");
    click(&mut a, "Repeats");
    golden(&mut a, SIZE, "repeat-list");
    click(&mut a, "Another way…");
    golden(&mut a, SIZE, "repeat");
    click(&mut a, "Cancel");
    click(&mut a, "First day");
    golden(&mut a, SIZE, "day-picker");
    key(&mut a, Key::Escape);
    click(&mut a, "Ends");
    golden(&mut a, SIZE, "end-time");

    let mut a = week();
    let r = rect(&a, REVIEW);
    let (x, y) = (f64::from(r.x + 30), f64::from(r.y + 20));
    motion(&mut a, x, y);
    send(&mut a, Input::Pointer(Pointer::Menu { x, y }));
    golden(&mut a, SIZE, "menu");
    let mut a = week();
    let r = rect(&a, REVIEW);
    let (x, y) = (f64::from(r.x + 30), f64::from(r.y + 20));
    down(&mut a, x, y);
    motion(&mut a, x + 6.0, y + 6.0);
    motion(&mut a, x + 100.0, y - 200.0);
    golden(&mut a, SIZE, "moving");
    up(&mut a, x + 100.0, y - 200.0);
    a.ui.set_focus(None);
    golden(&mut a, SIZE, "moved");

    let mut a = week();
    a.show(View::Month, day(11, 7));
    click(&mut a, "3 more on Wednesday 18 November");
    golden(&mut a, SIZE, "day-list");
    let mut a = week();
    a.show(View::Calendars, day(11, 7));
    click(&mut a, "Change Work");
    golden(&mut a, SIZE, "calendar");
    let mut a = week();
    focus(&mut a, "Gym, Tuesday 3 November, 17:00 to 18:00, Personal");
    key(&mut a, Key::Delete);
    golden(&mut a, SIZE, "which");
}

#[test]
fn goldens_of_narrow_windows() {
    let mut a = week();
    let size = (720, 1000);
    a.set_size(size);
    golden(&mut a, size, "narrow-week");
    a.show(View::Month, day(11, 7));
    golden(&mut a, size, "narrow-month");
    click(&mut a, "Show sidebar");
    a.ui.set_focus(None);
    golden(&mut a, size, "narrow-sidebar");
    let small = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = week();
    a.set_size(small);
    golden(&mut a, small, "small-week");
    send(&mut a, Input::Shortcut('n'));
    golden(&mut a, small, "small-new-event");
    let mut a = empty();
    a.set_size(small);
    golden(&mut a, small, "small-first-start");
}

/// At every size every page lays out without issues, every control has a name, and Tab
/// reaches each and shows it whole.
#[test]
fn every_control_is_named_reached_and_shown() {
    let views = [
        View::Day,
        View::Week,
        View::Month,
        View::Schedule,
        View::Year,
        View::Search,
        View::Calendars,
    ];
    for size in [
        (420, 300),
        (560, 420),
        (720, 1000),
        (1100, 700),
        (1500, 1000),
    ] {
        for view in views {
            let mut a = week();
            a.set_size(size);
            a.show(view, day(11, 7));
            assert!(a.ui.layout_issues().is_empty(), "{view:?} at {size:?}");
            walk(&mut a, &format!("{view:?} at {size:?}"), 400);
        }
        let mut a = week();
        a.set_size(size);
        send(&mut a, Input::Shortcut('n'));
        walk(&mut a, &format!("a new event at {size:?}"), 40);
        click(&mut a, "More options");
        walk(&mut a, &format!("the editor at {size:?}"), 40);
        let mut a = empty();
        a.set_size(size);
        walk(&mut a, &format!("the first start at {size:?}"), 40);
    }
}

fn walk(a: &mut CalendarApp, at: &str, most: usize) {
    for s in a.ui.semantics() {
        let named = s.name.is_some_and(|n| !Text::is_empty(n));
        assert!(named || !a.ui.tree().is_focusable(s.id), "{at}: a name");
    }
    a.ui.set_focus(None);
    let mut seen: Vec<NodeId> = Vec::new();
    for _ in 0..most {
        key(a, Key::Tab);
        let Some(f) = a.ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        let node = a.ui.tree().get(f).unwrap();
        // What is larger than the room it scrolls in cannot be shown whole.
        let fits = node.frame().w <= a.ui.tree().get(a.ui.root()).unwrap().rect().w - 60
            && node.frame().h <= 60;
        assert!(
            a.ui.fully_shown(f) || !fits,
            "{at}: control {} of the way is cut: {:?} of {:?}",
            seen.len(),
            node.rect(),
            node.frame()
        );
    }
    assert!(seen.len() >= 3, "{at}: {} controls", seen.len());
    // The ones inside groups too, reached with the arrows.
    let root = a.ui.tree().get(a.ui.root()).unwrap().rect();
    let all: Vec<NodeId> =
        a.ui.semantics()
            .into_iter()
            .map(|s| s.id)
            .filter(|n| a.ui.tree().is_focusable(*n))
            .collect();
    for n in all {
        a.ui.scroll_into_view(n);
        let f = a.ui.tree().get(n).unwrap().frame();
        assert!(
            a.ui.fully_shown(n) || f.w > root.w - 60 || f.h > 60,
            "{at}: {f:?} is cut"
        );
    }
}

#[test]
fn a_line_makes_an_event_and_undo_takes_it_away() {
    let mut a = week();
    send(&mut a, Input::Shortcut('n'));
    type_text(
        &mut a,
        "Dinner with Tom Tuesday 24 November 18:15 for 45 min",
    );
    assert_eq!(a.day(), day(11, 24), "the page follows the day");
    key(&mut a, Key::Enter);
    assert!(!a.is_covered());
    let d = day(11, 24);
    let made = ("Dinner with Tom".to_owned(), at(d, 18, 15), at(d, 19, 0));
    assert!(on(&mut a, d).contains(&made));
    send(&mut a, Input::Shortcut('z'));
    assert!(!on(&mut a, d).contains(&made));
    // Escape adds nothing.
    let before = on(&mut a, d);
    send(&mut a, Input::Shortcut('n'));
    type_text(&mut a, "Nothing");
    key(&mut a, Key::Escape);
    assert!(!a.is_covered());
    assert!(before == on(&mut a, d));
}

/// What was picked by hand stays when the line is typed on.
#[test]
fn a_picked_day_and_time_stay() {
    let mut a = week();
    send(&mut a, Input::Shortcut('n'));
    type_text(&mut a, "Lunch 12:00");
    click(&mut a, "Day");
    click(&mut a, "Monday 9 November 2026");
    click(&mut a, "Ends");
    click(&mut a, "12:45");
    focus(&mut a, "What and when");
    type_text(&mut a, " with Ida");
    click(&mut a, "Add");
    let d = day(11, 9);
    assert!(on(&mut a, d) == [("Lunch with Ida".into(), at(d, 12, 0), at(d, 12, 45))]);
}

#[test]
fn dragging_moves_by_quarters_and_changes_the_end() {
    let mut a = week();
    let d = day(11, 7);
    let r = rect(&a, REVIEW);
    let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 20));
    // 62 px an hour: down by about 20 minutes is a quarter; a day to the left.
    down(&mut a, x, y);
    motion(&mut a, x - 170.0, y + 20.0);
    up(&mut a, x - 170.0, y + 20.0);
    assert!(!a.is_covered(), "letting go opens nothing");
    let f = day(11, 6);
    let moved = ("Portfolio review".to_owned(), at(f, 14, 45), at(f, 16, 15));
    assert!(on(&mut a, f).contains(&moved));
    click(&mut a, "Undo");
    assert!(on(&mut a, d).iter().any(|e| e.1 == at(d, 14, 30)));

    // Its lower edge.
    let r = rect(&a, REVIEW);
    let (x, y) = (f64::from(r.x + 20), f64::from(r.bottom() - 3));
    down(&mut a, x, y);
    motion(&mut a, x, y + 62.0);
    up(&mut a, x, y + 62.0);
    let longer = ("Portfolio review".to_owned(), at(d, 14, 30), at(d, 17, 0));
    assert!(on(&mut a, d).contains(&longer));
    send(&mut a, Input::Shortcut('z'));

    // Escape leaves it where it was, and so does letting go where it was.
    let r = rect(&a, REVIEW);
    let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 20));
    down(&mut a, x, y);
    motion(&mut a, x - 170.0, y);
    key(&mut a, Key::Escape);
    up(&mut a, x - 170.0, y);
    assert!(on(&mut a, d).iter().any(|e| e.1 == at(d, 14, 30)));
    assert!(!a.is_covered());
}

#[test]
fn an_empty_place_makes_an_event_there() {
    let mut a = week();
    // An empty place on Friday, at a little past 14:00.
    let friday = rect(&a, "Open Friday 6 November");
    let hour = rect(&a, REVIEW);
    let (x, y) = (f64::from(friday.x + 60), f64::from(hour.y - 31 + 8));
    down(&mut a, x, y);
    up(&mut a, x, y);
    assert!(a.is_covered());
    type_text(&mut a, "Walk");
    key(&mut a, Key::Enter);
    let f = day(11, 6);
    assert!(on(&mut a, f).contains(&("Walk".into(), at(f, 14, 0), at(f, 15, 0))));

    // Dragging over an hour and a half.
    let (x, y) = (x, y + 62.0 * 2.0);
    down(&mut a, x, y);
    motion(&mut a, x, y + 80.0);
    up(&mut a, x, y + 80.0);
    type_text(&mut a, "Run");
    key(&mut a, Key::Enter);
    let run = on(&mut a, f).into_iter().find(|e| e.0 == "Run").unwrap();
    assert_eq!(run.1.time(), "16:00");
    assert_eq!(run.2.time(), "17:30");

    // A day of the month: the whole of it.
    a.show(View::Month, day(11, 7));
    let n = rect(&a, "Open Monday 9 November");
    let (x, y) = (f64::from(n.x + 60), f64::from(n.y + 80));
    down(&mut a, x, y);
    up(&mut a, x, y);
    type_text(&mut a, "Holiday");
    key(&mut a, Key::Enter);
    let m = day(11, 9);
    assert!(on(&mut a, m) == [("Holiday".into(), m.at(0), m.plus(1).at(0))]);
}

/// Every mouse action on an event has a key.
#[test]
fn the_keyboard_does_what_the_mouse_does() {
    let mut a = week();
    let d = day(11, 7);
    let review = |a: &mut CalendarApp| {
        on(a, d)
            .into_iter()
            .find(|e| e.0 == "Portfolio review")
            .map(|e| (e.1.time(), e.2.time()))
    };
    focus(&mut a, REVIEW);
    alt(&mut a, false, Key::Down);
    assert_eq!(review(&mut a), Some(("14:45".into(), "16:15".into())));
    // It keeps the keyboard: again, and its end.
    alt(&mut a, false, Key::Up);
    alt(&mut a, true, Key::Down);
    assert_eq!(review(&mut a), Some(("14:30".into(), "16:15".into())));
    alt(&mut a, false, Key::Right);
    assert_eq!(review(&mut a), None);
    for _ in 0..4 {
        send(&mut a, Input::Shortcut('z'));
    }
    assert_eq!(review(&mut a), Some(("14:30".into(), "16:00".into())));

    // Arrows go between events; Enter opens, E changes, Delete deletes.
    focus(&mut a, REVIEW);
    key(&mut a, Key::Right);
    let call = "Call with Tom, Today, 15:00 to 15:45, Work";
    assert_eq!(a.ui.focused(), a.control(call));
    key(&mut a, Key::Enter);
    assert!(a.control("Edit").is_some() && a.is_covered());
    key(&mut a, Key::Escape);
    assert_eq!(a.ui.focused(), a.control(call), "back where it was");
    send(&mut a, Input::Text("e".into()));
    assert!(a.control("Save").is_some());
    key(&mut a, Key::Escape);
    focus(&mut a, call);
    key(&mut a, Key::Delete);
    assert!(a.control(call).is_none());
    assert_eq!(a.ui.focused(), a.control("Undo"));
    key(&mut a, Key::Enter);
    assert!(a.control(call).is_some());

    // The menu: to another calendar, and a copy on another day.
    focus(&mut a, call);
    key(&mut a, Key::Menu);
    click(&mut a, "Family");
    let call = "Call with Tom, Today, 15:00 to 15:45, Family";
    focus(&mut a, call);
    key(&mut a, Key::Menu);
    for _ in 0..2 {
        key(&mut a, Key::Down);
    }
    key(&mut a, Key::Enter);
    key(&mut a, Key::Down);
    key(&mut a, Key::Enter);
    let next = day(11, 14);
    assert!(on(&mut a, next) == [("Call with Tom".into(), at(next, 15, 0), at(next, 15, 45))]);
    assert!(a.control(call).is_some());
}

#[test]
fn a_repeating_event_asks_which() {
    let mut a = week();
    let (tue, thu, next) = (day(11, 3), day(11, 5), day(11, 10));
    let gym = |a: &mut CalendarApp, d| on(a, d).iter().any(|e| e.0 == "Gym");
    let first = "Gym, Tuesday 3 November, 17:00 to 18:00, Personal";
    focus(&mut a, first);
    key(&mut a, Key::Delete);
    click(&mut a, "Cancel");
    assert!(gym(&mut a, tue));
    focus(&mut a, first);
    key(&mut a, Key::Delete);
    click(&mut a, "Only this one");
    assert!(!gym(&mut a, tue) && gym(&mut a, thu) && gym(&mut a, next));
    click(&mut a, "Undo");
    assert!(gym(&mut a, tue));
    focus(&mut a, first);
    alt(&mut a, false, Key::Down);
    assert!(a.is_covered(), "asked");
    click(&mut a, "All of them");
    for d in [tue, thu, next] {
        assert!(on(&mut a, d).contains(&("Gym".into(), at(d, 17, 15), at(d, 18, 15))));
    }
}

#[test]
fn the_repeat_editor_makes_a_rule() {
    let mut a = week();
    send(&mut a, Input::Shortcut('n'));
    type_text(&mut a, "Swim Friday 13 November 8:00");
    click(&mut a, "More options");
    click(&mut a, "Repeats");
    click(&mut a, "Another way…");
    click(&mut a, "How many");
    click(&mut a, "2");
    click(&mut a, "Monday");
    click(&mut a, "Until");
    click(&mut a, "A day…");
    click(&mut a, "Friday 11 December 2026");
    click(&mut a, "Done");
    click(&mut a, "Add");
    let days: Vec<Date> = (0..60)
        .map(|i| day(11, 9).plus(i))
        .filter(|d| on(&mut a, *d).iter().any(|e| e.0 == "Swim"))
        .collect();
    assert_eq!(
        days,
        [
            day(11, 13),
            day(11, 23),
            day(11, 27),
            day(12, 7),
            day(12, 11)
        ]
    );
}

#[test]
fn calendars_are_made_hidden_changed_and_removed() {
    let mut a = empty();
    click(&mut a, "Add a calendar");
    type_text(&mut a, "Rowing");
    click(&mut a, "Violet");
    click(&mut a, "Add");
    assert_eq!(a.store_mut().calendars.len(), 1);
    assert_eq!(a.store_mut().calendars[0].name, "Rowing");
    assert_eq!(a.store_mut().calendars[0].color, CalendarColor::Violet);

    let mut a = week();
    click(&mut a, "Personal");
    assert!(a.control(REVIEW).is_none(), "hidden");
    click(&mut a, "Personal");
    assert!(a.control(REVIEW).is_some());
    click(&mut a, "Your calendars");
    click(&mut a, "Change Work");
    click(&mut a, "New events go here");
    click(&mut a, "Done");
    assert_eq!(a.store_mut().default_calendar().unwrap().name, "Work");
    click(&mut a, "Change Personal");
    click(&mut a, "Remove");
    assert_eq!(a.store_mut().calendars.len(), 2);
    click(&mut a, "Undo");
    assert_eq!(a.store_mut().calendars.len(), 3);
    a.show(View::Week, day(11, 7));
    assert!(a.control(REVIEW).is_some());
}

#[test]
fn going_through_the_year() {
    let mut a = week();
    send(&mut a, Input::Shortcut('3'));
    assert!(a.view() == View::Month);
    click(&mut a, "On");
    assert_eq!(a.day(), day(12, 1));
    click(&mut a, "Show the year");
    assert!(a.view() == View::Year);
    click(&mut a, "Open March 2026");
    assert!(a.view() == View::Month && a.day() == day(3, 1));
    send(&mut a, Input::Shortcut('t'));
    assert_eq!(a.day(), day(11, 7));
    send(&mut a, Input::Shortcut('2'));
    alt(&mut a, false, Key::Right);
    assert_eq!(a.day(), day(11, 14));
    // The small month by keyboard.
    focus(&mut a, "Saturday 14 November 2026");
    key(&mut a, Key::Down);
    key(&mut a, Key::Down);
    key(&mut a, Key::Down);
    key(&mut a, Key::Enter);
    assert_eq!(a.day(), day(12, 5));
    // A day's name opens the day; Escape in a search goes back.
    click(&mut a, "Open Saturday 5 December");
    assert!(a.view() == View::Day);
    send(&mut a, Input::Shortcut('f'));
    type_text(&mut a, "dentist");
    assert!(a.view() == View::Search);
    assert!(
        a.control("Dentist with Ida, Wednesday 4 November, 13:30 to 14:15, Family")
            .is_some()
    );
    key(&mut a, Key::Escape);
    assert!(a.view() == View::Day);
}

#[test]
fn the_sidebar_hides_and_shows() {
    let mut a = week();
    let field = "On this computer";
    let shown = |a: &CalendarApp| a.control("Your calendars").is_some();
    assert!(shown(&a), "{field}");
    send(&mut a, Input::Shortcut('b'));
    assert!(!shown(&a));
    send(&mut a, Input::Shortcut('b'));
    a.set_size((720, 700));
    assert!(!shown(&a), "no room");
    click(&mut a, "Show sidebar");
    assert!(shown(&a));
    // A press beside it, then Escape.
    down(&mut a, 600.0, 400.0);
    up(&mut a, 600.0, 400.0);
    assert!(!shown(&a) && !a.is_covered());
    click(&mut a, "Show sidebar");
    key(&mut a, Key::Escape);
    assert!(!shown(&a));
    a.set_size(SIZE);
    assert!(shown(&a));
}

/// The app writes in its folder only, one file a calendar, for the user alone.
#[test]
fn what_is_made_is_kept() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("sash-calendar-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let dir = root.join("sash/calendar");
    let open = || {
        let here = here();
        let now = now(&here);
        CalendarApp::new(Some(dir.clone()), here, Some(now)).with_loader(loader())
    };
    let mut a = open();
    click(&mut a, "Start empty");
    send(&mut a, Input::Shortcut('n'));
    type_text(&mut a, "Tea 16:00");
    key(&mut a, Key::Enter);
    a.store_mut().settle();
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|f| f.unwrap())
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    let mut b = open();
    assert!(b.control("Tea, Today, 16:00 to 17:00, Personal").is_some());
    drop((a, b.store_mut()));
    let _ = std::fs::remove_dir_all(&root);
}
