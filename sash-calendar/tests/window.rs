// SPDX-License-Identifier: Apache-2.0

//! Calendar's window as drawn and driven (CPU, no compositor): goldens of every page and
//! card (dark; some light, narrow and small; SASH_UI_BLESS=1 writes them, each looked at
//! before it is kept), every control named, reached with Tab and fully shown at small
//! sizes, making, moving and changing events by mouse and by keyboard, undo, and the
//! calendars. Everything is made up, in memory or under the temporary directory, at a
//! fixed time in a fixed zone; nothing reads the machine's calendars.

#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;

use std::path::PathBuf;

use sash_calendar::{
    app::{CalendarApp, MIN_WINDOW, View},
    date::{Date, Here, Wall},
    ical,
    link::{Answer, Marks, Reply, Trouble},
    repeat::Rule,
    store::Draft,
};
use sash_theme::CalendarColor;
use sash_ui::{
    Canvas, Input, Key, Modifiers, NodeId, Pointer, Rect, Text, icon::IconLoader, window_bar::Place,
};

const SIZE: (i32, i32) = (1500, 978);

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
    sliding::settle(&mut a.ui);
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

/// A row of the menu behind the three dots.
fn from_menu(a: &mut CalendarApp, name: &str) {
    click(a, "Menu");
    click(a, name);
}

/// The bar as sash-wm gives it: its buttons at the left, or none in a tile.
fn bar(a: &mut CalendarApp, buttons: Option<i32>, focused: bool) {
    a.set_bar(Place { buttons, focused });
    a.ui.set_focus(None);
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
        bar(&mut a, Some(102), true);
        golden(&mut a, SIZE, &format!("week-{theme}"));
        a.set_bar(Place::default());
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
        click(&mut a, "Search");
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
    a.set_bar(Place {
        buttons: Some(102),
        focused: true,
    });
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
    bar(&mut a, Some(102), true);
    golden(&mut a, small, "small-week");
    let mut a = week();
    a.set_size(small);
    send(&mut a, Input::Shortcut('n'));
    golden(&mut a, small, "small-new-event");
    a.set_size(SIZE);
    type_text(&mut a, "Dinner with Tom Sunday at 20:00 every 2 weeks");
    click(&mut a, "More options");
    click(&mut a, "Repeats");
    click(&mut a, "Another way…");
    a.set_size(small);
    golden(&mut a, small, "small-repeat");
    let mut a = empty();
    a.set_size(small);
    golden(&mut a, small, "small-first-start");
}

#[test]
fn goldens_of_the_bar() {
    // A window low enough to look at closely.
    let size = (720, 300);
    for theme in ["dark", "light"] {
        for (name, buttons, focused) in [
            ("front", Some(102), true),
            ("behind", Some(102), false),
            ("tile", Some(0), true),
        ] {
            let mut a = week();
            a.set_value_for_tests("appearance", theme);
            a.set_size(size);
            bar(&mut a, buttons, focused);
            golden(&mut a, size, &format!("bar-{name}-{theme}"));
        }
        let mut a = week();
        a.set_value_for_tests("appearance", theme);
        a.set_size(size);
        bar(&mut a, Some(102), true);
        click(&mut a, "Menu");
        for scale in [1.0, 1.5, 2.0] {
            a.set_scale(scale);
            let (pixels, w, h) = render(&mut a, size, scale);
            compare(&format!("bar-menu-{theme}-{scale}"), &pixels, w, h);
        }
        a.set_scale(1.0);
        key(&mut a, Key::Escape);
        from_menu(&mut a, "Search");
        type_text(&mut a, "gym");
        golden(&mut a, size, &format!("bar-search-{theme}"));
    }
    // With room for the search field; and with the sidebar out of the way.
    let wide = (987, 300);
    let mut a = week();
    a.set_size(wide);
    bar(&mut a, Some(102), true);
    golden(&mut a, wide, "bar-wide-dark");
    send(&mut a, Input::Shortcut('b'));
    golden(&mut a, wide, "bar-no-sidebar-dark");
    let small = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut a = week();
    a.set_size(small);
    bar(&mut a, Some(102), true);
    click(&mut a, "View");
    golden(&mut a, small, "bar-small-views");
}

