// SPDX-License-Identifier: Apache-2.0

//! The Calculator's window (owner, 2026-12-15; mockup 32, docs/design.md "CALCULATOR"):
//! Basic, Scientific and Convert, chosen in the mode menu at the top, and the History
//! pane. The mode menu and the History button are in the window's bar
//! (sash_ui::window_bar). Started by sash-wm it reads the settings
//! (the theme, the glass, `calculator.online`) and asks for blur.
//!
//! Sums, results and history are the user's data: never logged or recorded. Currency
//! rates are fetched only while `calculator.online` is "on" (rates.rs).

mod build;
pub mod glyphs;

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc, time::Duration};

use sash_ui::{
    Canvas, IconLoader, Rect, Ui, UiEvent, View,
    app::{App, Ctl, Event, PopupSide, PopupSpec, SurfaceId, Transfer, WindowSpec},
    controls::Icons,
    input::{Input, Key, Modifiers},
    scroll::Go,
    theme::{Surface, Theme},
    tree::{Node, NodeId},
    window_bar::{self, HEIGHT as BAR},
};

use crate::{
    eval::{Angle, CalcError, Const, Func, Op, Post, Sum, Tok},
    history::History,
    number,
    rates::{self, Fetcher, Outcome, Rates, Worker},
    units::{self, Kind},
};

/// The window's size in each mode (docs/design.md: Basic 377 x 497; Scientific adds
/// its 220 grid and a 13 gap; the History pane adds 233).
pub const BASIC: (u32, u32) = (377, 497);
pub const SCIENTIFIC_EXTRA: u32 = 233;
pub const PANE_EXTRA: u32 = 233;
/// The smallest window (owner, 2026-12-19: apps shrink further): the keypad's four
/// columns side by side, and the display with a row of keys under the bar, the
/// rest scrolling. Basic's 377 x 497 stays the size it opens at.
pub const MIN_WINDOW: (u32, u32) = (300, 300);
const WINDOW_RADIUS: u32 = 13;
/// The rates worker's wake.
const RATES_WAKE: u64 = 1;
/// The paste's tag.
const PASTE_TAG: u64 = 1;
const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
/// Pasted text is read up to this (a number, never a document).
const MAX_PASTE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Basic,
    Scientific,
    Convert,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Basic, Mode::Scientific, Mode::Convert];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Basic => "Basic",
            Mode::Scientific => "Scientific",
            Mode::Convert => "Convert",
        }
    }

    /// Its shortcut, as the menu shows it (Ctrl+1 to Ctrl+3).
    pub fn shortcut(self) -> &'static str {
        match self {
            Mode::Basic => "Ctrl 1",
            Mode::Scientific => "Ctrl 2",
            Mode::Convert => "Ctrl 3",
        }
    }

    /// The window's width for this mode, without the History pane.
    pub fn width(self) -> u32 {
        match self {
            Mode::Scientific => BASIC.0 + SCIENTIFIC_EXTRA,
            _ => BASIC.0,
        }
    }
}

/// A key of a keypad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pad {
    Digit(char),
    Point,
    Op(Op),
    Equals,
    /// AC, or C while there is an entry or an error.
    Clear,
    Backspace,
    Paren,
    Percent,
    Second,
    Func(Func),
    Const(Const),
    Post(Post),
    /// eˣ and 10ˣ (2nd on ln and log).
    PowerOf(Const),
    Ten,
    Exponent,
    // Convert's own keys.
    Swap,
    Sign,
    Copy,
}

/// Something in the window that does something.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Pad(Pad),
    ModeMenu,
    Mode(Mode),
    /// The bar's three dots: what a narrow window has no room for.
    BarMenu,
    History,
    ClearHistory,
    Entry(usize),
    Angle,
    KindMenu,
    /// A conversion row's unit picker (0 the top row, 1 the bottom).
    UnitMenu(usize),
    /// A conversion row's value: makes it the one typed into.
    Row(usize),
}

/// The open menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Mode,
    Bar,
    Kind,
    Unit(usize),
}

/// A menu row's choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Mode(Mode),
    Kind(Kind),
    Unit(String),
    Do(Control),
}

pub struct Menu {
    pub ui: Ui,
    pub surface: SurfaceId,
    pub kind: MenuKind,
    pub rows: Vec<(NodeId, Choice)>,
}

/// What the window asks of the runtime (done in `flush`, kept for tests to read).
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Copy(String),
    Paste,
    Resize((u32, u32)),
    OpenMenu(MenuKind),
    CloseMenu,
}

/// Where the rates are.
#[derive(Clone, Debug, PartialEq)]
pub enum RatesState {
    /// `calculator.online` is not on: no currency.
    Off,
    /// Being fetched (or read from the cache).
    Waiting,
    Ready(Rates),
    /// Nothing cached and nothing fetched.
    Offline,
}

