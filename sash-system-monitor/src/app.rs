// SPDX-License-Identifier: Apache-2.0

//! System monitor's window (owner, 2026-12-15; mockups 26 to 28, docs/design.md
//! "SYSTEM MONITOR"): its things in the window's bar (`bar`; design 89), the sidebar
//! (Processes; CPU, Memory, Disks, Network, Graphics; Startup apps) and the page. Started by sash-wm it
//! reads the settings (the theme, the glass), asks for blur and hears which windows
//! stopped answering (sash_system_monitor_v1).
//!
//! It reads the machine once a second, only while the window is being drawn: a reading
//! that changed what is shown waits until that has been drawn (a window that is not
//! shown gets no frames, so nothing more is read until it is shown again).
//!
//! Process names, command lines and user names are client text: never logged.

mod bar;
mod build;
mod chart;
mod pages;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, IconSource, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, Event, MonitorEvent, PopupSide, PopupSpec, SurfaceId, Transfer, WindowSpec},
    apps::Apps,
    autostart::{self, Startup},
    icon::{IconLoader, loader::SymbolIcon},
    input::{Input, Key, Modifiers, Pointer},
    scroll::Go,
    sidebar::{Sidebar, SidebarMode},
    theme::{Surface, Theme},
    tree::{Node, NodeId},
    window_bar::{self, HEIGHT as BAR},
};

pub use chart::{History, Span};

use crate::{
    gpu::Nvidia,
    model::{self, Column, Filter, Matcher, Row, RowKey},
    os::{self, Lookup, Priority, ProcLookup, Refused, Signal, Target},
    system::{Process, Sampler, Snapshot},
};

/// docs/design.md, "SYSTEM MONITOR" (logical px).
pub const WINDOW: (u32, u32) = (1500, 978);
/// The page scrolling, the sidebar collapsed (owner, 2026-12-19: apps shrink further
/// so); the bar fits any width.
pub const MIN_WINDOW: (u32, u32) = (MIN_WIDTH, 300);
const MIN_WIDTH: u32 = 564;
const WINDOW_RADIUS: u32 = 13;
/// How often the machine is read while the window is shown.
pub const EVERY: Duration = Duration::from_secs(1);
/// The sampling timer's tag.
const TICK: u64 = 1;
/// nvidia-smi's thread wakes the window with this.
const NVIDIA_WAKE: u64 = 2;
/// Asks for Show in Files' activation token.
const FILES_TAG: u64 = 1;

/// A page of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Processes,
    Cpu,
    Memory,
    Disks,
    Network,
    Graphics,
    Startup,
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Control {
    Go(Page),
    Filter(Filter),
    Sort(Column),
    EndTask,
    Pane,
    Row(RowKey),
    Expand(RowKey),
    ShowMore,
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
    KeepWaiting,
    ForceQuit,
    Priority(Priority),
    ShowInFiles,
    ClearSearch,
    /// "All processes" on a resource page: the processes, busiest first by it.
    AllProcesses(Column),
    /// A startup app's switch (its index in the list).
    Startup(usize),
    WarnCancel,
    WarnConfirm,
    /// The page's search field in the bar; the magnifier where it has no room, and its end;
    /// the processes' search from a page without one.
    Search,
    OpenSearch,
    Find,
    /// How far back the charts go.
    Span(Span),
    /// What opens under the bar, and what is in it.
    Open(Opened),
    AddSearch,
    /// An installed app (its index in the apps), to open at login; taking that back.
    AddApp(usize),
    UndoAdd,
}

/// What is open under the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    /// The menu behind the three dots.
    Menu,
    /// The apps to add to the startup apps.
    Add,
}

/// What the last change to the startup apps did.
enum StartupNote {
    /// This app was added (its desktop file's name): Undo takes it away again.
    Added(String),
    Failed(&'static str),
}

/// A row of the right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    EndTask,
    ForceQuit,
    Pause,
    Continue,
    PriorityMenu,
    Priority(Priority),
    Back,
    ShowInFiles,
    CopyDetails,
    Details,
}

struct Menu {
    ui: Ui,
    surface: SurfaceId,
    rows: Vec<(NodeId, MenuAction)>,
    /// The row it is for.
    key: RowKey,
    /// Where it was asked for (the Priority submenu and Back open in the same place).
    at: MenuAt,
    /// What the compositor was asked for (tests).
    spec: Option<PopupSpec>,
}

/// Where a menu opens: at the pointer (a right click), or under the selected row (the
/// Menu key, Shift+F10: the keyboard, so the first row takes the focus ring).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAt {
    Pointer(Rect),
    Keyboard(Rect),
}

impl MenuAt {
    fn anchor(self) -> Rect {
        match self {
            MenuAt::Pointer(r) | MenuAt::Keyboard(r) => r,
        }
    }
}

/// The warning before ending something the desktop needs.
#[derive(Clone)]
pub struct Warning {
    pub needed: &'static model::Needed,
    pub targets: Vec<Target>,
    pub signal: Signal,
}

/// One process stopped answering its window's pings: for how long when told, and
/// when it was told (None: frozen, tests).
#[derive(Clone, Copy, Debug)]
struct Silent {
    silent: Duration,
    told: Option<Instant>,
}

/// The histories of the resource pages: shares 0 to 1, the disks' and the network's in
/// bytes a second.
#[derive(Default)]
pub struct Histories {
    pub cpu: History,
    pub cores: Vec<History>,
    pub memory: History,
    pub disk_read: History,
    pub disk_written: History,
    pub net_in: History,
    pub net_out: History,
    pub graphics: History,
}

/// The chosen row's own history (the details pane's charts).
#[derive(Default)]
pub struct RowHistory {
    key: Option<RowKey>,
    pub cpu: History,
    pub memory: History,
}

