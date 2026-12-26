// SPDX-License-Identifier: Apache-2.0

//! The Calculator's window as drawn and driven (CPU, no compositor): goldens of each
//! mode (dark and light at scale 1, Basic also at 2), the History pane, an error and
//! the mode menu (SASH_UI_BLESS=1 writes them, each looked at before it is kept); every
//! control named; the keyboard; History; the online switch (a stand-in fetcher, never
//! the network); the window's size per mode.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use sash_calculator::{
    app::{CalcApp, Choice, Control, Effect, MIN_WINDOW, MenuKind, Mode, Pad, RatesState},
    eval::{Angle, Func, Op},
    history::History,
    units::Kind,
};
use sash_ui::{
    Canvas, Input, Pointer, Rect, View,
    app::{App, Ctl, Event},
    input::Key,
    window_bar::Place,
};

/// 2026-12-15 13:00 UTC, in UTC.
const NOW: i64 = 1_797_339_600;
const DAY: i64 = 86_400;

const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gesmes:Envelope xmlns:gesmes="http://www.gesmes.org/xml/2002-08-01" xmlns="http://www.ecb.int/vocabulary/2002-08-01/eurofxref">
<gesmes:subject>Reference rates</gesmes:subject>
<Cube><Cube time="2026-11-06">
<Cube currency="USD" rate="1.0812"/><Cube currency="JPY" rate="163.42"/>
<Cube currency="DKK" rate="7.4604"/><Cube currency="GBP" rate="0.8391"/>
<Cube currency="SEK" rate="11.243"/><Cube currency="NOK" rate="11.702"/>
<Cube currency="CHF" rate="0.9381"/><Cube currency="PLN" rate="4.2655"/>
</Cube></Cube></gesmes:Envelope>"#;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "sash-calculator-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fetcher that counts its calls and answers the sample (or nothing: offline).
fn fetcher(calls: Arc<AtomicUsize>, online: bool) -> sash_calculator::rates::Fetcher {
    Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
        online.then(|| SAMPLE.as_bytes().to_vec())
    })
}

/// The app opened on a detached runtime, with its history in `dir` and rates from a
/// stand-in, at the window's Basic size.
fn app_in(dir: &Path, calls: Arc<AtomicUsize>, online: bool) -> (CalcApp, Ctl) {
    let history = History::load(Some(dir.join("state/sash/calculator-history")));
    let mut app = CalcApp::new(history)
        .with_rates(
            fetcher(calls, online),
            Some(dir.join("cache/sash/calculator")),
        )
        .with_wall(NOW, 0);
    let mut ctl = Ctl::detached();
    app.start(&mut ctl);
    app.set_size((377, 497));
    (app, ctl)
}

fn app(dir: &Path) -> (CalcApp, Ctl) {
    app_in(dir, Arc::new(AtomicUsize::new(0)), true)
}

fn input(app: &mut CalcApp, ctl: &mut Ctl, input: Input) {
    let surface = app.surface().expect("open");
    app.event(
        Event::Input {
            surface,
            input,
            now: Duration::ZERO,
        },
        ctl,
    );
}

fn typed(app: &mut CalcApp, ctl: &mut Ctl, text: &str) {
    input(app, ctl, Input::Text(text.into()));
}

fn key(app: &mut CalcApp, ctl: &mut Ctl, k: Key) {
    input(app, ctl, Input::Key(k));
}

fn click(app: &mut CalcApp, ctl: &mut Ctl, name: &str) {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui.tree().get(node).expect("node").rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    input(app, ctl, Input::Pointer(Pointer::Motion { x, y }));
    input(app, ctl, Input::Pointer(Pointer::Press { x, y }));
    input(app, ctl, Input::Pointer(Pointer::Release { x, y }));
}

