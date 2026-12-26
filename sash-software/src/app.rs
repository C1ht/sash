// SPDX-License-Identifier: Apache-2.0

//! Software's window (owner, 2026-12-22: the store designs 62, 64 and 65;
//! docs/design.md "SOFTWARE"): its things in the window's bar (back, forward, search;
//! design 89), the sidebar and the page. Started by sash-wm it reads the settings (the
//! theme, the glass) and asks for blur.
//!
//! This file holds the state, the jobs, where one is and what a press does; what the
//! pages look like is in `bar` (the window's bar), `parts` (buttons, rows, pictures on an app's colour), `browse`
//! (Discover, a category, New and updated, search, a maker), `details` (an app, its
//! screenshots, reviews and what it can reach) and `manage` (Installed, Updates, the
//! dialogs and menus).
//!
//! Everything shown about an app comes from the AppStream catalogue, flatpak or the
//! online services and is client text, never logged. While `software.online` is on
//! (online.rs), ratings and reviews come from odrs.gnome.org and screenshots from
//! dl.flathub.org; off, or before the settings have said, nothing is fetched or shown
//! and the cache is deleted. Installs go to the user's installation; a job keeps
//! running when the window closes (the process exits after it).

mod bar;
mod browse;
mod details;
mod manage;
mod parts;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Key, Rect, Surface, Text, Ui, UiEvent, View,
    app::{App, Ctl, Event, SoftwarePlace, SurfaceId, WindowSpec},
    icon::IconLoader,
    input::{Input, Modifiers, Pointer},
    sidebar::{Sidebar, SidebarMode},
    theme::Theme,
    tree::{Align, Insets, Node, NodeId, Paint, Size},
    window_bar::{self, HEIGHT as BAR},
};

use crate::{
    catalog::{Catalog, Category, Listing},
    flatpak::{self, Flatpak, Installed, Outcome, Permissions, Reach, Reply, Request, Update},
    online::{self, Online, Ratings, Review, Stars},
};
use parts::{Composed, Raw};

/// docs/design.md, "SOFTWARE" (logical px).
pub const WINDOW: (u32, u32) = (1500, 978);
/// The bar's buttons and a search field, the page
/// scrolling below; every page lays out from there with the sidebar collapsed.
pub const MIN_WINDOW: (u32, u32) = (425, 300);
const WINDOW_RADIUS: u32 = 13;
const SIDEBAR: i32 = 233;
/// Under this window width the sidebar hides behind its button and lists have one
/// column; under WIDE they have two, from there three.
const NARROW: i32 = 900;
const WIDE: i32 = 1300;
const PAGE_MIN: i32 = NARROW - SIDEBAR - 1;
/// The page's widest column (the design's window), centred in a wider one (PROPOSAL).
const PAGE_MAX: i32 = 1198;
/// The page's scroll container.
const SCROLL: &str = "software.page";
/// Rows of a long list shown before "Show more" (PROPOSAL).
const LIST: usize = 60;

/// Wake tags: the flatpak worker, the catalogue's thread, the online worker.
pub const FLATPAK_WAKE: u64 = 1;
const CATALOG_WAKE: u64 = 2;
const ONLINE_WAKE: u64 = 3;
/// Activation tokens asked for: opening an app, opening a maker's website.
const OPEN_TAG: u64 = 1;
const WEB_TAG: u64 = 2;
/// The setting behind "Update apps by themselves" (owner, 2026-12-23; off at first).
const AUTO_UPDATE: &str = "software.auto_update";

/// A page of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Discover,
    Updates,
    Installed,
    Category(Category),
    /// New and updated, by day.
    New,
    Search,
    App(String),
    /// An app's ratings and reviews, and what it can reach.
    Reviews(String),
    Reach(String),
    /// The maker of this app.
    Maker(String),
}

/// What flatpak is asked to do with an app (or, for no app, with the shared parts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Install,
    Update,
    Remove,
    RemoveWithData,
    CleanUp,
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
    Back,
    Forward,
    Go(Page),
    /// The search field.
    Search,
    /// The magnifier where the search field has no room, and its end.
    OpenSearch,
    /// A word of the list under the search field.
    Word(String),
    /// An app of that list.
    Suggestion(String),
    Install(String),
    Update(String),
    UpdateAll,
    Retry(String),
    /// Stops the running job; takes a waiting one out; stops everything.
    Cancel,
    Drop(String),
    StopAll,
    Open(String),
    /// The dialog that asks before removing.
    AskRemove(String),
    /// Asks the shell to pin an installed app to the dock.
    Pin(String),
    /// The switch "Update apps by themselves".
    AutoUpdate(bool),
    CleanUp,
    /// The page's segmented choice, its list's order, its "Show more".
    Filter(usize),
    Sort(usize),
    More,
    Menu(Menu),
    /// Reviews with this many stars only (again: all of them).
    Stars(u8),
    /// The row of screenshots moves on, or back; one shown large.
    Shots(bool),
    Shot(usize),
    /// A switch of "What it can reach"; back to how the app came; the dialog before
    /// restarting it.
    Allow(Reach, bool),
    AsItCame,
    AskRestart(String),
    Website(String),
    CheckAgain,
    TryAgain,
    /// The installed list's own field.
    Find,
    /// In what lies over the window: close it, its action, its switch.
    Close,
    Confirm,
    WithData,
}

/// A menu under a button.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Menu {
    /// Behind the bar's three dots.
    Bar,
    Sort,
    /// An installed app's "...".
    App(String),
}

/// What lies over the window and takes the input.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Over {
    Menu(Menu),
    /// The screenshots of the app shown, large, at this one.
    Shots(usize),
    /// "X can open all your files".
    Install(String),
    Remove(String, bool),
    Restart(String),
    NoSpace(String),
}

/// Where the app stands with flatpak.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Making sure Flathub is there and its catalogue is read.
    Preparing,
    Ready,
    /// /usr/bin/flatpak is not installed.
    NoFlatpak,
    /// Flathub could not be reached (judged from flatpak's error).
    Offline,
    /// Flatpak failed, or the catalogue could not be read.
    Failed,
}

/// Something fetched: asked and not answered, answered, or failed.
#[derive(Clone)]
pub enum Fetched<T> {
    Waiting,
    Got(T),
    Failed,
}

/// What a page remembers besides which page it is.
#[derive(Clone, Default)]
struct Seen {
    filter: usize,
    sort: usize,
    /// How many times "Show more" was pressed.
    more: usize,
    stars: Option<u8>,
    /// The first screenshot of the row.
    shot: usize,
    /// The installed list's field.
    find: String,
}

/// A page left behind, to come back to as it was.
struct Visit {
    page: Page,
    seen: Seen,
    scroll: i32,
    query: String,
}

/// The running job's progress.
struct Running {
    percent: Option<u8>,
    /// When flatpak first gave a percentage, and which: the time left is judged from
    /// there.
    since: Option<(Instant, u8)>,
}