pub struct MonitorApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    pub scale: f32,
    size: (i32, i32),
    apps: Apps,
    matcher: Matcher,
    /// None in tests (readings are given by hand).
    sampler: Option<Sampler>,
    pub snapshot: Snapshot,
    /// Every row of the reading, sorted.
    rows: Vec<Row>,
    /// The reading's processes by target (an opened app's processes, the pane).
    processes: HashMap<Target, Process>,
    pub histories: Histories,
    pub row_history: RowHistory,
    pub page: Page,
    pub filter: Filter,
    pub column: Column,
    search: String,
    search_field: Option<NodeId>,
    pub selected: Option<RowKey>,
    expanded: HashSet<RowKey>,
    /// The details pane is shown.
    pub pane: bool,
    /// The first list item shown.
    top: usize,
    /// How the list gets to `top` when it is built next.
    go: Go,
    targets: Vec<(NodeId, Control)>,
    focus_after: Option<Control>,
    menu: Option<Menu>,
    /// The menu shows the priorities.
    menu_priority: bool,
    /// Where the latest right click went down (logical, the window's surface): the
    /// menu it asks for opens there.
    menu_click: Option<(f64, f64)>,
    pub warning: Option<Warning>,
    /// How far back the charts go.
    pub span: Span,
    /// Where the window's bar is, its place in the page, what is in it and what of that is
    /// the app's; what did not fit.
    bar: window_bar::Place,
    built_bar: Option<window_bar::Built<Control>>,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Control>>,
    /// The search has the narrow bar.
    searching: bool,
    opened: Option<Opened>,
    /// What Up and Down go through there.
    opened_rows: Vec<NodeId>,
    startup_search: String,
    add_search: String,
    add_field: Option<NodeId>,
    startup_note: Option<StartupNote>,
    silent: HashMap<u32, Silent>,
    /// Not-responding notes the user chose to wait on (pids, until they answer).
    waiting: HashSet<u32>,
    /// The user's uid and the users' names (from /etc/passwd).
    user: u32,
    user_names: HashMap<u32, Vec<u8>>,
    lowest_nice: i32,
    /// The wall clock (seconds since 1970) and a fixed zone (seconds east of UTC) for
    /// "Started"; None: the real ones.
    wall: Option<i64>,
    zone: Option<i32>,
    lookup: Box<dyn Lookup>,
    /// What was asked to happen, when acting is off (tests).
    act: bool,
    pub acted: Vec<String>,
    /// What went wrong with the last action, shown on the processes page.
    pub note: Option<&'static str>,
    /// When the last reading was taken, and whether what it changed has been drawn.
    last_sample: Option<Instant>,
    /// Seconds without a reading before the one that comes.
    missed: usize,
    waiting_for_draw: bool,
    tick_armed: bool,
    nvidia: Option<Nvidia>,
    startups: Vec<Startup>,
    autostart: (Option<PathBuf>, Vec<PathBuf>),
    locale: String,
    /// Show in Files: the folder waiting for its token.
    opening: Option<PathBuf>,
    /// Readings taken (tests and the measurement).
    pub samples: u64,
    /// The modifier keys held.
    mods: Modifiers,
    /// The sidebar: docked, hidden or over the page (docs/plan.md, "Collapsible
    /// sidebars"); the user's choice lasts for the session.
    pub sidebar: Sidebar,
}