/// Waits for the rates worker (a stand-in: it answers at once).
fn settle(app: &mut CalcApp) {
    for _ in 0..500 {
        if app.take_rates() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the rates worker never answered");
}

fn online(app: &mut CalcApp, on: bool) {
    app.set_value_for_tests("calculator.online", if on { "on" } else { "off" });
}

fn render(app: &mut CalcApp, scale: f32) -> (Vec<u8>, u32, u32) {
    app.set_scale(scale);
    let size = app.size();
    let (w, h) = (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    );
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    canvas.clear();
    app.ui.draw(&mut canvas);
    (pixels, w, h)
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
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
    let mut off = 0usize;
    let mut worst = 0u8;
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

/// The mockup's sum, worked out.
fn mockup_sum(app: &mut CalcApp, ctl: &mut Ctl) {
    typed(app, ctl, "1284.5*1.25");
    key(app, ctl, Key::Enter);
}

/// History as in the mockup: two today, two yesterday.
fn fill_history(app: &mut CalcApp) {
    app.history.add(NOW - DAY - 3600, "120 × 0.15", 18.0);
    app.history.add(NOW - DAY - 600, "2^10", 1024.0);
    app.history.add(NOW - 1800, "45 ÷ 7", 45.0 / 7.0);
    app.history.add(NOW - 60, "1,284.5 × 1.25", 1605.625);
    app.rebuild();
}

/// The goldens share the thread's transparency and font size: one at a time.
static GOLDENS: Mutex<()> = Mutex::new(());

#[test]
fn goldens() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("goldens");
    // Basic, after the mockup's sum.
    let (mut a, mut ctl) = app(&dir.0);
    mockup_sum(&mut a, &mut ctl);
    assert_eq!(a.expression(), "1,284.5 × 1.25 =");
    assert_eq!(a.result(), "1,605.625");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-basic-dark-x1", &p, w, h);
    let (p, w, h) = render(&mut a, 2.0);
    golden("calculator-basic-dark-x2", &p, w, h);
    a.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-basic-light-x1", &p, w, h);

    // Scientific: sin(30) in degrees, 2nd off; then light with 2nd on.
    let dir = Scratch::new("goldens-sci");
    let (mut a, mut ctl) = app(&dir.0);
    a.set_mode(Mode::Scientific);
    a.set_size((610, 497));
    a.press(Pad::Func(Func::Sin));
    typed(&mut a, &mut ctl, "30");
    key(&mut a, &mut ctl, Key::Enter);
    assert_eq!(a.result(), "0.5");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-scientific-dark-x1", &p, w, h);
    a.press(Pad::Second);
    a.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-scientific-light-x1", &p, w, h);

    // The History pane.
    let dir = Scratch::new("goldens-history");
    let (mut a, mut ctl) = app(&dir.0);
    fill_history(&mut a);
    a.toggle_pane();
    a.set_size((610, 497));
    typed(&mut a, &mut ctl, "12+30");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-history-dark-x1", &p, w, h);
    a.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-history-light-x1", &p, w, h);

    // An error keeps the sum.
    let dir = Scratch::new("goldens-error");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "8÷0");
    key(&mut a, &mut ctl, Key::Enter);
    assert_eq!(a.result(), "Can't divide by zero");
    assert_eq!(a.clear_label(), "C");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-error-dark-x1", &p, w, h);

    // Convert: 100 euros in Danish kroner, rates from the stand-in.
    let dir = Scratch::new("goldens-convert");
    let (mut a, mut ctl) = app(&dir.0);
    online(&mut a, true);
    settle(&mut a);
    a.set_mode(Mode::Convert);
    a.choose_kind(Kind::Currency);
    typed(&mut a, &mut ctl, "100");
    assert_eq!(a.row_text(1), "746.04");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-convert-dark-x1", &p, w, h);
    a.set_value_for_tests("appearance", "light");
    let (p, w, h) = render(&mut a, 1.0);
    golden("calculator-convert-light-x1", &p, w, h);

    // The mode menu.
    let dir = Scratch::new("goldens-menu");
    let (a, _ctl) = app(&dir.0);
    let mut menu = a.build_menu(MenuKind::Mode);
    menu.ui.set_panel(13.0);
    let (w, h) = menu.ui.natural_size();
    let w = w.max(196);
    View::configure(&mut menu.ui, (w as u32, h as u32));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w as u32, h as u32, Rect::new(0, 0, w, h)).expect("canvas");
    canvas.clear();
    menu.ui.draw(&mut canvas);
    golden("calculator-mode-menu-dark-x1", &pixels, w as u32, h as u32);
}