pub struct CalcApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    pub scale: f32,
    size: (i32, i32),
    pub mode: Mode,
    /// The History pane is open (Basic and Scientific).
    pub pane: bool,
    pub angle: Angle,
    /// 2nd: the scientific keys show their inverses.
    pub second: bool,
    pub sum: Sum,
    /// After "=": the sum as shown and its result (the next digit starts again).
    pub done: Option<(String, f64)>,
    /// The sum could not be worked out; the sum stays to be fixed.
    pub error: Option<CalcError>,
    /// The big number while typing: the number typed, else the sum's value so far.
    big: String,
    pub history: History,
    /// The first History entry shown (newest first).
    history_top: usize,
    /// How the list gets there when it is built next.
    history_go: Go,
    pub kind: Kind,
    /// The user chose the kind (else Currency opens first once rates are offered).
    kind_chosen: bool,
    /// The two units (codes) of the conversion: the top row's and the bottom row's.
    pub units: [String; 2],
    /// The row typed into.
    pub active: usize,
    /// What was typed into it ("" is 0; may start with "-").
    pub entry: String,
    /// The next digit starts a new entry (after choosing a row or a unit).
    fresh: bool,
    pub rates: RatesState,
    /// `calculator.online` as last read; None until the settings arrive (an ordinary
    /// client never gets them, so it fetches nothing).
    online: Option<bool>,
    worker: Option<Worker>,
    fetcher: Fetcher,
    cache: Option<PathBuf>,
    waker: Option<sash_ui::app::Waker>,
    targets: Vec<(NodeId, Control)>,
    focus_after: Option<Control>,
    pub menu: Option<Menu>,
    /// The window's bar as sash-wm gives it, what in it is the Calculator's, and what
    /// did not fit in it.
    bar: window_bar::Place,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Control>>,
    icons: Icons,
    /// The wall clock and zone (tests); None: the real ones.
    wall: Option<i64>,
    zone: Option<i32>,
    mods: Modifiers,
    pub effects: Vec<Effect>,
}