impl MonitorApp {
    pub fn new(apps: Apps, user: u32) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(
            Node::stack().named("System monitor"),
            theme,
            Surface::Chrome,
        );
        let matcher = Matcher::new(&apps);
        let mut app = Self {
            ui,
            surface: None,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            apps,
            matcher,
            sampler: None,
            snapshot: Snapshot::default(),
            rows: Vec::new(),
            processes: HashMap::new(),
            histories: Histories::default(),
            row_history: RowHistory::default(),
            page: Page::Processes,
            filter: Filter::All,
            column: Column::Cpu,
            search: String::new(),
            search_field: None,
            selected: None,
            expanded: HashSet::new(),
            pane: true,
            top: 0,
            go: Go::Keep,
            targets: Vec::new(),
            focus_after: None,
            menu: None,
            menu_priority: false,
            menu_click: None,
            warning: None,
            span: Span::default(),
            bar: window_bar::Place::default(),
            built_bar: None,
            bar_items: Vec::new(),
            moved: Vec::new(),
            searching: false,
            opened: None,
            opened_rows: Vec::new(),
            startup_search: String::new(),
            add_search: String::new(),
            add_field: None,
            startup_note: None,
            silent: HashMap::new(),
            waiting: HashSet::new(),
            user,
            user_names: HashMap::new(),
            lowest_nice: 20,
            wall: None,
            zone: None,
            lookup: Box::new(ProcLookup),
            act: true,
            acted: Vec::new(),
            note: None,
            last_sample: None,
            missed: 0,
            waiting_for_draw: false,
            tick_armed: false,
            nvidia: None,
            startups: Vec::new(),
            autostart: (None, Vec::new()),
            locale: String::new(),
            opening: None,
            samples: 0,
            mods: Modifiers::default(),
            sidebar: Sidebar::new(),
        };
        app.rebuild();
        app
    }

    /// Opens the window, reads the machine once and starts the tick.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "System monitor".into(),
            app_id: "sash-system-monitor".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.blur = ctl.has_blur();
        self.apply_theme();
        let waker = ctl.waker();
        self.nvidia = Nvidia::start(move || waker.wake(NVIDIA_WAKE));
        self.reload_startups();
        self.sample();
        self.arm(ctl);
        self.rebuild();
    }

    // ---- Builders (main and tests) -------------------------------------------------

    /// Reads this machine (main).
    pub fn with_sampler(mut self, sampler: Sampler) -> Self {
        self.sampler = Some(sampler);
        self
    }

    /// Another icon loader (tests: no machine icons in goldens).
    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    pub fn with_user_names(mut self, names: HashMap<u32, Vec<u8>>) -> Self {
        self.user_names = names;
        self
    }

    /// A fixed wall clock and zone (tests).
    pub fn with_wall(mut self, secs: i64, zone: i32) -> Self {
        self.wall = Some(secs);
        self.zone = Some(zone);
        self
    }

    /// How processes are checked before an action (tests: made up).
    pub fn with_lookup(mut self, lookup: Box<dyn Lookup>) -> Self {
        self.lookup = lookup;
        self
    }

    /// Actions are recorded instead of done (tests).
    pub fn without_acting(mut self) -> Self {
        self.act = false;
        self
    }

    pub fn with_lowest_nice(mut self, lowest: i32) -> Self {
        self.lowest_nice = lowest;
        self
    }

    /// The autostart folders and locale (main: the session's).
    pub fn with_autostart(
        mut self,
        user: Option<PathBuf>,
        system: Vec<PathBuf>,
        locale: String,
    ) -> Self {
        self.autostart = (user, system);
        self.locale = locale;
        self.reload_startups();
        self
    }

    // ---- Readings ------------------------------------------------------------------

    /// A reading (from the sampler, or a test): the rows, the histories, the page.
    pub fn set_snapshot(&mut self, mut snapshot: Snapshot) {
        if let Some(n) = &self.nvidia {
            crate::gpu::merge(&mut snapshot.gpus, &n.cards());
        }
        let mut rows = model::rows(&snapshot.processes, &self.apps, &self.matcher, self.user);
        model::sort(&mut rows, self.column);
        self.rows = rows;
        self.processes = snapshot
            .processes
            .iter()
            .filter_map(|p| Some((Target::new(p.pid, p.start)?, p.clone())))
            .collect();
        let missed = std::mem::take(&mut self.missed);
        let h = &mut self.histories;
        if !snapshot.first {
            h.cpu.push_after(missed, snapshot.cpu);
            h.cores.resize_with(snapshot.cores.len(), History::default);
            for (c, v) in h.cores.iter_mut().zip(&snapshot.cores) {
                c.push_after(missed, *v);
            }
            let mem = snapshot.memory;
            let used = if mem.total > 0 {
                mem.used() as f64 / mem.total as f64
            } else {
                0.0
            };
            h.memory.push_after(missed, used);
            for (history, rate) in [
                (&mut h.disk_read, snapshot.disk_read),
                (&mut h.disk_written, snapshot.disk_written),
                (&mut h.net_in, snapshot.net_in),
                (&mut h.net_out, snapshot.net_out),
            ] {
                history.skip(missed, rate);
                history.push_rate(rate);
            }
            let busy = main_gpu(&snapshot.gpus).and_then(|g| g.busy);
            h.graphics.push_after(missed, busy.unwrap_or(0.0) / 100.0);
        }
        self.snapshot = snapshot;
        // Selected rows that ended are forgotten; so are opened ones.
        if let Some(key) = &self.selected
            && self.row(key).is_none()
        {
            self.selected = None;
        }
        let keys: HashSet<RowKey> = self.rows.iter().map(|r| r.key.clone()).collect();
        self.expanded.retain(|k| keys.contains(k));
        let live: HashSet<u32> = self
            .processes
            .keys()
            .filter_map(|t| u32::try_from(t.pid()).ok())
            .collect();
        self.silent.retain(|pid, _| live.contains(pid));
        self.waiting.retain(|pid| live.contains(pid));
        self.track_row(missed);
        self.rebuild();
    }

    /// A reading for the chosen row's charts, `missed` seconds without one before it.
    fn track_row(&mut self, missed: usize) {
        let Some(key) = self.selected.clone() else {
            self.row_history = RowHistory::default();
            return;
        };
        if self.row_history.key.as_ref() != Some(&key) {
            self.row_history = RowHistory {
                key: Some(key.clone()),
                ..Default::default()
            };
        }
        if self.snapshot.first {
            return;
        }
        let total = self.snapshot.memory.total.max(1) as f64;
        if let Some(row) = self.row(&key) {
            let (cpu, memory) = (row.cpu, row.memory);
            self.row_history.cpu.push_after(missed, cpu / 100.0);
            let share = memory as f64 / total;
            self.row_history.memory.push_after(missed, share);
        }
    }

    /// Reads the machine now (with a sampler).
    fn sample(&mut self) {
        let elapsed = self
            .last_sample
            .map_or(EVERY, |t| t.elapsed().max(Duration::from_millis(100)));
        let Some(sampler) = &mut self.sampler else {
            return;
        };
        let snapshot = sampler.sample(elapsed);
        self.last_sample = Some(Instant::now());
        self.missed = (elapsed.as_secs_f64().round() as usize).saturating_sub(1);
        self.samples += 1;
        self.set_snapshot(snapshot);
    }

    fn arm(&mut self, ctl: &mut Ctl) {
        if !self.tick_armed {
            ctl.timer(TICK, EVERY);
            self.tick_armed = true;
        }
    }

    /// The tick: a reading, unless what the last one changed was never drawn (the
    /// window is not shown). Returns whether it read.
    pub fn on_tick(&mut self) -> bool {
        if let Some(n) = &self.nvidia {
            n.want(!self.waiting_for_draw);
        }
        if self.waiting_for_draw {
            return false;
        }
        self.sample();
        if self.page == Page::Startup {
            self.reload_startups();
            self.rebuild();
        }
        true
    }

    fn tick(&mut self, ctl: &mut Ctl) {
        self.tick_armed = false;
        self.on_tick();
        self.arm(ctl);
    }

    /// What changed since the last call, for the compositor; a change waits until it
    /// is drawn before the next reading.
    pub fn take_changes(&mut self) -> sash_ui::Damage {
        let damage = self.ui.take_damage();
        if !damage.rects().is_empty() {
            self.waiting_for_draw = true;
        }
        damage
    }

    /// The window was drawn.
    pub fn drawn(&mut self) {
        self.waiting_for_draw = false;
    }

    // ---- Rows ----------------------------------------------------------------------

    /// A row by its key: a listed row, or one process of an app.
    pub fn row(&self, key: &RowKey) -> Option<Row> {
        if let Some(r) = self.rows.iter().find(|r| &r.key == key) {
            return Some(r.clone());
        }
        let RowKey::Process(t) = key else {
            return None;
        };
        let parent = self
            .rows
            .iter()
            .find(|r| r.members.iter().any(|m| m.target == *t))?;
        let p = self.processes.get(t)?;
        let mut row = model::process_row(p, self.user)?;
        row.group = parent.group;
        row.entry = parent.entry;
        Some(row)
    }

    /// The rows shown on the processes page (the filter and the search applied).
    pub fn shown(&self) -> model::Shown {
        model::shown(&self.rows, self.filter, &self.search)
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn select(&mut self, key: Option<RowKey>) {
        self.selected = key;
        self.track_row(0);
        self.rebuild();
    }

    pub fn set_search(&mut self, text: &str) {
        self.search = text.chars().take(128).collect();
        self.top = 0;
        self.go = Go::Jump;
        self.rebuild();
    }

    /// Chooses the filter; from another page it opens Processes, where it shows.
    pub fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.page = Page::Processes;
        self.top = 0;
        self.go = Go::Jump;
        self.rebuild();
    }

    pub fn sort_by(&mut self, column: Column) {
        if !column.sortable() {
            return;
        }
        self.column = column;
        model::sort(&mut self.rows, column);
        self.top = 0;
        self.go = Go::Jump;
        self.rebuild();
    }

    pub fn go(&mut self, page: Page) {
        self.page = page;
        self.top = 0;
        self.go = Go::Jump;
        self.searching = false;
        self.opened = None;
        self.startup_note = None;
        if page == Page::Startup {
            self.startup_search.clear();
            self.reload_startups();
        }
        self.rebuild();
    }

    /// The sidebar's toggle button and Ctrl+B: hides or shows it (the user's choice),
    /// or in a narrow window shows it over the page; shown over the page, the focus goes
    /// to its chosen page, else it stays on the toggle.
    pub fn toggle_sidebar(&mut self) {
        let in_sidebar = self.sidebar.shown()
            && matches!(
                self.ui.focused().and_then(|f| self.control_of(f)),
                Some(Control::Go(_))
            );
        self.sidebar.toggle();
        self.focus_after = if self.sidebar.mode() == SidebarMode::Over {
            Some(Control::Go(self.page))
        } else if in_sidebar && !self.sidebar.shown() {
            Some(Control::Sidebar)
        } else {
            None
        };
        self.rebuild();
    }

    pub fn expand(&mut self, key: RowKey) {
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.rebuild();
    }

    /// Whether any process of a row stopped answering, and for how long.
    pub fn silent_for(&self, row: &Row) -> Option<Duration> {
        row.members
            .iter()
            .filter_map(|m| u32::try_from(m.target.pid()).ok())
            .filter_map(|pid| self.silent.get(&pid))
            .map(|s| s.silent + s.told.map_or(Duration::ZERO, |t| t.elapsed()))
            .max()
    }

    /// A process stopped answering for `silent` (tests: frozen at that).
    pub fn set_not_responding(&mut self, pid: u32, silent: Duration, frozen: bool) {
        self.silent.insert(
            pid,
            Silent {
                silent,
                told: (!frozen).then(Instant::now),
            },
        );
        self.rebuild();
    }

    fn monitor_event(&mut self, event: MonitorEvent) {
        match event {
            MonitorEvent::NotResponding { pid, silent } => {
                self.silent.insert(
                    pid,
                    Silent {
                        silent,
                        told: Some(Instant::now()),
                    },
                );
            }
            MonitorEvent::Responding { pid } => {
                self.silent.remove(&pid);
                self.waiting.remove(&pid);
            }
        }
        self.rebuild();
    }

    // ---- Actions -------------------------------------------------------------------

    /// End task or Force quit on a row: a warning first when the desktop needs it.
    pub fn end(&mut self, key: &RowKey, force: bool) {
        let Some(row) = self.row(key) else {
            return;
        };
        if !row.own {
            self.note = Some("Only your own processes can be ended.");
            self.rebuild();
            return;
        }
        let signal = if force {
            Signal::Kill
        } else {
            Signal::Terminate
        };
        if let Some(needed) = row.needed {
            self.warning = Some(Warning {
                needed,
                targets: row.targets(),
                signal,
            });
            self.focus_after = Some(Control::WarnCancel);
            self.rebuild();
            return;
        }
        self.send(&row.targets(), signal);
    }

    fn send(&mut self, targets: &[Target], signal: Signal) {
        let mut refused = None;
        for t in targets {
            let result = if self.act {
                os::signal(*t, signal, self.lookup.as_ref())
            } else {
                // Tests: the same checks, the signal recorded.
                os::check(*t, self.lookup.as_ref()).map(|()| {
                    self.acted.push(format!("{signal:?} {}", t.pid()));
                })
            };
            if let Err(e) = result {
                refused.get_or_insert(e);
            }
        }
        self.note = refused.map(refusal_text);
        self.rebuild();
    }

    pub fn pause(&mut self, key: &RowKey, pause: bool) {
        let Some(row) = self.row(key) else {
            return;
        };
        if !row.own {
            self.note = Some("Only your own processes can be paused.");
            self.rebuild();
            return;
        }
        let signal = if pause {
            Signal::Stop
        } else {
            Signal::Continue
        };
        self.send(&row.targets(), signal);
    }

    pub fn set_priority(&mut self, key: &RowKey, priority: Priority) {
        let Some(row) = self.row(key) else {
            return;
        };
        if !self.priority_allowed(&row, priority) {
            return;
        }
        let mut refused = None;
        for t in row.targets() {
            let result = if self.act {
                os::set_priority(t, priority, self.lookup.as_ref())
            } else {
                os::check(t, self.lookup.as_ref()).map(|()| {
                    self.acted.push(format!("{priority:?} {}", t.pid()));
                })
            };
            if let Err(e) = result {
                refused.get_or_insert(e);
            }
        }
        self.note = refused.map(refusal_text);
        self.rebuild();
    }

    /// Whether the user may give the row `priority` (their own; raising only as far as
    /// their limit allows).
    pub fn priority_allowed(&self, row: &Row, priority: Priority) -> bool {
        row.own && os::may_set(row.nice, priority.nice(), self.lowest_nice)
    }

    fn confirm_warning(&mut self) {
        if let Some(w) = self.warning.take() {
            self.send(&w.targets, w.signal);
        }
        self.rebuild();
    }

    /// The folder of a row's program, if it is there to show.
    pub fn folder_of(&self, row: &Row) -> Option<PathBuf> {
        let dir = row.exe.as_deref()?.parent()?.to_path_buf();
        dir.is_dir().then_some(dir)
    }

    /// Whether Show in Files can work: a file manager that opens a folder (Sash's
    /// Files is started by sash-wm and opens no path: known limit).
    pub fn can_show_in_files(&self, row: &Row) -> bool {
        self.apps.files.is_some() && self.folder_of(row).is_some()
    }

    fn show_in_files(&mut self, key: &RowKey, ctl: Option<&mut Ctl>) {
        let Some(folder) = self
            .row(key)
            .filter(|r| self.can_show_in_files(r))
            .and_then(|r| self.folder_of(&r))
        else {
            return;
        };
        match ctl {
            Some(ctl) if self.act => {
                self.opening = Some(folder);
                ctl.token(FILES_TAG, self.surface);
            }
            _ => self.acted.push("show in files".into()),
        }
    }

    fn token(&mut self, token: String) {
        let (Some(folder), Some(i)) = (self.opening.take(), self.apps.files) else {
            return;
        };
        if let (Some(entry), Some(dir)) = (self.apps.entries.get(i), folder.to_str()) {
            sash_ui::apps::launch_with(entry, &[dir], Some(&token));
        }
    }

    /// The row's details as text (Copy details): its program, pid, user and command.
    pub fn details_text(&self, row: &Row) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"Name: ");
        out.extend_from_slice(&row.program_bytes);
        out.extend_from_slice(format!("\nProcess ID: {}\n", row.main.pid()).as_bytes());
        if let Some(name) = self.user_names.get(&row.uid) {
            out.extend_from_slice(b"User: ");
            out.extend_from_slice(name);
            out.push(b'\n');
        }
        out.extend_from_slice(b"Command: ");
        out.extend_from_slice(&row.command_bytes);
        out.push(b'\n');
        out
    }

    fn copy_details(&mut self, key: &RowKey, ctl: Option<&mut Ctl>) {
        let Some(row) = self.row(key) else {
            return;
        };
        let text = self.details_text(&row);
        match ctl {
            Some(ctl) => ctl.set_clipboard(Transfer {
                data: vec![
                    ("text/plain;charset=utf-8".into(), text.clone()),
                    ("text/plain".into(), text.clone()),
                    ("UTF8_STRING".into(), text),
                ],
            }),
            None => self.acted.push("copied".into()),
        }
    }

    // ---- Startup apps --------------------------------------------------------------

    fn reload_startups(&mut self) {
        self.startups =
            autostart::list(self.autostart.0.as_deref(), &self.autostart.1, &self.locale);
    }

    pub fn startups(&self) -> &[Startup] {
        &self.startups
    }

    fn toggle_startup(&mut self, i: usize) {
        let (Some(user), Some(s)) = (self.autostart.0.clone(), self.startups.get(i)) else {
            return;
        };
        self.startup_note = autostart::set_enabled(&user, s, !s.enabled)
            .err()
            .map(|_| StartupNote::Failed("That startup app could not be changed."));
        self.reload_startups();
        self.focus_after = Some(Control::Startup(i));
        self.rebuild();
    }

    /// Adds an installed app: a copy of its own desktop file, as Settings does it.
    fn add_startup(&mut self, i: usize) {
        let (Some(user), Some(entry)) = (&self.autostart.0, self.apps.entries.get(i)) else {
            return;
        };
        self.startup_note = Some(match autostart::add(user, entry) {
            Ok(()) => StartupNote::Added(entry.id.clone()),
            Err(_) => StartupNote::Failed("The app could not be added."),
        });
        self.startup_search.clear();
        self.reload_startups();
        self.focus_after = Some(Control::UndoAdd);
        self.rebuild();
    }

    fn undo_add(&mut self) {
        let Some(StartupNote::Added(id)) = self.startup_note.take() else {
            return;
        };
        let added = self.startups.iter().find(|s| s.id == id);
        if let (Some(user), Some(s)) = (&self.autostart.0, added)
            && autostart::remove(user, s).is_err()
        {
            self.startup_note = Some(StartupNote::Failed("The app could not be taken away."));
        }
        self.reload_startups();
        self.focus_after = Some(Control::Open(Opened::Add));
        self.rebuild();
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
        let icon_theme = self.value("icon_theme").to_owned();
        let icons_new = {
            let mut loader = self.loader.borrow_mut();
            let before = loader.theme().to_owned();
            loader.set_theme(&icon_theme) && loader.theme() != before
        };
        let font = self
            .value("font.size")
            .parse::<u32>()
            .unwrap_or(sash_ui::tree::BASE_FONT_SIZE);
        if font != sash_ui::tree::font_size() {
            sash_ui::tree::set_font_size(font);
            self.ui.text_changed();
        } else if icons_new {
            self.ui.icons_changed();
        }
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
        sash_ui::clock::set_24_hour(self.value("clock.24_hour") != "off");
    }

    /// Sets a setting as sash-wm would send it (tests: the light theme).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
        self.rebuild();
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

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.rebuild();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    // ---- Icons ---------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn app_icon(&self, entry: usize) -> Rc<dyn IconSource> {
        sash_ui::icon::app_icon(&self.loader, &self.apps, entry)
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
                    sash_ui::Text::Client(c) => *c == ClientText::new(name.as_bytes()),
                })
            })
            .map(|s| s.id)
    }

    /// The bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: window_bar::Place) {
        if self.bar != bar {
            self.bar = bar;
            self.ui.set_clear_top(bar.clear_top());
            self.rebuild();
        }
    }

    /// What in the bar is System monitor's (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    pub fn rebuild(&mut self) {
        let focused = self.ui.focused().and_then(|f| self.control_of(f));
        // The fields' selection and caret outlive the page built again.
        let edit = |ui: &Ui, field: Option<NodeId>| field.and_then(|f| ui.field_edit(f));
        let search_edit = edit(&self.ui, self.search_field);
        let add_edit = edit(&self.ui, self.add_field);
        self.ui.begin_batch();
        let base = self.rebuild_now();
        self.ui.end_batch();
        // What opens under the bar goes under what is in it: after the layout.
        self.ui.begin_batch();
        self.build_layers(base);
        for (field, edit) in [(self.search_field, search_edit), (self.add_field, add_edit)] {
            if let (Some(field), Some(edit)) = (field, edit) {
                self.ui.set_field_edit(field, edit);
            }
        }
        if let Some(c) = self.focus_after.take().or(focused) {
            // What was in the bar may be behind the three dots now.
            let in_bar = matches!(
                c,
                Control::Sidebar
                    | Control::Search
                    | Control::OpenSearch
                    | Control::Filter(_)
                    | Control::Span(_)
                    | Control::EndTask
                    | Control::Pane
                    | Control::Open(_)
            );
            let menu = || {
                self.node_of(&Control::Open(Opened::Menu))
                    .filter(|_| in_bar)
            };
            let node = self.node_of(&c).or_else(menu);
            if node.is_some() {
                self.ui.refocus(node);
            }
        }
        self.ui.end_batch();
        self.settle_bar();
    }

    /// Closes what is open under the bar; the keyboard goes back to its button.
    fn close_opened(&mut self) {
        if let Some(opened) = self.opened.take() {
            self.add_search.clear();
            self.focus_after = Some(Control::Open(opened));
            self.rebuild();
        }
    }

    /// Up and Down in what is open under the bar.
    fn step_opened(&mut self, down: bool) {
        let rows = &self.opened_rows;
        let at = self
            .ui
            .focused()
            .and_then(|f| rows.iter().position(|n| *n == f));
        let to = match at {
            Some(at) if down => at + 1,
            Some(at) => at.saturating_sub(1),
            None => 0,
        };
        if let Some(n) = rows.get(to) {
            self.ui.set_focus(Some(*n));
        }
    }

    /// The selected row's key, if it is shown (keyboard shortcuts act on it).
    fn chosen(&self) -> Option<RowKey> {
        self.selected.clone().filter(|k| self.row(k).is_some())
    }

    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(control) = self.control_of(node) else {
                        continue;
                    };
                    // A choice in the menu or the list of apps closes it.
                    if self.opened.is_some() && control != Control::AddSearch {
                        self.close_opened();
                    }
                    self.focus_after = Some(control.clone());
                    // Anything chosen while the sidebar shows over the page closes it
                    // (a page from it, or a control of the page beside it).
                    if control != Control::Sidebar && self.sidebar.close_over() {
                        self.rebuild();
                    }
                    self.activate(control, ctl.as_deref_mut());
                }
                UiEvent::Menu(node) => {
                    let key = match self.control_of(node) {
                        Some(Control::Row(key) | Control::Expand(key)) => key,
                        _ => continue,
                    };
                    // A right click opens the menu at the pointer; the Menu key under
                    // the row (the tree's rectangles are logical, the surface's own
                    // coordinates, with the list's scrolling already in them).
                    let click = self.menu_click.take();
                    self.selected = Some(key.clone());
                    self.track_row(0);
                    self.rebuild();
                    let at = match click {
                        Some((x, y)) => Some(MenuAt::Pointer(Rect::new(
                            x.floor() as i32,
                            y.floor() as i32,
                            1,
                            1,
                        ))),
                        None => self
                            .node_of(&Control::Row(key.clone()))
                            .and_then(|n| self.ui.tree().get(n).map(|n| n.rect()))
                            .map(|r| MenuAt::Keyboard(build::under_row(r))),
                    };
                    if let (Some(ctl), Some(at)) = (ctl.as_deref_mut(), at) {
                        self.open_menu(key, at, ctl);
                    }
                }
                UiEvent::TextChanged(node)
                    if Some(node) == self.search_field || Some(node) == self.add_field =>
                {
                    let text: String = self
                        .ui
                        .field_text(node)
                        .unwrap_or_default()
                        .chars()
                        .take(128)
                        .collect();
                    let typed = match self.page {
                        _ if Some(node) == self.add_field => &mut self.add_search,
                        Page::Startup => &mut self.startup_search,
                        _ => &mut self.search,
                    };
                    // Rebuilding puts the text back in the field: not a change.
                    if text == *typed {
                        continue;
                    }
                    *typed = text;
                    if self.page == Page::Processes {
                        self.top = 0;
                        self.go = Go::Jump;
                    }
                    self.focus_after = None;
                    self.rebuild();
                }
                UiEvent::Escape => {
                    if self.warning.take().is_some() {
                        self.focus_after = None;
                        self.rebuild();
                    } else if self.opened.is_some() {
                        self.close_opened();
                    } else if self.sidebar.close_over() {
                        self.focus_after = Some(Control::Sidebar);
                        self.rebuild();
                    } else if self.node_of(&Control::Search).is_some()
                        && self.node_of(&Control::OpenSearch).is_some()
                    {
                        self.open_search();
                    }
                }
                UiEvent::Scroll(dy) if self.opened.is_none() => self.scroll(dy),
                _ => {}
            }
        }
        if self.ui.take_press_away() {
            self.close_opened();
        }
        self.settle_rows();
    }

    fn activate(&mut self, control: Control, ctl: Option<&mut Ctl>) {
        match control {
            Control::Go(page) => self.go(page),
            Control::Filter(f) => self.set_filter(f),
            Control::Sort(c) => self.sort_by(c),
            Control::EndTask => {
                if self.page == Page::Processes
                    && let Some(key) = self.chosen()
                {
                    self.end(&key, false);
                }
            }
            Control::Pane => {
                self.pane = !self.pane;
                self.rebuild();
            }
            Control::Sidebar => self.toggle_sidebar(),
            Control::Row(key) => self.select(Some(key)),
            Control::Expand(key) => self.expand(key),
            Control::ShowMore => self.scroll_items(self.page_items() as isize),
            Control::KeepWaiting => {
                if let Some(row) = self.chosen().and_then(|k| self.row(&k)) {
                    for m in &row.members {
                        if let Ok(pid) = u32::try_from(m.target.pid()) {
                            self.waiting.insert(pid);
                        }
                    }
                }
                self.focus_after = None;
                self.rebuild();
            }
            Control::ForceQuit => {
                if let Some(key) = self.chosen() {
                    self.end(&key, true);
                }
            }
            Control::Priority(p) => {
                if let Some(key) = self.chosen() {
                    self.set_priority(&key, p);
                }
            }
            Control::ShowInFiles => {
                if let Some(key) = self.chosen() {
                    self.show_in_files(&key, ctl);
                }
            }
            Control::ClearSearch => {
                self.search.clear();
                self.focus_after = Some(Control::Search);
                self.rebuild();
            }
            Control::AllProcesses(c) => {
                self.page = Page::Processes;
                self.filter = Filter::All;
                self.sort_by(c);
            }
            Control::Startup(i) => self.toggle_startup(i),
            Control::Search | Control::AddSearch => {}
            Control::OpenSearch => self.open_search(),
            Control::Find => self.find(),
            Control::Span(span) => {
                self.span = span;
                self.rebuild();
            }
            Control::Open(opened) => {
                self.opened = Some(opened);
                if opened == Opened::Add {
                    self.focus_after = Some(Control::AddSearch);
                }
                self.rebuild();
            }
            Control::AddApp(i) => self.add_startup(i),
            Control::UndoAdd => self.undo_add(),
            Control::WarnCancel => {
                self.warning = None;
                self.focus_after = None;
                self.rebuild();
            }
            Control::WarnConfirm => {
                self.focus_after = None;
                self.confirm_warning();
            }
        }
    }

    /// Keys the window answers itself (with the menu's shortcuts): Delete ends the
    /// chosen row, Shift+Delete force quits it, Ctrl+C copies its details, Enter opens
    /// the details pane on it.
    fn key(&mut self, input: &Input, mods: Modifiers, ctl: &mut Ctl) -> bool {
        // Ctrl+B shows or hides the sidebar, wherever the focus is (also in the search
        // field, which would otherwise type nothing with it).
        if self.opened.is_some() {
            if let Input::Key(k @ (Key::Up | Key::Down)) = input {
                self.step_opened(*k == Key::Down);
                return true;
            }
            return matches!(input, Input::Shortcut('b' | 'f'));
        }
        if self.warning.is_none() && matches!(input, Input::Shortcut('b')) {
            self.toggle_sidebar();
            return true;
        }
        if self.warning.is_none() && matches!(input, Input::Shortcut('f')) {
            self.find();
            return true;
        }
        if self.warning.is_some() || self.page != Page::Processes {
            return false;
        }
        let in_field = self.ui.focused().is_some() && self.ui.focused() == self.search_field;
        let Some(key) = self.chosen() else {
            return false;
        };
        match input {
            Input::Key(Key::Delete) if !in_field => {
                self.end(&key, mods.shift);
                true
            }
            Input::Shortcut('c') if !in_field => {
                self.copy_details(&key, Some(ctl));
                true
            }
            _ => false,
        }
    }

    // ---- The menu ------------------------------------------------------------------

    /// Opens the menu of `key`'s row with its top-left corner at the anchor's
    /// bottom-right (the pointer, or under the row); the compositor flips it to the
    /// other side, then slides it, near the edges of the screen.
    fn open_menu(&mut self, key: RowKey, at: MenuAt, ctl: &mut Ctl) {
        self.close_menu(ctl);
        let Some(surface) = self.surface else {
            return;
        };
        let Some(mut menu) = self.build_menu(key, at) else {
            return;
        };
        let (w, h) = menu.ui.natural_size();
        let w = w.clamp(build::MENU_MIN, build::MENU_MAX);
        menu.ui
            .set_panel(sash_ui::ui::radius(Rect::new(0, 0, w, h), 1.0));
        let spec = PopupSpec {
            parent: surface,
            anchor: at.anchor(),
            side: PopupSide::Corner,
            gap: 0,
            size: (w as u32, h.max(1) as u32),
        };
        menu.spec = Some(spec.clone());
        menu.surface = ctl.create_popup(spec);
        self.menu = Some(menu);
    }

    /// The open menu: the row it is for, and what the compositor was asked for (tests).
    pub fn open_menu_spec(&self) -> Option<(RowKey, PopupSpec, SurfaceId)> {
        let menu = self.menu.as_ref()?;
        Some((menu.key.clone(), menu.spec.clone()?, menu.surface))
    }

    /// The window's surface without opening it (tests: `start` reads the machine).
    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    fn close_menu(&mut self, ctl: &mut Ctl) {
        if let Some(menu) = self.menu.take() {
            ctl.destroy(menu.surface);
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
                    chosen = menu.rows.iter().find(|(n, _)| *n == node).map(|(_, a)| *a);
                }
                UiEvent::Escape => close = true,
                _ => {}
            }
        }
        let key = menu.key.clone();
        let at = menu.at;
        match chosen {
            Some(MenuAction::PriorityMenu) | Some(MenuAction::Back) => {
                // The other level opens where this one was.
                self.menu_priority = chosen == Some(MenuAction::PriorityMenu);
                self.open_menu(key, at, ctl);
                return;
            }
            Some(action) => {
                self.close_menu(ctl);
                self.menu_priority = false;
                self.menu_action(action, &key, ctl);
            }
            None if close => {
                self.close_menu(ctl);
                self.menu_priority = false;
            }
            None => {}
        }
        self.flush(ctl);
    }

    /// Does a menu row's action (tests call it directly).
    pub fn menu_action(&mut self, action: MenuAction, key: &RowKey, ctl: &mut Ctl) {
        match action {
            MenuAction::EndTask => self.end(key, false),
            MenuAction::ForceQuit => self.end(key, true),
            MenuAction::Pause => self.pause(key, true),
            MenuAction::Continue => self.pause(key, false),
            MenuAction::Priority(p) => self.set_priority(key, p),
            MenuAction::ShowInFiles => self.show_in_files(key, Some(ctl)),
            MenuAction::CopyDetails => self.copy_details(key, Some(ctl)),
            MenuAction::Details => {
                self.pane = true;
                self.select(Some(key.clone()));
            }
            MenuAction::PriorityMenu | MenuAction::Back => {}
        }
    }

    /// The menu's rows for a row (tests): their names and whether each works.
    pub fn menu_rows(&mut self, key: &RowKey, priorities: bool) -> Vec<(String, bool)> {
        self.menu_priority = priorities;
        let Some(menu) = self.build_menu(key.clone(), MenuAt::Pointer(Rect::new(0, 0, 1, 1)))
        else {
            return Vec::new();
        };
        self.menu_priority = false;
        menu.ui
            .semantics()
            .into_iter()
            .filter_map(|s| {
                let name = match s.name? {
                    sash_ui::Text::Own(o) => o.to_string(),
                    sash_ui::Text::Client(_) => return None,
                };
                menu.rows
                    .iter()
                    .any(|(n, _)| *n == s.id)
                    .then_some((name, !s.disabled))
            })
            .collect()
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.take_changes().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
    }
}