/// Every control in every mode and menu has a name.
#[test]
fn every_control_is_named() {
    let dir = Scratch::new("named");
    let (mut a, _ctl) = app(&dir.0);
    online(&mut a, true);
    settle(&mut a);
    fill_history(&mut a);
    for mode in Mode::ALL {
        a.set_mode(mode);
        for pane in [false, true] {
            if pane != a.pane {
                a.toggle_pane();
            }
            for second in [false, true] {
                if second != a.second && mode == Mode::Scientific {
                    a.press(Pad::Second);
                }
                assert!(a.ui.issues().is_empty(), "{mode:?}: {:?}", a.ui.issues());
            }
        }
    }
    a.choose_kind(Kind::Currency);
    for kind in [
        MenuKind::Mode,
        MenuKind::Kind,
        MenuKind::Unit(0),
        MenuKind::Unit(1),
    ] {
        let menu = a.build_menu(kind);
        assert!(menu.ui.issues().is_empty(), "{kind:?}");
        assert!(!menu.rows.is_empty(), "{kind:?}");
    }
    a.choose_kind(Kind::Length);
    let menu = a.build_menu(MenuKind::Unit(1));
    assert!(menu.ui.issues().is_empty());
}

/// The keyboard: digits and operators, precedence, Enter, Backspace, Escape, Delete,
/// parentheses, the mode shortcuts, copy and paste.
#[test]
fn the_keyboard_does_everything() {
    let dir = Scratch::new("keys");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "12+3*4");
    assert_eq!(a.expression(), "12 + 3 × 4");
    assert_eq!(a.result(), "4", "the number being typed");
    key(&mut a, &mut ctl, Key::Enter);
    assert_eq!(a.result(), "24");
    // An operator continues from the result; a digit starts again.
    typed(&mut a, &mut ctl, "/2=");
    assert_eq!(a.result(), "12");
    typed(&mut a, &mut ctl, "7");
    assert_eq!(a.expression(), "7");
    typed(&mut a, &mut ctl, "89");
    key(&mut a, &mut ctl, Key::Backspace);
    assert_eq!(a.expression(), "78");
    key(&mut a, &mut ctl, Key::Delete);
    assert_eq!(a.expression(), "", "Delete clears the entry (C)");
    typed(&mut a, &mut ctl, "2*(3+4)=");
    assert_eq!(a.result(), "14");
    typed(&mut a, &mut ctl, "5+5");
    key(&mut a, &mut ctl, Key::Escape);
    assert_eq!((a.expression().as_str(), a.result().as_str()), ("", "0"));
    // Percent and the sign.
    typed(&mut a, &mut ctl, "200+10%=");
    assert_eq!(a.result(), "220");
    key(&mut a, &mut ctl, Key::Escape);
    typed(&mut a, &mut ctl, "-3^2=");
    assert_eq!(a.result(), "−9");
    // Ctrl+1 to 3.
    input(&mut a, &mut ctl, Input::Shortcut('2'));
    assert_eq!(a.mode, Mode::Scientific);
    input(&mut a, &mut ctl, Input::Shortcut('3'));
    assert_eq!(a.mode, Mode::Convert);
    input(&mut a, &mut ctl, Input::Shortcut('1'));
    assert_eq!(a.mode, Mode::Basic);
    // Copy gives the result as plain text; a pasted number goes in, other text not.
    typed(&mut a, &mut ctl, "1234.5*2=");
    a.effects.clear();
    assert_eq!(a.copy_text().as_deref(), Some("2469"));
    a.paste_text("1,000.25");
    assert_eq!(a.expression(), "1,000.25");
    a.paste_text("rm -rf /");
    a.paste_text(&"9".repeat(500));
    assert_eq!(a.expression(), "1,000.25", "only numbers are pasted");
}

/// Enter is "=" while a key or nothing has the focus, and presses a focused control
/// otherwise (the History button opens the pane, it does not work the sum out).
#[test]
fn enter_presses_a_focused_control() {
    let dir = Scratch::new("enter");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "1+1");
    let history = a.control("History").unwrap();
    a.ui.set_focus(Some(history));
    key(&mut a, &mut ctl, Key::Enter);
    assert!(a.pane, "Enter pressed History");
    assert_eq!(a.expression(), "1 + 1", "not worked out");
    // The window grows for the pane (the runtime does it; detached here).
    a.set_size((610, 497));
    let seven = a.control("7").unwrap();
    a.ui.set_focus(Some(seven));
    key(&mut a, &mut ctl, Key::Enter);
    assert_eq!(a.result(), "2", "Enter on a key is =");
    key(&mut a, &mut ctl, Key::Space);
    assert_eq!(a.expression(), "7", "Space presses the focused key");
}