/// Its things keep clear of the compositor's buttons and leave room to drag, at every
/// width, and what does not fit is in the menu.
#[test]
fn the_bar_leaves_the_buttons_and_room_to_drag() {
    for buttons in [Some(102), Some(0)] {
        for width in (233..=1500).step_by(7) {
            let mut a = week();
            a.set_size((width, 400));
            bar(&mut a, buttons, true);
            let mut items = a.bar_items().to_vec();
            items.sort_by_key(|r| r.x);
            assert!(!items.is_empty());
            let mut x = buttons.unwrap();
            let mut free = 0;
            for r in items {
                assert!(r.x >= x && r.y >= 0 && r.bottom() <= 34, "{width}: {r:?}");
                free = free.max(r.x - x);
                x = r.right();
            }
            assert!(x <= width && free >= 55, "{width}: {free} free");
            click(&mut a, "Menu");
            assert!(a.control("New event").is_some(), "{width}");
            // Everything under the open menu is Calendar's: a press closes it.
            assert!(a.bar_items().iter().any(|r| r.w >= width - 102));
        }
    }
}

#[test]
fn the_menu_behind_the_three_dots() {
    let mut a = week();
    bar(&mut a, Some(102), true);
    focus(&mut a, "Menu");
    key(&mut a, Key::Enter);
    assert!(a.is_covered());
    // The keyboard is on its first row; Escape gives it back.
    key(&mut a, Key::Escape);
    assert!(!a.is_covered());
    assert_eq!(a.ui.focused(), a.control("Menu"));
    from_menu(&mut a, "Your calendars");
    assert!(a.view() == View::Calendars && !a.is_covered());
    from_menu(&mut a, "New event");
    assert!(a.control("More options").is_some());
    key(&mut a, Key::Escape);
    // The views as one button.
    a.set_size((420, 300));
    a.show(View::Week, day(11, 7));
    click(&mut a, "View");
    click(&mut a, "Month");
    assert!(a.view() == View::Month && !a.is_covered());
    // The search is in the menu here; its button closes it.
    from_menu(&mut a, "Search");
    assert!(a.view() == View::Search);
    click(&mut a, "Close search");
    assert!(a.view() == View::Month);
}