fn refusal_text(r: Refused) -> &'static str {
    match r {
        Refused::Gone => "That process has already ended.",
        Refused::NotYours => "Only your own processes can be changed.",
        Refused::Denied => "The system did not allow that.",
    }
}

/// The card the Graphics page follows: the first that says how busy it is, else the
/// first.
pub fn main_gpu(gpus: &[crate::system::Gpu]) -> Option<&crate::system::Gpu> {
    gpus.iter().find(|g| g.busy.is_some()).or(gpus.first())
}

impl App for MonitorApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if let Some(menu) = &mut self.menu
            && menu.surface == surface
        {
            menu.ui.draw(canvas);
            return;
        }
        self.drawn();
        self.ui.draw(canvas);
    }

    fn text_cursor(&self, surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        let menu = self.menu.as_ref().is_some_and(|m| m.surface == surface);
        self.ui.text_cursor().filter(|_| !menu)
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
                    self.menu_priority = false;
                } else if Some(surface) == self.surface {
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
                self.menu_click = match &input {
                    Input::Pointer(Pointer::Menu { x, y }) => Some((*x, *y)),
                    _ => None,
                };
                // A press on the page beside the sidebar shown over it closes it (and
                // reaches nothing: the page under it is inert meanwhile).
                if let Input::Pointer(Pointer::Press { x, y }) = &input
                    && self.sidebar.mode() == SidebarMode::Over
                    && if *y >= f64::from(BAR) {
                        *x >= f64::from(build::SIDEBAR + 1)
                    } else {
                        // On the bar, where nothing is.
                        self.ui.hit(*x, *y).is_none()
                    }
                    && self.sidebar.close_over()
                {
                    self.focus_after = Some(Control::Sidebar);
                    self.rebuild();
                    self.flush(ctl);
                    return;
                }
                let mods = self.mods;
                if self.key(&input, mods, ctl) {
                    self.flush(ctl);
                    return;
                }
                let damage = View::input(&mut self.ui, input, now);
                if let Some(surface) = self.surface {
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.react(Some(ctl));
                self.flush(ctl);
            }
            Event::Timer { tag: TICK, .. } => {
                self.tick(ctl);
                self.flush(ctl);
            }
            Event::Woken { tag: NVIDIA_WAKE } => {
                if let Some(n) = &self.nvidia {
                    crate::gpu::merge(&mut self.snapshot.gpus, &n.cards());
                }
            }
            Event::Token {
                tag: FILES_TAG,
                token,
            } => self.token(token),
            Event::Monitor(m) => {
                self.monitor_event(m);
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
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
    }

    fn animating(&self, _surface: SurfaceId) -> bool {
        self.ui.animating()
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        for rect in View::frame(&mut self.ui, now).rects() {
            ctl.damage(surface, *rect);
        }
        self.settle_rows();
        for rect in self.ui.take_damage().rects() {
            ctl.damage(surface, *rect);
        }
    }
}

/// The app as main.rs starts it: this machine, this user.
pub fn system() -> MonitorApp {
    let user = os::uid();
    let names = crate::system::read(std::path::Path::new("/etc/passwd"))
        .map(|p| os::user_names(&p))
        .unwrap_or_default();
    let (auto_user, auto_system) = autostart::folders();
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    let mut apps = Apps::scan();
    for (program, add) in [
        ("sash-settings", Apps::add_settings as fn(&mut Apps)),
        ("sash-files", Apps::add_files),
        ("sash-software", Apps::add_software),
        ("sash-text-editor", Apps::add_text_editor),
        ("sash-system-monitor", Apps::add_system_monitor),
        ("sash-calculator", Apps::add_calculator),
        ("sash-calendar", Apps::add_calendar),
        ("sash-terminal", Apps::add_terminal),
    ] {
        if sash_ui::apps::built_in_installed(program) {
            add(&mut apps);
        }
    }
    MonitorApp::new(apps, user)
        .with_sampler(Sampler::system())
        .with_user_names(names)
        .with_lowest_nice(os::lowest_nice())
        .with_autostart(auto_user, auto_system, locale)
}