/// After a mouse click on a control Enter works the sum out; reached with Tab, Enter
/// presses it.
#[test]
fn enter_after_a_click_is_equals() {
    let dir = Scratch::new("enter-click");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "1+1");
    click(&mut a, &mut ctl, "History");
    assert!(a.pane, "the click opened History");
    a.set_size((610, 497));
    key(&mut a, &mut ctl, Key::Enter);
    assert!(a.pane, "Enter did not press History again");
    assert_eq!(a.result(), "2");
    for _ in 0..40 {
        key(&mut a, &mut ctl, Key::Tab);
        if a.ui.focused() == a.control("History") {
            break;
        }
    }
    assert_eq!(a.ui.focused(), a.control("History"), "Tab reached History");
    key(&mut a, &mut ctl, Key::Enter);
    assert!(!a.pane, "Enter pressed it");
}

/// Arrow keys move between the keys like a grid; Tab reaches every control.
#[test]
fn arrows_move_in_the_keypad() {
    let dir = Scratch::new("arrows");
    let (mut a, mut ctl) = app(&dir.0);
    let five = a.control("5").unwrap();
    a.ui.set_focus(Some(five));
    key(&mut a, &mut ctl, Key::Right);
    assert_eq!(a.ui.focused(), a.control("6"));
    key(&mut a, &mut ctl, Key::Up);
    assert_eq!(a.ui.focused(), a.control("9"));
    key(&mut a, &mut ctl, Key::Right);
    assert_eq!(a.ui.focused(), a.control("Multiply"));
    key(&mut a, &mut ctl, Key::Down);
    key(&mut a, &mut ctl, Key::Down);
    key(&mut a, &mut ctl, Key::Down);
    assert_eq!(a.ui.focused(), a.control("Equals"));
    key(&mut a, &mut ctl, Key::Down);
    assert_eq!(a.ui.focused(), a.control("Equals"), "no wrap");
    // Tab from the start visits every named control once around.
    a.ui.set_focus(None);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..40 {
        key(&mut a, &mut ctl, Key::Tab);
        if let Some(f) = a.ui.focused() {
            seen.insert(f);
        }
    }
    let focusable = a.ui.semantics().into_iter().filter(|s| s.focusable).count();
    assert_eq!(seen.len(), focusable, "Tab reaches every control");
}

/// History: kept across sessions in a 0600 file, newest first, a click puts a result
/// into the sum, Clear empties it.
#[test]
fn history_is_kept_and_used() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("history");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "45/7=");
    typed(&mut a, &mut ctl, "2+2=");
    let file = dir.0.join("state/sash/calculator-history");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(a);
    let (mut a, mut ctl) = app(&dir.0);
    assert_eq!(a.history.entries.len(), 2, "kept across sessions");
    a.toggle_pane();
    a.set_size((610, 497));
    // The newest first; a click puts its exact result into the sum.
    click(&mut a, &mut ctl, "45 ÷ 7 = 6.428571429");
    typed(&mut a, &mut ctl, "*7=");
    assert_eq!(a.result(), "45");
    click(&mut a, &mut ctl, "2 + 2 = 4");
    assert_eq!(a.expression(), "4");
    click(&mut a, &mut ctl, "Clear history");
    assert!(a.history.entries.is_empty());
    assert!(!file.exists());
    assert_eq!(History::load(Some(file)).entries.len(), 0);
}

/// The online switch: off fetches nothing, offers no currency and deletes the kept
/// rates; on fetches once (the stand-in, never the network) and shows the bank's day;
/// offline with no cache says so; offline with a cache uses it.
#[test]
fn the_online_switch() {
    let dir = Scratch::new("online");
    let cache = dir.0.join("cache/sash/calculator");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("rates.xml"), "old").unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut a, _ctl) = app_in(&dir.0, calls.clone(), true);
    // Off at start: nothing fetched, the cache deleted, no currency.
    online(&mut a, false);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!cache.exists(), "off deletes the kept rates");
    assert!(!a.kinds().contains(&Kind::Currency));
    assert_eq!(a.rates, RatesState::Off);
    // On: one fetch, the rates and their day.
    online(&mut a, true);
    settle(&mut a);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(a.kinds().contains(&Kind::Currency));
    let RatesState::Ready(r) = &a.rates else {
        panic!("rates");
    };
    assert_eq!(r.day.short(), "Fri 6 Nov");
    assert!(cache.join("rates.xml").exists());
    a.set_mode(Mode::Convert);
    a.choose_kind(Kind::Currency);
    assert!(a.control("Convert: Currency").is_some());
    // Off again: currency goes, Convert falls back, the cache is deleted.
    online(&mut a, false);
    assert!(!cache.exists());
    assert_eq!(a.kind, Kind::Length);
    assert!(!a.kinds().contains(&Kind::Currency));
    // A new window with the setting on and the bank unreachable: no cache, it says so.
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut b, _ctl) = app_in(&dir.0, calls.clone(), false);
    online(&mut b, true);
    settle(&mut b);
    assert_eq!(b.rates, RatesState::Offline);
    // With a (stale) cache it is used.
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("rates.xml"), SAMPLE).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
    std::fs::File::options()
        .write(true)
        .open(cache.join("rates.xml"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let (mut c, _ctl) = app_in(&dir.0, calls.clone(), false);
    online(&mut c, true);
    settle(&mut c);
    assert!(
        matches!(c.rates, RatesState::Ready(_)),
        "offline uses the cache"
    );
    // An ordinary client (no settings at all) fetches nothing.
    let calls = Arc::new(AtomicUsize::new(0));
    let (d, _ctl) = app_in(&dir.0, calls.clone(), true);
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!d.kinds().contains(&Kind::Currency));
}

