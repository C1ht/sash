// SPDX-License-Identifier: Apache-2.0

//! Calendar's window (owner, 2026-12-22: designs 66 and 67; docs/design.md "CALENDAR"):
//! its things in the window's bar (new event, the views, search, the menu; design 89), the
//! sidebar (a small month, the calendars) and the page.
//!
//! This file holds the state, what a press or a key does, and moving by dragging. What
//! things look like is in `frame` (the bar, sidebar and heading), `hours` (Day and
//! Week), `month` (Month and Year), `lists` (Schedule, Search, Your calendars, the first
//! start), `cards` (what opens over the page) and `parts` (what they are made of).
//!
//! - What lies over the page is a stack (`over`): only the last takes input; Escape or
//!   a press beside it closes it.
//! - Every change goes through `store` and can be undone (the note at the bottom, or
//!   Ctrl+Z).
//! - Calendars by link are fetched by `link`'s thread, started with the first of them:
//!   when one is added, when Calendar opens (a copy older than an hour) and with Sync
//!   now. How the last fetch went is kept here, not in the files.
//! - The page is built again after every change; the keyboard's place is found again by
//!   what a control does (`Target`), never by its node.

mod cards;
mod frame;
mod hours;
mod lists;
mod month;
mod parts;

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc, time::Duration};

use sash_text::ClientText;
use sash_theme::CalendarColor;
use sash_ui::{
    Canvas, IconLoader, Input, Key, Modifiers, Node, NodeId, Pointer, Rect, Size, Surface, Text,
    Theme, Ui, UiEvent,
    app::{App, Ctl, Event, SurfaceId, Waker, WindowSpec},
    controls::Icons,
    sidebar::{Sidebar, SidebarMode},
    tree::{Align, FieldEdit, Paint},
    window_bar::{self, HEIGHT as BAR},
};

use crate::{
    date::{Date, Here, Wall},
    link::{self, Fetcher, Trouble},
    phrase,
    repeat::{Freq, Rule, Until},
    store::{
        Draft, Key as EventKey, MAX_NOTES, Occurrence, Refused, Source, Store, Which, nth_weekday,
    },
};

pub const WINDOW: (u32, u32) = (1500, 978);
pub const MIN_WINDOW: (u32, u32) = (420, 300);
const WINDOW_RADIUS: u32 = 13;
const SIDEBAR: i32 = 233;
/// The page's least width beside the sidebar: a week of three days (design 67's narrow
/// window, 720 wide, has no sidebar).
const PAGE_MIN: i32 = 528;
/// The day view's details beside it.
const PANE: i32 = 400;
/// Hours, days and months scroll under these.
const HOURS: &str = "calendar.hours";
const PAGE: &str = "calendar.page";
const SIDE: &str = "calendar.side";
/// Dragging starts after this far, and the edge that changes an event's end is this
/// deep.
const DRAG: f64 = 5.0;
const EDGE: i32 = 8;
/// Near the hours' edge a drag scrolls them, by this much a motion.
const SCROLL_NEAR: i32 = 21;
const SCROLL_STEP: i32 = 13;
/// The calendars that are in no way fetched.
const HERE: &str = "On this computer";
/// How long a new event is, and the step things move by (minutes).
const LENGTH: i64 = 60;
const STEP: i64 = 15;
const NOTE_SHOWN: Duration = Duration::from_secs(8);
/// Timers: the minute, and the note's end. Wakes: a write failed, a link answered.
const MINUTE_TAG: u64 = 1;
const NOTE_TAG: u64 = 2;
const FAILED_WAKE: u64 = 1;
const LINK_WAKE: u64 = 2;
/// Events found and shown of a search, each way.
const FOUND: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Day,
    Week,
    Month,
    Schedule,
    Year,
    Search,
    Calendars,
}

impl View {
    /// The ones in the bar, as Ctrl+1 to Ctrl+4 (Year: Ctrl+5).
    const SHOWN: [View; 4] = [View::Day, View::Week, View::Month, View::Schedule];

    fn name(self) -> &'static str {
        match self {
            View::Day => "Day",
            View::Week => "Week",
            View::Month => "Month",
            View::Schedule => "Schedule",
            View::Year => "Year",
            View::Search => "Search",
            View::Calendars => "Your calendars",
        }
    }
}

/// What a control does (and how it is found again after the page is built again).
#[derive(Clone, PartialEq)]
enum Target {
    /// The three dots in the bar.
    Menu,
    Sidebar,
    New,
    View(View),
    Search,
    OpenSearch,
    Step(i32),
    Today,
    Year,
    MiniStep(i32),
    Mini(Date),
    Shown(Rc<str>),
    Calendars,
    AddCalendar,
    /// The ways to add one.
    AddEmpty,
    AddLink,
    AddHolidays,
    SyncNow,
    StartEmpty,
    EditCalendar(Rc<str>),
    Day(Date),
    More(Date),
    Month(Date),
    /// An event, on the page's day it is drawn from.
    Event(EventKey, Date),
    /// Where a new event would be.
    Preview,
    // Details and the menu on an event.
    Edit,
    Delete,
    Open,
    Copy,
    MoveTo(Rc<str>),
    Close,
    // The new event and the editor.
    Line,
    Name,
    Place,
    Notes,
    AllDay,
    Pick(PickFor),
    List(ListOf),
    MoreOptions,
    Save,
    // The day picker.
    PickStep(i32),
    PickDay(Date),
    PickToday,
    PickMonday,
    // A list's row.
    Row(usize),
    // The repeat editor.
    OnDay(u8),
    RepeatDone,
    // One day or all.
    This,
    All,
    // A calendar's editor.
    CalendarName,
    Address,
    Color(CalendarColor),
    NewEventsHere,
    RemoveCalendar,
    CalendarDone,
    Undo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickFor {
    Start,
    End,
    Until,
    Copy,
}

/// The lists that open under a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListOf {
    Views,
    Calendar,
    StartTime,
    EndTime,
    Repeat,
    Interval,
    Unit,
    OnKind,
    Until,
}

/// What lies over the page, and the control it opened from.
struct Over {
    from: Target,
    what: What,
}

enum What {
    Details(EventKey),
    /// Everything on a day.
    DayList(Date),
    /// A new event or a change to one.
    Editor,
    Repeat(Rule),
    /// The month the picker shows.
    Pick(PickFor, Date),
    List(ListOf),
    /// The app's menu, or the views where the bar has one button for them.
    BarMenu(BarMenu),
    /// The menu on an event, where it was asked for (None: at the event).
    Menu(EventKey, Option<(i32, i32)>),
    Which(Change),
    /// The ways to add a calendar.
    Add,
    Calendar(CalendarEdit),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarMenu {
    App,
    Views,
}

/// A change to a repeating event that waits for "this one" or "all".
enum Change {
    Edit(Box<(Occurrence, Draft)>),
    Delete(EventKey),
}

/// The new event or the change being made.
struct Editing {
    /// The event it changes.
    was: Option<Occurrence>,
    /// All its fields, not only the line.
    full: bool,
    line: String,
    draft: Draft,
    /// What the line does not say.
    base: Draft,
    /// Chosen by hand: the line no longer changes them.
    day_picked: bool,
    time_picked: bool,
}

struct CalendarEdit {
    id: Option<Rc<str>>,
    kind: Kind,
    /// A link's address as typed, and what is wrong with it.
    address: String,
    wrong: Option<&'static str>,
    name: String,
    color: CalendarColor,
    default: bool,
}

/// What a calendar's editor is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Here,
    Link,
    Holidays,
}

/// How a link's last fetch goes, when it did not simply end well.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sync {
    Now,
    Failed(Trouble),
}

/// The note at the bottom after a change.
struct Note {
    text: &'static str,
    undo: bool,
}

/// What the pointer holds.
enum Grab {
    /// Seconds from the event's start to where it is held.
    Move(Occurrence, i64),
    End(Occurrence),
    /// A new event from here.
    New(Place),
}

struct Drag {
    grab: Grab,
    from: (f64, f64),
    /// It moved far enough to be a drag.
    active: bool,
    start: Wall,
    end: Wall,
    all_day: bool,
}

/// A place on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Time(Wall),
    Day(Date),
}

/// What of the page the pointer finds days and times in.
enum Area {
    /// Days side by side, an hour this high.
    Hours {
        node: NodeId,
        days: Vec<Date>,
        hour: i32,
    },
    /// Days side by side with no times.
    Days { node: NodeId, days: Vec<Date> },
}

/// A day as sash-wm passes it on: YYYY-MM-DD.
fn parse_day(value: &str) -> Option<Date> {
    let mut parts = value.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    Date::new(year, month, parts.next()?.parse().ok()?)
}