/// The search field in the bar: typing shows what is found, emptied it goes back.
#[test]
fn the_search_field_in_the_bar() {
    let mut a = week();
    bar(&mut a, Some(102), true);
    a.show(View::Month, day(11, 7));
    click(&mut a, "Search");
    assert!(a.view() == View::Month, "only a press in the field");
    type_text(&mut a, "gym");
    assert!(a.view() == View::Search);
    assert!(a.control("Close search").is_none());
    for _ in 0..3 {
        key(&mut a, Key::Backspace);
    }
    assert!(a.view() == View::Month);
    assert_eq!(a.ui.focused(), a.control("Search"), "the keyboard stays");
    // The sidebar's button is in the bar only while it is not beside the page.
    assert!(a.control("Show sidebar").is_none());
    send(&mut a, Input::Shortcut('b'));
    click(&mut a, "Show sidebar");
    from_menu(&mut a, "Hide sidebar");
    assert!(a.control("Show sidebar").is_some());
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
        for card in ["add", "link", "wrong", "change", "holidays", "event"] {
            let mut a = followed();
            a.set_size(size);
            open_card(&mut a, card);
            assert!(a.ui.layout_issues().is_empty(), "{card} at {size:?}");
            walk(&mut a, &format!("the card {card} at {size:?}"), 40);
        }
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
    assert!(!seen.is_empty(), "{at}: no controls");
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
    click(&mut a, "On this computer");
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
    assert_eq!(a.ui.focused(), a.control("Show sidebar"), "on its button");
    click(&mut a, "Show sidebar");
    key(&mut a, Key::Escape);
    assert!(!shown(&a));
    assert_eq!(a.ui.focused(), a.control("Show sidebar"));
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

// ---- Links and holidays --------------------------------------------------------------

const CLUB: &str = "https://club.example/calendar-0f3a.ics";
const LATE: &str = "https://school.example/plan.ics";

fn id_of(a: &mut CalendarApp, name: &str) -> String {
    let all = &a.store_mut().calendars;
    let c = all.iter().find(|c| c.name == name).expect("the calendar");
    c.id.to_string()
}

fn answer(a: &mut CalendarApp, name: &str, address: &str, answer: Answer) {
    let id = id_of(a, name);
    a.answer_for_tests(Reply {
        id,
        address: address.into(),
        answer,
    });
}

fn regatta() -> Answer {
    let text = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:r@club.example\r\n\
                DTSTART:20261106T080000Z\r\nDTEND:20261106T110000Z\r\nSUMMARY:Regatta\r\n\
                LOCATION:The harbour\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:t@club.example\r\n\
                DTSTART:20261103T080000Z\r\nDTEND:20261103T093000Z\r\n\
                RRULE:FREQ=WEEKLY\r\nSUMMARY:Training\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    Answer::New {
        parts: ical::parse(text.as_bytes()).unwrap().components,
        name: "Rowing club".into(),
        marks: Marks::default(),
    }
}

/// The full week with a calendar by link that came 4 minutes ago, one that did not
/// come, and the holidays.
fn followed() -> CalendarApp {
    let mut a = week();
    let now = now(&here());
    let s = a.store_mut();
    s.add_link(CLUB, "", CalendarColor::Violet).ok().unwrap();
    s.add_link(LATE, "School", CalendarColor::Amber)
        .ok()
        .unwrap();
    s.add_holidays().ok().unwrap();
    a.set_clock(now - 240);
    answer(&mut a, "club.example", CLUB, regatta());
    answer(&mut a, "School", LATE, Answer::Failed(Trouble::Offline));
    a.set_clock(now);
    a
}

const REGATTA: &str = "Regatta, Yesterday, 09:00 to 12:00, Rowing club";

fn open_card(a: &mut CalendarApp, card: &str) {
    if card == "event" {
        a.show(View::Day, day(11, 6));
        focus(a, REGATTA);
        return key(a, Key::Enter);
    }
    a.show(View::Calendars, day(11, 7));
    let press = |a: &mut CalendarApp, name: &str| {
        focus(a, name);
        key(a, Key::Enter);
    };
    match card {
        "change" => press(a, "Change School"),
        "holidays" => press(a, "Change Danish holidays"),
        _ => press(a, "Add a calendar"),
    }
    if card == "link" || card == "wrong" {
        press(a, "By link");
    }
    if card == "wrong" {
        type_text(a, "http://club.example/a.ics");
        key(a, Key::Enter);
    }
}

#[test]
fn goldens_of_links_and_holidays() {
    for theme in ["dark", "light"] {
        let mut a = followed();
        a.set_value_for_tests("appearance", theme);
        golden(&mut a, SIZE, &format!("links-week-{theme}"));
        a.show(View::Calendars, day(11, 7));
        golden(&mut a, SIZE, &format!("links-calendars-{theme}"));
        a.show(View::Month, day(12, 25));
        golden(&mut a, SIZE, &format!("links-month-{theme}"));
        for card in ["add", "wrong", "change"] {
            let mut a = followed();
            a.set_value_for_tests("appearance", theme);
            open_card(&mut a, card);
            golden(&mut a, SIZE, &format!("links-{card}-{theme}"));
        }
    }
    for card in ["link", "holidays"] {
        let mut a = followed();
        open_card(&mut a, card);
        golden(&mut a, SIZE, &format!("links-{card}"));
    }
    let mut a = followed();
    click(&mut a, REGATTA);
    golden(&mut a, SIZE, "links-event");
    let mut a = followed();
    a.show(View::Month, day(12, 25));
    click(
        &mut a,
        "Christmas Day, Friday 25 December, all day, Danish holidays",
    );
    golden(&mut a, SIZE, "links-holiday");
    let small = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    for card in ["add", "wrong", "event"] {
        let mut a = followed();
        a.set_size(small);
        open_card(&mut a, card);
        golden(&mut a, small, &format!("small-links-{card}"));
    }
    let mut a = followed();
    a.set_size(small);
    a.show(View::Calendars, day(11, 7));
    golden(&mut a, small, "small-links-calendars");
}

/// Whether some label reads `text`.
fn says(a: &CalendarApp, text: &str) -> bool {
    a.control(text).is_some()
}

#[test]
fn a_calendar_is_followed_by_its_link() {
    let mut a = week();
    assert!(a.waiting().is_empty(), "with no link nothing is fetched");
    click(&mut a, "Add a calendar");
    click(&mut a, "By link");
    // Refused, with the reason, and the card stays.
    key(&mut a, Key::Enter);
    assert!(says(&a, "Type or paste the calendar's address"));
    type_text(&mut a, "http://club.example/a.ics");
    click(&mut a, "Add");
    assert!(a.is_covered() && a.waiting().is_empty());
    assert_eq!(a.store_mut().calendars.len(), 3);
    a.ui.select_all_field(node(&a, "Address"));
    type_text(&mut a, "webcal://club.example/calendar-0f3a.ics");
    key(&mut a, Key::Enter);
    assert!(!a.is_covered() && a.view() == View::Calendars);
    assert_eq!(a.waiting().len(), 1);
    assert!(says(&a, "Syncing…") && says(&a, "club.example"));
    // Pressed again while it is on its way: not asked twice.
    click(&mut a, "Sync now");
    assert_eq!(a.waiting().len(), 1);
    answer(&mut a, "club.example", CLUB, regatta());
    assert!(a.waiting().is_empty());
    assert!(says(&a, "Rowing club") && says(&a, "Up to date, just now"));
    assert!(says(&a, "Follows a link, read only") && says(&a, "2 events"));
    // The address is shown where it is edited and nowhere else.
    assert!(!says(&a, CLUB));
    click(&mut a, "Change Rowing club");
    let field = node(&a, "Address");
    assert!(a.ui.field_text(field) == Some(CLUB));
    key(&mut a, Key::Escape);

    // What goes wrong is said, and the events stay.
    let later = now(&here()) + 2 * 3600;
    a.set_clock(later);
    for (trouble, words) in [
        (Trouble::Offline, "No connection. Synced 2 hours ago"),
        (
            Trouble::Gone,
            "The link no longer works. Synced 2 hours ago",
        ),
        (
            Trouble::NotCalendar,
            "The link leads to no calendar. Synced 2 hours ago",
        ),
    ] {
        click(&mut a, "Sync now");
        assert_eq!(a.waiting().len(), 1);
        answer(&mut a, "Rowing club", CLUB, Answer::Failed(trouble));
        assert!(says(&a, words), "{words}");
        assert!(on(&mut a, day(11, 6)).iter().any(|e| e.0 == "Regatta"));
    }
    click(&mut a, "Sync now");
    answer(&mut a, "Rowing club", CLUB, Answer::Same);
    assert!(says(&a, "Up to date, just now"));

    // The same one twice is refused; another address is fetched.
    click(&mut a, "Add a calendar");
    click(&mut a, "By link");
    type_text(&mut a, CLUB);
    key(&mut a, Key::Enter);
    assert!(says(&a, "You follow that calendar already"));
    key(&mut a, Key::Escape);
    click(&mut a, "Change Rowing club");
    click(&mut a, "Green");
    click(&mut a, "Done");
    assert!(a.waiting().is_empty(), "a colour asks nothing");
    click(&mut a, "Change Rowing club");
    focus(&mut a, "Address");
    a.ui.select_all_field(node(&a, "Address"));
    type_text(&mut a, LATE);
    click(&mut a, "Done");
    assert_eq!(a.waiting().len(), 1);

    // Removed while it is fetched: the answer changes nothing.
    let id = id_of(&mut a, "Rowing club");
    click(&mut a, "Change Rowing club");
    click(&mut a, "Remove");
    a.answer_for_tests(Reply {
        id,
        address: LATE.into(),
        answer: regatta(),
    });
    assert_eq!(a.store_mut().calendars.len(), 3);
    assert!(a.waiting().is_empty());
}

/// Neither the mouse nor a key changes an event that is only read.
#[test]
fn events_only_read_are_opened_and_no_more() {
    const TRAINING: &str = "Training, Tuesday 3 November, 09:00 to 10:30, Rowing club";
    let mut a = followed();
    let before = on(&mut a, day(11, 6));
    for name in [REGATTA, TRAINING] {
        let r = rect(&a, name);
        let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 20));
        down(&mut a, x, y);
        motion(&mut a, x + 6.0, y + 6.0);
        motion(&mut a, x + 6.0, y + 120.0);
        up(&mut a, x + 6.0, y + 120.0);
        key(&mut a, Key::Escape);
        focus(&mut a, name);
        for (shift, k) in [(false, Key::Down), (false, Key::Right), (true, Key::Down)] {
            alt(&mut a, shift, k);
        }
        key(&mut a, Key::Delete);
        send(&mut a, Input::Text("e".into()));
        assert!(!a.is_covered(), "nothing is asked or edited");
        key(&mut a, Key::Menu);
        for gone in ["Edit", "Delete", "Copy to another day"] {
            assert!(a.control(gone).is_none(), "{gone} in the menu");
        }
        key(&mut a, Key::Enter);
        assert!(says(&a, "Close"));
        assert!(a.control("Edit").is_none() && a.control("Delete").is_none());
        key(&mut a, Key::Delete);
        send(&mut a, Input::Text("e".into()));
        key(&mut a, Key::Enter);
        assert!(!a.is_covered(), "Close closes");
        assert_eq!(a.ui.focused(), a.control(name));
    }
    assert!(before == on(&mut a, day(11, 6)));
    // New events cannot go there, and an event cannot be moved there.
    send(&mut a, Input::Shortcut('n'));
    click(&mut a, "Calendar");
    for name in ["Rowing club", "School", "Danish holidays"] {
        assert!(a.control(name).is_none(), "{name} is no choice");
    }
}