/// Convert: worked out as typed, the units swapped, a row chosen, the sign, units of
/// every kind from the picker, copy.
#[test]
fn convert_as_you_type() {
    let dir = Scratch::new("convert");
    let (mut a, mut ctl) = app(&dir.0);
    a.set_mode(Mode::Convert);
    a.choose_kind(Kind::Temperature);
    typed(&mut a, &mut ctl, "100");
    assert_eq!((a.row_text(0), a.row_text(1)), ("100".into(), "212".into()));
    click(&mut a, &mut ctl, "Swap units");
    assert_eq!(a.units, ["°F".to_owned(), "°C".to_owned()]);
    assert_eq!(a.row_text(1), "37.77777778");
    click(&mut a, &mut ctl, "Change sign");
    assert_eq!(a.row_text(0), "−100");
    assert_eq!(a.row_text(1), "−73.33333333");
    // The bottom row becomes the one typed into; the next digit starts again.
    click(&mut a, &mut ctl, "To: −73.33333333");
    assert_eq!(a.active, 1);
    typed(&mut a, &mut ctl, "0");
    assert_eq!(a.row_text(0), "32");
    a.choose(Choice::Kind(Kind::Length), MenuKind::Kind);
    a.choose(Choice::Unit("in".into()), MenuKind::Unit(1));
    typed(&mut a, &mut ctl, "1");
    assert_eq!(a.units[1], "in");
    a.choose(Choice::Unit("nonsense".into()), MenuKind::Unit(1));
    assert_eq!(a.units[1], "in", "only listed units");
    a.effects.clear();
    a.press(Pad::Copy);
    assert_eq!(a.effects, [Effect::Copy("39370.07874".into())]);
    // Through the window the copy goes to the runtime at once.
    click(&mut a, &mut ctl, "Copy result");
    assert!(a.effects.is_empty());
    click(&mut a, &mut ctl, "All clear");
    assert_eq!(a.row_text(0), "0");
}

/// The window asks for its mode's size: Scientific 610 wide, the History pane 233 more;
/// the mode menu chooses a mode.
#[test]
fn the_window_grows_with_its_mode() {
    let dir = Scratch::new("size");
    let (mut a, mut ctl) = app(&dir.0);
    a.effects.clear();
    a.set_mode(Mode::Scientific);
    assert_eq!(a.effects, [Effect::Resize((610, 497))]);
    a.effects.clear();
    a.set_size((610, 497));
    a.toggle_pane();
    assert_eq!(a.effects, [Effect::Resize((843, 497))]);
    a.effects.clear();
    a.set_mode(Mode::Convert);
    assert_eq!(a.effects, [Effect::Resize((377, 497))]);
    // The mode menu: a click opens it, a row chooses.
    a.set_size((377, 497));
    click(&mut a, &mut ctl, "Mode");
    assert!(a.menu.is_some(), "the menu opened");
    let surface = a.menu.as_ref().unwrap().surface;
    let (w, h) = a.menu.as_mut().unwrap().ui.natural_size();
    a.event(
        Event::Configured {
            surface,
            size: (w.max(196) as u32, h as u32),
        },
        &mut ctl,
    );
    let menu = a.menu.as_ref().unwrap();
    let (row, _) = menu.rows[0];
    let r = menu.ui.tree().get(row).unwrap().rect();
    let (x, y) = (f64::from(r.x + 4), f64::from(r.y + 4));
    for p in [
        Pointer::Motion { x, y },
        Pointer::Press { x, y },
        Pointer::Release { x, y },
    ] {
        a.event(
            Event::Input {
                surface,
                input: Input::Pointer(p),
                now: Duration::ZERO,
            },
            &mut ctl,
        );
    }
    assert!(a.menu.is_none());
    assert_eq!(a.mode, Mode::Basic);
}