pub struct SoftwareApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    pub scale: f32,
    size: (i32, i32),
    /// The time, fixed in tests.
    clock: Option<u64>,
    pub status: Status,
    pub catalog: Option<Catalog>,
    /// How many people rated each app of the catalogue (0 without ratings).
    rated: Vec<u32>,
    pub installed: HashMap<String, Installed>,
    pub updates: Vec<Update>,
    /// When the updates were last read.
    checked: Option<u64>,
    /// Apps updated lately and how many days ago.
    updated: Vec<(String, u32)>,
    /// What cleaning up would free.
    unused: u64,
    /// When apps were last opened (the shell's list), by app id.
    opened_at: HashMap<String, u64>,
    /// An app's sandbox as it is and as it came, or None when flatpak could not read it.
    permissions: HashMap<String, Option<(Permissions, Permissions)>>,
    /// Downloads, in bytes.
    sizes: HashMap<String, u64>,
    asked: HashSet<String>,
    running_apps: HashSet<String>,
    /// An install waiting for the app's permissions (it may have to ask first).
    checking: Option<String>,
    /// An app Settings asked to show (sash_software_v1) before the catalogue was read.
    waiting_app: Option<String>,
    pub page: Page,
    seen: Seen,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    /// Where the page's scroll goes once it is built.
    scroll_to: Option<i32>,
    /// The field's text, and the search the results show.
    search: String,
    query: String,
    /// The list under the search field shows.
    typing: bool,
    search_field: Option<NodeId>,
    /// The bar has room for the search field all the time; if not, whether it is used.
    search_docked: bool,
    searching: bool,
    /// Where the window's bar is, its place in the page, what is in it and what of that
    /// is Software's; what did not fit.
    bar: window_bar::Place,
    built_bar: Option<window_bar::Built<Target>>,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Target>>,
    /// The rows of the open menu or of the list under the search field (Up and Down).
    rows: Vec<NodeId>,
    find_field: Option<NodeId>,
    /// The jobs in order, the first running.
    jobs: Vec<(Option<String>, Job)>,
    running: Option<Running>,
    /// "Update all": how many are done, of how many.
    batch: Option<(usize, usize)>,
    /// Jobs that failed, by app.
    failed: HashMap<String, (Job, Outcome)>,
    targets: Vec<(NodeId, Target)>,
    focus_after: Option<Target>,
    over: Option<Over>,
    modifiers: Modifiers,
    /// The sidebar: docked, hidden or over the page; the user's choice lasts for the
    /// session.
    pub sidebar: Sidebar,
    worker: Option<Flatpak>,
    waker: Option<sash_ui::app::Waker>,
    loading: Option<std::sync::mpsc::Receiver<Option<Catalog>>>,
    /// The window closed while a job ran: quit when it is done.
    closing: bool,
    /// Apps whose install ended after the window closed: the shell says so.
    pub finished: Vec<String>,
    /// Where the shell keeps what is pinned (read only); what was asked of sash-wm with
    /// no compositor (tests).
    pins: Option<PathBuf>,
    pub sent: Vec<(&'static str, String)>,
    opening: Option<String>,
    /// A stopped app to start again, once a token can be asked for.
    restarting: Option<String>,
    website: Option<String>,
    /// Opened apps and websites (tests: no launching).
    pub opened: Vec<String>,
    launch: bool,
    /// The data home (`$XDG_DATA_HOME`, else ~/.local/share): where the user's
    /// Flatpak installation exports desktop files.
    data_home: Option<PathBuf>,
    /// Free bytes on the disk the user's apps go to, as flatpak's worker last said.
    free: Option<u64>,
    /// The shell's list of opened apps.
    recents: Option<PathBuf>,
    online_config: Option<online::Config>,
    online: Option<Online>,
    online_wake: Option<Arc<dyn Fn(u64) + Send + Sync>>,
    /// `software.online` as the settings last said; None until they have (then nothing
    /// is fetched: an ordinary client gets no settings).
    online_on: Option<bool>,
    ratings: Fetched<Rc<Ratings>>,
    /// The app Flathub shows today.
    pick: Option<String>,
    /// By app id; only the app shown and the few before it.
    reviews: HashMap<String, Fetched<Rc<Vec<Review>>>>,
    /// Screenshots by link, and the links the page shown wants.
    shots: HashMap<String, Fetched<Rc<Raw>>>,
    wanted: Vec<String>,
    /// Pictures put together on an app's colour, kept while the page is built again.
    composed: HashMap<parts::Look, Rc<Composed>>,
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

impl SoftwareApp {
    pub fn new(data_home: Option<PathBuf>) -> Self {
        let theme = Theme::dark();
        let ui = Ui::new(Node::stack().named("Software"), theme, Surface::Chrome);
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
            clock: None,
            status: Status::Preparing,
            catalog: None,
            rated: Vec::new(),
            installed: HashMap::new(),
            updates: Vec::new(),
            checked: None,
            updated: Vec::new(),
            unused: 0,
            opened_at: HashMap::new(),
            permissions: HashMap::new(),
            sizes: HashMap::new(),
            asked: HashSet::new(),
            running_apps: HashSet::new(),
            checking: None,
            waiting_app: None,
            page: Page::Discover,
            seen: Seen::default(),
            back: Vec::new(),
            forward: Vec::new(),
            scroll_to: None,
            search: String::new(),
            query: String::new(),
            typing: false,
            search_field: None,
            search_docked: true,
            searching: false,
            bar: window_bar::Place::default(),
            built_bar: None,
            bar_items: Vec::new(),
            moved: Vec::new(),
            rows: Vec::new(),
            find_field: None,
            jobs: Vec::new(),
            running: None,
            batch: None,
            failed: HashMap::new(),
            targets: Vec::new(),
            focus_after: None,
            over: None,
            modifiers: Modifiers::default(),
            sidebar: Sidebar::new(),
            worker: None,
            waker: None,
            loading: None,
            closing: false,
            finished: Vec::new(),
            pins: None,
            sent: Vec::new(),
            opening: None,
            restarting: None,
            website: None,
            opened: Vec::new(),
            launch: true,
            data_home,
            free: None,
            recents: None,
            online_config: None,
            online: None,
            online_wake: None,
            online_on: None,
            ratings: Fetched::Waiting,
            pick: None,
            reviews: HashMap::new(),
            shots: HashMap::new(),
            wanted: Vec::new(),
            composed: HashMap::new(),
        };
        app.rebuild();
        app
    }

    /// Opens the window and starts the flatpak worker.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Software".into(),
            app_id: "sash-software".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
        self.blur = ctl.has_blur();
        self.apply_theme();
        let waker = ctl.waker();
        self.waker = Some(waker.clone());
        let worker = Flatpak::system(move || waker.wake(FLATPAK_WAKE));
        worker.send(Request::Prepare);
        self.worker = Some(worker);
        let wake = ctl.waker();
        self.connect_online(Arc::new(move |tag| wake.wake(tag)));
        self.rebuild();
    }

    /// The online worker can now wake the window. sash-ui delivers the first settings
    /// before `start` (in its first round trips): if they already said on, the worker
    /// starts here (found on the owner's machine: it never started).
    pub fn connect_online(&mut self, wake: Arc<dyn Fn(u64) + Send + Sync>) {
        self.online_wake = Some(wake);
        if self.online_shown() {
            self.start_online();
            self.ask_online();
            self.rebuild();
        }
    }

    /// Whether the online worker runs (tests).
    pub fn online_running(&self) -> bool {
        self.online.is_some()
    }

    /// Whether the ratings arrived (tests).
    pub fn ratings_arrived(&self) -> bool {
        matches!(self.ratings, Fetched::Got(_))
    }

    /// Another icon loader (tests: no machine icons in goldens).
    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    /// A fixed time (tests: "Today", "New" and the feature never change).
    pub fn with_clock(mut self, secs: u64) -> Self {
        self.clock = Some(secs);
        self.rebuild();
        self
    }

    /// Fetches from `config` while `software.online` is on (system(): the real
    /// services and the session's cache).
    pub fn with_online(mut self, config: online::Config) -> Self {
        self.online_config = Some(config);
        self
    }

    /// Where the shell keeps which apps were opened, and when.
    pub fn with_recents(mut self, path: Option<PathBuf>) -> Self {
        self.recents = path;
        self
    }

    /// Where the shell keeps the apps pinned to the dock.
    pub fn with_pins(mut self, path: Option<PathBuf>) -> Self {
        self.pins = path;
        self
    }

    /// Whether the dock has this app pinned already.
    fn pinned(&self, id: &str) -> bool {
        const MAX: u64 = 16 * 1024;
        let Some(path) = &self.pins else { return false };
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX)
            && std::fs::read_to_string(path).is_ok_and(|text| {
                text.lines()
                    .any(|l| l.trim().strip_suffix(".desktop") == Some(id))
            })
    }

    /// Opening an app or a website records it instead of starting it (tests).
    pub fn without_launching(mut self) -> Self {
        self.launch = false;
        self
    }

    /// The window's surface without a compositor (tests: input reaches the window).
    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    /// Seconds since 1970.
    fn now(&self) -> u64 {
        self.clock.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        })
    }

    fn ask(&self, request: Request) {
        if let Some(w) = &self.worker {
            w.send(request);
        }
    }

    // ---- State ---------------------------------------------------------------------

    /// The catalogue was read (from the worker; tests call it directly).
    pub fn set_catalog(&mut self, catalog: Catalog) {
        self.catalog = Some(catalog);
        self.status = Status::Ready;
        self.count_ratings();
        if let Some(id) = self.waiting_app.take() {
            self.open_place(SoftwarePlace::App(id));
            return;
        }
        self.ask_online();
        self.rebuild();
    }

    fn count_ratings(&mut self) {
        let ratings = match &self.ratings {
            Fetched::Got(r) => Some(r.clone()),
            _ => None,
        };
        self.rated = self
            .catalog
            .iter()
            .flat_map(|c| c.apps())
            .map(|a| {
                ratings
                    .as_ref()
                    .and_then(|r| online::rating_of(r, a))
                    .map_or(0, Stars::total)
            })
            .collect();
    }

    /// Where Settings asked Software to go (sash_software_v1): its Updates, or an
    /// app's page when the catalogue or the installed list knows the app (before the
    /// catalogue is read, the app waits for it). An app nothing knows is ignored.
    pub fn open_place(&mut self, place: SoftwarePlace) {
        match place {
            SoftwarePlace::Updates => {
                self.waiting_app = None;
                self.go(Page::Updates);
            }
            SoftwarePlace::App(id) => {
                if !crate::catalog::valid_app_id(&id) {
                    return;
                }
                if self.catalog.is_none() {
                    self.waiting_app = Some(id);
                    return;
                }
                if self.listing(&id).is_some() || self.installed.contains_key(&id) {
                    self.go(Page::App(id));
                }
            }
        }
    }

    /// What flatpak says is installed and can be updated (tests call it directly).
    pub fn set_installed(&mut self, installed: Vec<Installed>, updates: Vec<Update>) {
        self.installed = installed.into_iter().map(|a| (a.id.clone(), a)).collect();
        self.updates = updates;
        self.rebuild();
    }

    pub fn set_status(&mut self, status: Status) {
        self.status = status;
        self.rebuild();
    }

    /// The worker's replies.
    pub fn reply(&mut self, reply: Reply) {
        match reply {
            Reply::Ready(path) => return self.load_catalog(path),
            Reply::NoFlatpak => self.status = Status::NoFlatpak,
            Reply::Offline => self.status = Status::Offline,
            Reply::Failed => self.status = Status::Failed,
            Reply::Installed(list) => {
                self.installed = list.into_iter().map(|a| (a.id.clone(), a)).collect();
            }
            Reply::Updates(list) => {
                self.updates = list;
                self.checked = Some(self.now());
            }
            Reply::Permissions(id, now, came) => {
                self.permissions.insert(id.clone(), Some((now, came)));
                self.checked_permissions(&id);
            }
            Reply::PermissionsUnknown(id) => {
                self.permissions.insert(id.clone(), None);
                self.checked_permissions(&id);
            }
            Reply::Size(id, bytes) => {
                self.sizes.insert(id, bytes);
            }
            Reply::Free(bytes) => self.free = Some(bytes),
            Reply::Running(list) => self.running_apps = list.into_iter().collect(),
            Reply::Stopped(id) => {
                self.running_apps.remove(&id);
                self.restarting = Some(id);
            }
            Reply::Unused(bytes) => self.unused = bytes,
            Reply::Updated(list) => self.updated = list,
            Reply::Progress { percent, .. } => {
                let since = match (&self.running, percent) {
                    (Some(r), Some(p)) if r.since.is_none() => Some((Instant::now(), p)),
                    (Some(r), _) => r.since,
                    (None, _) => None,
                };
                self.running = Some(Running { percent, since });
            }
            Reply::Done { id, outcome } => self.job_done(id, outcome),
        }
        self.rebuild();
    }

    /// Reads the catalogue on a thread of its own (a quarter of a second and some
    /// 200 MiB at its peak for Flathub's, measured), then wakes the window; without a
    /// window (tests) at once.
    fn load_catalog(&mut self, path: PathBuf) {
        let Some(waker) = self.waker.clone() else {
            match Catalog::load(&path) {
                Ok(catalog) => self.set_catalog(catalog),
                Err(_) => self.set_status(Status::Failed),
            }
            return;
        };
        let (send, receive) = std::sync::mpsc::channel();
        self.loading = Some(receive);
        let spawned = std::thread::Builder::new()
            .name("catalogue".into())
            .spawn(move || {
                let _ = send.send(Catalog::load(&path).ok());
                waker.wake(CATALOG_WAKE);
            });
        if spawned.is_err() {
            self.loading = None;
            self.set_status(Status::Failed);
        }
    }

    fn catalog_loaded(&mut self) {
        let Some(receive) = &self.loading else {
            return;
        };
        let failed = match receive.try_recv() {
            Ok(Some(catalog)) => {
                self.loading = None;
                return self.set_catalog(catalog);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            _ => true,
        };
        self.loading = None;
        // A catalogue already shown stays when a newer one could not be read.
        if failed && self.catalog.is_none() {
            self.set_status(Status::Failed);
        }
    }

    // ---- Jobs ----------------------------------------------------------------------

    /// No job queued or running.
    pub fn idle(&self) -> bool {
        self.jobs.is_empty()
    }

    /// The jobs in order, the first running (tests).
    pub fn jobs(&self) -> &[(Option<String>, Job)] {
        &self.jobs
    }

    fn queue(&mut self, job: Job, id: Option<String>) {
        if self.jobs.iter().any(|(j, _)| *j == id) {
            return;
        }
        let request = match (job, &id) {
            (Job::Update, id) => Request::Update(id.clone()),
            (Job::CleanUp, _) => Request::CleanUp,
            (_, None) => return,
            (Job::Install, Some(id)) => Request::Install(id.clone()),
            (Job::Remove, Some(id)) => Request::Remove(id.clone()),
            (Job::RemoveWithData, Some(id)) => Request::RemoveWithData(id.clone()),
        };
        if let Some(id) = &id {
            self.failed.remove(id);
        }
        self.jobs.push((id, job));
        self.ask(request);
    }

    fn job_done(&mut self, id: Option<String>, outcome: Outcome) {
        let Some(at) = self.jobs.iter().position(|(j, _)| *j == id) else {
            return;
        };
        let (_, job) = self.jobs.remove(at);
        if at == 0 {
            self.running = None;
        }
        if job == Job::Update
            && id.is_some()
            && let Some((done, _)) = &mut self.batch
        {
            *done += 1;
        }
        if self.jobs.is_empty() {
            self.batch = None;
        }
        // The lists as they will be: the worker reads them again after each job.
        if outcome == Outcome::Ok {
            match (&id, job) {
                (Some(id), Job::Install) => {
                    if self.closing {
                        self.finished.push(id.clone());
                    }
                    let version = self.listing(id).and_then(|l| l.version.clone());
                    self.installed
                        .entry(id.clone())
                        .or_insert_with(|| Installed {
                            id: id.clone(),
                            version: version.unwrap_or_else(|| ClientText::from("")),
                            size: None,
                        });
                    // Read again: an installed app's can be changed.
                    self.permissions.remove(id);
                    self.asked.remove(id);
                }
                (Some(id), Job::Update) => {
                    self.updates.retain(|u| u.id != *id);
                    self.updated.retain(|(u, _)| u != id);
                    self.updated.insert(0, (id.clone(), 0));
                }
                (Some(id), Job::Remove | Job::RemoveWithData) => {
                    self.installed.remove(id);
                    self.updates.retain(|u| u.id != *id);
                    self.permissions.remove(id);
                    self.asked.remove(id);
                    self.ask(Request::Unused);
                }
                (_, Job::CleanUp) => self.unused = 0,
                _ => {}
            }
            self.ask_page();
            return;
        }
        let Some(id) = id.filter(|_| outcome != Outcome::Cancelled) else {
            return;
        };
        self.failed.insert(id.clone(), (job, outcome));
        if outcome == Outcome::NoSpace {
            self.show_over(Over::NoSpace(id));
        }
    }

    /// Install was pressed: an app that asks for every file is asked about first, once
    /// flatpak has said what it asks for.
    fn install(&mut self, id: String) {
        // What it downloads does not fit: said before anything is fetched.
        if let (Some(size), Some(free)) = (self.sizes.get(&id), self.free)
            && *size > free
        {
            self.checking = None;
            return self.show_over(Over::NoSpace(id));
        }
        match self.permissions.get(&id) {
            Some(Some((_, came))) if came.every_file() => {
                self.checking = None;
                self.show_over(Over::Install(id));
            }
            Some(_) => {
                self.checking = None;
                self.queue(Job::Install, Some(id));
            }
            None => {
                self.failed.remove(&id);
                self.checking = Some(id.clone());
                if self.asked.insert(id.clone()) {
                    // The size first: whether it fits is known when this is answered.
                    self.ask(Request::Size(id.clone()));
                    self.ask(Request::Permissions(id));
                }
            }
        }
    }

    fn checked_permissions(&mut self, id: &str) {
        if self.checking.as_deref() == Some(id) {
            self.install(id.to_owned());
        }
    }

    fn update_all(&mut self) {
        let ids: Vec<String> = self.updates.iter().map(|u| u.id.clone()).collect();
        let before = self.jobs.len();
        for id in ids {
            self.queue(Job::Update, Some(id));
        }
        self.batch = Some((0, self.jobs.len() - before));
        // The shared parts the apps run on.
        self.queue(Job::Update, None);
    }

    // ---- Where one is --------------------------------------------------------------

    pub fn go(&mut self, page: Page) {
        self.typing = false;
        if page == self.page {
            return;
        }
        self.searching = false;
        let visit = self.leave(page);
        self.back.push(visit);
        self.forward.clear();
        self.entered(0);
    }

    /// The page shown, put away, `page` in its place.
    fn leave(&mut self, page: Page) -> Visit {
        Visit {
            page: std::mem::replace(&mut self.page, page),
            seen: std::mem::take(&mut self.seen),
            scroll: self.ui.scroll_offset(SCROLL).map_or(0, |(at, _)| at),
            query: self.query.clone(),
        }
    }

    /// Shows the results of `query` (a new page; from results, in their place).
    pub fn search_for(&mut self, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        self.search = query.to_owned();
        self.typing = false;
        if self.page == Page::Search {
            self.query = query.to_owned();
            self.seen = Seen::default();
            self.entered(0);
            return;
        }
        let visit = self.leave(Page::Search);
        self.back.push(visit);
        self.forward.clear();
        self.query = query.to_owned();
        self.entered(0);
    }

    fn entered(&mut self, scroll: i32) {
        self.over = None;
        self.scroll_to = Some(scroll);
        self.ask_page();
        self.ask_online();
        self.rebuild();
    }

    /// Asks flatpak for what the page shows and is not known yet.
    fn ask_page(&mut self) {
        match self.page.clone() {
            Page::App(id) => {
                if self.asked.insert(id.clone()) {
                    self.ask(Request::Permissions(id.clone()));
                    if !self.installed.contains_key(&id) {
                        self.ask(Request::Size(id));
                    }
                }
            }
            Page::Reach(id) => {
                self.ask(Request::Running);
                if self.asked.insert(id.clone()) {
                    self.ask(Request::Permissions(id));
                }
            }
            Page::Installed => {
                self.read_recents();
                self.ask(Request::Unused);
            }
            Page::Updates => self.ask(Request::History),
            _ => {}
        }
    }

    fn step(&mut self, back: bool) {
        let from = if back {
            &mut self.back
        } else {
            &mut self.forward
        };
        let Some(to) = from.pop() else {
            return;
        };
        let visit = self.leave(to.page);
        if back {
            self.forward.push(visit);
        } else {
            self.back.push(visit);
        }
        self.seen = to.seen;
        self.query = to.query;
        if self.page == Page::Search {
            self.search = self.query.clone();
        }
        self.typing = false;
        self.entered(to.scroll);
    }

    pub fn go_back(&mut self) {
        self.step(true);
    }

    pub fn go_forward(&mut self) {
        self.step(false);
    }

    fn listing(&self, id: &str) -> Option<&Listing> {
        self.catalog.as_ref().and_then(|c| c.get(id))
    }

    /// When the shell last opened each Flatpak app ("Last opened"): its own list of the
    /// last 20, lines of seconds and a desktop file's name.
    fn read_recents(&mut self) {
        use std::io::Read;
        const CAP: u64 = 16 << 10;
        self.opened_at.clear();
        let Some(file) = self
            .recents
            .as_ref()
            .and_then(|p| std::fs::File::open(p).ok())
            .filter(|f| f.metadata().is_ok_and(|m| m.is_file()))
        else {
            return;
        };
        let mut text = String::new();
        if file.take(CAP).read_to_string(&mut text).is_err() {
            return;
        }
        for line in text.lines() {
            if let Some((at, id)) = line.split_once('\t')
                && let Ok(at) = at.parse::<u64>()
                && let Some(id) = id.strip_suffix(".desktop")
                && crate::catalog::valid_app_id(id)
            {
                let newest = self.opened_at.entry(id.to_owned()).or_default();
                *newest = at.max(*newest);
            }
        }
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    fn light(&self) -> bool {
        self.value("appearance") == "light"
    }

    fn apply_theme(&mut self) {
        let mode = if self.light() {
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
    }

    /// Sets a setting as sash-wm would send it, then its "done" (tests: the light
    /// theme, `software.online`).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.apply_theme();
        self.apply_online();
        self.rebuild();
    }

    // ---- Online --------------------------------------------------------------------

    /// Follows `software.online`: on, the worker starts (if there is one to start);
    /// off, it stops, everything fetched is dropped and the cache is deleted (also
    /// when it was already off at start: a cache left by an earlier run goes).
    fn apply_online(&mut self) {
        let on = self.value("software.online") == "on";
        if self.online_on == Some(on) {
            return;
        }
        self.online_on = Some(on);
        if on {
            self.start_online();
            self.ask_online();
            return;
        }
        if let Some(worker) = self.online.take() {
            worker.forget();
        }
        if let Some(cache) = self.online_config.as_ref().and_then(|c| c.cache.as_deref()) {
            online::forget_cache(cache);
        }
        self.ratings = Fetched::Waiting;
        self.count_ratings();
        self.pick = None;
        self.reviews.clear();
        self.shots.clear();
        self.composed.clear();
        if matches!(self.over, Some(Over::Shots(_))) {
            self.over = None;
        }
    }

    /// Whether the online parts are shown.
    pub fn online_shown(&self) -> bool {
        self.online_on == Some(true)
    }

    fn start_online(&mut self) {
        if self.online.is_some() {
            return;
        }
        let (Some(config), Some(wake)) = (self.online_config.clone(), self.online_wake.clone())
        else {
            return;
        };
        let worker = Online::start(config, move || wake(ONLINE_WAKE));
        if let Some(l) = sash_ui::clock::local(self.now() as i64) {
            let day = format!("{:04}-{:02}-{:02}", l.year, l.month + 1, l.day);
            worker.send(online::Request::Pick(day));
        }
        worker.send(online::Request::Ratings);
        self.online = Some(worker);
    }

    /// Asks for the shown app's reviews (forgetting all but the last few apps').
    fn ask_online(&mut self) {
        // Nothing is marked asked without a worker to ask (it starts with the window).
        if !self.online_shown() || self.online.is_none() {
            return;
        }
        let (Page::App(id) | Page::Reviews(id)) = &self.page else {
            return;
        };
        let Some(l) = self.listing(id) else {
            return;
        };
        let (key, app_id) = (
            l.id.clone(),
            l.component_id.clone().unwrap_or_else(|| l.id.clone()),
        );
        if self.reviews.contains_key(&key) {
            return;
        }
        if self.reviews.len() > 8 {
            self.reviews.clear();
        }
        self.reviews.insert(key.clone(), Fetched::Waiting);
        if let Some(worker) = &self.online {
            worker.send(online::Request::Reviews { key, app_id });
        }
    }

    /// Asks for the screenshots the page just built wants, and forgets old ones.
    fn ask_shots(&mut self) {
        /// Screenshots kept for the pages before this one (1.3 MB each as Flathub
        /// serves them).
        const KEPT: usize = 21;
        if !self.online_shown() {
            return;
        }
        if self.shots.len() > KEPT {
            let wanted: HashSet<&String> = self.wanted.iter().collect();
            self.shots.retain(|url, _| wanted.contains(url));
        }
        let shots = &self.shots;
        self.composed
            .retain(|look, _| look.shots.iter().all(|(url, _)| shots.contains_key(url)));
        let Some(worker) = &self.online else {
            return;
        };
        for url in &self.wanted {
            if !self.shots.contains_key(url) {
                self.shots.insert(url.clone(), Fetched::Waiting);
                worker.send(online::Request::Shot(url.clone()));
            }
        }
    }

    /// An answer from the online worker (tests call it directly). Ignored once
    /// `software.online` is off, and for what is not shown any more.
    pub fn online_reply(&mut self, reply: online::Reply) {
        if !self.online_shown() {
            return;
        }
        match reply {
            online::Reply::Ratings(r) => {
                self.ratings = r.map_or(Fetched::Failed, |r| Fetched::Got(Rc::new(r)));
                self.count_ratings();
            }
            online::Reply::Pick(id) => self.pick = id,
            online::Reply::Reviews { key, reviews } => {
                if matches!(&self.page, Page::App(id) | Page::Reviews(id) if *id == key) {
                    let got = reviews.map_or(Fetched::Failed, |r| Fetched::Got(Rc::new(r)));
                    self.reviews.insert(key, got);
                }
            }
            online::Reply::Shot { url, shot } => {
                if self.wanted.contains(&url) {
                    let got = shot.map_or(Fetched::Failed, |s| Fetched::Got(Rc::new(Raw::new(s))));
                    self.shots.insert(url, got);
                }
            }
        }
        self.rebuild();
    }

    /// The online worker's answers that arrived.
    pub fn drain_online(&mut self) {
        let replies = self
            .online
            .as_ref()
            .map(Online::replies)
            .unwrap_or_default();
        for reply in replies {
            self.online_reply(reply);
        }
    }

    /// An app's ratings while they are shown: None when off or not fetched.
    fn stars_of(&self, listing: Option<&Listing>) -> Option<Stars> {
        let Fetched::Got(ratings) = &self.ratings else {
            return None;
        };
        if !self.online_shown() {
            return None;
        }
        online::rating_of(ratings, listing?).copied()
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

    /// The bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: window_bar::Place) {
        if self.bar != bar {
            self.bar = bar;
            self.ui.set_clear_top(bar.clear_top());
            self.rebuild();
        }
    }

    /// What in the bar is Software's (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    // ---- Building ------------------------------------------------------------------

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    /// The control that does `target`: one in what lies over the page before the same
    /// one on the page under it.
    fn node_of(&self, target: &Target) -> Option<NodeId> {
        let of = |live: bool| {
            self.targets
                .iter()
                .find(|(n, t)| t == target && (!live || self.ui.tree().is_focusable(*n)))
                .map(|(n, _)| *n)
        };
        of(true).or_else(|| of(false))
    }

    /// Whether the window is too narrow for the sidebar and more than one column.
    fn narrow(&self) -> bool {
        self.size.0 < NARROW
    }

    /// How many columns a list of apps has.
    fn columns(&self) -> usize {
        match self.size.0 {
            ..NARROW => 1,
            NARROW..WIDE => 2,
            _ => 3,
        }
    }

    /// The page's width beside the sidebar.
    fn page_width(&self) -> i32 {
        let side = if self.sidebar.docked() {
            SIDEBAR + 1
        } else {
            0
        };
        (self.size.0 - side).max(1)
    }

    /// The width of a page's column inside paddings of `pad`.
    fn column_width(&self, pad: i32) -> i32 {
        (self.page_width() - 2 * pad).clamp(1, PAGE_MAX)
    }

    pub fn rebuild(&mut self) {
        let focused = self.ui.focused().and_then(|f| self.target(f));
        self.ui.begin_batch();
        let (main, anchor) = self.rebuild_now();
        self.ui.end_batch();
        // What lies over the page, after the layout: the list under the search field and
        // the bar's menu go under what is in the bar.
        self.ui.begin_batch();
        self.build_layers(main, anchor);
        if let Some(t) = self.focus_after.take().or(focused) {
            // What was in the bar may be behind the three dots now.
            let in_bar = matches!(
                t,
                Target::Sidebar
                    | Target::Back
                    | Target::Forward
                    | Target::Search
                    | Target::OpenSearch
            );
            let menu = || self.node_of(&Target::Menu(Menu::Bar)).filter(|_| in_bar);
            self.ui.refocus(self.node_of(&t).or_else(menu));
        }
        self.ui.end_batch();
        self.settle_bar();
        if let Some(to) = self.scroll_to.take() {
            self.ui.set_scroll_offset(SCROLL, to);
        }
        self.ask_shots();
    }

    /// The bar, the sidebar and the page. Comes back with the node that holds them and
    /// where the open menu's button was.
    fn rebuild_now(&mut self) -> (NodeId, Option<Rect>) {
        // The fields' selection and caret outlive the page built again.
        let edit = |ui: &Ui, field: Option<NodeId>| field.and_then(|f| ui.field_edit(f));
        let search_edit = edit(&self.ui, self.search_field);
        let find_edit = edit(&self.ui, self.find_field);
        // Where a menu's button was (the menu is placed under it before the new page
        // is laid out).
        let anchor = match &self.over {
            Some(Over::Menu(menu)) => self
                .node_of(&Target::Menu(menu.clone()))
                .and_then(|n| self.ui.tree().get(n))
                .map(Node::rect),
            _ => None,
        };
        self.targets.clear();
        self.wanted.clear();
        self.rows.clear();
        self.search_field = None;
        self.find_field = None;
        let root = self.ui.root();
        let children = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        let fill = |node: Node| node.width(Size::Flex(1)).height(Size::Flex(1));
        let main = self.ui.add(root, fill(Node::column()));
        self.build_bar(main);
        // The body, and the sidebar over it when a narrow window shows it there.
        let area = self.ui.add(main, fill(Node::stack()).align(Align::Start));
        let body = self.ui.add(area, fill(Node::row()));
        if self.sidebar.docked() {
            self.build_sidebar(body);
            self.ui.add(body, parts::vline());
        }
        let content = self.ui.add(
            body,
            fill(Node::column())
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .align(Align::Center)
                .scrolls(SCROLL),
        );
        self.build_page(content);
        if self.sidebar.mode() == SidebarMode::Over {
            // The page waits under it: a press there closes it (`intercept`).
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
        for (field, edit) in [
            (self.search_field, search_edit),
            (self.find_field, find_edit),
        ] {
            if let (Some(field), Some(edit)) = (field, edit) {
                self.ui.set_field_edit(field, edit);
            }
        }
        (main, anchor)
    }

    fn build_layers(&mut self, main: NodeId, anchor: Option<Rect>) {
        let root = self.ui.root();
        let fill = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Start);
        if self.typing && self.over.is_none() {
            let layer = self.ui.add(root, fill.clone());
            self.build_suggestions(layer);
        }
        let Some(over) = self.over.clone() else {
            return;
        };
        self.ui.set_inert(main, true);
        // A dialog and its scrim leave the bar free: the window can still be moved.
        let below = Node::stack()
            .at(0, BAR)
            .width(Size::Fixed(self.size.0))
            .height(Size::Fixed((self.size.1 - BAR).max(1)))
            .align(Align::Start);
        let layer = self.ui.add(root, fill);
        let layer = match over {
            Over::Menu(_) | Over::Shots(_) => layer,
            _ => self.ui.add(layer, below),
        };
        self.build_over(layer, over, anchor);
    }

    fn build_page(&mut self, content: NodeId) {
        // What is installed shows without the catalogue; the rest needs it.
        let own = matches!(self.page, Page::Installed | Page::Updates);
        match self.status {
            Status::Ready => {}
            Status::NoFlatpak => return self.build_status(content),
            _ if own => {}
            Status::Preparing => return self.build_skeleton(content),
            _ => return self.build_status(content),
        }
        match self.page.clone() {
            Page::Discover => self.build_discover(content),
            Page::Category(c) => self.build_category(content, c),
            Page::New => self.build_new(content),
            Page::Search => self.build_search(content),
            Page::Maker(id) => self.build_maker(content, &id),
            Page::App(id) => self.build_app(content, &id),
            Page::Reviews(id) => self.build_reviews(content, &id),
            Page::Reach(id) => self.build_reach(content, &id),
            Page::Installed => self.build_installed(content),
            Page::Updates => self.build_updates(content),
        }
    }

    // ---- Acting --------------------------------------------------------------------

    fn show_over(&mut self, over: Over) {
        self.typing = false;
        self.sidebar.close_over();
        // A dialog starts on the button that changes nothing.
        self.focus_after = Some(match &over {
            Over::Menu(_) => return self.over = Some(over),
            _ => Target::Close,
        });
        self.over = Some(over);
    }

    /// Closes what lies over the window; the keyboard goes back to what opened it.
    fn close_over(&mut self) {
        self.focus_after = match self.over.take() {
            Some(Over::Menu(menu)) => Some(Target::Menu(menu)),
            Some(Over::Shots(i)) => Some(Target::Shot(i)),
            // From the installed list it was asked for in the app's menu.
            Some(Over::Remove(id, _)) if self.page == Page::Installed => {
                Some(Target::Menu(Menu::App(id)))
            }
            Some(Over::Remove(id, _)) => Some(Target::AskRemove(id)),
            Some(Over::Install(id)) => Some(Target::Install(id)),
            Some(Over::Restart(id)) => Some(Target::AskRestart(id)),
            Some(Over::NoSpace(id)) if self.failed.contains_key(&id) => Some(Target::Retry(id)),
            Some(Over::NoSpace(id)) => Some(Target::Install(id)),
            None => None,
        };
        self.rebuild();
    }

    /// The dialog's action.
    fn confirm(&mut self) {
        match self.over.take() {
            Some(Over::Install(id)) => self.queue(Job::Install, Some(id)),
            Some(Over::Remove(id, data)) => {
                let job = if data {
                    Job::RemoveWithData
                } else {
                    Job::Remove
                };
                self.queue(job, Some(id));
            }
            Some(Over::Restart(id)) => self.ask(Request::Stop(id)),
            // The largest apps first: something to remove.
            Some(Over::NoSpace(_)) => {
                self.go(Page::Installed);
                self.seen.sort = manage::BY_SPACE;
            }
            _ => {}
        }
        self.rebuild();
    }

    /// Something for sash-wm: a setting, or a word for the shell.
    fn send(&mut self, key: &'static str, value: String, ctl: Option<&mut Ctl>) {
        match ctl {
            Some(ctl) => ctl.set_setting(key, &value),
            None => self.sent.push((key, value)),
        }
    }

    /// The large screenshots, one on or back.
    fn turn_shot(&mut self, on: bool) {
        let Page::App(id) = &self.page else { return };
        let count = self.listing(id).map_or(0, |l| l.screenshots.len());
        if let Some(Over::Shots(i)) = &mut self.over {
            let to = if on { *i + 1 } else { i.wrapping_sub(1) };
            if to < count {
                *i = to;
                self.rebuild();
            }
        }
    }

    fn press(&mut self, target: Target, ctl: Option<&mut Ctl>) {
        self.focus_after = Some(target.clone());
        // Anything chosen while the sidebar shows over the page closes it.
        if target != Target::Sidebar {
            self.sidebar.close_over();
        }
        // A choice in a menu closes it.
        if matches!(self.over, Some(Over::Menu(_))) {
            if self.over == Some(Over::Menu(Menu::Bar)) {
                self.focus_after = Some(Target::Menu(Menu::Bar));
            }
            self.over = None;
        }
        match target {
            Target::Sidebar => return self.toggle_sidebar(),
            Target::Back => return self.go_back(),
            Target::Forward => return self.go_forward(),
            Target::Go(page) => self.go(page),
            Target::OpenSearch => return self.open_search(),
            Target::Search => {
                let query = self.search.clone();
                self.search_for(&query);
            }
            Target::Word(word) => {
                self.search_for(&word);
                self.focus_after = Some(Target::Search);
            }
            Target::Suggestion(id) => self.go(Page::App(id)),
            Target::Install(id) => self.install(id),
            Target::Update(id) => self.queue(Job::Update, Some(id)),
            Target::UpdateAll => self.update_all(),
            Target::Retry(id) => match self.failed.remove(&id) {
                Some((Job::Install, _)) | None => self.install(id),
                Some((job, _)) => self.queue(job, Some(id)),
            },
            Target::Cancel => self.ask(Request::Cancel),
            Target::Drop(id) => {
                if self.checking.as_deref() == Some(id.as_str()) {
                    self.checking = None;
                } else {
                    self.ask(Request::Drop(id));
                }
            }
            Target::StopAll => self.ask(Request::CancelAll),
            Target::Open(id) => match ctl {
                Some(ctl) => {
                    self.opening = Some(id);
                    ctl.token(OPEN_TAG, self.surface);
                }
                None => self.opened.push(id),
            },
            Target::AskRemove(id) => self.show_over(Over::Remove(id, false)),
            Target::CleanUp => self.queue(Job::CleanUp, None),
            Target::Pin(id) => {
                self.focus_after = Some(Target::Menu(Menu::App(id.clone())));
                self.send("dock.pin", id, ctl);
            }
            Target::AutoUpdate(on) => {
                let value = if on { "on" } else { "off" };
                self.focus_after = Some(Target::AutoUpdate(!on));
                self.values.insert(AUTO_UPDATE.into(), value.into());
                self.send(AUTO_UPDATE, value.into(), ctl);
            }
            Target::Filter(i) => {
                self.seen.filter = i;
                self.seen.more = 0;
            }
            Target::Sort(i) => {
                self.seen.sort = i;
                self.focus_after = Some(Target::Menu(Menu::Sort));
            }
            Target::More => self.seen.more += 1,
            Target::Menu(menu) => self.show_over(Over::Menu(menu)),
            Target::Stars(n) => {
                self.seen.stars = (self.seen.stars != Some(n)).then_some(n);
            }
            Target::Shots(on) => {
                self.seen.shot = if on {
                    self.seen.shot + 1
                } else {
                    self.seen.shot.saturating_sub(1)
                };
            }
            // From the row it opens; from the small pictures under it, it changes.
            Target::Shot(i) => {
                if matches!(self.over, Some(Over::Shots(_))) {
                    self.over = Some(Over::Shots(i));
                } else {
                    self.show_over(Over::Shots(i));
                }
            }
            Target::Allow(reach, on) => {
                if let Page::Reach(id) = &self.page {
                    self.ask(Request::Allow(id.clone(), reach, on));
                }
            }
            Target::AsItCame => {
                if let Page::Reach(id) = &self.page {
                    self.ask(Request::AsItCame(id.clone()));
                }
            }
            Target::AskRestart(id) => self.show_over(Over::Restart(id)),
            Target::Website(host) => match ctl {
                Some(ctl) => {
                    self.website = Some(host);
                    ctl.token(WEB_TAG, self.surface);
                }
                None => self.opened.push(host),
            },
            Target::CheckAgain => self.check_again(),
            Target::TryAgain => {
                self.status = Status::Preparing;
                self.ask(Request::Prepare);
            }
            Target::Find => {}
            Target::Close => return self.close_over(),
            Target::Confirm => return self.confirm(),
            Target::WithData => {
                if let Some(Over::Remove(_, data)) = &mut self.over {
                    *data = !*data;
                }
            }
        }
        self.rebuild();
    }

    /// Reads the catalogue and the updates again (Ctrl+R).
    fn check_again(&mut self) {
        self.ask(Request::RefreshCatalogue);
        self.ask(Request::Updates);
    }

    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    if let Some(target) = self.target(node) {
                        self.press(target, ctl.as_deref_mut());
                    }
                }
                UiEvent::TextChanged(node) => {
                    let text: String = self
                        .ui
                        .field_text(node)
                        .unwrap_or_default()
                        .chars()
                        .take(128)
                        .collect();
                    // Rebuilding puts the text back in the field: not a change.
                    if Some(node) == self.search_field && text != self.search {
                        self.search = text;
                        self.typing = !self.search.trim().is_empty();
                        self.rebuild();
                    } else if Some(node) == self.find_field && text != self.seen.find {
                        self.seen.find = text;
                        self.rebuild();
                    }
                }
                UiEvent::Escape => {
                    if self.over.is_some() {
                        self.close_over();
                    } else if self.typing {
                        self.typing = false;
                        self.focus_after = Some(Target::Search);
                        self.rebuild();
                    } else if self.sidebar.close_over() {
                        self.focus_after = Some(Target::Sidebar);
                        self.rebuild();
                    } else if self.searching {
                        self.open_search();
                    }
                }
                _ => {}
            }
        }
        let away = self.ui.take_press_away();
        if away && matches!(self.over, Some(Over::Menu(_) | Over::Shots(_))) {
            self.close_over();
        }
        // The list under the search field goes with the keyboard.
        if self.typing {
            let focused = self.ui.focused().and_then(|f| self.target(f));
            let kept = matches!(
                focused,
                Some(
                    Target::Search
                        | Target::Word(_)
                        | Target::Suggestion(_)
                        // Pressed: let go, it ends the search and the list with it.
                        | Target::OpenSearch
                )
            );
            if away || !kept {
                self.typing = false;
                self.rebuild();
            }
        }
    }

    /// Up and Down in the open menu, or between the search field and the list under it.
    fn step_row(&mut self, down: bool) {
        let mut rows: Vec<NodeId> = Vec::new();
        rows.extend(self.search_field.filter(|_| self.typing));
        rows.extend(&self.rows);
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

    /// Keys and presses the window answers before its widgets. Whether it was taken.
    pub fn intercept(&mut self, input: &Input) -> bool {
        match input {
            Input::Modifiers(m) => {
                self.modifiers = *m;
                false
            }
            // What lies over the window has the keyboard: only its own keys.
            Input::Key(k @ (Key::Left | Key::Right))
                if matches!(self.over, Some(Over::Shots(_))) =>
            {
                self.turn_shot(*k == Key::Right);
                true
            }
            Input::Shortcut(_) if self.over.is_some() => true,
            Input::Shortcut('b') => {
                self.toggle_sidebar();
                true
            }
            Input::Shortcut('f') => {
                if self.sidebar.close_over() {
                    self.rebuild();
                }
                if self.search_field.is_none() {
                    self.open_search();
                }
                self.ui.set_focus(self.search_field);
                if let Some(f) = self.search_field {
                    self.ui.select_all_field(f);
                }
                true
            }
            Input::Shortcut('r') => {
                self.check_again();
                true
            }
            Input::Key(k @ (Key::Left | Key::Right))
                if self.modifiers.alt && self.over.is_none() =>
            {
                self.step(*k == Key::Left);
                true
            }
            Input::Key(k @ (Key::Up | Key::Down))
                if self.typing || matches!(self.over, Some(Over::Menu(_))) =>
            {
                self.step_row(*k == Key::Down);
                true
            }
            Input::Pointer(Pointer::Press { x, y })
                if self.sidebar.mode() == SidebarMode::Over
                    && self.over.is_none()
                    && if *y >= f64::from(BAR) {
                        *x >= f64::from(SIDEBAR + 1)
                    } else {
                        // On the bar, where nothing is.
                        self.ui.hit(*x, *y).is_none()
                    } =>
            {
                self.sidebar.close_over();
                self.focus_after = Some(Target::Sidebar);
                self.rebuild();
                true
            }
            _ => false,
        }
    }

    /// The sidebar's toggle button and Ctrl+B: hides or shows it (the user's choice),
    /// or in a narrow window shows it over the page; shown over the page, the focus goes
    /// to its chosen page; hidden from under the focus, the focus goes to the toggle.
    pub fn toggle_sidebar(&mut self) {
        let in_sidebar = self.sidebar.shown()
            && matches!(
                self.ui.focused().and_then(|f| self.target(f)),
                Some(Target::Go(_))
            );
        self.sidebar.toggle();
        self.typing = false;
        self.focus_after = if self.sidebar.mode() == SidebarMode::Over {
            Some(Target::Go(self.side_page()))
        } else if in_sidebar && !self.sidebar.shown() {
            Some(Target::Sidebar)
        } else {
            None
        };
        self.rebuild();
    }

    /// The token for an open arrived: starts the app from its exported desktop file.
    fn open_app(&mut self, token: &str) {
        let Some(id) = self.opening.take() else {
            return;
        };
        if !self.launch {
            self.opened.push(id);
            return;
        }
        if let Some(entry) = self
            .data_home
            .as_deref()
            .and_then(|h| flatpak::desktop_entry(h, &id))
        {
            sash_ui::apps::launch(&entry, Some(token));
        }
    }

    /// The token for a maker's website arrived: opens it in the default browser.
    fn open_website(&mut self, token: &str) {
        let Some(host) = self.website.take() else {
            return;
        };
        if !self.launch {
            self.opened.push(host);
            return;
        }
        let apps = sash_ui::apps::Apps::scan();
        let lists = sash_ui::recent_files::mimeapps_lists();
        if let Some(entry) =
            sash_ui::recent_files::default_app(&apps, "x-scheme-handler/https", &lists)
                .and_then(|i| apps.entries.get(i))
        {
            sash_ui::apps::launch_with(entry, &[&format!("https://{host}/")], Some(token));
        }
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
    }

    fn drain(&mut self, ctl: &mut Ctl) {
        let replies = self
            .worker
            .as_ref()
            .map(Flatpak::replies)
            .unwrap_or_default();
        for reply in replies {
            self.reply(reply);
        }
        if let Some(id) = self.restarting.take() {
            self.opening = Some(id);
            ctl.token(OPEN_TAG, self.surface);
        }
        for id in std::mem::take(&mut self.finished) {
            ctl.set_setting("software.finished", &id);
        }
        if self.closing && self.idle() {
            ctl.quit();
        }
    }

    /// A control by its accessible name (tests).
    pub fn control(&self, name: &str) -> Option<NodeId> {
        let named: Vec<NodeId> = self
            .ui
            .semantics()
            .into_iter()
            .filter(|s| {
                s.name.is_some_and(|n| match n {
                    Text::Own(o) => o == name,
                    Text::Client(c) => *c == ClientText::new(name.as_bytes()),
                })
            })
            .map(|s| s.id)
            .collect();
        // A control before a text that says the same.
        let live = named.iter().find(|n| self.ui.tree().is_focusable(**n));
        live.or(named.first()).copied()
    }
}