#[test]
fn the_holidays_are_added_once_and_removed() {
    let mut a = empty();
    let good_friday = "Good Friday, Friday 3 April, all day, Danish holidays";
    a.show(View::Month, day(4, 1));
    click(&mut a, "Add a calendar");
    click(&mut a, "Danish holidays");
    a.show(View::Month, day(4, 1));
    assert!(says(&a, good_friday));
    // Only read: a new event asks for a calendar first.
    send(&mut a, Input::Shortcut('n'));
    assert!(says(&a, "New calendar"));
    key(&mut a, Key::Escape);
    click(&mut a, "Danish holidays");
    assert!(!says(&a, good_friday), "hidden");
    click(&mut a, "Your calendars");
    assert!(says(&a, "10 a year") && a.waiting().is_empty());
    click(&mut a, "Change Danish holidays");
    click(&mut a, "Remove");
    assert!(a.store_mut().calendars.is_empty());
    click(&mut a, "Undo");
    assert!(a.store_mut().has_holidays());
    a.show(View::Calendars, day(4, 1));
    focus(&mut a, "Add a calendar");
    key(&mut a, Key::Enter);
    let row = a.control("Danish holidays").unwrap();
    assert!(!a.ui.tree().is_focusable(row) || a.store_mut().calendars.len() == 1);
    assert!(says(&a, "Added already"));
}

/// The clock panel's day (sash-wm's `calendar.day`): Calendar goes there; anything that
/// is no day is nothing.
#[test]
fn a_day_asked_for_is_shown() {
    let mut a = calendars();
    a.set_value_for_tests("calendar.day", "2026-12-24");
    assert_eq!(a.shown_for_tests(), (View::Day, day(12, 24)));
    a.set_value_for_tests("calendar.day", "tomorrow");
    a.set_value_for_tests("calendar.day", "2026-02-30");
    assert_eq!(a.shown_for_tests(), (View::Day, day(12, 24)));
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

/// Smooth scrolling (owner, 2026-12-26): a day's hours.
#[test]
fn the_hours_glide() {
    let make = || {
        let mut a = week();
        a.set_surface_for_tests(gliding::SURFACE);
        a.set_size((1100, 500));
        a.show(View::Day, day(11, 6));
        a.ui.set_scroll_offset("calendar.hours", 0);
        gliding::Window::new(a, gliding::SURFACE, (1100, 500))
    };
    gliding::glides_as_it_jumps("calendar", make, (500.0, 350.0), 3);
}