/// A long result shrinks to fit; one that cannot fit keeps its last digits.
#[test]
fn long_results_shrink() {
    let dir = Scratch::new("shrink");
    let (mut a, mut ctl) = app(&dir.0);
    typed(&mut a, &mut ctl, "12=");
    assert_eq!(a.result_size(), 55.0);
    typed(&mut a, &mut ctl, "123456789*1000=");
    assert_eq!(a.result(), "123,456,789,000");
    assert!(a.result_size() < 55.0, "{}", a.result_size());
    typed(&mut a, &mut ctl, "2^100=");
    assert_eq!(a.result(), "1.2676506E30");
}

/// Scientific keys and Deg/Rad; 2nd shows the inverses.
#[test]
fn scientific_keys() {
    let dir = Scratch::new("sci");
    let (mut a, mut ctl) = app(&dir.0);
    a.set_mode(Mode::Scientific);
    a.set_size((610, 497));
    click(&mut a, &mut ctl, "Second functions");
    assert!(a.second);
    assert!(a.control("Inverse sine").is_some());
    click(&mut a, &mut ctl, "Inverse sine");
    typed(&mut a, &mut ctl, "1=");
    assert_eq!(a.result(), "90");
    click(&mut a, &mut ctl, "Angle unit: degrees");
    assert_eq!(a.angle, Angle::Rad);
    a.press(Pad::Func(Func::Asin));
    typed(&mut a, &mut ctl, "1=");
    assert_eq!(a.result(), "1.570796327");
    a.press(Pad::Clear);
    click(&mut a, &mut ctl, "Pi");
    a.press(Pad::Op(Op::Mul));
    typed(&mut a, &mut ctl, "2=");
    assert_eq!(a.result(), "6.283185307");
    click(&mut a, &mut ctl, "10 to the power of");
    typed(&mut a, &mut ctl, "3=");
    assert_eq!(a.result(), "1,000");
}

/// History past the shown entries is reached with Page Up and Page Down.
#[test]
fn page_keys_scroll_history() {
    let dir = Scratch::new("pages");
    let (mut a, mut ctl) = app(&dir.0);
    for i in 0..40u8 {
        a.history
            .add(NOW - 60 * (40 - i64::from(i)), "1+1", f64::from(i));
    }
    a.rebuild();
    a.toggle_pane();
    a.set_size((610, 497));
    assert_eq!(a.history_top(), 0);
    key(&mut a, &mut ctl, Key::PageDown);
    key(&mut a, &mut ctl, Key::PageDown);
    assert_eq!(a.history_top(), 10);
    for _ in 0..20 {
        key(&mut a, &mut ctl, Key::PageDown);
    }
    assert_eq!(a.history_top(), 39, "stops at the oldest");
    key(&mut a, &mut ctl, Key::PageUp);
    assert_eq!(a.history_top(), 34);
    // The oldest entry can be used from the keyboard: it is in the tree.
    for _ in 0..20 {
        key(&mut a, &mut ctl, Key::PageDown);
    }
    assert!(a.control("1+1 = 0").is_some());
    // Too narrow for both (a tile): History alone, the keypad hidden.
    a.set_size((377, 497));
    assert!(a.pane_alone());
    assert!(a.control("7").is_none() && a.control("History").is_some());
    a.set_size((610, 497));
    assert!(!a.pane_alone() && a.control("7").is_some());
    // Closed, the keys do nothing.
    a.toggle_pane();
    key(&mut a, &mut ctl, Key::PageUp);
    assert_eq!(a.history_top(), 39);
}