impl App for SoftwareApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn text_cursor(&self, _surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        self.ui.text_cursor()
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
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
            Event::Closed { surface } if Some(surface) == self.surface => {
                // A job keeps running; the process ends after it (CLAUDE.md,
                // "Software").
                if self.idle() {
                    ctl.quit();
                } else {
                    self.closing = true;
                    ctl.destroy(surface);
                    self.surface = None;
                }
            }
            Event::Input { input, now, .. } => {
                if self.surface.is_none() {
                    return;
                }
                if self.intercept(&input) {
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
            Event::Token { tag, token } => match tag {
                OPEN_TAG => self.open_app(&token),
                WEB_TAG => self.open_website(&token),
                _ => {}
            },
            Event::Woken { tag } => {
                if tag == CATALOG_WAKE {
                    self.catalog_loaded();
                }
                if tag == ONLINE_WAKE {
                    self.drain_online();
                }
                self.drain(ctl);
                self.flush(ctl);
            }
            Event::Software(place) => {
                self.open_place(place);
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.apply_theme();
                self.apply_online();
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
    }
}

/// The app as main.rs starts it.
pub fn system() -> SoftwareApp {
    let var = |k: &str| std::env::var(k).ok();
    let absolute = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let state =
        absolute("XDG_STATE_HOME").or_else(|| absolute("HOME").map(|h| h.join(".local/state")));
    SoftwareApp::new(sash_ui::desktop::data_home(
        var("XDG_DATA_HOME").as_deref(),
        var("HOME").as_deref(),
    ))
    .with_pins(state.as_ref().map(|s| s.join("sash/pinned")))
    .with_recents(state.map(|s| s.join("sash/recents")))
    .with_online(online::Config::real(
        sash_ui::desktop::session_software_cache(),
    ))
}