impl CalcApp {
    pub fn new(history: History) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(Node::stack().named("Calculator"), theme, Surface::Chrome);
        let (a, b) = Kind::Length.default_pair();
        let mut app = Self {
            ui,
            surface: None,
            theme,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            size: (BASIC.0 as i32, BASIC.1 as i32),
            mode: Mode::Basic,
            pane: false,
            angle: Angle::Deg,
            second: false,
            sum: Sum::new(),
            done: None,
            error: None,
            big: "0".into(),
            history,
            history_top: 0,
            history_go: Go::Keep,
            kind: Kind::Length,
            kind_chosen: false,
            units: [a.into(), b.into()],
            active: 0,
            entry: "1".into(),
            fresh: true,
            rates: RatesState::Off,
            online: None,
            worker: None,
            fetcher: std::sync::Arc::new(|| None),
            cache: None,
            waker: None,
            targets: Vec::new(),
            focus_after: None,
            menu: None,
            bar: window_bar::Place::default(),
            bar_items: Vec::new(),
            moved: Vec::new(),
            icons: Rc::new(RefCell::new(IconLoader::system())),
            wall: None,
            zone: None,
            mods: Modifiers::default(),
            effects: Vec::new(),
        };
        app.rebuild();
        app
    }

    /// Opens the window.
    pub fn start(&mut self, ctl: &mut Ctl) {
        let size = self.wanted_size();
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Calculator".into(),
            app_id: "sash-calculator".into(),
            size,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.size = (size.0 as i32, size.1 as i32);
        self.blur = ctl.has_blur();
        self.waker = Some(ctl.waker());
        self.apply_theme();
        self.rebuild();
    }

    // ---- Builders (main and tests) -------------------------------------------------

    /// How rates are fetched (main: the bank; tests: a stand-in) and where they are kept.
    pub fn with_rates(mut self, fetcher: Fetcher, cache: Option<PathBuf>) -> Self {
        self.fetcher = fetcher;
        self.cache = cache;
        self
    }

    /// A fixed wall clock and zone (tests: Today and Yesterday).
    pub fn with_wall(mut self, secs: i64, zone: i32) -> Self {
        self.wall = Some(secs);
        self.zone = Some(zone);
        self.rebuild();
        self
    }

    fn now(&self) -> i64 {
        self.wall.unwrap_or_else(sash_ui::clock::epoch_now)
    }

    fn zone_at(&self, secs: i64) -> i32 {
        self.zone
            .or_else(|| sash_ui::clock::local_offset(secs))
            .unwrap_or(0)
    }

    // ---- The size ------------------------------------------------------------------

    /// The size the window asks for in its mode (the height it has now).
    pub fn wanted_size(&self) -> (u32, u32) {
        let mut w = self.mode.width();
        if self.pane && self.mode != Mode::Convert {
            w += PANE_EXTRA;
        }
        (w, (self.size.1.max(BASIC.1 as i32)) as u32)
    }

    fn resize_for_mode(&mut self) {
        let size = self.wanted_size();
        if size.0 as i32 != self.size.0 {
            self.effects.push(Effect::Resize(size));
        }
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.rebuild();
    }

    /// The bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: window_bar::Place) {
        if self.bar != bar {
            self.bar = bar;
            self.ui.set_clear_top(bar.clear_top());
            self.rebuild();
        }
    }

    /// What in the bar is the Calculator's (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// The window's surface, once opened.
    pub fn surface(&self) -> Option<SurfaceId> {
        self.surface
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn apply_theme(&mut self) {
        let mode = match self.value("appearance") {
            "light" => sash_theme::Mode::Light,
            _ => sash_theme::Mode::Dark,
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
        }
        self.glass = self.blur && self.value("effects.glass") != "off";
        self.ui.set_glass(self.glass);
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        }
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
    }

    /// Sets a setting as sash-wm would send it, then the end of the batch (tests).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.settings_done();
    }

    fn settings_done(&mut self) {
        self.apply_theme();
        self.apply_online();
        self.rebuild();
    }

    /// `calculator.online`: on starts the worker (once); off stops it, deletes the
    /// kept rates and hides currencies.
    fn apply_online(&mut self) {
        let on = self.value("calculator.online") == "on";
        if self.online == Some(on) {
            return;
        }
        self.online = Some(on);
        if on {
            self.rates = RatesState::Waiting;
            let waker = self.waker.clone();
            self.worker = Some(Worker::start(
                self.cache.clone(),
                self.fetcher.clone(),
                move || {
                    if let Some(w) = &waker {
                        w.wake(RATES_WAKE);
                    }
                },
            ));
        } else {
            if let Some(w) = self.worker.take() {
                w.forget();
            }
            if let Some(c) = &self.cache {
                rates::forget_cache(c);
            }
            self.rates = RatesState::Off;
            if self.kind == Kind::Currency {
                self.choose_kind(Kind::Length);
            }
        }
    }

    /// Takes what the rates worker found (main: on its wake; tests: polled). True when
    /// something arrived.
    pub fn take_rates(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let replies = worker.replies();
        let Some(last) = replies.into_iter().last() else {
            return false;
        };
        self.worker = None;
        if self.online != Some(true) {
            return true;
        }
        self.rates = match last {
            Outcome::Rates(r) => RatesState::Ready(r),
            Outcome::Offline => RatesState::Offline,
        };
        // Currency is the first kind while rates are offered (mockup 32), unless the
        // user already chose another.
        if !self.kind_chosen && matches!(self.rates, RatesState::Ready(_)) {
            // Once: a kind chosen since (or this one) stays.
            self.choose_kind(Kind::Currency);
        }
        if self.kind == Kind::Currency {
            self.fix_currency_units();
        }
        self.rebuild();
        true
    }

    /// Whether currencies are offered (online on).
    pub fn currency_offered(&self) -> bool {
        self.online == Some(true)
    }

    pub fn kinds(&self) -> Vec<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|k| *k != Kind::Currency || self.currency_offered())
            .collect()
    }

    // ---- The sum -------------------------------------------------------------------

    /// What the clear key says: C while there is an entry or an error, else AC.
    pub fn clear_label(&self) -> &'static str {
        if self.done.is_none() && (self.error.is_some() || self.sum.last_number().is_some()) {
            "C"
        } else {
            "AC"
        }
    }

    /// The small line: the sum (after "=", the sum worked out and " =").
    pub fn expression(&self) -> String {
        match &self.done {
            Some((text, _)) => format!("{text} ="),
            None if self.error.is_some() => format!("{} =", self.closed_sum()),
            None => drawn(&self.sum.display()),
        }
    }

    /// The sum as worked out: its open parentheses closed.
    fn closed_sum(&self) -> String {
        let mut text = self.sum.display();
        text.push_str(&")".repeat(self.sum.open()));
        drawn(&text)
    }

    /// The big line: the result, the error, or the number being typed.
    pub fn result(&self) -> String {
        if let Some(e) = self.error {
            return e.message().into();
        }
        match &self.done {
            Some((_, v)) => number::show(*v),
            None => self.big.clone(),
        }
    }

    fn after_change(&mut self) {
        self.error = None;
        self.big = match self.sum.last_number() {
            Some(n) => number::group_typed(n),
            None if self.sum.is_empty() => "0".into(),
            None => match self.sum.eval(self.angle) {
                Ok(v) => number::show(v),
                Err(_) => self.big.clone(),
            },
        };
    }

    /// Continue from a result: the next operator works on it.
    fn continue_from_result(&mut self) {
        if let Some((_, v)) = self.done.take() {
            self.sum = Sum::new();
            self.sum.put_value(v);
        }
    }

    /// Starts over after a result (a digit, a constant, a function).
    fn start_over(&mut self) {
        if self.done.take().is_some() {
            self.sum = Sum::new();
        }
    }

    pub fn press(&mut self, pad: Pad) {
        if self.mode == Mode::Convert {
            self.convert_press(pad);
            return;
        }
        match pad {
            Pad::Digit(c) => {
                self.start_over();
                self.sum.digit(c);
            }
            Pad::Point => {
                self.start_over();
                self.sum.digit('.');
            }
            Pad::Op(op) => {
                self.continue_from_result();
                self.sum.op(op);
            }
            Pad::Equals => {
                self.equals();
                return;
            }
            Pad::Clear => {
                self.clear();
                return;
            }
            Pad::Backspace => {
                if self.done.take().is_some() {
                    // Backspace after a result edits the sum that gave it.
                } else {
                    self.sum.backspace();
                }
            }
            Pad::Paren => {
                self.start_over();
                self.sum.paren();
            }
            Pad::Percent => {
                self.continue_from_result();
                self.sum.push(Tok::Post(Post::Percent));
            }
            Pad::Second => {
                self.second = !self.second;
                self.rebuild();
                return;
            }
            Pad::Func(f) => {
                self.start_over();
                self.sum.push(Tok::Func(f));
            }
            Pad::Const(c) => {
                self.start_over();
                self.sum.push(Tok::Const(c));
            }
            Pad::Post(p) => {
                self.continue_from_result();
                self.sum.push(Tok::Post(p));
            }
            Pad::PowerOf(c) => {
                self.start_over();
                self.sum.power_of(Tok::Const(c));
            }
            Pad::Ten => {
                self.start_over();
                self.sum.power_of(Tok::Num("10".into()));
            }
            Pad::Exponent => {
                self.sum.exponent();
            }
            Pad::Swap | Pad::Sign | Pad::Copy => {}
        }
        self.after_change();
        self.rebuild();
    }

    fn equals(&mut self) {
        if self.done.is_some() || self.sum.is_empty() {
            return;
        }
        match self.sum.eval(self.angle) {
            Ok(v) => {
                let text = self.closed_sum();
                let now = self.now();
                self.history.add(now, &text, v);
                self.history_top = 0;
                self.history_go = Go::Jump;
                self.done = Some((text, v));
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.rebuild();
    }

    fn clear(&mut self) {
        if self.clear_label() == "C" {
            if self.error.take().is_none() {
                self.sum.clear_entry();
                self.after_change();
            }
        } else {
            self.sum = Sum::new();
            self.done = None;
            self.error = None;
            self.big = "0".into();
        }
        self.rebuild();
    }

    /// A History entry's result goes into the sum (as one number).
    pub fn use_entry(&mut self, i: usize) {
        let Some(e) = self.history.entries.len().checked_sub(i + 1) else {
            return;
        };
        let v = self.history.entries[e].result;
        if self.done.take().is_some() || self.error.is_some() {
            self.sum = Sum::new();
        }
        self.sum.put_value(v);
        self.after_change();
        self.rebuild();
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_top = 0;
        self.history_go = Go::Jump;
        self.focus_after = Some(Control::History);
        self.rebuild();
    }

    /// The text to copy: the result, the number being typed, or the conversion.
    pub fn copy_text(&self) -> Option<String> {
        if self.mode == Mode::Convert {
            return self.converted(1 - self.active).map(number::plain);
        }
        if self.error.is_some() {
            return None;
        }
        Some(match &self.done {
            Some((_, v)) => number::plain(*v),
            None => match self.sum.last_number() {
                Some(n) => n.to_owned(),
                None => number::plain(self.sum.eval(self.angle).ok()?),
            },
        })
    }

    /// Pasted text: a number goes in, anything else is ignored.
    pub fn paste_text(&mut self, text: &str) {
        let text: String = text.chars().take(MAX_PASTE + 1).collect();
        if text.len() > MAX_PASTE {
            return;
        }
        let Some(v) = number::parse_pasted(&text) else {
            return;
        };
        if self.mode == Mode::Convert {
            self.active_entry(number::plain(v));
            return;
        }
        if self.done.take().is_some() || self.error.is_some() {
            self.sum = Sum::new();
        }
        self.sum.put_value(v);
        self.after_change();
        self.rebuild();
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        self.mode = mode;
        self.second = false;
        if mode == Mode::Convert && self.kind == Kind::Currency {
            self.fix_currency_units();
        }
        self.resize_for_mode();
        self.rebuild();
    }

    pub fn toggle_pane(&mut self) {
        if self.mode == Mode::Convert {
            return;
        }
        self.pane = !self.pane;
        self.resize_for_mode();
        self.focus_after = Some(Control::History);
        self.rebuild();
    }

    pub fn toggle_angle(&mut self) {
        self.angle = match self.angle {
            Angle::Deg => Angle::Rad,
            Angle::Rad => Angle::Deg,
        };
        if self.done.is_none() {
            self.after_change();
        }
        self.rebuild();
    }

    // ---- Convert -------------------------------------------------------------------

    pub fn choose_kind(&mut self, kind: Kind) {
        self.kind_chosen = true;
        self.kind = kind;
        let (a, b) = kind.default_pair();
        self.units = [a.into(), b.into()];
        self.active = 0;
        self.entry = "1".into();
        self.fresh = true;
        if kind == Kind::Currency {
            self.fix_currency_units();
        }
        self.rebuild();
    }

    /// Currency units the rates do not have become the euro and the first other one.
    fn fix_currency_units(&mut self) {
        let RatesState::Ready(r) = &self.rates else {
            return;
        };
        let codes = r.codes();
        for (i, fallback) in [(0, "EUR"), (1, "DKK")] {
            if !codes.contains(&self.units[i].as_str()) {
                self.units[i] = if codes.contains(&fallback) {
                    fallback.into()
                } else {
                    codes.get(i).copied().unwrap_or("EUR").into()
                };
            }
        }
    }

    pub fn choose_unit(&mut self, row: usize, code: &str) {
        if row > 1 {
            return;
        }
        let valid = match self.kind {
            Kind::Currency => self.currency_codes().iter().any(|c| c == code),
            k => units::find(k, code).is_some(),
        };
        if valid {
            self.units[row] = code.to_owned();
            self.fresh = true;
        }
        self.focus_after = Some(Control::UnitMenu(row));
        self.rebuild();
    }

    pub fn currency_codes(&self) -> Vec<String> {
        match &self.rates {
            RatesState::Ready(r) => r.codes().into_iter().map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    }

    /// The units shown in a unit menu: (code, name).
    pub fn unit_choices(&self) -> Vec<(String, String)> {
        match self.kind {
            Kind::Currency => self
                .currency_codes()
                .into_iter()
                .map(|c| {
                    let n = rates::name(&c).to_owned();
                    (c, n)
                })
                .collect(),
            k => k
                .units()
                .iter()
                .map(|u| (u.code.to_owned(), u.name.to_owned()))
                .collect(),
        }
    }

    pub fn unit_name(&self, code: &str) -> String {
        match self.kind {
            Kind::Currency => rates::name(code).to_owned(),
            k => units::find(k, code)
                .map(|u| u.name.to_owned())
                .unwrap_or_default(),
        }
    }

    fn entry_value(&self) -> f64 {
        match self.entry.as_str() {
            "" | "-" => 0.0,
            e => e.parse().unwrap_or(0.0),
        }
    }

    /// A row's value: the typed one, or the other converted.
    pub fn converted(&self, row: usize) -> Option<f64> {
        if row == self.active {
            return Some(self.entry_value());
        }
        let rates = match &self.rates {
            RatesState::Ready(r) => Some(r),
            _ => None,
        };
        let v = units::convert(
            self.kind,
            &self.units[self.active],
            &self.units[row],
            self.entry_value(),
            rates,
        )?;
        Some(if self.kind == Kind::Currency {
            // Money to the cent (PROPOSAL).
            (v * 100.0).round() / 100.0
        } else {
            v
        })
    }

    /// A row's value as shown.
    pub fn row_text(&self, row: usize) -> String {
        if row == self.active {
            let (sign, digits) = match self.entry.strip_prefix('-') {
                Some(d) => ("−", d),
                None => ("", self.entry.as_str()),
            };
            let digits = if digits.is_empty() { "0" } else { digits };
            return format!("{sign}{}", number::group_typed(digits));
        }
        match self.converted(row) {
            Some(v) => number::show(v),
            None => "—".into(),
        }
    }

    fn active_entry(&mut self, text: String) {
        self.entry = text;
        self.fresh = false;
        self.rebuild();
    }

    pub fn select_row(&mut self, row: usize) {
        if row > 1 || row == self.active {
            return;
        }
        let v = self.converted(row).unwrap_or(0.0);
        self.active = row;
        self.entry = number::plain(v);
        self.fresh = true;
        self.focus_after = Some(Control::Row(row));
        self.rebuild();
    }

    fn convert_press(&mut self, pad: Pad) {
        let digits = |e: &str| e.chars().filter(char::is_ascii_digit).count();
        match pad {
            Pad::Digit(c) => {
                if self.fresh {
                    self.entry.clear();
                    self.fresh = false;
                }
                let neg = self.entry.starts_with('-');
                let body = self.entry.trim_start_matches('-');
                if body == "0" {
                    self.entry = if neg { "-".into() } else { String::new() };
                }
                if digits(&self.entry) < crate::eval::MAX_DIGITS {
                    self.entry.push(c);
                }
            }
            Pad::Point => {
                if self.fresh {
                    self.entry.clear();
                    self.fresh = false;
                }
                if !self.entry.contains('.') {
                    if self.entry.trim_start_matches('-').is_empty() {
                        self.entry.push('0');
                    }
                    self.entry.push('.');
                }
            }
            Pad::Backspace => {
                self.fresh = false;
                self.entry.pop();
                if self.entry == "-" {
                    self.entry.clear();
                }
            }
            Pad::Clear => {
                self.entry.clear();
                self.fresh = false;
            }
            Pad::Sign => {
                self.fresh = false;
                if let Some(rest) = self.entry.strip_prefix('-') {
                    self.entry = rest.to_owned();
                } else {
                    self.entry.insert(0, '-');
                }
            }
            Pad::Swap => {
                self.units.swap(0, 1);
                self.focus_after = Some(Control::Pad(Pad::Swap));
            }
            Pad::Copy => {
                if let Some(t) = self.copy_text() {
                    self.effects.push(Effect::Copy(t));
                }
                return;
            }
            _ => return,
        }
        self.rebuild();
    }

    // ---- Keys ----------------------------------------------------------------------

    /// Whether Enter means "=": not while a control other than a key was reached with the
    /// keyboard (then Enter presses it). The focus a mouse click leaves behind does not
    /// count: after a click on History, Enter still works the sum out.
    fn enter_is_equals(&self) -> bool {
        if !self.ui.focus_visible() {
            return true;
        }
        match self.ui.focused().and_then(|f| self.control_of(f)) {
            None => true,
            Some(Control::Pad(_)) => true,
            Some(_) => false,
        }
    }

    /// Keys the window answers itself: digits, operators, Enter and "=", Backspace,
    /// Escape (AC), Delete (C), parentheses, Ctrl+1 to 3, Ctrl+C, Ctrl+V and Ctrl+H.
    /// True when the key was used.
    pub fn key(&mut self, input: &Input) -> bool {
        match input {
            Input::Text(t) => {
                let mut used = false;
                for c in t.chars().take(MAX_PASTE) {
                    used |= self.typed(c);
                }
                used
            }
            Input::Key(Key::Enter) if self.enter_is_equals() => {
                self.press(Pad::Equals);
                true
            }
            Input::Key(Key::Backspace) => {
                self.press(Pad::Backspace);
                true
            }
            Input::Key(Key::Delete) => {
                if self.mode == Mode::Convert {
                    self.press(Pad::Clear);
                } else if self.clear_label() == "C" {
                    self.clear();
                }
                true
            }
            Input::Key(k @ (Key::PageUp | Key::PageDown))
                if self.pane && self.mode != Mode::Convert =>
            {
                self.scroll_history(if *k == Key::PageDown { 5 } else { -5 });
                true
            }
            Input::Key(Key::Escape) => {
                if self.mode == Mode::Convert {
                    self.press(Pad::Clear);
                } else {
                    self.sum = Sum::new();
                    self.done = None;
                    self.error = None;
                    self.big = "0".into();
                    self.rebuild();
                }
                true
            }
            Input::Shortcut(c) => match c {
                '1' | '2' | '3' => {
                    let mode = Mode::ALL[(*c as u8 - b'1') as usize];
                    self.focus_after = None;
                    self.set_mode(mode);
                    true
                }
                'c' => {
                    if let Some(t) = self.copy_text() {
                        self.effects.push(Effect::Copy(t));
                    }
                    true
                }
                'v' => {
                    self.effects.push(Effect::Paste);
                    true
                }
                'h' if self.mode != Mode::Convert => {
                    self.toggle_pane();
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// One typed character.
    fn typed(&mut self, c: char) -> bool {
        let pad = match c {
            '0'..='9' => Pad::Digit(c),
            '.' | ',' => Pad::Point,
            '+' => Pad::Op(Op::Add),
            '-' | '−' => {
                if self.mode == Mode::Convert {
                    Pad::Sign
                } else {
                    Pad::Op(Op::Sub)
                }
            }
            '*' | 'x' | 'X' | '×' => Pad::Op(Op::Mul),
            '/' | '÷' => Pad::Op(Op::Div),
            '^' => Pad::Op(Op::Pow),
            '%' => Pad::Percent,
            '=' => Pad::Equals,
            '!' => Pad::Post(Post::Factorial),
            '(' | ')' if self.mode != Mode::Convert => {
                self.start_over();
                let ok = if c == '(' {
                    self.sum.push(Tok::Open)
                } else {
                    self.sum.push(Tok::Close)
                };
                if ok {
                    self.after_change();
                    self.rebuild();
                }
                return true;
            }
            _ => return false,
        };
        if self.mode == Mode::Convert
            && !matches!(pad, Pad::Digit(_) | Pad::Point | Pad::Sign | Pad::Equals)
        {
            return false;
        }
        if self.mode == Mode::Convert && pad == Pad::Equals {
            return true;
        }
        self.press(pad);
        true
    }

    // ---- Controls ------------------------------------------------------------------

    fn control_of(&self, node: NodeId) -> Option<Control> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    fn node_of(&self, control: &Control) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| t == control)
            .map(|(n, _)| *n)
    }

    /// A control by its accessible name (tests).
    pub fn control(&self, name: &str) -> Option<NodeId> {
        self.ui
            .semantics()
            .into_iter()
            .find(|s| {
                s.name.is_some_and(|n| match n {
                    sash_ui::Text::Own(o) => o == name,
                    sash_ui::Text::Client(_) => false,
                })
            })
            .map(|s| s.id)
    }

    pub fn rebuild(&mut self) {
        self.ui.begin_batch();
        let bar = self.rebuild_now();
        self.ui.end_batch();
        // The menus are popups of their own: nothing covers the bar.
        self.bar_items = bar.items(&self.ui, self.bar, false);
    }

    pub fn react(&mut self) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(control) = self.control_of(node) else {
                        continue;
                    };
                    self.focus_after = Some(control.clone());
                    self.activate(control);
                }
                UiEvent::Scroll(dy) if self.pane && self.mode != Mode::Convert => {
                    let notch = sash_ui::input::WHEEL_NOTCH as i32;
                    if !self.ui.follow_rows(build::ENTRIES, dy, notch) {
                        let by = self.ui.wheel_rows(dy);
                        self.scroll_history(by as isize);
                    }
                }
                _ => {}
            }
        }
        self.settle_history();
    }

    /// Moves the History list by `by` entries (the wheel one, Page Up and Down five).
    pub fn scroll_history(&mut self, by: isize) {
        self.ui.roll_rows(build::ENTRIES, by);
        self.settle_history();
    }

    /// `history_top` follows what scrolled: the entries that came to show are built,
    /// and the group over them is said.
    fn settle_history(&mut self) {
        let Some(top) = self.ui.row_at_top(build::ENTRIES) else {
            return;
        };
        let moved = top != self.history_top;
        self.history_top = top;
        if moved || self.ui.rows_stale(build::ENTRIES) {
            self.rebuild();
            self.ui.point_again();
        }
    }

    /// The first History entry shown (0: the newest).
    pub fn history_top(&self) -> usize {
        self.history_top
    }

    pub fn activate(&mut self, control: Control) {
        match control {
            Control::Pad(p) => self.press(p),
            Control::ModeMenu => self.effects.push(Effect::OpenMenu(MenuKind::Mode)),
            Control::BarMenu => self.effects.push(Effect::OpenMenu(MenuKind::Bar)),
            Control::Mode(m) => {
                self.focus_after = Some(Control::ModeMenu);
                self.set_mode(m);
            }
            Control::KindMenu => self.effects.push(Effect::OpenMenu(MenuKind::Kind)),
            Control::UnitMenu(r) => self.effects.push(Effect::OpenMenu(MenuKind::Unit(r))),
            Control::History => self.toggle_pane(),
            Control::ClearHistory => self.clear_history(),
            Control::Entry(i) => self.use_entry(i),
            Control::Angle => self.toggle_angle(),
            Control::Row(r) => self.select_row(r),
        }
    }

    /// A menu's choice.
    pub fn choose(&mut self, choice: Choice, menu: MenuKind) {
        match choice {
            Choice::Mode(m) => self.activate(Control::Mode(m)),
            Choice::Do(control) => self.activate(control),
            Choice::Kind(k) => {
                self.focus_after = Some(Control::KindMenu);
                self.choose_kind(k);
            }
            Choice::Unit(code) => {
                if let MenuKind::Unit(r) = menu {
                    self.choose_unit(r, &code);
                }
            }
        }
    }

    /// Arrow keys between the keys of a keypad (a grid): true when one moved.
    fn arrow(&mut self, key: Key) -> bool {
        let Some(focused) = self.ui.focused() else {
            return false;
        };
        let Some(Control::Pad(_)) = self.control_of(focused) else {
            return false;
        };
        let Some(r) = self.ui.tree().get(focused).map(|n| n.rect()) else {
            return false;
        };
        let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
        let mut best: Option<(i64, NodeId)> = None;
        for (node, control) in &self.targets {
            if !matches!(control, Control::Pad(_)) || *node == focused {
                continue;
            }
            let Some(o) = self.ui.tree().get(*node).map(|n| n.rect()) else {
                continue;
            };
            let (ox, oy) = (o.x + o.w / 2, o.y + o.h / 2);
            let (dx, dy) = (i64::from(ox - cx), i64::from(oy - cy));
            let ahead = match key {
                Key::Left => dx < 0 && dy.abs() < i64::from(r.h / 2),
                Key::Right => dx > 0 && dy.abs() < i64::from(r.h / 2),
                Key::Up => dy < 0 && dx.abs() <= i64::from(r.w),
                Key::Down => dy > 0 && dx.abs() <= i64::from(r.w),
                _ => false,
            };
            if !ahead {
                continue;
            }
            let d = dx * dx + dy * dy * 4;
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, *node));
            }
        }
        match best {
            Some((_, node)) => {
                self.ui.set_focus(Some(node));
                true
            }
            None => false,
        }
    }

    fn logical(&self, r: Rect) -> Rect {
        let s = self.scale.max(0.1);
        Rect::new(
            (r.x as f32 / s) as i32,
            (r.y as f32 / s) as i32,
            (r.w as f32 / s) as i32,
            (r.h as f32 / s) as i32,
        )
    }

    // ---- The runtime ---------------------------------------------------------------

    fn open_menu(&mut self, kind: MenuKind, ctl: &mut Ctl) {
        self.close_menu(ctl);
        let Some(surface) = self.surface else {
            return;
        };
        let anchor_control = match kind {
            MenuKind::Mode => Control::ModeMenu,
            MenuKind::Bar => Control::BarMenu,
            MenuKind::Kind => Control::KindMenu,
            MenuKind::Unit(r) => Control::UnitMenu(r),
        };
        let Some(anchor) = self
            .node_of(&anchor_control)
            .and_then(|n| self.ui.tree().get(n).map(|n| n.rect()))
            .map(|r| self.logical(r))
        else {
            return;
        };
        if matches!(kind, MenuKind::Unit(_)) && self.unit_choices().is_empty() {
            return;
        }
        let mut menu = self.build_menu(kind);
        let (w, h) = menu.ui.natural_size();
        let w = build::MENU_WIDTH.max(w);
        menu.ui.set_panel(build::MENU_RADIUS);
        menu.surface = ctl.create_popup(PopupSpec {
            parent: surface,
            anchor,
            side: PopupSide::Below,
            gap: match kind {
                // As the menus of the other apps' bars, 4 under the bar.
                MenuKind::Mode | MenuKind::Bar => BAR + 4 - anchor.bottom(),
                _ => 5,
            },
            size: (w as u32, h.max(1) as u32),
        });
        self.menu = Some(menu);
        // The bar's button shows that its menu is open.
        self.rebuild();
    }

    fn close_menu(&mut self, ctl: &mut Ctl) {
        if let Some(menu) = self.menu.take() {
            ctl.destroy(menu.surface);
            self.rebuild();
        }
    }

    fn menu_event(&mut self, input: Input, now: Duration, ctl: &mut Ctl) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        let damage = View::input(&mut menu.ui, input, now);
        for rect in damage.rects() {
            ctl.damage(menu.surface, *rect);
        }
        let mut chosen = None;
        let mut close = false;
        for event in menu.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    chosen = menu
                        .rows
                        .iter()
                        .find(|(n, _)| *n == node)
                        .map(|(_, c)| c.clone());
                }
                UiEvent::Escape => close = true,
                _ => {}
            }
        }
        let kind = menu.kind;
        if chosen.is_some() || close {
            self.close_menu(ctl);
        }
        if let Some(c) = chosen {
            self.choose(c, kind);
        }
        self.flush(ctl);
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        for effect in std::mem::take(&mut self.effects) {
            match effect {
                Effect::Copy(text) => {
                    let bytes = text.into_bytes();
                    ctl.set_clipboard(Transfer {
                        data: TEXT_MIMES
                            .iter()
                            .map(|m| ((*m).to_owned(), bytes.clone()))
                            .collect(),
                    });
                }
                Effect::Paste => ctl.paste(PASTE_TAG, &TEXT_MIMES),
                Effect::Resize(size) => {
                    if let Some(s) = self.surface {
                        ctl.request_window_size(s, size);
                    }
                }
                Effect::OpenMenu(kind) => self.open_menu(kind, ctl),
                Effect::CloseMenu => self.close_menu(ctl),
            }
        }
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
    }

    fn apply_blur(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.surface else {
            return;
        };
        if !ctl.has_blur() {
            return;
        }
        // sash_blur_v1 is in logical pixels.
        let (w, h) = self.size;
        let region = self.glass.then(|| (Rect::new(0, 0, w, h), WINDOW_RADIUS));
        ctl.set_blur(surface, region);
    }
}