/// Convert opens on Currency once rates come (the mockup), unless a kind was chosen;
/// with no rates yet the unit pickers are disabled (an empty menu never opens).
#[test]
fn currency_first_and_no_empty_pickers() {
    let dir = Scratch::new("currency-first");
    let (mut a, _ctl) = app(&dir.0);
    a.set_mode(Mode::Convert);
    assert_eq!(a.kind, Kind::Length);
    online(&mut a, true);
    settle(&mut a);
    assert_eq!(a.kind, Kind::Currency);
    assert_eq!(a.units, ["EUR".to_owned(), "DKK".to_owned()]);
    // A chosen kind stays when rates come again.
    let dir = Scratch::new("currency-chosen");
    let (mut b, _ctl) = app(&dir.0);
    b.set_mode(Mode::Convert);
    b.choose(Choice::Kind(Kind::Weight), MenuKind::Kind);
    online(&mut b, true);
    settle(&mut b);
    assert_eq!(b.kind, Kind::Weight);
    // Offline with no cache, Currency chosen while waiting: the pickers are disabled.
    let dir = Scratch::new("currency-offline");
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut c, _ctl) = app_in(&dir.0, calls, false);
    c.set_mode(Mode::Convert);
    online(&mut c, true);
    c.choose_kind(Kind::Currency);
    c.rebuild();
    for side in ["From", "To"] {
        let node = c
            .ui
            .tree()
            .order()
            .into_iter()
            .find(|n| {
                c.ui.tree().get(*n).is_some_and(|x| {
                    x.name().is_some_and(
                        |l| matches!(l, sash_ui::Text::Own(s) if s.starts_with(&format!("{side} unit"))),
                    )
                })
            })
            .unwrap_or_else(|| panic!("the {side} unit picker"));
        assert!(c.ui.tree().is_disabled(node), "{side}: no units, disabled");
    }
}

/// A big tile and the smallest window draw without a panic (looked at by hand once:
/// tests/golden is not used for them).
#[test]
fn large_and_cramped_windows_draw() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("sizes");
    let (mut a, mut ctl) = app(&dir.0);
    fill_history(&mut a);
    mockup_sum(&mut a, &mut ctl);
    for mode in [Mode::Basic, Mode::Scientific, Mode::Convert] {
        a.set_mode(mode);
        for pane in [false, true] {
            if pane != a.pane {
                a.toggle_pane();
            }
            for size in [(1280, 1400), (377, 497)] {
                a.set_size(size);
                let (p, w, h) = render(&mut a, 1.0);
                if let Some(dir) = std::env::var_os("SASH_CALCULATOR_SIZES") {
                    let name = format!("{mode:?}-{pane}-{}x{}.png", size.0, size.1);
                    let file = std::fs::File::create(Path::new(&dir).join(name)).unwrap();
                    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                    e.set_color(png::ColorType::Rgba);
                    e.set_depth(png::BitDepth::Eight);
                    e.write_header().unwrap().write_image_data(&p).unwrap();
                }
            }
        }
    }
}

/// The bar as sash-wm gives it: its buttons at the left (none in a tile). The mode and
/// History are the Calculator's there, the rest is sash-wm's to drag; the History pane
/// goes up to the window's top beside it.
#[test]
fn the_things_in_the_bar() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("bar");
    let place = |buttons, focused| Place {
        buttons: Some(buttons),
        focused,
    };
    let (mut a, mut ctl) = app(&dir.0);
    fill_history(&mut a);
    a.set_bar(place(102, true));
    let rect = |a: &CalcApp, name: &str| {
        let n = a.control(name).unwrap_or_else(|| panic!("{name}"));
        a.ui.tree().get(n).unwrap().rect()
    };
    let (mode, history) = (rect(&a, "Mode"), rect(&a, "History"));
    assert_eq!(a.bar_items(), [mode, history]);
    assert!((mode.x - (377 - mode.right())).abs() <= 1, "{mode:?}");
    assert_eq!(history, Rect::new(344, 3, 28, 28));
    let picture = |a: &mut CalcApp, name: &str, scale: f32| {
        let (p, w, h) = render(a, scale);
        golden(&format!("calculator-bar-{name}"), &p, w, h);
    };
    picture(&mut a, "dark-x1", 1.0);
    picture(&mut a, "dark-x1.5", 1.5);
    a.set_scale(1.0);
    // With the pane the bar ends where the pane starts.
    a.toggle_pane();
    a.set_size((610, 497));
    assert_eq!(rect(&a, "Mode").x, mode.x - 1, "centred beside the pane");
    assert_eq!(rect(&a, "History").right(), 371);
    assert!(
        rect(&a, "Clear history").y < 34,
        "the pane's head is beside it"
    );
    picture(&mut a, "history-dark-x1", 1.0);
    a.set_bar(place(102, false));
    a.set_value_for_tests("appearance", "light");
    picture(&mut a, "history-behind-light-x1", 1.0);
    a.set_value_for_tests("appearance", "dark");
    // A tile has no buttons; too narrow for the pane beside it, the pane is alone.
    a.set_bar(place(0, true));
    a.set_size((377, 497));
    assert!(a.pane_alone());
    assert_eq!(rect(&a, "Clear history").y, 34 + 10);
    picture(&mut a, "tile-dark-x1", 1.0);
    a.toggle_pane();
    // The narrowest window has room for both; a smaller tile has the modes and History
    // behind the three dots.
    a.set_bar(place(102, true));
    a.set_mode(Mode::Scientific);
    a.set_size((MIN_WINDOW.0 as i32, 497));
    assert!(a.control("Mode").is_some() && a.control("History").is_some());
    a.set_size((270, 497));
    assert!(a.control("Mode").is_none() && a.control("History").is_none());
    click(&mut a, &mut ctl, "Menu");
    let menu = a.menu.as_ref().expect("the menu");
    let what: Vec<Choice> = menu.rows.iter().map(|r| r.1.clone()).collect();
    let mode = |m| Choice::Do(Control::Mode(m));
    let modes = Mode::ALL.map(mode);
    assert_eq!(what[..3], modes);
    assert_eq!(what[3], Choice::Do(Control::History));
    a.choose(what[0].clone(), MenuKind::Bar);
    assert_eq!(a.mode, Mode::Basic);
}