pub struct CalendarApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    loader: Icons,
    theme: Theme,
    /// The day the clock panel asked for, until the values are all here.
    asked_day: Option<Date>,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    scale: f32,
    size: (i32, i32),
    /// Where the window's bar is, what in it is Calendar's, and what did not fit.
    bar: window_bar::Place,
    /// The bar has room for the search field all the time.
    search_docked: bool,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Target>>,
    /// Seconds since 1970, fixed (tests).
    clock: Option<i64>,
    store: Store,
    /// Links that are being fetched, or could not be.
    syncs: HashMap<Rc<str>, Sync>,
    /// Starts the thread that fetches (None: nothing is ever fetched, as in tests).
    waker: Option<Waker>,
    fetcher: Option<Fetcher>,
    view: View,
    /// Where Search and Your calendars go back to.
    before: View,
    /// The day the page is about.
    day: Date,
    /// The month the small month shows (its first day).
    mini: Date,
    search: String,
    sidebar: Sidebar,
    over: Vec<Over>,
    editing: Option<Editing>,
    /// The day view's event shown beside it.
    selected: Option<EventKey>,
    note: Option<Note>,
    /// Which note its timer is for.
    notes: u64,
    drag: Option<Drag>,
    modifiers: Modifiers,
    /// Where the pointer asked for a menu.
    menu_at: Option<(i32, i32)>,
    // The page as last built.
    targets: Vec<(NodeId, Target)>,
    areas: Vec<Area>,
    fields: Vec<(NodeId, Target)>,
    focus_after: Option<Target>,
    /// The hours scroll to this minute after the next build (the schedule to today).
    reveal: Option<i64>,
    /// The schedule's today, or the first day after it.
    today_at: Option<NodeId>,
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> sash_ui::Insets {
    sash_ui::Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn fill(node: Node) -> Node {
    node.width(Size::Flex(1)).height(Size::Flex(1))
}

/// The user's text as it is drawn.
fn client(text: &str) -> Text {
    Text::Client(ClientText::from(text))
}

/// To the nearest step down.
fn snapped(wall: Wall) -> Wall {
    wall.date().at(wall.minute() / STEP * STEP)
}

impl CalendarApp {
    /// The calendars in `folder` (None: in memory only), on the clock of `here`, at the
    /// time `clock` (None: now).
    pub fn new(folder: Option<PathBuf>, here: Here, clock: Option<i64>) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(Node::stack().named("Calendar"), theme, Surface::Chrome);
        let store = Store::open(folder, here);
        let today = store
            .here
            .clock
            .read(clock.unwrap_or_else(sash_ui::clock::epoch_now))
            .date();
        let mut app = Self {
            ui,
            surface: None,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            asked_day: None,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            bar: window_bar::Place::default(),
            search_docked: true,
            bar_items: Vec::new(),
            moved: Vec::new(),
            clock,
            store,
            syncs: HashMap::new(),
            waker: None,
            fetcher: None,
            view: View::Week,
            before: View::Week,
            day: today,
            mini: today.month_start(),
            search: String::new(),
            sidebar: Sidebar::new(),
            over: Vec::new(),
            editing: None,
            selected: None,
            note: None,
            notes: 0,
            drag: None,
            modifiers: Modifiers::default(),
            menu_at: None,
            targets: Vec::new(),
            areas: Vec::new(),
            fields: Vec::new(),
            focus_after: None,
            reveal: Some(480),
            today_at: None,
        };
        app.ui.resize(app.size.0, app.size.1);
        app.rebuild();
        app
    }

    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Calendar".into(),
            app_id: "sash-calendar".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.blur = ctl.has_blur();
        let waker = ctl.waker();
        self.store.on_failure(move || waker.wake(FAILED_WAKE));
        self.waker = Some(ctl.waker());
        self.sync(false);
        self.apply_theme();
        self.tick(ctl);
        self.rebuild();
    }

    // ---- For tests -----------------------------------------------------------------

    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn day(&self) -> Date {
        self.day
    }

    pub fn show(&mut self, view: View, day: Date) {
        self.go(view, day);
        self.rebuild();
    }

    /// Another time (tests: a minute later, the next day).
    pub fn set_clock(&mut self, clock: i64) {
        self.clock = Some(clock);
        self.rebuild();
    }

    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    /// Sets a setting as sash-wm would send it, then its "done".
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.value_arrived(key.to_owned(), value.to_owned());
        self.apply_theme();
        self.go_asked();
        self.rebuild();
    }

    pub fn shown_for_tests(&self) -> (View, Date) {
        (self.view, self.day)
    }

    /// A value sash-wm sent.
    fn value_arrived(&mut self, key: String, value: String) {
        // The clock panel asked for this day (relayed by sash-wm, never kept).
        if key == "calendar.day" {
            self.asked_day = parse_day(&value);
        } else {
            self.values.insert(key, value);
        }
    }

    /// Goes to the day the clock panel asked for, if it did.
    fn go_asked(&mut self) {
        if let Some(day) = self.asked_day.take() {
            self.go(View::Day, day);
        }
    }

    /// Input as the window gets it, without a compositor.
    pub fn input_for_tests(&mut self, input: Input) {
        if !self.intercept(&input) {
            sash_ui::View::input(&mut self.ui, input, Duration::ZERO);
            self.react();
        }
    }

    /// The links that wait for an answer (none is fetched without a compositor).
    pub fn waiting(&self) -> Vec<Rc<str>> {
        let now = |(id, s): (&Rc<str>, &Sync)| (*s == Sync::Now).then(|| id.clone());
        self.syncs.iter().filter_map(now).collect()
    }

    /// An answer as the thread would bring it.
    pub fn answer_for_tests(&mut self, reply: link::Reply) {
        self.synced(reply);
        self.rebuild();
    }

    /// Whether something lies over the page.
    pub fn is_covered(&self) -> bool {
        !self.over.is_empty()
    }

    /// A control by its accessible name, one that takes input first.
    pub fn control(&self, name: &str) -> Option<NodeId> {
        let named: Vec<NodeId> = self
            .ui
            .semantics()
            .into_iter()
            .filter(|s| {
                s.name.is_some_and(|n| match n {
                    Text::Own(o) => o == name,
                    Text::Client(c) => *c == ClientText::from(name),
                })
            })
            .map(|s| s.id)
            .collect();
        let live = named
            .iter()
            .rev()
            .find(|n| self.ui.tree().is_focusable(**n));
        live.or(named.first()).copied()
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn apply_theme(&mut self) {
        let mode = if self.value("appearance") == "light" {
            sash_theme::Mode::Light
        } else {
            sash_theme::Mode::Dark
        };
        let accent = sash_theme::Accent::from_key(self.value("accent")).unwrap_or_default();
        let theme = Theme::with(mode, accent);
        if theme != self.theme {
            self.theme = theme;
            self.ui.set_theme(theme);
        }
        self.glass = self.blur && self.value("effects.glass") != "off";
        self.ui.set_glass(self.glass);
        sash_ui::clock::set_24_hour(self.value("clock.24_hour") != "off");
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

    fn apply_blur(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface
            && ctl.has_blur()
        {
            let (w, h) = self.size;
            let region = self.glass.then(|| (Rect::new(0, 0, w, h), WINDOW_RADIUS));
            ctl.set_blur(surface, region);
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

    /// What in the bar is Calendar's (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    // ---- Time ----------------------------------------------------------------------

    fn utc(&self) -> i64 {
        self.clock.unwrap_or_else(sash_ui::clock::epoch_now)
    }

    fn now(&self) -> Wall {
        self.store.here.clock.read(self.utc())
    }

    fn today(&self) -> Date {
        self.now().date()
    }

    /// Wakes at the next minute (the line for now, "Started 2 minutes ago").
    fn tick(&self, ctl: &mut Ctl) {
        let left = 60 - self.utc().rem_euclid(60);
        ctl.timer(MINUTE_TAG, Duration::from_secs(left as u64));
    }

    // ---- Room ----------------------------------------------------------------------

    fn page_width(&self) -> i32 {
        let side = if self.sidebar.docked() {
            SIDEBAR + 1
        } else {
            0
        };
        (self.size.0 - side).max(1)
    }

    /// The day view shows an event beside it instead of over it.
    fn has_pane(&self) -> bool {
        self.view == View::Day && self.page_width() - PANE > 377
    }

    /// The days the week view shows: the week, or in a narrow window three days around
    /// the day.
    fn week(&self) -> Vec<Date> {
        let (first, n) = if self.page_width() < PAGE_MIN + SIDEBAR {
            (self.day.plus(-1), 3)
        } else {
            (self.day.monday(), 7)
        };
        (0..n).map(|i| first.plus(i)).collect()
    }

    // ---- Building ------------------------------------------------------------------

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// The control that does `target`: one that takes input first, the last added
    /// first; an event also where another day of it is drawn.
    fn node_of(&self, target: &Target) -> Option<NodeId> {
        let find = |same: &dyn Fn(&Target) -> bool, live: bool| {
            self.targets
                .iter()
                .rev()
                .find(|(n, t)| same(t) && (!live || self.ui.tree().is_focusable(*n)))
                .map(|(n, _)| *n)
        };
        let exact = |t: &Target| t == target;
        find(&exact, true)
            .or_else(|| find(&exact, false))
            .or_else(|| {
                let Target::Event(key, _) = target else {
                    return None;
                };
                find(&|t| matches!(t, Target::Event(k, _) if k == key), false)
            })
    }

    fn add(&mut self, parent: NodeId, target: Target, node: Node) -> NodeId {
        let id = self.ui.add(parent, node);
        self.targets.push((id, target));
        id
    }

    /// A text field; its caret is kept when the page is built again.
    fn add_field(&mut self, parent: NodeId, target: Target, node: Node, text: &str) -> NodeId {
        let id = self.add(parent, target.clone(), node);
        self.ui.set_field_text(id, text);
        self.fields.push((id, target));
        id
    }

    pub fn rebuild(&mut self) {
        let focused = self.ui.focused().and_then(|f| self.target(f));
        let edits: Vec<(Target, FieldEdit)> = std::mem::take(&mut self.fields)
            .into_iter()
            .filter_map(|(n, t)| Some((t, self.ui.field_edit(n)?)))
            .collect();
        self.targets.clear();
        self.areas.clear();
        self.today_at = None;
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        let root = self.ui.root();
        self.ui.begin_batch();
        let old = self.ui.tree().get(root).map(|n| n.children().to_vec());
        for c in old.unwrap_or_default() {
            self.ui.remove(c);
        }
        let main = self.ui.add(root, fill(Node::column()));
        let bar = self.build_bar(main);
        self.build_main(main);
        // Laid out now: what lies over the page is placed by what it opened from.
        self.ui.end_batch();
        let covered = !self.over.is_empty() || self.sidebar.mode() == SidebarMode::Over;
        self.bar_items = bar.items(&self.ui, self.bar, covered);
        if let Some(minute) = self.reveal {
            let hour = self.areas.iter().find_map(|a| match a {
                Area::Hours { hour, .. } => Some(*hour),
                Area::Days { .. } => None,
            });
            if let Some(hour) = hour {
                self.ui
                    .set_scroll_offset(HOURS, (minute as i32 * hour / 60 - hour / 5).max(0));
                self.reveal = None;
            }
            let tree = self.ui.tree();
            let at = self.today_at.and_then(|n| tree.get(n));
            let top = at.and_then(|n| tree.get(n.parent()?));
            if let (Some(at), Some(top)) = (at, top) {
                let to = at.frame().y - top.rect().y;
                self.ui.set_scroll_offset(PAGE, to);
                self.reveal = None;
            }
        }
        // What is made or changed is in sight.
        if self.editing.is_some()
            && let Some(n) = self.held_node()
        {
            self.ui.scroll_into_view(n);
        }
        let mut under = main;
        for i in 0..self.over.len() {
            self.ui.begin_batch();
            self.ui.set_inert(under, true);
            let layer = self.ui.add(root, fill(Node::stack()).align(Align::Start));
            self.build_over(layer, i);
            self.ui.end_batch();
            under = layer;
        }
        if self.note.is_some() && self.over.is_empty() {
            self.ui.begin_batch();
            let layer = self.ui.add(root, fill(Node::stack()).align(Align::Start));
            self.build_note(layer);
            self.ui.end_batch();
        }
        for (target, edit) in edits {
            if let Some((n, _)) = self.fields.iter().find(|(_, t)| *t == target) {
                self.ui.set_field_edit(*n, edit);
            }
        }
        // Setting the fields' text is no typing.
        let events = self.ui.take_events();
        debug_assert!(
            events.iter().all(|e| matches!(e, UiEvent::TextChanged(_))),
            "a press was lost in building the page"
        );
        if let Some(t) = self.focus_after.take().or(focused) {
            // What was in the bar may be behind the three dots now.
            let menu = || self.node_of(&Target::Menu).filter(|_| self.over.is_empty());
            self.ui.refocus(self.node_of(&t).or_else(menu));
        }
    }

    /// Where the event being made or changed is drawn.
    fn held_node(&self) -> Option<NodeId> {
        let e = self.editing.as_ref()?;
        self.node_of(&match &e.was {
            Some(was) => Target::Event(was.key.clone(), e.draft.start.date()),
            None => Target::Preview,
        })
    }

    fn build_main(&mut self, main: NodeId) {
        let area = self.ui.add(main, fill(Node::stack()).align(Align::Start));
        let body = self.ui.add(area, fill(Node::row()));
        if self.sidebar.docked() {
            self.build_sidebar(body);
            self.ui.add(body, parts::vline());
        }
        let page = self.ui.add(
            body,
            fill(Node::column())
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        if self.store.calendars.is_empty() {
            self.build_first_start(page);
        } else {
            match self.view {
                View::Day | View::Week => self.build_hours(page),
                View::Month => self.build_month(page),
                View::Year => self.build_year(page),
                View::Schedule => self.build_schedule(page),
                View::Search => self.build_search(page),
                View::Calendars => self.build_calendars(page),
            }
        }
        if self.sidebar.mode() == SidebarMode::Over {
            self.ui.set_inert(body, true);
            let over = self.ui.add(
                area,
                Node::row()
                    .width(Size::Fixed(SIDEBAR + 1))
                    .height(Size::Flex(1))
                    .fill(Paint::Popover)
                    .radius(0.0),
            );
            self.build_sidebar(over);
            self.ui.add(over, parts::vline());
        }
    }

    // ---- Going places --------------------------------------------------------------

    fn go(&mut self, view: View, day: Date) {
        if !matches!(self.view, View::Search | View::Calendars) {
            self.before = self.view;
        }
        if view != View::Search {
            self.search.clear();
        }
        let hours = |v| matches!(v, View::Day | View::Week);
        if (hours(view) && view != self.view) || view == View::Schedule {
            self.reveal = Some(480);
        }
        if view != View::Day {
            self.selected = None;
        }
        self.view = view;
        self.day = day;
        self.mini = day.month_start();
    }

    fn step(&mut self, by: i32) {
        let day = match self.view {
            View::Day => self.day.plus(i64::from(by)),
            View::Week => self.day.plus(i64::from(by) * self.week().len() as i64),
            View::Month | View::Schedule => self.day.month_start().plus_months(by),
            View::Year => self.day.plus_months(12 * by),
            View::Search | View::Calendars => return,
        };
        // The month today is in opens on today.
        let today = self.today();
        let same_month = day.month_start() == today.month_start();
        let day = if matches!(self.view, View::Month | View::Schedule) && same_month {
            today
        } else {
            day
        };
        self.selected = None;
        self.go(self.view, day);
    }

    fn go_today(&mut self) {
        let view = match self.view {
            View::Search | View::Calendars => self.before,
            v => v,
        };
        let today = self.today();
        self.go(view, today);
        if matches!(view, View::Day | View::Week) {
            self.reveal =
                Some((self.now().minute() - 120).clamp(0, 480.max(self.now().minute() - 120)));
        }
    }

    fn toggle_sidebar(&mut self) {
        let inside = self
            .ui
            .focused()
            .and_then(|f| self.target(f))
            .is_some_and(|t| {
                matches!(
                    t,
                    Target::Mini(_)
                        | Target::MiniStep(_)
                        | Target::Shown(_)
                        | Target::Calendars
                        | Target::AddCalendar
                )
            });
        self.sidebar.toggle();
        if self.sidebar.mode() == SidebarMode::Over {
            self.focus_after = Some(Target::Mini(self.day));
        } else if inside {
            self.focus_after = Some(Target::Sidebar);
        }
        self.rebuild();
    }

    // ---- Over the page -------------------------------------------------------------

    fn open(&mut self, from: Target, what: What, focus: Target) {
        self.sidebar.close_over();
        self.over.push(Over { from, what });
        self.focus_after = Some(focus);
    }

    /// Closes the last thing over the page; the keyboard goes back to what opened it.
    fn close(&mut self) {
        if let Some(over) = self.over.pop() {
            if matches!(over.what, What::Editor) {
                self.editing = None;
            }
            self.focus_after = Some(over.from);
        }
        self.rebuild();
    }

    fn close_all(&mut self) {
        self.editing = None;
        if let Some(first) = self.over.drain(..).next() {
            self.focus_after = Some(first.from);
        }
    }

    /// The event the last thing over the page, or the pane, is about.
    fn about(&self) -> Option<EventKey> {
        match self.over.last().map(|o| &o.what) {
            Some(What::Details(k) | What::Menu(k, _)) => Some(k.clone()),
            Some(_) => None,
            None => self.selected.clone(),
        }
    }

    /// A menu under the bar; the keyboard starts at its first row.
    fn open_bar_menu(&mut self, which: BarMenu) {
        let (from, first) = match which {
            BarMenu::App => (Target::Menu, self.bar_menu(which)),
            BarMenu::Views => (Target::List(ListOf::Views), self.bar_menu(which)),
        };
        let first = first.into_iter().find_map(|e| match e {
            window_bar::Entry::Row(r) if !r.disabled => Some(r.action),
            _ => None,
        });
        if let Some(first) = first {
            self.open(from, What::BarMenu(which), first);
        }
    }

    fn show_event(&mut self, key: EventKey, from: Target) {
        if self.over.is_empty() && self.has_pane() {
            self.focus_after = Some(from);
            self.selected = Some(key);
        } else {
            let focus = if self.store.can_change(&key) {
                Target::Edit
            } else {
                Target::Close
            };
            self.open(from, What::Details(key), focus);
        }
    }

    fn say(&mut self, text: &'static str, undo: bool) {
        self.note = Some(Note { text, undo });
        self.notes += 1;
    }

    fn refused(&mut self, why: Refused) {
        self.say(
            match why {
                Refused::Full => "There is no room for more here",
                Refused::Gone => "That is not there any more",
            },
            false,
        );
    }

    // ---- Making and changing events --------------------------------------------------

    /// Opens the new event's line for `start` to `end`.
    fn new_event(&mut self, start: Wall, end: Wall, all_day: bool, from: Target) {
        let Some(calendar) = self.store.default_calendar().map(|c| c.id.clone()) else {
            // Nowhere to put it: a calendar first.
            return self.new_calendar(Kind::Here, from);
        };
        let base = Draft {
            calendar,
            name: String::new(),
            place: String::new(),
            notes: String::new(),
            all_day,
            start,
            end,
            rule: None,
        };
        self.editing = Some(Editing {
            was: None,
            full: false,
            line: String::new(),
            draft: base.clone(),
            base,
            day_picked: false,
            time_picked: false,
        });
        self.open(from, What::Editor, Target::Line);
    }

    /// The New event button and Ctrl+N: the next whole hour today, else 09:00 on the
    /// day the page is about.
    fn new_event_somewhere(&mut self) {
        let now = self.now();
        let shows_today = match self.view {
            View::Day => self.day == now.date(),
            View::Week => self.week().contains(&now.date()),
            View::Month | View::Schedule => self.day.month_start() == now.date().month_start(),
            _ => true,
        };
        let start = if shows_today {
            now.date().at((now.minute() / 60 + 1) * 60)
        } else {
            self.day.at(540)
        };
        self.new_event(start, start.plus(LENGTH), false, Target::New);
    }

    /// Reads the line again.
    fn understand(&mut self) {
        let today = self.today();
        let Some(e) = &mut self.editing else { return };
        let p = phrase::read(&e.line, today);
        let day = if e.day_picked { None } else { p.day };
        e.draft.name = p.name;
        e.draft.rule = p.rule.or_else(|| e.base.rule.clone());
        if e.time_picked {
            if let Some(day) = day {
                let by = day.days() - e.draft.start.date().days();
                e.draft.start = e.draft.start.plus(by * 1440);
                e.draft.end = e.draft.end.plus(by * 1440);
            }
            return;
        }
        let day = day.unwrap_or(if e.day_picked {
            e.draft.start.date()
        } else {
            e.base.start.date()
        });
        let timed = p.start.is_some() || p.length.is_some();
        e.draft.all_day = p.all_day || (e.base.all_day && !timed);
        if e.draft.all_day {
            let days = if e.base.all_day {
                e.base.end.since(e.base.start)
            } else {
                1440
            };
            e.draft.start = day.at(0);
            e.draft.end = day.at(0).plus(days);
            return;
        }
        let (minute, length) = if e.base.all_day {
            (540, LENGTH)
        } else {
            (e.base.start.minute(), e.base.end.since(e.base.start))
        };
        e.draft.start = day.at(p.start.unwrap_or(minute));
        let length = p
            .length
            .unwrap_or(if p.start.is_some() { LENGTH } else { length });
        e.draft.end = e.draft.start.plus(length);
    }

    /// The page goes to the day of the event being made or changed.
    fn follow(&mut self) {
        let day = self.editing.as_ref().map(|e| e.draft.start.date());
        if let Some(day) = day.filter(|d| !self.shows(*d)) {
            self.go(self.view, day);
        }
    }

    /// Opens every field of an event.
    fn edit_event(&mut self, key: &EventKey) {
        if self.is_read_only(key) {
            return;
        }
        let Some(was) = self.store.occurrence(key) else {
            self.close_all();
            return self.refused(Refused::Gone);
        };
        let draft = self.store.draft(&was);
        let day = was.start.date();
        // Over the event itself, not over its details or menu.
        while matches!(
            self.over.last().map(|o| &o.what),
            Some(What::Details(_) | What::Menu(..))
        ) {
            self.over.pop();
        }
        self.editing = Some(Editing {
            was: Some(was),
            full: true,
            line: String::new(),
            base: draft.clone(),
            draft,
            day_picked: true,
            time_picked: true,
        });
        self.open(Target::Event(key.clone(), day), What::Editor, Target::Name);
    }

    fn save(&mut self) {
        let now = self.utc();
        let Some(e) = &self.editing else { return };
        let mut draft = e.draft.clone();
        if draft.name.trim().is_empty() {
            draft.name = "New event".into();
        }
        match e.was.clone() {
            None => match self.store.add(&draft, now) {
                Ok(key) => {
                    self.close_all();
                    self.focus_after = Some(Target::Event(key, draft.start.date()));
                    self.say("Event added", true);
                }
                Err(why) => self.refused(why),
            },
            Some(was) => {
                if draft == self.store.draft(&was) {
                    self.close_all();
                } else {
                    self.change(was, draft);
                }
            }
        }
    }

    /// Makes a change, asking first which days of a repeating event it is for. A new
    /// repeat is always for all of them.
    fn change(&mut self, was: Occurrence, draft: Draft) {
        let old = self.store.draft(&was);
        if self.store.asks_which(&was.key) {
            if draft.rule != old.rule {
                return self.change_now(&was, &draft, Which::All);
            }
            let from = Target::Event(was.key.clone(), was.start.date());
            let what = What::Which(Change::Edit(Box::new((was, draft))));
            return self.open(from, what, Target::This);
        }
        self.change_now(&was, &draft, Which::This);
    }

    fn change_now(&mut self, was: &Occurrence, draft: &Draft, which: Which) {
        let now = self.utc();
        match self.store.edit(was, draft, which, now) {
            Ok(key) => {
                self.close_all();
                if self.selected.as_ref() == Some(&was.key) {
                    self.selected = Some(key.clone());
                }
                self.focus_after = Some(Target::Event(key, draft.start.date()));
                let moved = draft.start != was.start || draft.end != was.end;
                self.say(
                    if moved {
                        "Event moved"
                    } else {
                        "Event changed"
                    },
                    true,
                );
            }
            Err(why) => {
                self.close_all();
                self.refused(why);
            }
        }
    }

    /// An event of a calendar that is only read: nothing changes it.
    fn is_read_only(&self, key: &EventKey) -> bool {
        self.store
            .calendar(&key.calendar)
            .is_some_and(|c| !c.writable())
    }

    fn delete(&mut self, key: EventKey) {
        if self.is_read_only(&key) {
            return;
        }
        if self.store.asks_which(&key) {
            let day = self
                .store
                .occurrence(&key)
                .map_or(self.day, |o| o.start.date());
            let from = Target::Event(key.clone(), day);
            let what = What::Which(Change::Delete(key));
            return self.open(from, what, Target::This);
        }
        self.delete_now(&key, Which::All);
    }

    fn delete_now(&mut self, key: &EventKey, which: Which) {
        let done = self.store.remove(key, which);
        self.close_all();
        self.selected = None;
        match done {
            Ok(()) => {
                self.focus_after = Some(Target::Undo);
                self.say("Event deleted", true);
            }
            Err(why) => self.refused(why),
        }
    }

    fn copy_to(&mut self, key: &EventKey, day: Date) {
        let Some(was) = self.store.occurrence(key) else {
            self.close_all();
            return self.refused(Refused::Gone);
        };
        let mut draft = self.store.draft(&was);
        let by = day.days() - was.start.date().days();
        draft.start = was.start.plus(by * 1440);
        draft.end = was.end.plus(by * 1440);
        draft.rule = None;
        let now = self.utc();
        match self.store.add(&draft, now) {
            Ok(key) => {
                self.close_all();
                self.focus_after = Some(Target::Event(key, day));
                self.say("Event copied", true);
            }
            Err(why) => self.refused(why),
        }
    }

    /// Moves the focused event or its end with the keyboard.
    fn nudge(&mut self, key: EventKey, k: Key, end: bool) {
        if self.is_read_only(&key) {
            return;
        }
        let Some(was) = self.store.occurrence(&key) else {
            return;
        };
        let timed = matches!(self.view, View::Day | View::Week) && !was.is_bar();
        let by = match (k, timed) {
            (Key::Up, true) => -STEP,
            (Key::Down, true) => STEP,
            (Key::Up, false) => -7 * 1440,
            (Key::Down, false) => 7 * 1440,
            (Key::Left, _) => -1440,
            (Key::Right, _) => 1440,
            _ => return,
        };
        let mut draft = self.store.draft(&was);
        if end {
            // An end at least a step (a day) after the start.
            let least = if was.all_day { 1440 } else { STEP };
            draft.end = draft.end.plus(by);
            if draft.end < draft.start.plus(least) {
                return;
            }
        } else {
            draft.start = draft.start.plus(by);
            draft.end = draft.end.plus(by);
        }
        // The page follows it.
        let day = draft.start.date();
        if !self.shows(day) {
            self.go(self.view, day);
        }
        self.change(was, draft);
        self.rebuild();
    }

    /// Whether the page shows `day`.
    fn shows(&self, day: Date) -> bool {
        match self.view {
            View::Day => day == self.day,
            View::Week => self.week().contains(&day),
            View::Month => {
                let first = self.day.month_start().monday();
                (first..=first.plus(41)).contains(&day)
            }
            View::Schedule => self.day.month_start() == day.month_start(),
            _ => true,
        }
    }

    // ---- Calendars -------------------------------------------------------------------

    fn edit_calendar(&mut self, id: &str, from: Target) {
        let Some(c) = self.store.calendar(id) else {
            return self.refused(Refused::Gone);
        };
        let edit = CalendarEdit {
            kind: match &c.source {
                Source::Here => Kind::Here,
                Source::Link(_) => Kind::Link,
                Source::Holidays => Kind::Holidays,
            },
            address: c.link().map(|l| l.address.clone()).unwrap_or_default(),
            wrong: None,
            name: c.name.clone(),
            color: c.color,
            default: self.store.default_calendar().is_some_and(|d| d.id == c.id),
            id: Some(c.id.clone()),
        };
        self.open(from, What::Calendar(edit), Target::CalendarName);
    }

    fn new_calendar(&mut self, kind: Kind, from: Target) {
        let edit = CalendarEdit {
            id: None,
            kind,
            address: String::new(),
            wrong: None,
            name: String::new(),
            color: self.store.next_color(),
            default: false,
        };
        let focus = if kind == Kind::Link {
            Target::Address
        } else {
            Target::CalendarName
        };
        self.open(from, What::Calendar(edit), focus);
    }

    /// The address of the link being edited, when it can be followed; else the card
    /// says why.
    fn checked_address(&mut self) -> Option<String> {
        let edit = self.calendar_mut()?;
        let (typed, own) = (edit.address.clone(), edit.id.clone());
        let wrong = match link::address(&typed) {
            Err(bad) => bad.words(),
            Ok(address) => {
                let taken = self.store.calendars.iter().any(|c| {
                    Some(&c.id) != own.as_ref() && c.link().is_some_and(|l| l.address == address)
                });
                if !taken {
                    return Some(address);
                }
                "You follow that calendar already"
            }
        };
        if let Some(edit) = self.calendar_mut() {
            edit.wrong = Some(wrong);
        }
        self.focus_after = Some(Target::Address);
        None
    }

    fn save_link(&mut self) {
        let Some(address) = self.checked_address() else {
            return;
        };
        let Some(edit) = self.calendar_mut() else {
            return;
        };
        let (id, name, color) = (edit.id.clone(), edit.name.clone(), edit.color);
        let new = id.is_none();
        let mut ask = new;
        let done = match id {
            None => self.store.add_link(&address, &name, color),
            Some(id) => {
                let c = self.store.calendar(&id);
                let same = c.is_some_and(|c| c.name == name.trim() && c.color == color);
                let moved = c.and_then(|c| c.link()).map(|l| &l.address) != Some(&address);
                let mut done = Ok(());
                if !same {
                    done = self.store.rename_calendar(&id, &name, color);
                }
                if moved && done.is_ok() {
                    ask = true;
                    done = self.store.change_address(&id, &address);
                }
                done.map(|()| id)
            }
        };
        self.close();
        match done {
            Ok(id) => {
                if ask {
                    self.syncs.remove(&id);
                    self.sync(false);
                }
                if new {
                    // Where it says how the first fetch goes.
                    self.go(View::Calendars, self.day);
                    self.focus_after = Some(Target::EditCalendar(id));
                    self.say("Calendar added", true);
                }
            }
            Err(why) => self.refused(why),
        }
    }

    // ---- Links -----------------------------------------------------------------------

    /// Fetches the links whose copy is old (or all of them) but those on their way.
    fn sync(&mut self, all: bool) {
        for request in self.store.due(self.utc(), all) {
            let id: Rc<str> = request.id.as_str().into();
            if self.syncs.get(&id) == Some(&Sync::Now) {
                continue;
            }
            let mut sent = true;
            if let Some(waker) = &self.waker {
                let fetcher = self.fetcher.get_or_insert_with(|| {
                    let waker = waker.clone();
                    Fetcher::start(link::Config::real(), move || waker.wake(LINK_WAKE))
                });
                sent = fetcher.send(request);
            }
            let how = if sent {
                Sync::Now
            } else {
                Sync::Failed(Trouble::Offline)
            };
            self.syncs.insert(id, how);
        }
    }

    fn synced(&mut self, reply: link::Reply) {
        let id: Rc<str> = reply.id.as_str().into();
        let now = self.utc();
        match self.store.synced(reply, now) {
            Some(Ok(())) => {
                self.syncs.remove(&id);
            }
            Some(Err(why)) => {
                self.syncs.insert(id, Sync::Failed(why));
            }
            // Removed meanwhile, or another address is on its way.
            None => {
                if self.store.calendar(&id).is_none() {
                    self.syncs.remove(&id);
                }
            }
        }
    }

    fn save_calendar(&mut self) {
        let Some(Over {
            what: What::Calendar(edit),
            ..
        }) = self.over.last()
        else {
            return;
        };
        if edit.kind == Kind::Link {
            return self.save_link();
        }
        let (name, color, default) = (edit.name.clone(), edit.color, edit.default);
        let done = match edit.id.clone() {
            None => {
                let name = if name.trim().is_empty() {
                    "Personal"
                } else {
                    &name
                };
                self.store.add_calendar(name, color)
            }
            Some(id) => {
                let same = self
                    .store
                    .calendar(&id)
                    .is_some_and(|c| c.name == name.trim() && c.color == color);
                if same {
                    Ok(id)
                } else {
                    self.store.rename_calendar(&id, &name, color).map(|()| id)
                }
            }
        };
        let done = done.and_then(|id| {
            let is = self.store.default_calendar().is_some_and(|d| d.id == id);
            if default && !is {
                self.store.use_calendar(&id)?;
            }
            Ok(())
        });
        self.close();
        if let Err(why) = done {
            self.refused(why);
        }
    }

    // ---- Pressing ------------------------------------------------------------------

    fn press(&mut self, target: Target) {
        // Chosen in the sidebar while it shows over the page: it closes, unless more
        // than one thing is chosen there.
        if !matches!(
            target,
            Target::Sidebar | Target::Shown(_) | Target::MiniStep(_)
        ) {
            self.sidebar.close_over();
        }
        // A row of a menu under the bar: the menu goes first.
        let mut from = target.clone();
        if matches!(self.over.last(), Some(o) if matches!(o.what, What::BarMenu(_)))
            && let Some(menu) = self.over.pop()
        {
            from = menu.from;
            self.focus_after = Some(from.clone());
        }
        match target {
            Target::Menu => self.open_bar_menu(BarMenu::App),
            Target::List(ListOf::Views) => self.open_bar_menu(BarMenu::Views),
            Target::Sidebar => return self.toggle_sidebar(),
            Target::New => self.new_event_somewhere(),
            Target::View(v) => {
                self.over.clear();
                self.go(v, self.day);
            }
            Target::Search => {}
            // Again: back to where the search began.
            Target::OpenSearch if self.view == View::Search => self.go(self.before, self.day),
            Target::OpenSearch => {
                self.go(View::Search, self.day);
                self.focus_after = Some(Target::Search);
            }
            Target::Step(by) => self.step(by),
            Target::Today => self.go_today(),
            Target::Year => self.go(View::Year, self.day),
            Target::MiniStep(by) => self.mini = self.mini.plus_months(by),
            Target::Mini(day) => {
                let view = match self.view {
                    View::Year | View::Search | View::Calendars => View::Day,
                    v => v,
                };
                self.go(view, day);
            }
            Target::Shown(id) => {
                let shown = self.store.calendar(&id).is_some_and(|c| c.shown);
                if let Err(why) = self.store.show_calendar(&id, !shown) {
                    self.refused(why);
                }
            }
            Target::Calendars => self.go(View::Calendars, self.day),
            Target::AddCalendar => self.open(from, What::Add, Target::AddEmpty),
            Target::AddEmpty | Target::AddLink => {
                self.over.pop();
                let kind = if target == Target::AddLink {
                    Kind::Link
                } else {
                    Kind::Here
                };
                self.new_calendar(kind, Target::AddCalendar);
            }
            Target::AddHolidays => {
                self.over.pop();
                match self.store.add_holidays() {
                    Ok(_) => self.say("Danish holidays added", true),
                    Err(why) => self.refused(why),
                }
                self.focus_after = Some(Target::AddCalendar);
            }
            Target::SyncNow => self.sync(true),
            Target::StartEmpty => {
                let color = self.store.next_color();
                if let Err(why) = self.store.add_calendar("Personal", color) {
                    self.refused(why);
                }
                self.focus_after = Some(Target::New);
            }
            Target::EditCalendar(id) => self.edit_calendar(&id, from),
            Target::Day(day) => {
                self.over.clear();
                self.go(View::Day, day);
            }
            Target::More(day) => self.open(from, What::DayList(day), Target::Day(day)),
            Target::Month(day) => self.go(View::Month, day),
            Target::Event(key, _) => {
                // From a day's list: the details open where the list was.
                self.show_event(key, from);
            }
            Target::Preview => {}
            Target::Open => {
                if let Some(key) = self.about() {
                    let from = self.over.pop().map_or(Target::Today, |o| o.from);
                    self.show_event(key, from);
                }
            }
            Target::Edit => {
                if let Some(key) = self.about() {
                    self.edit_event(&key);
                }
            }
            Target::Delete => {
                if let Some(key) = self.about() {
                    self.delete(key);
                }
            }
            Target::Copy => {
                if let Some(key) = self.about() {
                    let day = self
                        .store
                        .occurrence(&key)
                        .map_or(self.day, |o| o.start.date());
                    let month = day.month_start();
                    self.open(from, What::Pick(PickFor::Copy, month), Target::PickDay(day));
                }
            }
            Target::MoveTo(id) => {
                if let Some(was) = self.about().and_then(|k| self.store.occurrence(&k)) {
                    let mut draft = self.store.draft(&was);
                    draft.calendar = id;
                    self.change_now(&was, &draft, Which::All);
                }
            }
            Target::Close => {
                if self.over.is_empty() {
                    let back = self.selected.take();
                    self.focus_after = back.map(|k| Target::Event(k, self.day));
                } else {
                    return self.close();
                }
            }
            Target::Line | Target::Save => self.save(),
            Target::Name | Target::Place => {
                if self
                    .editing
                    .as_ref()
                    .is_some_and(|e| e.full || e.was.is_none())
                {
                    self.save();
                }
            }
            // Enter in the notes is a new line in them.
            Target::Notes => {
                if let Some(e) = &mut self.editing
                    && e.draft.notes.chars().count() < MAX_NOTES
                {
                    e.draft.notes.push('\n');
                }
            }
            Target::AllDay => self.toggle_all_day(),
            Target::Pick(which) => self.open_pick(which),
            Target::List(list) => self.open_list(list),
            Target::MoreOptions => {
                if let Some(e) = &mut self.editing {
                    e.full = true;
                }
                self.focus_after = Some(Target::Name);
            }
            Target::PickStep(by) => {
                if let Some(Over {
                    what: What::Pick(_, month),
                    ..
                }) = self.over.last_mut()
                {
                    *month = month.plus_months(by);
                }
            }
            Target::PickDay(day) => self.picked(day),
            Target::PickToday => self.picked(self.today()),
            Target::PickMonday => self.picked(self.today().monday().plus(7)),
            Target::Row(i) => self.choose(i),
            Target::OnDay(day) => {
                if let Some(rule) = self.repeat_mut() {
                    match rule.days.iter().position(|d| d.1 == day) {
                        // At least one day is left.
                        Some(at) if rule.days.len() > 1 => {
                            rule.days.remove(at);
                        }
                        Some(_) => {}
                        None => {
                            rule.days.push((0, day));
                            rule.days.sort_unstable();
                        }
                    }
                }
            }
            Target::RepeatDone => {
                if let Some(Over {
                    what: What::Repeat(rule),
                    ..
                }) = self.over.pop()
                    && let Some(e) = &mut self.editing
                {
                    e.draft.rule = Some(rule);
                }
                self.focus_after = Some(Target::List(ListOf::Repeat));
            }
            Target::This => self.answer(Which::This),
            Target::All => self.answer(Which::All),
            Target::CalendarName | Target::Address | Target::CalendarDone => {
                self.save_calendar();
            }
            Target::Color(color) => {
                if let Some(edit) = self.calendar_mut() {
                    edit.color = color;
                }
            }
            Target::NewEventsHere => {
                if let Some(edit) = self.calendar_mut() {
                    edit.default = !edit.default;
                }
            }
            Target::RemoveCalendar => {
                let id = self.calendar_mut().and_then(|e| e.id.clone());
                if let Some(id) = id {
                    self.over.pop();
                    match self.store.remove_calendar(&id) {
                        Ok(()) => self.say("Calendar removed", true),
                        Err(why) => self.refused(why),
                    }
                    self.focus_after = Some(Target::Undo);
                }
            }
            Target::Undo => return self.undo(),
        }
        self.rebuild();
    }

    fn undo(&mut self) {
        let done = self.store.undo();
        self.note = None;
        self.selected = self
            .selected
            .take()
            .filter(|k| self.store.occurrence(k).is_some());
        if done {
            // A link that is back may be old.
            self.sync(false);
            self.say("Undone", false);
        }
        self.rebuild();
    }

    fn answer(&mut self, which: Which) {
        let Some(Over {
            what: What::Which(change),
            ..
        }) = self.over.pop()
        else {
            return;
        };
        match change {
            Change::Edit(change) => self.change_now(&change.0, &change.1, which),
            Change::Delete(key) => self.delete_now(&key, which),
        }
    }

    fn repeat_mut(&mut self) -> Option<&mut Rule> {
        self.over.iter_mut().rev().find_map(|o| match &mut o.what {
            What::Repeat(rule) => Some(rule),
            _ => None,
        })
    }

    fn calendar_mut(&mut self) -> Option<&mut CalendarEdit> {
        match self.over.last_mut().map(|o| &mut o.what) {
            Some(What::Calendar(edit)) => Some(edit),
            _ => None,
        }
    }

    fn toggle_all_day(&mut self) {
        let Some(e) = &mut self.editing else { return };
        let d = &mut e.draft;
        d.all_day = !d.all_day;
        if d.all_day {
            let last = Wall(d.end.0.max(d.start.0 + 1) - 1).date();
            d.start = d.start.date().at(0);
            d.end = last.plus(1).at(0);
        } else {
            let last = Wall(d.end.0 - 1).date();
            d.start = d.start.date().at(540);
            d.end = last.at(540 + LENGTH);
        }
        e.time_picked = true;
    }

    fn open_pick(&mut self, which: PickFor) {
        let day = match which {
            PickFor::Copy => self.day,
            PickFor::Until => self
                .repeat_mut()
                .and_then(|r| r.until)
                .map_or(self.day.plus_months(1), |u| self.until_day(u)),
            PickFor::Start | PickFor::End => {
                let Some(e) = &self.editing else { return };
                match which {
                    PickFor::Start => e.draft.start.date(),
                    _ if e.draft.all_day => Wall(e.draft.end.0 - 1).date(),
                    _ => e.draft.end.date(),
                }
            }
        };
        self.open(
            Target::Pick(which),
            What::Pick(which, day.month_start()),
            Target::PickDay(day),
        );
    }

    /// The last day a repeat reaches, on this computer's clock.
    fn until_day(&self, until: Until) -> Date {
        match until {
            Until::Day(d) => d,
            Until::Wall(w) => w.date(),
            Until::Utc(u) => self.store.here.clock.read(u).date(),
        }
    }

    fn picked(&mut self, day: Date) {
        let Some(Over {
            what: What::Pick(which, _),
            from,
        }) = self.over.pop()
        else {
            return;
        };
        self.focus_after = Some(from);
        match which {
            PickFor::Copy => {
                if let Some(key) = self.about() {
                    self.copy_to(&key, day);
                }
            }
            PickFor::Until => {
                if let Some(rule) = self.repeat_mut() {
                    rule.count = None;
                    rule.until = Some(Until::Day(day));
                }
            }
            PickFor::Start => {
                if let Some(e) = &mut self.editing {
                    let by = day.days() - e.draft.start.date().days();
                    e.draft.start = e.draft.start.plus(by * 1440);
                    e.draft.end = e.draft.end.plus(by * 1440);
                    e.day_picked = true;
                }
                self.follow();
            }
            PickFor::End => {
                if let Some(e) = &mut self.editing {
                    let d = &mut e.draft;
                    let day = day.max(d.start.date());
                    d.end = if d.all_day {
                        day.plus(1).at(0)
                    } else {
                        day.at(d.end.minute()).max(d.start.plus(STEP))
                    };
                    e.time_picked = true;
                }
            }
        }
    }

    // ---- Lists -----------------------------------------------------------------------

    fn open_list(&mut self, list: ListOf) {
        let chosen = self
            .list_rows(list)
            .iter()
            .position(|r| r.chosen)
            .unwrap_or(0);
        self.open(Target::List(list), What::List(list), Target::Row(chosen));
    }

    fn choose(&mut self, i: usize) {
        let Some(Over {
            what: What::List(list),
            from,
        }) = self.over.pop()
        else {
            return;
        };
        self.focus_after = Some(from);
        match list {
            // (Its rows are `BarMenu::Views`.)
            ListOf::Views => {}
            ListOf::Calendar => {
                let id = self.writable().get(i).map(|c| c.0.clone());
                if let (Some(e), Some(id)) = (&mut self.editing, id) {
                    e.draft.calendar = id;
                }
            }
            ListOf::StartTime => {
                if let Some(e) = &mut self.editing {
                    let d = &mut e.draft;
                    let start = d.start.date().at(i as i64 * STEP);
                    d.end = Wall(start.0 + d.end.0 - d.start.0);
                    d.start = start;
                    e.time_picked = true;
                }
            }
            ListOf::EndTime => {
                if let Some(e) = &mut self.editing {
                    e.draft.end = e.draft.start.plus((i as i64 + 1) * STEP);
                    e.time_picked = true;
                }
            }
            ListOf::Repeat => {
                let start = self
                    .editing
                    .as_ref()
                    .map_or(self.day, |e| e.draft.start.date());
                let freq = match i {
                    0 => None,
                    1 => Some(Freq::Daily),
                    2 => Some(Freq::Weekly),
                    3 => Some(Freq::Monthly),
                    4 => Some(Freq::Yearly),
                    _ => {
                        let rule = self.editing.as_ref().and_then(|e| e.draft.rule.clone());
                        let mut rule = rule.unwrap_or_else(|| Rule::every(Freq::Weekly, 1));
                        if rule.freq == Freq::Weekly && rule.days.is_empty() {
                            rule.days = vec![(0, start.weekday())];
                        }
                        let focus = Target::List(ListOf::Interval);
                        return self.open(Target::List(list), What::Repeat(rule), focus);
                    }
                };
                if let Some(e) = &mut self.editing {
                    e.draft.rule = freq.map(|f| Rule::every(f, 1));
                }
            }
            ListOf::Interval => {
                if let Some(rule) = self.repeat_mut() {
                    rule.interval = i as u32 + 1;
                }
            }
            ListOf::Unit => {
                let start = self
                    .editing
                    .as_ref()
                    .map_or(self.day, |e| e.draft.start.date());
                if let Some(rule) = self.repeat_mut() {
                    let freq = [Freq::Daily, Freq::Weekly, Freq::Monthly, Freq::Yearly][i.min(3)];
                    if freq != rule.freq {
                        *rule = Rule {
                            count: rule.count,
                            until: rule.until,
                            ..Rule::every(freq, rule.interval)
                        };
                        if freq == Freq::Weekly {
                            rule.days = vec![(0, start.weekday())];
                        }
                    }
                }
            }
            ListOf::OnKind => {
                let start = self
                    .editing
                    .as_ref()
                    .map_or(self.day, |e| e.draft.start.date());
                if let Some(rule) = self.repeat_mut() {
                    rule.month_days.clear();
                    rule.positions.clear();
                    rule.days = match i {
                        0 => Vec::new(),
                        i => vec![(nth_weekday(start, i == 2), start.weekday())],
                    };
                }
            }
            ListOf::Until => {
                if i == 0 {
                    if let Some(rule) = self.repeat_mut() {
                        rule.until = None;
                        rule.count = None;
                    }
                } else if i == 1 {
                    self.open_pick(PickFor::Until);
                    if let Some(o) = self.over.last_mut() {
                        o.from = Target::List(ListOf::Until);
                    }
                }
            }
        }
    }

    /// The calendars that can be written: (id, name, colour).
    fn writable(&self) -> Vec<(Rc<str>, String, CalendarColor)> {
        self.store
            .calendars
            .iter()
            .filter(|c| c.writable())
            .map(|c| (c.id.clone(), c.name.clone(), c.color))
            .collect()
    }

    // ---- Dragging --------------------------------------------------------------------

    /// The day (and time) at a point of the page.
    fn place_at(&self, x: f64, y: f64) -> Option<Place> {
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        self.areas.iter().rev().find_map(|area| {
            let (Area::Hours { node, days, .. } | Area::Days { node, days }) = area;
            let node = self.ui.tree().get(*node)?;
            if !node.rect().contains(x, y) {
                return None;
            }
            let f = node.frame();
            let i = (i64::from(x - f.x) * days.len() as i64 / i64::from(f.w.max(1))) as usize;
            let day = *days.get(i)?;
            Some(match area {
                Area::Hours { hour, .. } => {
                    Place::Time(day.at(i64::from(y - f.y) * 60 / i64::from((*hour).max(1))))
                }
                Area::Days { .. } => Place::Day(day),
            })
        })
    }

    /// A press over the page: what it could drag.
    fn grab(&self, x: f64, y: f64) -> Option<Drag> {
        let place = self.place_at(x, y)?;
        let hit = self.ui.hit(x, y);
        let drag = |grab, start, end, all_day| {
            Some(Drag {
                grab,
                from: (x, y),
                active: false,
                start,
                end,
                all_day,
            })
        };
        let Some(node) = hit else {
            // An empty place: a new event there.
            return match place {
                Place::Time(t) => drag(
                    Grab::New(Place::Time(snapped(t))),
                    snapped(t),
                    snapped(t).plus(STEP),
                    false,
                ),
                Place::Day(d) => drag(Grab::New(place), d.at(0), d.plus(1).at(0), true),
            };
        };
        let Some(Target::Event(key, day)) = self.target(node) else {
            return None;
        };
        if self.is_read_only(&key) {
            return None;
        }
        let occ = self.store.occurrence(&key)?;
        let f = self.ui.tree().get(node)?.frame();
        let (start, end, all_day) = (occ.start, occ.end, occ.all_day);
        let at_end = match place {
            // The part that has the end (it may go on past midnight).
            Place::Time(_) => {
                occ.last_day() == day && f.h >= 3 * EDGE && y as i32 >= f.bottom() - EDGE
            }
            Place::Day(_) => {
                occ.all_day && x as i32 >= f.right() - EDGE && f.w >= 3 * EDGE && {
                    occ.last_day() == self.place_day(place)
                }
            }
        };
        if at_end {
            return drag(Grab::End(occ), start, end, all_day);
        }
        let held = match place {
            Place::Time(t) => t.0 - start.0,
            Place::Day(d) => d.at(0).0 - start.date().at(0).0,
        };
        drag(Grab::Move(occ, held), start, end, all_day)
    }

    fn place_day(&self, place: Place) -> Date {
        match place {
            Place::Time(t) => t.date(),
            Place::Day(d) => d,
        }
    }

    fn drag_to(&mut self, x: f64, y: f64) {
        self.scroll_near_edge(y as i32);
        let Some(place) = self.place_at(x, y) else {
            return;
        };
        let day = self.place_day(place);
        let Some(d) = &mut self.drag else { return };
        match (&d.grab, place) {
            (Grab::Move(occ, held), Place::Time(t)) if !occ.is_bar() => {
                let length = occ.end.0 - occ.start.0;
                d.start = snapped(Wall(t.0 - held + 60 * STEP / 2));
                d.end = Wall(d.start.0 + length);
            }
            (Grab::Move(occ, held), _) => {
                let first = Wall(day.at(0).0 - held.div_euclid(86400) * 86400).date();
                let by = first.at(0).0 - occ.start.date().at(0).0;
                d.start = Wall(occ.start.0 + by);
                d.end = Wall(occ.end.0 + by);
            }
            (Grab::End(occ), Place::Time(t)) => {
                d.end = snapped(Wall(t.0 + 60 * STEP / 2)).max(occ.start.plus(STEP));
            }
            (Grab::End(occ), Place::Day(day)) => {
                d.end = day.max(occ.start.date()).plus(1).at(0);
            }
            (Grab::New(Place::Time(from)), Place::Time(t)) => {
                let to = snapped(t);
                d.start = (*from).min(to);
                d.end = from.plus(STEP).max(to.plus(STEP));
                // A new event stays in the day it was begun in.
                if to.date() != from.date() {
                    let to = from.date().at(to.minute());
                    d.start = (*from).min(to);
                    d.end = from.plus(STEP).max(to.plus(STEP));
                }
            }
            (Grab::New(Place::Day(from)), _) => {
                d.start = (*from).min(day).at(0);
                d.end = (*from).max(day).plus(1).at(0);
            }
            (Grab::New(_), Place::Day(_)) => {}
        }
        self.rebuild();
    }

    fn scroll_near_edge(&mut self, y: i32) {
        let Some(view) = self.areas.iter().find_map(|a| match a {
            Area::Hours { node, .. } => self.ui.tree().get(*node).map(Node::rect),
            Area::Days { .. } => None,
        }) else {
            return;
        };
        let by = if y < view.y + SCROLL_NEAR {
            -SCROLL_STEP
        } else if y > view.bottom() - SCROLL_NEAR {
            SCROLL_STEP
        } else {
            return;
        };
        if let Some((at, _)) = self.ui.scroll_offset(HOURS) {
            self.ui.set_scroll_offset(HOURS, at + by);
        }
    }

    fn drop_drag(&mut self, drag: Drag) {
        match drag.grab {
            Grab::Move(was, _) | Grab::End(was) => {
                if (drag.start, drag.end) != (was.start, was.end) {
                    let mut draft = self.store.draft(&was);
                    draft.start = drag.start;
                    draft.end = drag.end;
                    self.change(was, draft);
                }
            }
            Grab::New(place) => {
                let (start, end) = match place {
                    // A click: an hour from the half hour.
                    Place::Time(t) if !drag.active => {
                        let start = t.date().at(t.minute() / 30 * 30);
                        (start, start.plus(LENGTH))
                    }
                    _ => (drag.start, drag.end),
                };
                self.new_event(start, end, drag.all_day, Target::Preview);
            }
        }
        self.rebuild();
    }

    /// The pointer over the page: a drag begins, goes on or ends. Whether it was taken.
    fn pointer(&mut self, p: Pointer) -> bool {
        match p {
            Pointer::Press { x, y } => {
                self.drag = if self.over.is_empty() && self.sidebar.mode() != SidebarMode::Over {
                    self.grab(x, y)
                } else {
                    None
                };
                self.drag
                    .as_ref()
                    .is_some_and(|d| matches!(d.grab, Grab::New(_)))
            }
            Pointer::Motion { x, y } => {
                let Some(d) = &mut self.drag else {
                    return false;
                };
                if !d.active && (x - d.from.0).hypot(y - d.from.1) < DRAG {
                    return true;
                }
                if !d.active {
                    d.active = true;
                    // The press on the event is dropped: letting go does not open it.
                    self.ui.pointer(Pointer::Leave, Duration::ZERO);
                }
                self.drag_to(x, y);
                true
            }
            Pointer::Release { .. } => match self.drag.take() {
                Some(d) if d.active || matches!(d.grab, Grab::New(_)) => {
                    self.drop_drag(d);
                    true
                }
                _ => false,
            },
            Pointer::Leave if self.drag.as_ref().is_some_and(|d| d.active) => true,
            Pointer::Leave => {
                self.drag = None;
                false
            }
            _ => false,
        }
    }

    // ---- Keys ------------------------------------------------------------------------

    fn focused_event(&self) -> Option<EventKey> {
        match self.ui.focused().and_then(|f| self.target(f)) {
            Some(Target::Event(key, _)) => Some(key),
            _ => None,
        }
    }

    fn in_field(&self) -> bool {
        self.ui
            .focused()
            .is_some_and(|f| self.fields.iter().any(|(n, _)| *n == f))
    }

    /// Arrows between what lies in two directions: events, days and months go to the
    /// nearest that way; a day picker goes by days. Whether it was one of those.
    fn arrow(&mut self, key: Key) -> bool {
        let Some(node) = self.ui.focused() else {
            return false;
        };
        let by = match key {
            Key::Left => -1,
            Key::Right => 1,
            Key::Up => -7,
            Key::Down => 7,
            _ => return false,
        };
        if matches!(
            self.over.last().map(|o| &o.what),
            Some(What::Menu(..) | What::List(_) | What::Add)
        ) {
            let back = matches!(key, Key::Left | Key::Up);
            let key = if back { Key::BackTab } else { Key::Tab };
            self.ui.key(key, Duration::ZERO);
            return true;
        }
        match self.target(node) {
            Some(Target::PickDay(day)) => {
                let to = day.plus(by);
                if let Some(Over {
                    what: What::Pick(_, month),
                    ..
                }) = self.over.last_mut()
                {
                    *month = to.month_start();
                }
                self.focus_after = Some(Target::PickDay(to));
                self.rebuild();
            }
            Some(Target::Mini(day)) => {
                let to = day.plus(by);
                self.mini = to.month_start();
                self.focus_after = Some(Target::Mini(to));
                self.rebuild();
            }
            Some(Target::Event(..) | Target::Day(_) | Target::More(_) | Target::Month(_))
                if self.over.is_empty() =>
            {
                if let Some(to) = self.nearest(node, key) {
                    self.ui.set_focus(Some(to));
                }
            }
            Some(Target::Event(..) | Target::Day(_)) => {
                // A day's list: up and down it.
                let back = matches!(key, Key::Left | Key::Up);
                self.ui
                    .key(if back { Key::BackTab } else { Key::Tab }, Duration::ZERO);
            }
            Some(Target::Color(c)) => {
                let all = CalendarColor::ALL;
                let at = all.iter().position(|x| *x == c).unwrap_or(0) as i64;
                let to = (at + by.signum()).clamp(0, all.len() as i64 - 1) as usize;
                self.ui.set_focus(self.node_of(&Target::Color(all[to])));
            }
            _ => return false,
        }
        true
    }

    /// The nearest thing of the page's grid in a direction from `from`.
    fn nearest(&self, from: NodeId, key: Key) -> Option<NodeId> {
        let tree = self.ui.tree();
        let a = tree.get(from)?.frame();
        self.targets
            .iter()
            .filter(|(n, t)| {
                *n != from
                    && tree.is_focusable(*n)
                    && matches!(
                        t,
                        Target::Event(..) | Target::Day(_) | Target::More(_) | Target::Month(_)
                    )
            })
            .filter_map(|(n, _)| {
                let b = tree.get(*n)?.frame();
                let gap = |a0: i32, a1: i32, b0: i32, b1: i32| (b0 - a1).max(a0 - b1).max(0);
                let (ahead, across) = match key {
                    Key::Left => (a.x - b.x, gap(a.y, a.bottom(), b.y, b.bottom())),
                    Key::Right => (b.x - a.x, gap(a.y, a.bottom(), b.y, b.bottom())),
                    Key::Up => (a.y - b.y, gap(a.x, a.right(), b.x, b.right())),
                    _ => (b.y - a.y, gap(a.x, a.right(), b.x, b.right())),
                };
                (ahead > 0).then_some((ahead + 4 * across, b.y, b.x, *n))
            })
            .min_by_key(|c| (c.0, c.1, c.2))
            .map(|c| c.3)
    }

    /// Keys and presses the window answers before its widgets. Whether it was taken.
    pub fn intercept(&mut self, input: &Input) -> bool {
        if let Input::Modifiers(m) = input {
            self.modifiers = *m;
            return false;
        }
        // While something is dragged only Escape is heard: it stays where it was.
        if self.drag.as_ref().is_some_and(|d| d.active) && !matches!(input, Input::Pointer(_)) {
            if *input == Input::Key(Key::Escape) {
                self.drag = None;
                self.rebuild();
            }
            return true;
        }
        let free = self.over.is_empty();
        match input {
            Input::Pointer(Pointer::Press { x, y })
                if free
                    && self.sidebar.mode() == SidebarMode::Over
                    && if *y >= f64::from(BAR) {
                        *x >= f64::from(SIDEBAR + 1)
                    } else {
                        self.ui.hit(*x, *y).is_none()
                    } =>
            {
                self.sidebar.close_over();
                self.focus_after = Some(Target::Sidebar);
                self.rebuild();
                true
            }
            Input::Pointer(p) => {
                if let Pointer::Menu { x, y } = p {
                    self.menu_at = Some((*x as i32, *y as i32));
                }
                self.pointer(*p)
            }
            Input::Key(Key::Menu) => {
                self.menu_at = None;
                false
            }
            Input::Shortcut('z') if !self.in_field() && free => {
                self.undo();
                true
            }
            Input::Shortcut(_) if !free => true,
            Input::Shortcut(c) => self.shortcut(*c),
            Input::Key(k @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                if self.modifiers.alt && free {
                    match self.focused_event() {
                        Some(key) => self.nudge(key, *k, self.modifiers.shift),
                        None if *k == Key::Left => self.press(Target::Step(-1)),
                        None if *k == Key::Right => self.press(Target::Step(1)),
                        None => {}
                    }
                    return true;
                }
                self.arrow(*k)
            }
            Input::Key(k @ (Key::PageUp | Key::PageDown)) => {
                let by = if *k == Key::PageDown { 1 } else { -1 };
                match self.ui.focused().and_then(|f| self.target(f)) {
                    Some(Target::PickDay(day)) => {
                        let to = day.plus_months(by);
                        if let Some(Over {
                            what: What::Pick(_, month),
                            ..
                        }) = self.over.last_mut()
                        {
                            *month = to.month_start();
                        }
                        self.focus_after = Some(Target::PickDay(to));
                        self.rebuild();
                        true
                    }
                    _ => false,
                }
            }
            Input::Key(Key::Delete) if !self.in_field() => {
                let on_page = self.focused_event().filter(|_| free);
                match on_page.or_else(|| self.about()) {
                    Some(key) => {
                        self.delete(key);
                        self.rebuild();
                        true
                    }
                    None => false,
                }
            }
            Input::Text(t) if (t == "e" || t == "E") && !self.in_field() => {
                let on_page = self.focused_event().filter(|_| free);
                match on_page.or_else(|| self.about()) {
                    Some(key) => {
                        self.edit_event(&key);
                        self.rebuild();
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    fn shortcut(&mut self, c: char) -> bool {
        match c {
            'b' => self.toggle_sidebar(),
            'n' => self.press(Target::New),
            't' => self.press(Target::Today),
            'f' => {
                if self.sidebar.close_over() {
                    self.rebuild();
                }
                if self.node_of(&Target::Search).is_none() {
                    self.press(Target::OpenSearch);
                }
                let field = self.node_of(&Target::Search);
                self.ui.set_focus(field);
                if let Some(f) = field {
                    self.ui.select_all_field(f);
                }
            }
            '1'..='4' => self.press(Target::View(View::SHOWN[c as usize - '1' as usize])),
            '5' => self.press(Target::Year),
            _ => return false,
        }
        true
    }

    // ---- Events ----------------------------------------------------------------------

    pub fn react(&mut self) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    if let Some(target) = self.target(node) {
                        self.press(target);
                    }
                }
                UiEvent::TextChanged(node) => self.typed(node),
                UiEvent::Menu(node) => {
                    if let Some(from @ Target::Event(..)) = self.target(node)
                        && let Target::Event(key, _) = from.clone()
                    {
                        self.open(from, What::Menu(key, self.menu_at), Target::Open);
                        self.rebuild();
                    }
                }
                UiEvent::Escape => self.escape(),
                _ => {}
            }
        }
        if self.ui.take_press_away() && !self.over.is_empty() {
            self.close();
        }
    }

    fn escape(&mut self) {
        if !self.over.is_empty() {
            self.close();
        } else if self.sidebar.close_over() {
            self.focus_after = Some(Target::Sidebar);
            self.rebuild();
        } else if self.selected.is_some() {
            self.press(Target::Close);
        } else if matches!(self.view, View::Search | View::Calendars) {
            self.go(self.before, self.day);
            self.focus_after = Some(Target::Today);
            self.rebuild();
        } else if self.note.take().is_some() {
            self.rebuild();
        }
    }

    fn typed(&mut self, node: NodeId) {
        let text = self.ui.field_text(node).unwrap_or_default().to_owned();
        match self.target(node) {
            Some(Target::Search) => {
                if self.search == text {
                    return;
                }
                // Going to a page empties the search: its text after that.
                if text.trim().is_empty() && self.view == View::Search && self.search_docked {
                    self.go(self.before, self.day);
                } else if self.view != View::Search {
                    self.go(View::Search, self.day);
                }
                self.search = text;
            }
            Some(Target::Line) => {
                if let Some(e) = &mut self.editing {
                    e.line = text;
                }
                self.understand();
                self.follow();
            }
            Some(Target::Name) => {
                if let Some(e) = &mut self.editing {
                    e.draft.name = text;
                }
            }
            Some(Target::Place) => {
                if let Some(e) = &mut self.editing {
                    e.draft.place = text;
                }
            }
            Some(Target::Notes) => {
                if let Some(e) = &mut self.editing {
                    e.draft.notes = text.replace(cards::NEW_LINE, "\n");
                }
            }
            Some(Target::CalendarName) => {
                if let Some(edit) = self.calendar_mut() {
                    edit.name = text;
                }
                // Nothing else on the page shows it.
                return;
            }
            Some(Target::Address) => {
                let Some(edit) = self.calendar_mut() else {
                    return;
                };
                edit.address = text;
                if edit.wrong.take().is_none() {
                    return;
                }
            }
            _ => return,
        }
        self.rebuild();
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
    }
}

impl App for CalendarApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn text_cursor(&self, _surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        self.ui.text_cursor()
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        let notes = self.notes;
        match event {
            Event::Configured { size, .. } => {
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                sash_ui::View::configure(&mut self.ui, size);
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
                self.flush(ctl);
            }
            Event::WindowLook { surface, look } if Some(surface) == self.surface => {
                self.set_bar(window_bar::Place::of(&look));
                self.flush(ctl);
            }
            Event::Closed { surface } if Some(surface) == self.surface => ctl.quit(),
            Event::Input { input, now, .. } => {
                if !self.intercept(&input) {
                    let damage = sash_ui::View::input(&mut self.ui, input, now);
                    if let Some(surface) = self.surface {
                        for rect in damage.rects() {
                            ctl.damage(surface, *rect);
                        }
                    }
                    self.react();
                }
                self.flush(ctl);
            }
            // Another window of Calendar may have changed something meanwhile.
            Event::KeyboardFocus { focused: true, .. } => {
                if self.editing.is_none() && self.drag.is_none() && self.store.refresh() {
                    self.over.clear();
                    self.selected = None;
                    self.note = None;
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Timer {
                tag: MINUTE_TAG, ..
            } => {
                self.tick(ctl);
                // Not under a drag or a line being typed: they are built again soon.
                if self.drag.is_none() {
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Timer { tag, .. } if tag == NOTE_TAG + self.notes => {
                self.note = None;
                self.rebuild();
                self.flush(ctl);
            }
            Event::Woken { tag: FAILED_WAKE } => {
                if self.store.take_failed() {
                    self.say("Changes could not be saved to the disk", false);
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Woken { tag: LINK_WAKE } => {
                let replies = self.fetcher.as_ref().map(Fetcher::replies);
                for reply in replies.unwrap_or_default() {
                    self.synced(reply);
                }
                if self.drag.is_none() {
                    self.rebuild();
                }
                self.flush(ctl);
            }
            Event::Setting { key, value } => self.value_arrived(key, value),
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                self.go_asked();
                self.rebuild();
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
        if self.notes != notes {
            ctl.timer(NOTE_TAG + self.notes, NOTE_SHOWN);
        }
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        for rect in sash_ui::View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// The app as main.rs starts it.
pub fn system() -> CalendarApp {
    let var = |k: &str| std::env::var(k).ok();
    let home = sash_ui::desktop::data_home(var("XDG_DATA_HOME").as_deref(), var("HOME").as_deref());
    CalendarApp::new(
        home.map(|h| h.join("sash/calendar")),
        Here::system(sash_ui::clock::epoch_now()),
        None,
    )
}