impl App for CalcApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if let Some(menu) = &mut self.menu
            && menu.surface == surface
        {
            menu.ui.draw(canvas);
            return;
        }
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                if let Some(menu) = &mut self.menu
                    && menu.surface == surface
                {
                    View::configure(&mut menu.ui, size);
                    return;
                }
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                View::configure(&mut self.ui, size);
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
                self.flush(ctl);
            }
            Event::WindowLook { surface, look } if Some(surface) == self.surface => {
                self.set_bar(window_bar::Place::of(&look));
                self.flush(ctl);
            }
            Event::Closed { surface } => {
                if self.menu.as_ref().is_some_and(|m| m.surface == surface) {
                    self.menu = None;
                    self.rebuild();
                    self.flush(ctl);
                } else if Some(surface) == self.surface {
                    if let Some(w) = self.worker.take() {
                        drop(w);
                    }
                    ctl.quit();
                }
            }
            Event::Input {
                surface,
                input,
                now,
            } => {
                if self.menu.as_ref().is_some_and(|m| m.surface == surface) {
                    self.menu_event(input, now, ctl);
                    return;
                }
                if Some(surface) != self.surface {
                    return;
                }
                if let Input::Modifiers(m) = &input {
                    self.mods = *m;
                }
                let moved = match &input {
                    Input::Key(k @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                        self.arrow(*k)
                    }
                    _ => false,
                };
                if moved || self.key(&input) {
                    self.flush(ctl);
                    return;
                }
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.react();
                self.flush(ctl);
            }
            Event::Woken { tag: RATES_WAKE } => {
                self.take_rates();
                self.flush(ctl);
            }
            Event::Pasted {
                tag: PASTE_TAG,
                data,
            } => {
                if let Some(d) = data
                    && d.bytes.len() <= MAX_PASTE
                    && let Ok(text) = std::str::from_utf8(&d.bytes)
                {
                    self.paste_text(text);
                }
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.settings_done();
                if glass != self.glass {
                    self.apply_blur(ctl);
                }
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            _ => {}
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        if let Some(menu) = &mut self.menu
            && menu.surface == surface
        {
            for rect in View::frame(&mut menu.ui, now).rects() {
                ctl.damage(surface, *rect);
            }
            return;
        }
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
        self.settle_history();
        for rect in self.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// A sum as drawn: the signs the bundled fonts do not have written another way (the
/// inverse functions as asin, acos and atan, "⁻¹" as "^−1", the cube root as "³√").
pub fn drawn(text: &str) -> String {
    text.replace("sin⁻¹", "asin")
        .replace("cos⁻¹", "acos")
        .replace("tan⁻¹", "atan")
        .replace("⁻¹", "^−1")
        .replace('∛', "³√")
}

/// The app as main.rs starts it: the history in the state folder, the bank's rates
/// kept in the cache folder.
pub fn system() -> CalcApp {
    let history = History::load(crate::history::session_path());
    CalcApp::new(history).with_rates(
        std::sync::Arc::new(rates::fetch_from_bank),
        rates::session_cache(),
    )
}