/// Draws the window at `w` x `h` (scale 1).
fn draw_at(ui: &mut sash_ui::Ui, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w as u32, h as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    canvas.clear();
    ui.draw(&mut canvas);
    pixels
}

/// Windows of any size (owner, 2026-12-19): nothing shows outside its parent or the
/// window; with `reach`, Tab brings every control it stops at into view.
fn check_fits(ui: &mut sash_ui::Ui, what: &str, reach: bool) {
    let issues = ui.layout_issues();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    if !reach {
        return;
    }
    let mut seen = Vec::new();
    for _ in 0..120 {
        ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let Some(f) = ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        assert!(
            ui.fully_shown(f),
            "{what}: control {} not in view: {:?}",
            seen.len(),
            ui.tree().get(f).map(|n| (n.frame(), n.clip()))
        );
    }
}

#[test]
fn every_mode_fits_any_window_size() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("fits-any");
    for (w, h) in [
        (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
        (240, 240),
        (377, 300),
        (377, 497),
        (640, 300),
        (2560, 400),
        (900, 360),
    ] {
        for mode in [Mode::Basic, Mode::Scientific, Mode::Convert] {
            let (mut a, mut ctl) = app(&dir.0);
            mockup_sum(&mut a, &mut ctl);
            a.set_mode(mode);
            a.set_size((w, h));
            check_fits(&mut a.ui, &format!("{mode:?} at {w}x{h}"), true);
        }
    }
}

/// Goldens at small sizes: the display kept and the keys scrolled under the top row
/// (looked at before keeping).
#[test]
fn small_window_goldens() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("small");
    for (w, h) in [
        (377, 300),
        (300, 400),
        (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
    ] {
        let (mut a, mut ctl) = app(&dir.0);
        mockup_sum(&mut a, &mut ctl);
        a.set_size((w, h));
        if (w, h) == (377, 300) {
            a.ui.set_scroll_offset("calculator.keys", 120);
        }
        golden(
            &format!("calculator-small-{w}x{h}-dark-x1"),
            &draw_at(&mut a.ui, w, h),
            w as u32,
            h as u32,
        );
    }
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

/// Smooth scrolling (owner, 2026-12-26): the history.
#[test]
fn the_history_glides() {
    let _one = GOLDENS.lock().unwrap();
    let dir = Scratch::new("glide");
    let make = || {
        let (mut a, _) = app(&dir.0);
        for i in 0..60u8 {
            let ago = 60 * (60 - i64::from(i)) + if i < 40 { DAY } else { 0 };
            a.history.add(NOW - ago, "1+1", f64::from(i));
        }
        a.rebuild();
        a.toggle_pane();
        a.set_size((610, 497));
        let surface = a.surface().expect("open");
        gliding::Window::new(a, surface, (610, 497))
    };
    gliding::glides_as_it_jumps("calculator", make, (500.0, 300.0), 2);
}
