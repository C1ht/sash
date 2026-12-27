// SPDX-License-Identifier: Apache-2.0

//! Files' window (owner, 2026-12-13; docs/design.md, "FILES"): the toolbar, the
//! sidebar, the folder as a grid or a list, the details pane and the status bar, under
//! Sash's own bar (option A). Started by sash-wm it reads the settings (the theme, the
//! glass) and asks for blur; started any other way it is dark with no blur.
//!
//! The folder's entries, the cursor, the selection and the scroll position are the
//! app's own state; only the lines that show are made into widgets, so a folder of any
//! size costs the same to draw. Names and paths are untrusted (client text), never
//! logged.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::Ordering,
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, IconName, IconRaster, IconSource, Input, Key, Modifiers, Pointer, Rect, Symbol, Ui,
    UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    group_heading,
    icon::{IconLoader, loader::SymbolIcon},
    scroll::Go,
    sidebar::{Sidebar, SidebarMode},
    theme::{Surface, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size},
    window_bar,
};

mod actions;
mod ask;
mod band;
mod choose;
mod devices;
mod favourites;
mod find;
mod grouping;
mod menus;
pub mod path_bar;
mod pill;
mod props;
mod tabs;
mod view;
pub use tabs::MAX_TABS;

use actions::Undo;
pub use actions::{Clip, Message, UNDO_KEPT};
pub use favourites::INSERT_BAND;
use menus::Menu;
pub use menus::MenuKind;
use pill::Work;
use props::Props;
/// A thumbnail made: its pixels and their size.
type Picture = (Rc<Vec<u8>>, (u32, u32));

use crate::{
    groups::{Group, Key as GroupKey},
    io::{self, Io, Item, Reply, Request, ThumbKey},
    listing::{Kind, SortBy},
    mime,
    notices::{self, Board, Say},
    places::{self, Usage},
    remember::{self, Remembered},
    views::{self, FolderView, Views},
};

/// docs/design.md, "FILES" (logical px).
pub const WINDOW: (u32, u32) = (1500, 947);
pub const MIN_WINDOW: (u32, u32) = (506, 340);
const WINDOW_RADIUS: u32 = 13;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const SIDEBAR: i32 = 233;
/// The narrowest page beside the places: under 720 in all they go behind a button.
const PAGE_MIN: i32 = 720 - SIDEBAR;
const ROW: i32 = 34;
const DETAILS: i32 = 280;
/// The narrowest the files get beside Details (docs/design.md: a page of 377).
const NARROW_CONTENT: i32 = 377;
/// The gap between folders and files.
const GAP: i32 = 13;
/// docs/design.md, "FILES" (PROPOSAL values).
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);
pub const THUMBS_KEPT: usize = 1024;
const CRUMBS_SHOWN: usize = 4;
const HISTORY: usize = 100;
/// What a search takes at most.
const SEARCH_CHARS: usize = 255;
/// The timer that lets a job's pill show (only work that takes longer than this).
const WORK_TIMER: u64 = u64::MAX - 1;
const WORK_AFTER: Duration = Duration::from_millis(500);

/// What the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Folder(PathBuf),
    Recent,
}

/// What a widget does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    /// A control of the dialog over the window (ask.rs).
    Ask(ask::Asked),
    Back,
    Forward,
    Crumb(PathBuf),
    /// The room after the path, and its last part: a press or Enter makes it a text field.
    PathBar,
    Here,
    /// The path bar's text field.
    PathField,
    Search,
    SearchField,
    StopSearch,
    /// "Look in all of Home", where a search found nothing.
    SearchHome,
    /// The button that shows the other view.
    View,
    Details,
    Menu,
    Go(Place),
    Item(usize),
    /// A group's heading, which folds it, and its "Select all".
    Head(GroupKey),
    SelectGroup(GroupKey),
    Sort(SortBy),
    /// The item being renamed's text field.
    RenameField,
    /// An empty folder's button.
    NewFolder,
    /// The pill's buttons.
    EmptyTrash,
    Dismiss,
    Undo,
    Cancel,
    ConfirmYes,
    ConfirmNo,
    /// The tab row (F3): a tab, the shown tab's close button, a new tab.
    Tab(usize),
    CloseTab(usize),
    /// The bar's plus, and the one after the tabs.
    NewTab,
    NewTabInRow,
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
    /// The sidebar's other drives (F3): open one (mounting it), eject one.
    Drive(usize),
    Eject(usize),
    /// A favourite after Home (its place in the shown list).
    Favourite(usize),
}

/// A line of the content: a row of icons, a list row, the gap between the folders and
/// the files, or the heading of a group (its place in them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Gap,
    Head(usize),
    Cells { start: usize, end: usize },
    Row(usize),
}

impl Line {
    fn has_items(self) -> bool {
        matches!(self, Line::Cells { .. } | Line::Row(_))
    }
}

/// The first of a file type's icon names the theme has, else the theme's fallback.
struct TypeIcon {
    loader: Rc<RefCell<IconLoader>>,
    names: Vec<IconName>,
    chosen: Cell<Option<usize>>,
}

impl IconSource for TypeIcon {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let mut loader = self.loader.borrow_mut();
        let index = match self.chosen.get() {
            Some(i) => i,
            None => {
                let found = self
                    .names
                    .iter()
                    .position(|n| loader.has_named(n, px, scale))
                    .unwrap_or(self.names.len());
                self.chosen.set(Some(found));
                found
            }
        };
        Some(match self.names.get(index) {
            Some(name) => loader.named(name, px, scale),
            None => loader.fallback(px),
        })
    }
}

/// An item's icon as Files' grid draws it (the desktop draws it too): a folder's
/// "folder", else its type's icon names from the MIME database (without one, the
/// type's own name and the generic text icon), the first the theme has.
pub fn type_icon(
    loader: &Rc<RefCell<IconLoader>>,
    mime_db: Option<&mime::Mime>,
    folder: bool,
    mime: &str,
) -> Rc<dyn IconSource> {
    if folder {
        return named_icon(loader, &["folder"]);
    }
    let names: Vec<String> = match mime_db {
        Some(m) => m.icons(mime),
        None => vec![mime.replace('/', "-"), "text-x-generic".to_owned()],
    };
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    named_icon(loader, &refs)
}

/// The first of `names` the icon theme has, else its fallback.
pub fn named_icon(loader: &Rc<RefCell<IconLoader>>, names: &[&str]) -> Rc<dyn IconSource> {
    Rc::new(TypeIcon {
        loader: loader.clone(),
        names: names
            .iter()
            .filter_map(|n| IconName::parse(n.as_bytes()).ok())
            .collect(),
        chosen: Cell::new(None),
    })
}

/// The installed apps are read again after this long (an app installed while a
/// window stays open).
const APPS_FRESH: std::time::Duration = std::time::Duration::from_secs(5);

pub struct FilesApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    loader: Rc<RefCell<IconLoader>>,
    theme: Theme,
    values: HashMap<String, String>,
    glass: bool,
    blur: bool,
    /// The scale the tree's sizes are divided by (tests set it; 1 under sash-ui's
    /// runtime, which hands every app logical sizes).
    pub scale: f32,
    /// The scale the window is drawn at (`Ctl::scale`; tests: `set_scale`), for the
    /// pictures made ahead of drawing (thumbnails, the drag picture).
    pixel_scale: f32,
    /// Logical window size.
    size: (i32, i32),
    home: Option<PathBuf>,
    trash: Option<PathBuf>,
    usage: Option<Usage>,
    me: u32,
    pub place: Place,
    back: Vec<Place>,
    forward: Vec<Place>,
    /// Every entry of the place, and the ones shown (sorted, filtered), as indexes.
    all: Vec<Item>,
    pub shown: Vec<usize>,
    /// The groups they stand in, the day that was worked out on, and the ones folded
    /// (grouping.rs).
    groups: Vec<Group>,
    grouped_on: i64,
    folded: HashSet<GroupKey>,
    /// The offset the list goes to when it is built next (`top` alone does not say it
    /// where a heading stays over the first line).
    aim: Option<i32>,
    /// Where things were before a file came to the folder.
    moves: Option<grouping::Moves>,
    pub loading: bool,
    pub failed: bool,
    /// The folder is not there any more (else it could not be read).
    gone: bool,
    truncated: bool,
    generation: u64,
    /// Into `shown`.
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pub top: usize,
    /// How the list gets to `top` when it is built next (a key glides).
    go: Go,
    /// The folder's lines as built last, and the pictures' places in them by path.
    built: Option<view::Built>,
    frames: HashMap<PathBuf, NodeId>,
    /// The item `follow` brought into sight last.
    followed: Option<usize>,
    pub remembered: Remembered,
    /// The sidebar: docked, hidden or over the folder (docs/plan.md, "Collapsible
    /// sidebars"); hidden by hand is remembered with the view.
    pub sidebar: Sidebar,
    state_path: Option<PathBuf>,
    /// Each folder's own view (views.rs), and what a folder without one shows.
    views: Views,
    standard_view: FolderView,
    /// The user's download folder (user-dirs.dirs): it starts as the newest first.
    downloads: Option<PathBuf>,
    pub search_open: bool,
    search: String,
    search_field: Option<NodeId>,
    /// The search (find.rs): the folder's own items while results show, where it looks
    /// when not here, its number, whether it runs, whether it stopped at a cap.
    folder_items: Option<Vec<Item>>,
    search_root: Option<PathBuf>,
    search_generation: u64,
    search_running: bool,
    search_capped: bool,
    /// The path bar is a text field (path_bar.rs): what is typed in it, whether all of
    /// it is selected, the field, and whether the message row shows its error.
    path_open: bool,
    path_typed: String,
    path_all: bool,
    path_field: Option<NodeId>,
    path_error: bool,
    targets: Vec<(NodeId, Target)>,
    /// Where the window's bar is, what in it is Files', and what did not fit in it.
    bar: window_bar::Place,
    built_bar: Option<window_bar::Built<Target>>,
    bar_items: Vec<Rect>,
    moved: Vec<window_bar::Row<Target>>,
    menu: Option<Menu>,
    /// The Properties windows, the oldest first.
    props: Vec<Props>,
    last_press: Option<(usize, Duration)>,
    pub modifiers: Modifiers,
    io: Option<Io>,
    thumbs: HashMap<ThumbKey, Option<Picture>>,
    thumb_order: VecDeque<ThumbKey>,
    thumbs_asked: HashSet<ThumbKey>,
    dimensions: HashMap<PathBuf, (u32, u32)>,
    mime: Option<mime::Mime>,
    /// The installed apps, read again when older than `APPS_FRESH` (an app installed,
    /// or Gallery updated, while this window stays open); fixed in tests.
    apps: Option<sash_ui::apps::Apps>,
    apps_read: Option<std::time::Instant>,
    apps_fixed: bool,
    /// The mimeapps.list files (tests: their own; else the user's, read at each open).
    lists: Option<Vec<PathBuf>>,
    /// Tests: what would go through sash-wm to Gallery and the Text Editor (as if
    /// sash-wm offered both), recorded instead.
    pub through_sash_wm: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    opening: HashMap<u64, Start>,
    next_tag: u64,
    focus_after: Option<Target>,
    /// The keyboard was used last (the focus ring shows), else the pointer.
    ring: bool,
    /// What tests saw opened (path) and with which token.
    pub opened: Vec<(PathBuf, Option<String>)>,
    /// And with which app named (its desktop id), of the files.
    pub opened_with: Vec<Option<String>>,
    /// Tests: when everything was made.
    pub created_for_tests: Option<i64>,
    /// Tests: what time it is.
    pub time_for_tests: Option<i64>,
    /// Opening goes through the app (false in tests: recorded only).
    pub launch: bool,
    /// Tests without the disk thread: folders are read at once, on this thread.
    pub inline: bool,
    /// What is asked over the window (ask.rs), and a folder being chosen.
    asks: ask::Asks,
    choosing: Option<choose::Choosing>,
    /// Folders read, where a crash may have left something half-made.
    sweeper: Option<std::sync::mpsc::Sender<PathBuf>>,
    swept: Option<PathBuf>,
    // F2: file operations (actions.rs).
    undo: Vec<Undo>,
    clip: Option<Clip>,
    /// The clipboard changed and the session's selection should follow.
    clip_changed: bool,
    message: Message,
    /// The jobs on the operations thread (the first one runs), and what the pill says of
    /// it.
    work: VecDeque<Work>,
    /// Where work is said while nobody looks, and what it says there now.
    board: Option<Box<dyn Board>>,
    noticed: Option<(Say, std::time::Instant)>,
    /// The window has the keyboard; it was closed while work goes on.
    front: bool,
    closing: bool,
    renaming: Option<usize>,
    rename_text: String,
    rename_field: Option<NodeId>,
    /// Nothing typed yet: the part before the last dot is selected.
    rename_fresh: bool,
    /// Paths to select once the folder has been read again.
    pending_select: Vec<PathBuf>,
    content_node: Option<NodeId>,
    /// The pill's place: a press on it never reaches the file under it.
    pill_node: Option<NodeId>,
    /// The box drawn on empty space (band.rs).
    band: Option<band::Band>,
    /// Where the pointer is, and the drive it is on (its Eject shows).
    pointer: Option<(f64, f64)>,
    drive_hot: Option<usize>,
    /// The newest event's time (fades start from it).
    now: Duration,
    /// A press on an item (where, which), until it moves far enough to drag.
    press: Option<(f64, f64, usize)>,
    /// The paths of a drag Files started, until it ends.
    dragging: Option<Vec<PathBuf>>,
    /// The folder a drag over the window would drop into (drawn chosen).
    drop_target: Option<PathBuf>,
    /// A plain press on one of several selected items: selects only it at release,
    /// unless a drag started.
    collapse: Option<usize>,
    /// A cut was pasted: the session's clipboard is cleared (with the next Ctl).
    clear_session: bool,
    // F3: tabs (tabs.rs); the shown tab's state is in the fields above.
    tabs: Vec<tabs::Tab>,
    active_tab: usize,
    tab: tabs::TabState,
    /// The view of a tab shown again (a folder's own is the last one given to it).
    pending_view: Option<FolderView>,
    /// Something was done in the window; its last tab was closed.
    used: bool,
    close_asked: bool,
    /// Where a tab shown again was scrolled, until its listing arrives.
    pending_top: Option<usize>,
    // F3: other drives (devices.rs).
    devices: devices::DeviceState,
    // The Favourites (favourites.rs).
    favs: favourites::FavState,
}

/// Items `start` to `end` in rows of icons.
fn push_cells(out: &mut Vec<Line>, start: usize, end: usize, cols: usize) {
    for at in (start..end).step_by(cols.max(1)) {
        out.push(Line::Cells {
            start: at,
            end: (at + cols).min(end),
        });
    }
}

/// What an activation token was asked for.
enum Start {
    /// A file, with the app of this desktop id or its type's.
    File(Item, Option<String>),
    /// A terminal at a folder.
    Terminal(PathBuf),
}

/// Whether (x, y) is in `r`.
fn within(r: Rect, x: f64, y: f64) -> bool {
    x >= f64::from(r.x)
        && y >= f64::from(r.y)
        && x < f64::from(r.x + r.w)
        && y < f64::from(r.y + r.h)
}

/// Where `path` is shown: the folder to open and what to select in it. A folder is
/// itself; anything else is its parent folder with it selected; a path that is gone,
/// its parent when that is a folder (nothing selected), else the path itself (which
/// then says it cannot be opened).
fn where_to_show(path: &Path) -> (PathBuf, Vec<PathBuf>) {
    let path = &normal(path);
    if path.is_dir() {
        return (path.to_path_buf(), Vec::new());
    }
    let there = std::fs::symlink_metadata(path).is_ok();
    match path.parent().filter(|p| p.is_dir()) {
        Some(parent) if there => (parent.to_path_buf(), vec![path.to_path_buf()]),
        Some(parent) => (parent.to_path_buf(), Vec::new()),
        None => (path.to_path_buf(), Vec::new()),
    }
}

/// `path` without "." and ".." parts (as written: a ".." drops the part before it), so
/// the crumbs, the parent folder and the history see one folder one way.
fn normal(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
}

fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

pub(crate) fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

fn name_of(item: &Item) -> ClientText {
    ClientText::new(std::os::unix::ffi::OsStrExt::as_bytes(
        item.entry.name.as_os_str(),
    ))
}

impl FilesApp {
    /// The app for `home` (None: no home folder) opening `place`, keeping its view in
    /// `state_path`.
    pub fn new(home: Option<PathBuf>, place: Place, state_path: Option<PathBuf>) -> Self {
        let theme = Theme::dark();
        let mut ui = Ui::new(Node::column().named("Files"), theme, Surface::Chrome);
        ui.set_glass_kind(sash_theme::Glass::App);
        let remembered = state_path
            .as_deref()
            .map(Remembered::load)
            .unwrap_or_default();
        let views = state_path
            .as_deref()
            .map_or_else(Views::none, |p| Views::load(&p.with_file_name(views::FILE)));
        let standard_view = FolderView {
            grid: remembered.grid,
            sort: remembered.sort,
            ascending: remembered.ascending,
            groups: true,
        };
        let mut favs = favourites::FavState::default();
        let mut trash = None;
        let mut downloads = None;
        if let Some(home) = &home {
            let text = places::user_dirs_text(home);
            let symbols = [Symbol::FileText, Symbol::Download, Symbol::Photo];
            for ((key, default), symbol) in places::FAVOURITES.iter().zip(symbols) {
                if let Some(path) = places::user_dir(text.as_deref(), home, key, default) {
                    if *key == places::DOWNLOADS {
                        downloads = Some(path.clone());
                    }
                    favs.defaults.push(path.clone());
                    favs.standard.push((path, symbol, *default));
                }
            }
            // The home's own config folder (the session's is set by `system`).
            favs.file = Some(crate::bookmarks::path_in(&home.join(".config")));
            trash = Some(places::trash(&home.join(".local/share")).join("files"));
        }
        let me = std::os::unix::fs::MetadataExt::uid(
            &std::fs::metadata("/proc/self")
                .unwrap_or_else(|_| std::fs::metadata("/").expect("the root folder")),
        );
        let mut app = Self {
            ui,
            surface: None,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            theme,
            values: HashMap::new(),
            glass: false,
            blur: false,
            scale: 1.0,
            pixel_scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            home,
            trash,
            usage: None,
            me,
            place,
            back: Vec::new(),
            forward: Vec::new(),
            all: Vec::new(),
            shown: Vec::new(),
            groups: Vec::new(),
            grouped_on: 0,
            folded: HashSet::new(),
            aim: None,
            moves: None,
            loading: true,
            failed: false,
            gone: false,
            truncated: false,
            generation: 0,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            top: 0,
            go: Go::Keep,
            built: None,
            frames: HashMap::new(),
            followed: None,
            sidebar: Sidebar::hidden_by_hand_from(!remembered.sidebar),
            remembered,
            state_path,
            views,
            standard_view,
            downloads,
            search_open: false,
            search: String::new(),
            search_field: None,
            folder_items: None,
            search_root: None,
            search_generation: 0,
            search_running: false,
            search_capped: false,
            path_open: false,
            path_typed: String::new(),
            path_all: false,
            path_field: None,
            path_error: false,
            targets: Vec::new(),
            bar: window_bar::Place::default(),
            built_bar: None,
            bar_items: Vec::new(),
            moved: Vec::new(),
            menu: None,
            props: Vec::new(),
            last_press: None,
            modifiers: Modifiers::default(),
            io: None,
            thumbs: HashMap::new(),
            thumb_order: VecDeque::new(),
            thumbs_asked: HashSet::new(),
            dimensions: HashMap::new(),
            mime: None,
            apps: None,
            apps_read: None,
            apps_fixed: false,
            lists: None,
            through_sash_wm: None,
            opening: HashMap::new(),
            next_tag: 0,
            focus_after: None,
            ring: false,
            opened: Vec::new(),
            opened_with: Vec::new(),
            created_for_tests: None,
            time_for_tests: None,
            launch: true,
            inline: false,
            undo: Vec::new(),
            clip: None,
            clip_changed: false,
            message: Message::Idle,
            work: VecDeque::new(),
            asks: ask::Asks::default(),
            choosing: None,
            sweeper: None,
            swept: None,
            board: None,
            noticed: None,
            front: true,
            closing: false,
            renaming: None,
            rename_text: String::new(),
            rename_field: None,
            rename_fresh: false,
            pending_select: Vec::new(),
            content_node: None,
            pill_node: None,
            band: None,
            pointer: None,
            drive_hot: None,
            now: Duration::ZERO,
            press: None,
            dragging: None,
            drop_target: None,
            collapse: None,
            clear_session: false,
            tabs: Vec::new(),
            active_tab: 0,
            tab: tabs::TabState::default(),
            pending_view: None,
            used: false,
            close_asked: false,
            pending_top: None,
            devices: devices::DeviceState::default(),
            favs,
        };
        app.tabs.push(tabs::Tab::at(app.place.clone()));
        app.folder_view();
        app.reread_favourites();
        app.rebuild();
        app
    }

    /// Opens the window and starts the disk work.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.open_window(ctl);
        ctl.accept_drops(&[crate::uri::URI_LIST]);
        let waker = ctl.waker();
        let drives_waker = waker.clone();
        let favourites_waker = waker.clone();
        self.io = Some(Io::start(
            move |tag| waker.wake(tag),
            Some(crate::archive::run),
        ));
        if self.board.is_none()
            && let Some(io) = &self.io
        {
            let cancel = io.cancel.clone();
            let bus = notices::Bus::start(move || cancel.store(true, Ordering::Relaxed));
            self.board = bus.map(|b| Box::new(b) as Box<dyn Board>);
        }
        self.start_drives(move || drives_waker.wake(crate::drives::DRIVES_WAKE));
        self.watch_favourites(favourites_waker);
        self.blur = ctl.has_blur();
        self.apply_theme();
        self.load();
        if let Some(io) = &self.io {
            io.send(Request::Usage {
                path: PathBuf::from("/"),
            });
        }
    }

    fn open_window(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Files".into(),
            app_id: "sash-files".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            fills_bar: true,
        }));
    }

    /// Hidden files show, or not, in every folder (Ctrl+H).
    pub fn toggle_hidden(&mut self) {
        self.remembered.hidden = !self.remembered.hidden;
        self.save_view();
        self.reload();
    }

    // ---- State -------------------------------------------------------------------

    /// Asks for the place's entries (the listing replaces them when it comes).
    fn load(&mut self) {
        // Recent is never read while `privacy.recent_files` is off.
        if self.place == Place::Recent && !self.recent_on() {
            self.loading = false;
            return;
        }
        self.generation += 1;
        self.loading = true;
        let request = match &self.place {
            Place::Folder(dir) => Request::Folder {
                generation: self.generation,
                dir: dir.clone(),
                hidden: self.remembered.hidden,
            },
            Place::Recent => Request::Recent {
                generation: self.generation,
            },
        };
        if let Some(io) = &self.io {
            io.send(request);
        } else if let Some(mime) = &self.mime
            && self.inline
        {
            // No disk thread (tests that drive operations): read the place at once.
            let reply = io::serve(mime, request);
            self.listed(reply);
            return;
        }
        self.rebuild();
    }

    /// A listing arrived (tests call it with a reply of `io::serve`). The selection and
    /// the cursor stay on the same names when the same place is read again.
    pub fn listed(&mut self, reply: Reply) {
        let (generation, items, truncated, failed) = match reply {
            Reply::Listed {
                generation,
                items,
                truncated,
                failed,
            } => (generation, items, truncated, failed),
            Reply::Usage { path, usage } => {
                if path == Path::new("/") {
                    self.usage = usage;
                } else {
                    self.drive_usage(path, usage);
                }
                self.rebuild();
                return;
            }
            Reply::Found {
                generation,
                items,
                first,
                done,
                capped,
            } => {
                self.found(generation, items, first, done, capped);
                return;
            }
        };
        if generation != self.generation {
            return;
        }
        self.loading = false;
        self.failed = failed;
        self.gone = failed
            && matches!(&self.place, Place::Folder(dir) if std::fs::symlink_metadata(dir)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
        self.truncated = truncated;
        if self.searching() {
            // Results show: the folder waits behind them and is searched again.
            self.folder_items = Some(items);
            self.search_again();
            return;
        }
        self.take_items(items);
        self.sweep();
    }

    /// Other items to show. The selection and the cursor stay on the same names; what
    /// an operation made is selected instead.
    fn take_items(&mut self, items: Vec<Item>) {
        let pending = std::mem::take(&mut self.pending_select);
        let keep: HashSet<PathBuf> = if pending.is_empty() {
            self.selected
                .iter()
                .filter_map(|&i| self.item(i).map(|it| it.path.clone()))
                .collect()
        } else {
            pending.iter().cloned().collect()
        };
        let cursor = if pending.is_empty() {
            self.cursor
                .and_then(|i| self.item(i))
                .map(|it| it.path.clone())
        } else {
            pending.first().cloned()
        };
        // A name being changed stays with its file (the folder is read again when the
        // window gets the keyboard).
        let renamed = self
            .renaming
            .and_then(|i| self.item(i))
            .map(|it| it.path.clone());
        let before = self.before_change();
        self.all = items;
        self.reshow();
        self.selected = self
            .shown
            .iter()
            .enumerate()
            .filter(|&(_, &a)| keep.contains(&self.all[a].path))
            .map(|(i, _)| i)
            .collect();
        let find = |p: PathBuf| self.shown.iter().position(|&a| self.all[a].path == p);
        self.cursor = cursor.and_then(find);
        self.renaming = renamed.and_then(find);
        if let Some(top) = self.pending_top.take() {
            self.top = top;
            self.go = Go::Jump;
        }
        self.clamp_top();
        if !pending.is_empty() {
            self.anchor = self.cursor;
            self.reveal();
        }
        self.after_change(before, !pending.is_empty());
        self.rebuild();
    }

    /// Sorts `all` into `shown` (the selection is cleared).
    fn reshow(&mut self) {
        self.sort_and_group();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
    }

    fn item(&self, shown: usize) -> Option<&Item> {
        self.shown.get(shown).map(|&a| &self.all[a])
    }

    /// The folder shown as its view is remembered by: its path; Recent has none.
    fn view_key(&self) -> &Path {
        match &self.place {
            Place::Folder(dir) => dir,
            Place::Recent => Path::new(""),
        }
    }

    /// How a folder nobody changed shows: Downloads as a list, the newest first (owner,
    /// 2026-12-26).
    fn first_view(&self) -> FolderView {
        match (&self.place, &self.downloads) {
            (Place::Folder(dir), Some(downloads)) if dir == downloads => FolderView {
                grid: false,
                sort: SortBy::Modified,
                ascending: false,
                groups: true,
            },
            _ => self.standard_view,
        }
    }

    /// The view and the sorting of the folder being entered.
    fn folder_view(&mut self) {
        let v = self
            .views
            .get(self.view_key())
            .unwrap_or_else(|| self.first_view());
        let v = self.pending_view.take().unwrap_or(v);
        self.remembered.grid = v.grid;
        self.remembered.sort = v.sort;
        self.remembered.ascending = v.ascending;
        self.remembered.groups = v.groups;
    }

    /// The view or the sorting was changed: this folder's from now on.
    fn save_folder_view(&mut self) {
        let view = FolderView {
            grid: self.remembered.grid,
            sort: self.remembered.sort,
            ascending: self.remembered.ascending,
            groups: self.remembered.groups,
        };
        let key = self.view_key().to_path_buf();
        if let Err(err) = self.views.set(&key, view) {
            eprintln!("sash-files: the view was not saved: {}", err.kind());
        }
    }

    /// What the window remembers for every folder: Details, the places, hidden files.
    fn save_view(&self) {
        let kept = Remembered {
            grid: self.standard_view.grid,
            sort: self.standard_view.sort,
            ascending: self.standard_view.ascending,
            ..self.remembered
        };
        if let Some(path) = &self.state_path
            && let Err(err) = kept.save(path)
        {
            eprintln!("sash-files: the view was not saved: {}", err.kind());
        }
    }

    /// Whether Recent is offered (`privacy.recent_files` not off; owner, 2026-12-16).
    pub fn recent_on(&self) -> bool {
        self.value("privacy.recent_files") != "off"
    }

    /// `privacy.recent_files` turned off: Recent leaves every tab and the history
    /// (the home folder in its place, else the system's root), and is never read.
    fn leave_recent_if_off(&mut self) {
        if self.recent_on() {
            return;
        }
        let instead = Place::Folder(self.home.clone().unwrap_or_else(|| PathBuf::from("/")));
        self.back.retain(|p| *p != Place::Recent);
        self.forward.retain(|p| *p != Place::Recent);
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            tab.back.retain(|p| *p != Place::Recent);
            tab.forward.retain(|p| *p != Place::Recent);
            if tab.place == Place::Recent && i != self.active_tab {
                tab.place = instead.clone();
            }
        }
        if self.place == Place::Recent {
            self.place = instead;
            self.entered();
        }
    }

    /// Goes to `place` (a new step in the history).
    pub fn go(&mut self, place: Place) {
        if place == Place::Recent && !self.recent_on() {
            return;
        }
        if place == self.place {
            return;
        }
        let old = std::mem::replace(&mut self.place, place);
        self.back.push(old);
        if self.back.len() > HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
        self.entered();
    }

    pub fn go_back(&mut self) {
        if let Some(place) = self.back.pop() {
            let old = std::mem::replace(&mut self.place, place);
            self.forward.push(old);
            self.entered();
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(place) = self.forward.pop() {
            let old = std::mem::replace(&mut self.place, place);
            self.back.push(old);
            self.entered();
        }
    }

    /// The parent folder (Backspace).
    pub fn go_up(&mut self) {
        if let Place::Folder(dir) = &self.place
            && let Some(parent) = dir.parent()
        {
            let parent = parent.to_path_buf();
            self.go(Place::Folder(parent));
        }
    }

    /// Shows `path` in the shown tab (a new step in the history): a folder opens; a
    /// file (anything else) opens its folder with it selected; a path that is gone opens
    /// its folder when that is there (the shell or sash-wm sent it; the path bar).
    pub fn show(&mut self, path: &Path) {
        let (folder, select) = where_to_show(path);
        if !select.is_empty() {
            self.pending_select = select;
        }
        let place = Place::Folder(folder);
        if place == self.place {
            // The same folder: read again, so what is to be selected is.
            self.close_path_field();
            self.load();
        } else {
            self.go(place);
        }
    }

    /// Opens the window at `path` instead of the home folder (Files started with a
    /// folder as its argument), as `show` would.
    pub fn at(mut self, path: &Path) -> Self {
        let (folder, select) = where_to_show(path);
        self.place = Place::Folder(folder);
        self.pending_select = select;
        self.tabs[self.active_tab] = tabs::Tab::at(self.place.clone());
        self.folder_view();
        self.rebuild();
        self
    }

    fn entered(&mut self) {
        self.close_path_field();
        self.all.clear();
        self.shown.clear();
        self.groups.clear();
        self.folded.clear();
        self.moves = None;
        self.aim = None;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.top = 0;
        self.go = Go::Jump;
        self.end_search();
        self.search_open = false;
        self.renaming = None;
        self.band = None;
        self.failed = false;
        self.gone = false;
        self.truncated = false;
        self.told();
        self.folder_view();
        self.load();
    }

    // ---- Geometry ----------------------------------------------------------------

    /// Whether the window is wide enough for the places, the files and Details.
    fn details_fit(&self) -> bool {
        self.size.0 >= self.side_width() + NARROW_CONTENT + DETAILS
    }

    /// The width the places take from the page: their own while docked, none hidden or
    /// over the page.
    fn side_width(&self) -> i32 {
        if self.sidebar.docked() { SIDEBAR } else { 0 }
    }

    /// Whether a press at (x, y) lands on the window beside the sidebar shown over the
    /// folder (below the bar, right of the places).
    fn beside_over(&self, x: f64, y: f64) -> bool {
        x >= f64::from(SIDEBAR) && y >= f64::from(view::BAR)
    }

    /// The places' button, "Hide places" in the menu, and Ctrl+B: hides or shows them
    /// (the user's choice, remembered), or in a narrow window shows it over the folder; shown over the
    /// folder, the focus goes to it, else it stays where it was (on the toggle when it
    /// was in the sidebar).
    pub fn toggle_sidebar(&mut self) {
        let in_sidebar = self.sidebar.shown()
            && matches!(
                self.ui.focused().and_then(|f| self.target(f)),
                Some(Target::Go(_) | Target::Favourite(_) | Target::Drive(_) | Target::Eject(_))
            );
        self.sidebar.toggle();
        if self.remembered.sidebar == self.sidebar.hidden_by_hand() {
            self.remembered.sidebar = !self.sidebar.hidden_by_hand();
            self.save_view();
        }
        self.focus_after = if self.sidebar.mode() == SidebarMode::Over {
            self.sidebar_place()
        } else if in_sidebar && !self.sidebar.shown() {
            Some(Target::Sidebar)
        } else {
            None
        };
        self.rebuild();
        // A place not in the sidebar (a folder inside Home): its first row.
        if self.sidebar.mode() == SidebarMode::Over
            && self
                .ui
                .focused()
                .and_then(|f| self.target(f))
                .is_none_or(|t| t == Target::Sidebar)
        {
            let first = self
                .node_of(&Target::Favourite(0))
                .or_else(|| self.node_of(&Target::Go(Place::Folder(PathBuf::from("/")))));
            if self.ring {
                self.ui.set_focus(first);
            } else {
                self.ui.focus_quietly(first);
            }
        }
    }

    /// The sidebar row of the shown place (the focus when the sidebar opens over the
    /// folder), else its first row.
    fn sidebar_place(&self) -> Option<Target> {
        Some(match &self.place {
            Place::Recent => Target::Go(Place::Recent),
            Place::Folder(dir) => {
                if let Some(i) = self.favs.shown.iter().position(|f| &f.path == dir) {
                    Target::Favourite(i)
                } else {
                    Target::Go(Place::Folder(dir.clone()))
                }
            }
        })
    }

    /// Whether the details pane shows: chosen, and room for it.
    fn details_shown(&self) -> bool {
        self.remembered.details && self.details_fit()
    }

    /// The files' place on the page: beside Details, under the tabs.
    fn content_size(&self) -> (i32, i32) {
        let details = if self.details_shown() { DETAILS } else { 0 };
        let w = self.size.0 - self.side_width() - details;
        let h = self.size.1 - view::BAR - self.tab_row();
        (w.max(1), h.max(1))
    }

    /// Whether the files show as icons (what a search found is always a list).
    pub fn grid(&self) -> bool {
        self.remembered.grid && !self.searching()
    }

    /// The icons' columns and each cell's width.
    pub fn columns(&self) -> (usize, i32) {
        let inner = (self.content_size().0 - 2 * view::GRID_SIDE).max(1);
        let cols = (inner / view::CELL.0).max(1);
        (cols as usize, inner / cols)
    }

    /// Every line of the content, in order.
    pub fn lines(&self) -> Vec<Line> {
        let n = self.shown.len();
        let (cols, _) = self.columns();
        if self.headed() {
            let mut out = Vec::with_capacity(n + self.groups.len());
            for (g, group) in self.groups.iter().enumerate() {
                out.push(Line::Head(g));
                if self.folded.contains(&group.key) {
                    continue;
                }
                if self.grid() {
                    push_cells(&mut out, group.start, group.end, cols);
                } else {
                    out.extend((group.start..group.end).map(Line::Row));
                }
            }
            return out;
        }
        if !self.grid() {
            return (0..n).map(Line::Row).collect();
        }
        // The folders' own lines, with a gap after them, only where they come first.
        let first = self.remembered.sort.folders_first();
        let folders = self
            .shown
            .iter()
            .take_while(|&&a| first && self.all[a].entry.kind == Kind::Folder)
            .count();
        let mut out = Vec::new();
        for (start, end) in [(0, folders), (folders, n)] {
            if start == end {
                continue;
            }
            if !out.is_empty() {
                out.push(Line::Gap);
            }
            push_cells(&mut out, start, end, cols);
        }
        out
    }

    fn line_height(&self, line: Line) -> i32 {
        match line {
            Line::Gap => GAP,
            Line::Head(g) => {
                let (above, below) = self.around_heading(g);
                above + group_heading::HEIGHT + below
            }
            Line::Cells { .. } => view::CELL.1 + view::CELL_GAP,
            Line::Row(_) => ROW,
        }
    }

    /// The room over the first line that scrolls away with it (the list has its header).
    fn room_above(&self) -> i32 {
        match (self.grid(), self.headed()) {
            (false, _) => 0,
            (true, false) => view::GRID_TOP - view::EDGE,
            (true, true) => view::GROUPS_TOP - view::EDGE,
        }
    }

    /// Line `i`'s height, the first one's with the room above it.
    fn height_of(&self, lines: &[Line], i: usize) -> i32 {
        self.line_height(lines[i]) + if i == 0 { self.room_above() } else { 0 }
    }

    /// The height the lines are drawn in, and how much of it is clear of the pill.
    fn drawn_height(&self) -> i32 {
        let top = if self.grid() {
            view::EDGE
        } else {
            view::LIST_TOP + view::LIST_HEADER
        };
        self.content_size().1 - top
    }

    fn available(&self) -> i32 {
        self.drawn_height() - view::ROOM
    }

    /// How many lines from `top` fit (at least one).
    fn fitting(&self, lines: &[Line], top: usize) -> usize {
        let avail = self.available();
        let mut used = 0;
        let mut n = 0;
        for i in top..lines.len() {
            let h = self.height_of(lines, i);
            if n > 0 && used + h > avail {
                break;
            }
            used += h;
            n += 1;
        }
        // The gap or a heading alone shows nothing: the line after it comes too (cut if
        // need be).
        let gap_first = matches!(lines.get(top), Some(Line::Gap | Line::Head(_)));
        let least = if gap_first { 2 } else { 1 };
        n.max(least).min(lines.len().saturating_sub(top).max(1))
    }

    fn line_of(&self, lines: &[Line], index: usize) -> Option<usize> {
        lines.iter().position(|l| match *l {
            Line::Cells { start, end } => (start..end).contains(&index),
            Line::Row(i) => i == index,
            Line::Gap | Line::Head(_) => false,
        })
    }

    fn clamp_top(&mut self) {
        self.top = self.top.min(self.last_top(&self.lines()));
    }

    /// The last line that can be at the top.
    fn last_top(&self, lines: &[Line]) -> usize {
        // The last screen ends at the last line.
        let mut last_top = lines.len();
        let mut used = 0;
        while last_top > 0 {
            let h = self.height_of(lines, last_top - 1);
            if used + h > self.available() && used > 0 {
                break;
            }
            used += h;
            last_top -= 1;
        }
        last_top
    }

    /// Scrolls so the cursor's line shows.
    fn reveal(&mut self) {
        let Some(cursor) = self.cursor else {
            return;
        };
        self.unfold_for(cursor);
        let lines = self.lines();
        let Some(line) = self.line_of(&lines, cursor) else {
            return;
        };
        if self.headed() {
            self.aim = Some(self.reveal_under_heading(&lines, line));
            return;
        }
        if line < self.top {
            self.top = line;
        }
        while line >= self.top + self.fitting(&lines, self.top) {
            self.top += 1;
        }
    }

    /// The folder scrolls as far as a page in any other app does, not by its rows: a
    /// row of icons is two and a half notches high.
    pub fn scroll(&mut self, dy: i32) {
        self.ui.scroll_rows(view::ITEMS, dy);
        self.settle_rows();
    }

    /// `top` follows what scrolled; the lines that came to show are built, the ones
    /// behind a glide that is over go.
    fn settle_rows(&mut self) {
        if let Some(top) = self.ui.row_at_top(view::ITEMS) {
            self.top = top;
        }
        if self.ui.rows_stale(view::ITEMS) {
            if !self.follow_lines() {
                self.rebuild();
            }
            self.ui.point_again();
        }
    }

    // ---- Selection and keys --------------------------------------------------------

    /// A press on item `index` at `now` (with the held modifiers).
    pub fn press_item(&mut self, index: usize, now: Duration, ctl: Option<&mut Ctl>) {
        self.collapse = None;
        self.told();
        let double = self
            .last_press
            .is_some_and(|(i, at)| i == index && now.saturating_sub(at) <= DOUBLE_CLICK);
        if double {
            self.last_press = None;
            self.selected = BTreeSet::from([index]);
            self.cursor = Some(index);
            self.open(index, ctl);
            return;
        }
        self.last_press = Some((index, now));
        if self.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(index);
            let (a, b) = (anchor.min(index), anchor.max(index));
            if !self.modifiers.ctrl {
                self.selected.clear();
            }
            let range = self.unfolded(a, b);
            self.selected.extend(range);
            self.anchor = Some(anchor);
        } else if self.modifiers.ctrl {
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
            self.anchor = Some(index);
        } else if self.selected.contains(&index) && self.selected.len() > 1 {
            // Kept for a drag of them all; only this one at release.
            self.collapse = Some(index);
        } else {
            self.selected = BTreeSet::from([index]);
            self.anchor = Some(index);
        }
        self.cursor = Some(index);
        self.focus_after = Some(Target::Item(index));
        self.rebuild();
    }

    /// Moves the cursor to `to`: Shift extends the selection from the anchor, Ctrl moves
    /// it alone, else it selects only `to`.
    fn move_cursor(&mut self, to: usize) {
        if self.shown.is_empty() {
            return;
        }
        let to = to.min(self.shown.len() - 1);
        self.told();
        if self.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(to);
            self.selected = self
                .unfolded(anchor.min(to), anchor.max(to))
                .into_iter()
                .collect();
            self.anchor = Some(anchor);
        } else if !self.modifiers.ctrl {
            self.selected = BTreeSet::from([to]);
            self.anchor = Some(to);
        }
        self.cursor = Some(to);
        self.reveal();
        self.go = Go::Glide;
        self.focus_after = Some(Target::Item(to));
        self.rebuild();
    }

    /// The cursor's move for an arrow, Home, End or a page key (None: nothing to do).
    pub fn step(&self, key: Key) -> Option<usize> {
        let n = self.shown.len();
        if n == 0 {
            return None;
        }
        let Some(at) = self.cursor else {
            return self.beside(None, true);
        };
        let lines = self.lines();
        let page = |forward: bool| -> usize {
            let fit = self.fitting(&lines, self.top);
            let line = self.line_of(&lines, at).unwrap_or(0);
            let target = if forward {
                (line + fit.saturating_sub(1)).min(lines.len() - 1)
            } else {
                line.saturating_sub(fit.saturating_sub(1))
            };
            self.same_column(&lines, at, target, forward)
        };
        Some(match key {
            Key::Home => self.beside(None, true)?,
            Key::End => self.beside(None, false)?,
            Key::PageDown => page(true),
            Key::PageUp => page(false),
            Key::Left if self.grid() => self.beside(Some(at), false).unwrap_or(at),
            Key::Right if self.grid() => self.beside(Some(at), true).unwrap_or(at),
            Key::Up | Key::Down => {
                let line = self.line_of(&lines, at)?;
                let forward = key == Key::Down;
                let mut next = line;
                loop {
                    next = if forward {
                        if next + 1 >= lines.len() {
                            return Some(at);
                        }
                        next + 1
                    } else {
                        if next == 0 {
                            return Some(at);
                        }
                        next - 1
                    };
                    if lines[next].has_items() {
                        break;
                    }
                }
                self.same_column(&lines, at, next, forward)
            }
            _ => return None,
        })
    }

    /// The item in line `target` under item `at`'s column (the nearest cell).
    fn same_column(&self, lines: &[Line], at: usize, target: usize, forward: bool) -> usize {
        let column = match self.line_of(lines, at).map(|l| lines[l]) {
            Some(Line::Cells { start, .. }) => at - start,
            _ => 0,
        };
        let mut t = target;
        loop {
            match lines.get(t) {
                Some(Line::Cells { start, end }) => return (start + column).min(end - 1),
                Some(Line::Row(i)) => return *i,
                Some(Line::Gap | Line::Head(_)) => {
                    if forward {
                        t += 1;
                    } else if t == 0 {
                        return at;
                    } else {
                        t -= 1;
                    }
                }
                None => return at,
            }
        }
    }

    pub fn select_all(&mut self) {
        self.told();
        self.selected = (0..self.shown.len()).collect();
        self.rebuild();
    }

    /// Opens item `index`: a folder in this window, a file with its default app (with
    /// an activation token for the press or key that opened it).
    pub fn open(&mut self, index: usize, ctl: Option<&mut Ctl>) {
        let Some(item) = self.item(index).cloned() else {
            return;
        };
        if item.entry.kind == Kind::Folder {
            self.go(Place::Folder(item.path));
            return;
        }
        self.open_file(item, None, ctl);
    }

    /// The items Open acts on: the chosen ones, else the one the cursor is on.
    fn chosen_items(&self) -> Vec<Item> {
        let mut indices: Vec<usize> = self.selected.iter().copied().collect();
        if indices.is_empty() {
            indices.extend(self.cursor);
        }
        indices
            .into_iter()
            .filter_map(|i| self.item(i).cloned())
            .collect()
    }

    /// Opens what is chosen, files with the app `with` (its desktop id) if one is named:
    /// one folder here, of several each in a tab of its own.
    fn open_chosen(&mut self, with: Option<&str>, mut ctl: Option<&mut Ctl>) {
        let items = self.chosen_items();
        let one = items.len() == 1;
        for item in items.into_iter().take(menus::MAX_OPENED) {
            match item.entry.kind {
                Kind::Folder if one => self.go(Place::Folder(item.path)),
                Kind::Folder => self.open_behind(Place::Folder(item.path)),
                _ => self.open_file(item, with, ctl.as_deref_mut()),
            }
        }
    }

    /// The app a file opens with: `with`, else its type's.
    fn app_for(&mut self, mime: &str, with: Option<&str>) -> Option<usize> {
        let lists = self.lists();
        let apps = self.apps();
        match with {
            Some(id) => apps.by_id(id),
            None => sash_ui::recent_files::default_app(apps, mime, &lists),
        }
    }

    fn open_file(&mut self, item: Item, with: Option<&str>, mut ctl: Option<&mut Ctl>) {
        // An archive opens by being taken apart where it is, unless an app is named.
        if with.is_none() && menus::is_archive(&item) && !self.in_trash() {
            self.extract(vec![item.path], None);
            return;
        }
        let app = self.app_for(&item.mime, with);
        let apps = self.apps();
        // The Text Editor and Gallery get theirs through sash-wm (CLAUDE.md, "Text Editor"
        // and "Gallery"): started there, with their own role, and brought forward.
        let to_editor = app.is_some() && app == apps.text_editor;
        let to_gallery = app.is_some() && app == apps.gallery;
        if let Some((gallery, editor)) = &mut self.through_sash_wm {
            // Tests: as if sash-wm offered both.
            if to_editor {
                editor.push(item.path);
                return;
            }
            if to_gallery {
                gallery.push(item.path);
                return;
            }
        }
        if let (Some(path), Some(ctl)) = (item.path.to_str(), ctl.as_deref_mut()) {
            if to_editor && ctl.has_text_editor() {
                ctl.open_in_text_editor(path);
                return;
            }
            if to_gallery && ctl.has_gallery() {
                ctl.open_in_gallery(path);
                return;
            }
        }
        self.next_tag += 1;
        match ctl {
            Some(ctl) => {
                let start = Start::File(item, with.map(str::to_owned));
                self.opening.insert(self.next_tag, start);
                ctl.token(self.next_tag, self.surface);
            }
            None => {
                self.opened.push((item.path, None));
                self.opened_with.push(with.map(str::to_owned));
            }
        }
    }

    /// The app that starts a terminal.
    fn terminal(&mut self) -> Option<usize> {
        let apps = self.apps();
        let terminal = |i: &usize| {
            let kinds = &apps.entries[*i].categories;
            kinds.iter().any(|c| c == "TerminalEmulator")
        };
        apps.listed().into_iter().find(terminal)
    }

    /// Opens a terminal at `dir`.
    fn open_terminal(&mut self, dir: PathBuf, ctl: Option<&mut Ctl>) {
        self.next_tag += 1;
        match ctl {
            Some(ctl) => {
                self.opening.insert(self.next_tag, Start::Terminal(dir));
                ctl.token(self.next_tag, self.surface);
            }
            None => self.opened.push((dir, None)),
        }
    }

    /// The apps that open every one of the types, and the usual one (first) when it is the
    /// same for all.
    fn openers(&mut self, mimes: &[String]) -> (Option<usize>, Vec<usize>) {
        let usual = mimes
            .iter()
            .map(|m| self.app_for(m, None))
            .reduce(|a, b| a.filter(|_| a == b))
            .flatten();
        let mut wanted = Vec::new();
        for mime in mimes {
            let mut names = sash_ui::recent_files::mime_names(mime);
            if mime.starts_with("text/") {
                names.push("text/plain".to_owned());
            }
            wanted.push(names);
        }
        let apps = self.apps();
        let opens = |i: &usize| {
            let types = &apps.entries[*i].mime_types;
            !wanted.is_empty()
                && wanted
                    .iter()
                    .all(|names| types.iter().any(|t| names.contains(t)))
        };
        let others = apps.listed().into_iter().filter(|i| Some(*i) != usual);
        let mut out: Vec<usize> = usual.into_iter().collect();
        out.extend(others.filter(opens));
        (usual, out)
    }

    /// The installed apps, read again when older than `APPS_FRESH`, with the Text
    /// Editor and Gallery added when they are installed.
    fn apps(&mut self) -> &mut sash_ui::apps::Apps {
        let stale = !self.apps_fixed && self.apps_read.is_none_or(|t| t.elapsed() > APPS_FRESH);
        if self.apps.is_none() || stale {
            let mut apps = sash_ui::apps::Apps::scan();
            if sash_ui::apps::built_in_installed("sash-text-editor") {
                apps.add_text_editor();
            }
            if sash_ui::apps::built_in_installed("sash-gallery") {
                apps.add_gallery();
            }
            self.apps = Some(apps);
            self.apps_read = Some(std::time::Instant::now());
        }
        self.apps.get_or_insert_with(sash_ui::apps::Apps::scan)
    }

    fn lists(&self) -> Vec<PathBuf> {
        self.lists
            .clone()
            .unwrap_or_else(sash_ui::recent_files::mimeapps_lists)
    }

    /// Fixed apps and mimeapps lists (tests: no machine's apps or the user's lists).
    pub fn with_apps(mut self, apps: sash_ui::apps::Apps, lists: Vec<PathBuf>) -> Self {
        self.apps = Some(apps);
        self.apps_fixed = true;
        self.lists = Some(lists);
        self
    }

    /// The token for an open arrived: starts the app.
    fn token(&mut self, tag: u64, token: String) {
        let Some(start) = self.opening.remove(&tag) else {
            return;
        };
        let (item, with) = match start {
            Start::File(item, with) => (item, with),
            Start::Terminal(dir) => {
                if !self.launch {
                    self.opened.push((dir, Some(token)));
                    return;
                }
                let app = self.terminal();
                let entry = app.map(|i| self.apps().entries[i].clone());
                if let (Some(mut entry), Some(dir)) = (entry, dir.to_str()) {
                    entry.path = Some(dir.to_owned());
                    sash_ui::apps::launch(&entry, Some(&token));
                }
                return;
            }
        };
        if !self.launch {
            self.opened.push((item.path, Some(token)));
            self.opened_with.push(with);
            return;
        }
        let Some(path) = item.path.to_str() else {
            // A path that is not UTF-8 cannot be passed through the Exec field codes
            // (known limit).
            return;
        };
        if let Some(app) = self.app_for(&item.mime, with.as_deref()) {
            let entry = &self.apps().entries[app];
            sash_ui::apps::launch_with(entry, &[path], Some(&token));
        }
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    /// The appearance, accent, glass, icon theme and font size from the settings
    /// (defaults while none came: dark, no blur).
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
        // Glass only over the compositor's blur; else the opaque surface.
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

    /// The window as if the compositor had made it.
    pub fn set_surface_for_tests(&mut self, surface: SurfaceId) {
        self.surface = Some(surface);
    }

    /// Sets a setting as sash-wm would send it (tests: the light theme).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.leave_recent_if_off();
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

    /// Lays the window out at `size` logical pixels (tests, and each configure).
    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.clamp_top();
        self.rebuild();
    }

    /// The window's bar as the compositor gives it (`Event::WindowLook`).
    pub fn set_bar(&mut self, bar: window_bar::Place) {
        if self.bar != bar {
            self.bar = bar;
            self.ui.set_clear_top(bar.clear_top());
            self.rebuild();
        }
    }

    /// What in the bar is Files' (tests).
    pub fn bar_items(&self) -> &[Rect] {
        &self.bar_items
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.pixel_scale = scale;
        self.ui.set_scale(scale);
        self.rebuild();
    }

    // ---- Building ------------------------------------------------------------------

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn type_icon(&self, item: &Item) -> Rc<dyn IconSource> {
        type_icon(
            &self.loader,
            self.mime.as_ref(),
            item.entry.kind == Kind::Folder,
            &item.mime,
        )
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| t.clone())
    }

    fn node_of(&self, target: &Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| t == target)
            .map(|(n, _)| *n)
    }

    /// The whole window from the state; the keyboard stays on the same control.
    pub fn rebuild(&mut self) {
        self.keep_to_the_day();
        // One layout for the whole page (sash-ui's batch), not one per widget.
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
        self.slide_row();
        self.slide_moved();
        // What lies over the page takes the whole row: a press there closes it.
        let covered = self.sidebar.mode() == SidebarMode::Over;
        if let Some(built) = self.built_bar.take() {
            self.bar_items = built.items(&self.ui, self.bar, covered);
        }
    }

    fn rebuild_now(&mut self) {
        let password = self.keep_password();
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        let search_focused = focused.is_some() && focused == self.search_field;
        let path_focused = focused.is_some() && focused == self.path_field;
        // The caret and the selection of the field that is typed in.
        let edit = focused
            .filter(|_| {
                search_focused || path_focused || matches!(focused_target, Some(Target::Ask(_)))
            })
            .and_then(|f| self.ui.field_edit(f));
        self.keep_path_field();
        self.targets.clear();
        self.built = None;
        self.frames.clear();
        self.search_field = None;
        self.path_field = None;
        self.rename_field = None;
        self.content_node = None;
        self.pill_node = None;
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
        // A question over all of it: the window waits under it.
        let window = root;
        let root = if self.asking() {
            let all = Node::stack().width(Size::Flex(1)).height(Size::Flex(1));
            let all = self.ui.add(root, all.align(Align::Start));
            let page = Node::column().width(Size::Flex(1)).height(Size::Flex(1));
            self.ui.add(all, page)
        } else {
            root
        };
        // The sidebar first (from the window's width alone), then the details pane
        // from what is left.
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR, PAGE_MIN));
        self.build_bar(root);
        // The body, and the sidebar over it when a narrow window shows it there.
        let area = self.ui.add(
            root,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        let body = self
            .ui
            .add(area, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        if self.sidebar.docked() {
            self.build_sidebar(body);
        }
        self.build_page(body);
        if self.sidebar.mode() == SidebarMode::Over {
            // The folder waits under it: a press there closes it (`beside_over`).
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
            self.ui.add(over, vline());
        }
        self.build_held_tab(area);
        if root != window
            && let Some(all) = self.ui.tree().get(root).and_then(Node::parent)
        {
            self.ui.set_inert(root, true);
            self.build_ask(all, password.as_ref());
        }
        drop(password);
        let was = focused_target.clone();
        let want = self.focus_after.take().or(if search_focused {
            Some(Target::SearchField)
        } else if path_focused {
            Some(Target::PathField)
        } else {
            focused_target
        });
        if let Some(t) = want {
            let node = match &t {
                Target::SearchField => self.search_field,
                Target::PathField => self.path_field,
                Target::RenameField => self.rename_field,
                _ => self.node_of(&t),
            };
            // A dialog's fields show the keyboard by the box around them.
            let boxed = matches!(t, Target::Ask(ask::Asked::Name | ask::Asked::Password));
            if self.ring && !boxed {
                self.ui.set_focus(node);
            } else {
                self.ui.focus_quietly(node);
            }
            let same = (search_focused && t == Target::SearchField)
                || (path_focused && t == Target::PathField)
                || (matches!(t, Target::Ask(_)) && was.as_ref() == Some(&t));
            if let (Some(node), Some(edit), true) = (node, edit, same) {
                self.ui.set_field_edit(node, edit);
            }
        }
    }

    /// Sorts again, keeping the selection and the cursor on the same entries.
    fn resort(&mut self) {
        let keep: HashSet<usize> = self.selected.iter().map(|&i| self.shown[i]).collect();
        let cursor = self.cursor.map(|i| self.shown[i]);
        self.reshow();
        self.selected = self
            .shown
            .iter()
            .enumerate()
            .filter(|(_, a)| keep.contains(a))
            .map(|(i, _)| i)
            .collect();
        self.cursor = cursor.and_then(|c| self.shown.iter().position(|&a| a == c));
        self.reveal();
        self.rebuild();
    }

    // ---- Events --------------------------------------------------------------------

    /// Acts on what the widgets reported.
    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self.target(node) else {
                        continue;
                    };
                    // Anything chosen while the sidebar shows over the folder closes it
                    // (a place from it, or a control beside it).
                    if target != Target::Sidebar && self.sidebar.close_over() {
                        self.rebuild();
                    }
                    self.act(target, ctl.as_deref_mut());
                }
                UiEvent::TextChanged(node) if Some(node) == self.rename_field => {
                    self.rename_text = self.ui.field_text(node).unwrap_or_default().to_owned();
                }
                UiEvent::TextChanged(node) if Some(node) == self.path_field => {
                    self.path_typed_changed(node);
                }
                UiEvent::TextChanged(node) if self.asking() => self.ask_typed(node),
                UiEvent::Escape | UiEvent::Scroll(_) if self.asking() => {}
                UiEvent::TextChanged(node) if Some(node) == self.search_field => {
                    let typed = self.ui.field_text(node).unwrap_or_default().to_owned();
                    // Building the field again is no typing.
                    if typed == self.search {
                        continue;
                    }
                    self.search = typed;
                    self.focus_after = Some(Target::SearchField);
                    self.search_typed();
                }
                UiEvent::Scroll(dy) => self.scroll(dy),
                UiEvent::Escape if self.renaming.is_some() => self.cancel_rename(),
                UiEvent::Escape if matches!(self.message, Message::Confirm { .. }) => {
                    self.cancel_confirm();
                }
                UiEvent::Escape if self.search_open => self.toggle_search(),
                _ => {}
            }
        }
        self.settle_rows();
        self.follow();
        self.follow_ask();
    }

    /// Does what a control says.
    fn act(&mut self, target: Target, ctl: Option<&mut Ctl>) {
        match target {
            Target::Ask(what) => self.asked(what, ctl),
            Target::Sidebar => self.toggle_sidebar(),
            Target::Back => self.go_back(),
            Target::Forward => self.go_forward(),
            Target::Crumb(path) => self.go(Place::Folder(path)),
            Target::Go(place) => self.go(place),
            Target::Search => self.toggle_search(),
            Target::SearchField | Target::PathField => {}
            Target::PathBar | Target::Here => self.open_path_field(),
            Target::StopSearch => self.toggle_search(),
            Target::SearchHome => self.search_home(),
            Target::View => {
                self.remembered.grid = !self.remembered.grid;
                self.save_folder_view();
                self.top = 0;
                self.go = Go::Jump;
                self.reveal();
                self.focus_after = Some(target);
                self.rebuild();
            }
            Target::Details => {
                self.remembered.details = !self.remembered.details;
                self.save_view();
                self.focus_after = Some(Target::Details);
                self.rebuild();
            }
            Target::Menu => {
                if let Some(ctl) = ctl {
                    self.open_menu(ctl);
                }
            }
            Target::Head(key) => self.fold(key),
            Target::SelectGroup(key) => self.select_group(key),
            Target::Sort(by) => {
                let turned = self.remembered.sort == by;
                self.sort_by(
                    by,
                    if turned {
                        !self.remembered.ascending
                    } else {
                        by.starts_ascending()
                    },
                );
                self.focus_after = Some(Target::Sort(by));
                self.resort();
            }
            // Items act on the press (selection, double-click) and Enter.
            Target::Item(_) => {}
            Target::RenameField => {}
            Target::NewFolder => self.new_folder(),
            Target::EmptyTrash => self.empty_trash(),
            Target::Dismiss => {
                self.told();
                self.rebuild();
            }
            Target::Undo => self.undo_last(),
            Target::Cancel => self.cancel_job(),
            Target::ConfirmYes => self.confirm(),
            Target::ConfirmNo => self.cancel_confirm(),
            Target::Tab(i) => {
                self.switch_tab(i);
                self.focus_after = Some(Target::Tab(self.active_tab));
                self.rebuild();
            }
            Target::CloseTab(i) => {
                self.close_tab(i);
                self.focus_after = Some(Target::Tab(self.active_tab));
                self.rebuild();
            }
            Target::Drive(i) => self.open_drive(i),
            Target::Favourite(i) => {
                if let Some(f) = self.favs.shown.get(i) {
                    let place = Place::Folder(f.path.clone());
                    self.go(place);
                }
            }
            Target::Eject(i) => self.eject_drive(i),
            Target::NewTab | Target::NewTabInRow => {
                self.new_tab(None);
                self.focus_after = Some(target);
                self.rebuild();
            }
        }
    }

    /// After the widgets moved the keyboard or the pointer: the drive under either
    /// shows its Eject, and an item given the keyboard is scrolled into sight.
    fn follow(&mut self) {
        let focused = self.ui.focused().and_then(|f| self.target(f));
        let item = match focused {
            Some(Target::Item(i)) => Some(i),
            _ => None,
        };
        // Once for each item the keyboard comes to: scrolling away from it is free.
        let came = item != std::mem::replace(&mut self.followed, item);
        if let Some(i) = item.filter(|_| came)
            && let Some(node) = self.ui.focused()
            && let (Some(files), Some(n)) = (self.content_node, self.ui.tree().get(node))
            && let Some(files) = self.ui.tree().get(files)
            && n.rect().y + n.rect().h > files.rect().y + files.rect().h - view::ROOM
        {
            let before = self.top;
            let cursor = self.cursor.replace(i);
            self.reveal();
            if cursor.is_some() {
                self.cursor = cursor;
            }
            if self.top != before || self.has_aim() {
                self.go = Go::Glide;
                self.focus_after = Some(Target::Item(i));
                self.rebuild();
            }
        }
        self.follow_tab();
        let hot = self.hot_drive(focused.as_ref());
        if hot != self.drive_hot {
            self.drive_hot = hot;
            self.rebuild();
        }
    }

    fn focused_item(&self) -> Option<usize> {
        match self.ui.focused().and_then(|f| self.target(f)) {
            Some(Target::Item(i)) => Some(i),
            _ => None,
        }
    }

    /// Input for the window: the content's keys and presses are Files' own; the rest
    /// goes to the widgets. Returns whether the widgets should see it too.
    pub fn input(&mut self, input: &Input, now: Duration, mut ctl: Option<&mut Ctl>) -> bool {
        let focused = self.ui.focused();
        let in_rename = focused.is_some() && focused == self.rename_field;
        let in_path = focused.is_some() && focused == self.path_field;
        let in_search = focused.is_some() && focused == self.search_field;
        self.now = now;
        if self.keep_to_the_day() {
            self.rebuild();
        }
        match input {
            Input::Pointer(
                Pointer::Motion { x, y } | Pointer::Press { x, y } | Pointer::Release { x, y },
            ) => self.pointer = Some((*x, *y)),
            Input::Pointer(Pointer::Leave) => self.pointer = None,
            _ => {}
        }
        self.used |= matches!(
            input,
            Input::Key(_)
                | Input::Shortcut(_)
                | Input::Text(_)
                | Input::Pointer(
                    Pointer::Press { .. } | Pointer::Menu { .. } | Pointer::Middle { .. }
                )
        );
        if self.asking() {
            return self.ask_input(input);
        }
        if in_rename && matches!(input, Input::Key(_)) {
            self.rename_fresh = false;
        }
        // The sidebar shown over the folder closes first: on Escape, or a press on the
        // window beside it (which reaches nothing: the folder is inert meanwhile).
        if self.sidebar.mode() == SidebarMode::Over {
            let close = match input {
                Input::Key(Key::Escape) => true,
                Input::Pointer(Pointer::Press { x, y }) => self.beside_over(*x, *y),
                _ => false,
            };
            if close && self.sidebar.close_over() {
                self.ring = matches!(input, Input::Key(_));
                self.focus_after = Some(Target::Sidebar);
                self.rebuild();
                return false;
            }
        }
        // In a text field the keys edit the text: never Delete to the Trash, Backspace
        // to the parent folder or the clipboard's files.
        let in_field = in_rename || in_search || in_path;
        if in_path {
            match input {
                Input::Key(Key::Enter) => {
                    self.ring = true;
                    self.commit_path();
                    return false;
                }
                Input::Key(Key::Escape) => {
                    self.ring = true;
                    self.cancel_path_field();
                    return false;
                }
                _ => {}
            }
        }
        if self.path_open
            && let Input::Pointer(Pointer::Press { x, y }) = input
            && self
                .ui
                .hit(*x, *y)
                .is_none_or(|n| Some(n) != self.path_field)
        {
            // A click elsewhere: the crumbs again (the press goes on to what it hit).
            self.close_path_field();
        }
        if in_rename {
            match input {
                Input::Key(Key::Enter) => {
                    self.commit_rename();
                    return false;
                }
                Input::Key(Key::Escape) => {
                    self.cancel_rename();
                    return false;
                }
                _ => {}
            }
        }
        if self.renaming.is_some()
            && let Input::Pointer(Pointer::Press { x, y }) = input
            && self
                .ui
                .hit(*x, *y)
                .is_none_or(|n| Some(n) != self.rename_field)
        {
            // A click elsewhere keeps the old name.
            self.cancel_rename();
        }
        // Tabs and the path field, also from a text field.
        match input {
            Input::Shortcut('b') => {
                self.ring = true;
                self.toggle_sidebar();
                return false;
            }
            Input::Shortcut('h') => {
                self.toggle_hidden();
                return false;
            }
            Input::Shortcut('l') => {
                self.ring = true;
                self.open_path_field();
                return false;
            }
            Input::Shortcut('t') => {
                if self.modifiers.shift {
                    self.reopen_tab();
                } else {
                    self.new_tab(None);
                }
                return false;
            }
            // Alt+1 to 8, and Alt+9 the last one.
            Input::Text(t) if self.modifiers.alt => {
                if let Ok(n @ 1..=9) = t.parse::<usize>() {
                    let last = self.tabs.len() - 1;
                    self.switch_tab(if n == 9 { last } else { n - 1 });
                    return false;
                }
            }
            Input::Shortcut('w') => {
                self.close_tab(self.active_tab);
                return false;
            }
            Input::Key(Key::Tab) if self.modifiers.ctrl => {
                self.step_tab(!self.modifiers.shift);
                return false;
            }
            Input::Key(Key::PageDown | Key::PageUp) if self.modifiers.ctrl => {
                let on = matches!(input, Input::Key(Key::PageDown));
                if self.modifiers.shift {
                    self.shift_tab(on);
                } else {
                    self.step_tab(on);
                }
                return false;
            }
            Input::Pointer(Pointer::Middle { x, y }) => {
                match self.target_at(*x, *y) {
                    Some(Target::Tab(i) | Target::CloseTab(i)) => self.close_tab(i),
                    Some(Target::Item(i)) => {
                        if let Some(it) = self.item(i)
                            && it.entry.kind == Kind::Folder
                            && !self.in_trash()
                        {
                            self.open_behind(Place::Folder(it.path.clone()));
                        }
                    }
                    Some(Target::Go(place)) => self.open_behind(place),
                    Some(t) => {
                        if let Some(folder) = self.target_folder(&t) {
                            self.open_behind(Place::Folder(folder));
                        }
                    }
                    None => {}
                }
                return false;
            }
            Input::Pointer(Pointer::Scroll { dy: by } | Pointer::ScrollSideways { dx: by })
                if self.scroll_tabs(*by) =>
            {
                return false;
            }
            Input::Key(Key::Left | Key::Right) if !self.modifiers.alt => {
                if let Some(Target::Tab(i)) = focused.and_then(|f| self.target(f)) {
                    self.ring = true;
                    self.tab_beside(i, matches!(input, Input::Key(Key::Right)));
                    return false;
                }
            }
            _ => {}
        }
        if !in_field {
            match input {
                Input::Shortcut('c') => {
                    self.copy_selection(false);
                    return false;
                }
                Input::Shortcut('x') => {
                    self.copy_selection(true);
                    return false;
                }
                Input::Shortcut('v') => {
                    self.paste(ctl);
                    return false;
                }
                Input::Shortcut('z') => {
                    self.undo_last();
                    return false;
                }
                Input::Shortcut('n') if self.modifiers.shift => {
                    self.new_folder();
                    return false;
                }
                Input::Key(Key::F2) => {
                    self.start_rename();
                    return false;
                }
                Input::Key(Key::Enter) if self.modifiers.alt => {
                    self.open_properties(None, ctl);
                    return false;
                }
                Input::Key(Key::Delete) => {
                    self.trash_selection(self.modifiers.shift);
                    return false;
                }
                Input::Key(Key::Escape) if matches!(self.message, Message::Confirm { .. }) => {
                    self.cancel_confirm();
                    return false;
                }
                Input::Key(Key::Menu) => {
                    if let Some(ctl) = ctl.as_deref_mut() {
                        self.context_menu(None, ctl);
                    }
                    return false;
                }
                Input::Pointer(Pointer::Menu { x, y }) => {
                    if let Some(ctl) = ctl.as_deref_mut() {
                        self.context_menu(Some((*x, *y)), ctl);
                    }
                    return false;
                }
                _ => {}
            }
        }
        match input {
            Input::Key(_) | Input::Shortcut(_) => self.ring = true,
            Input::Pointer(Pointer::Press { .. } | Pointer::Menu { .. }) => self.ring = false,
            _ => {}
        }
        // A favourite: Alt+Up and Alt+Down move it; Escape stops a drag of one.
        if let Input::Key(key @ (Key::Up | Key::Down)) = input
            && self.modifiers.alt
            && !in_field
            && let Some(i) = self.focused_favourite()
        {
            if *key == Key::Up {
                self.favourite_up(i);
            } else {
                self.favourite_down(i);
            }
            return false;
        }
        if let Input::Key(Key::Escape) = input
            && (self.fav_cancel() || self.tab_cancel())
        {
            return false;
        }
        match input {
            Input::Modifiers(m) => {
                self.modifiers = *m;
                false
            }
            Input::Shortcut('a') if !in_field => {
                self.select_all();
                false
            }
            Input::Shortcut('f') => {
                self.sidebar.close_over();
                if !self.search_open {
                    self.toggle_search();
                } else {
                    self.focus_after = Some(Target::SearchField);
                    self.rebuild();
                    if let Some(field) = self.search_field {
                        self.ui.select_all_field(field);
                    }
                }
                false
            }
            Input::Shortcut(_) => false,
            Input::Key(Key::Left) if self.modifiers.alt => {
                self.go_back();
                false
            }
            Input::Key(Key::Right) if self.modifiers.alt => {
                self.go_forward();
                false
            }
            Input::Key(Key::Backspace) if !in_field => {
                self.go_up();
                false
            }
            Input::Key(Key::Down) if in_search || in_rename => {
                if let Some(to) = self.cursor.or_else(|| self.beside(None, true)) {
                    self.move_cursor(to);
                }
                false
            }
            Input::Key(key) if self.heading_key(*key) => false,
            Input::Key(key) => {
                let in_content = self.focused_item().is_some() || self.ui.focused().is_none();
                if !in_content {
                    return true;
                }
                match key {
                    Key::Enter => {
                        if let Some(i) = self.cursor.or(self.focused_item()) {
                            // With Ctrl a folder opens behind, in a tab of its own.
                            if self.modifiers.ctrl
                                && !self.in_trash()
                                && let Some(it) = self.item(i)
                                && it.entry.kind == Kind::Folder
                            {
                                self.open_behind(Place::Folder(it.path.clone()));
                                return false;
                            }
                            self.open(i, ctl);
                        }
                        false
                    }
                    Key::Space => {
                        if let Some(i) = self.cursor.or(self.focused_item()) {
                            if self.modifiers.ctrl && self.selected.contains(&i) {
                                self.selected.remove(&i);
                            } else {
                                self.selected.insert(i);
                            }
                            self.anchor = Some(i);
                            self.focus_after = Some(Target::Item(i));
                            self.rebuild();
                        }
                        false
                    }
                    _ => match self.step(*key) {
                        Some(to) => {
                            self.move_cursor(to);
                            false
                        }
                        None => true,
                    },
                }
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                let hit = self.target_at(*x, *y);
                if hit.is_none() && self.on_pill(*x, *y) {
                    return false;
                }
                let item = match hit {
                    Some(Target::Item(i)) => Some(i),
                    _ => None,
                };
                let favourite = match hit {
                    Some(Target::Favourite(i)) => Some(i),
                    _ => None,
                };
                if let Some(i) = item {
                    self.press_item(i, now, ctl);
                    // The widgets still see the press (focus moves to the item).
                }
                if hit.is_none() {
                    self.band_press(*x, *y);
                }
                self.tab_press(
                    *x,
                    *y,
                    match hit {
                        Some(Target::Tab(i)) => Some(i),
                        _ => None,
                    },
                );
                self.note_press(*x, *y, item);
                self.fav_press(*x, *y, favourite);
                true
            }
            Input::Pointer(Pointer::Motion { x, y }) => {
                if self.tab_motion(*x, *y) || self.fav_motion(*x, *y) || self.band_motion(*x, *y) {
                    return false;
                }
                if let (Some(ctl), Some(surface)) = (ctl, self.surface) {
                    self.maybe_drag(*x, *y, surface, ctl);
                }
                true
            }
            Input::Pointer(Pointer::Release { .. }) => {
                self.note_release();
                // A tab moved: the release is no click on it.
                if self.tab_release(ctl) {
                    return false;
                }
                if self.band_end() {
                    return true;
                }
                // A favourite moved: the release is not a click on what is under it.
                !self.fav_release()
            }
            Input::Pointer(Pointer::Leave) => {
                self.note_release();
                self.band_end();
                self.fav_cancel();
                self.tab_cancel();
                true
            }
            _ => true,
        }
    }

    /// The menu of a tab or of what is in the sidebar.
    fn menu_of(&self, target: &Target) -> Option<MenuKind> {
        match target {
            Target::Tab(i) | Target::CloseTab(i) => Some(MenuKind::Tab(*i)),
            Target::Favourite(i) => Some(MenuKind::Favourite(*i)),
            Target::Drive(i) | Target::Eject(i) => Some(MenuKind::Drive(Some(*i))),
            Target::Go(Place::Folder(d)) if Some(d) == self.home.as_ref() => Some(MenuKind::Home),
            Target::Go(Place::Folder(d)) if d == Path::new("/") => Some(MenuKind::Drive(None)),
            _ => None,
        }
    }

    /// The right button or the Menu key: an item's menu (the item selected first if it
    /// was not), else the folder background's.
    fn context_menu(&mut self, at: Option<(f64, f64)>, ctl: &mut Ctl) {
        let item = match at {
            Some((x, y)) => match self.target_at(x, y) {
                Some(Target::Item(i)) => Some(i),
                // The folder's own menu, as beside them.
                Some(Target::Head(_) | Target::SelectGroup(_)) => None,
                Some(target) => {
                    if let Some(kind) = self.menu_of(&target) {
                        let at = Rect::new(x as i32, y as i32, 1, 1);
                        self.open_menu_at(kind, at, ctl);
                    }
                    return;
                }
                None if self.on_pill(x, y) => return,
                None => None,
            },
            None => {
                self.ring = true;
                if let Some(f) = self.ui.focused()
                    && let Some(kind) = self.target(f).and_then(|t| self.menu_of(&t))
                {
                    let at = self.ui.tree().get(f).map(|n| n.rect());
                    self.open_menu_at(kind, at.unwrap_or_default(), ctl);
                    return;
                }
                self.focused_item().or(self.cursor)
            }
        };
        if let Some(i) = item
            && !self.selected.contains(&i)
        {
            self.selected.clear();
            self.selected.insert(i);
            self.cursor = Some(i);
            self.anchor = Some(i);
            self.focus_after = Some(Target::Item(i));
            self.rebuild();
        }
        let anchor = match (at, item.and_then(|i| self.node_of(&Target::Item(i)))) {
            (Some((x, y)), _) => Rect::new(x as i32, y as i32, 1, 1),
            (None, Some(node)) => self
                .ui
                .tree()
                .get(node)
                .map(|n| n.rect())
                .unwrap_or_default(),
            (None, None) => match self.content_node.and_then(|n| self.ui.tree().get(n)) {
                Some(n) => {
                    let r = n.rect();
                    Rect::new(r.x + 13, r.y + 13, 1, 1)
                }
                None => return,
            },
        };
        let kind = if item.is_some() {
            MenuKind::Items
        } else {
            MenuKind::Background
        };
        self.open_menu_at(kind, anchor, ctl);
    }

    fn flush(&mut self, ctl: &mut Ctl) {
        // The last tab closed: its window with it.
        if std::mem::take(&mut self.close_asked) {
            self.close_window(ctl);
            return;
        }
        self.guard_password(ctl);
        self.notice_work();
        if self.closing && self.work.is_empty() {
            if let Some(board) = &mut self.board {
                board.finish();
            }
            ctl.quit();
        }
        if let Some(work) = self.work.front_mut()
            && !std::mem::replace(&mut work.armed, true)
        {
            ctl.timer(WORK_TIMER, WORK_AFTER);
        }
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
            ctl.set_bar_items(surface, self.bar_items.clone());
        }
        self.damage_props(ctl);
    }

    /// The window closes; work goes on without it (docs/design.md, "FILES"), and Files
    /// ends with it.
    fn close_window(&mut self, ctl: &mut Ctl) {
        if self.work.is_empty() {
            ctl.quit();
            return;
        }
        self.close_menu(ctl);
        self.close_all_props(ctl);
        if let Some(surface) = self.surface.take() {
            ctl.destroy(surface);
        }
        self.closing = true;
        self.flush(ctl);
    }

    /// The disk's replies (from the worker threads).
    fn drain_io(&mut self) {
        let (replies, thumbs, ops) = match &self.io {
            Some(io) => (io.replies(), io.thumbs(), io.op_replies()),
            None => return,
        };
        for reply in ops {
            self.op_reply(reply);
        }
        for reply in replies {
            self.listed(reply);
        }
        if !thumbs.is_empty() {
            let came: Vec<ThumbKey> = thumbs.iter().map(|t| t.key.clone()).collect();
            for t in thumbs {
                self.thumbnail(t);
            }
            if !self.show_pictures(&came) {
                self.rebuild();
            }
            self.refresh_props(false);
        }
    }

    /// Another icon loader (tests: a made-up theme, so goldens do not depend on the
    /// machine's icons).
    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    /// The Trash under another data folder (the session's `$XDG_DATA_HOME`; `new`
    /// uses the home's `.local/share` and never reads the environment).
    pub fn with_data_home(mut self, data: &Path) -> Self {
        if self.home.is_some() {
            self.trash = Some(places::trash(data).join("files"));
            self.rebuild();
        }
        self
    }

    /// Item `index`'s widget, when its line shows.
    pub fn item_node(&self, index: usize) -> Option<NodeId> {
        self.node_of(&Target::Item(index))
    }

    /// A control's widget by its accessible name ("Back", "Grid view", "Open", a
    /// sidebar row, a crumb), the first one built.
    pub fn control(&self, name: &str) -> Option<NodeId> {
        self.ui
            .semantics()
            .into_iter()
            .find(|s| {
                s.name
                    .is_some_and(|n| matches!(n, sash_ui::Text::Own(o) if o == name))
            })
            .map(|s| s.id)
    }

    /// Item `index`'s name, lossily as text (tests only: names are never logged).
    pub fn item_name(&self, index: usize) -> Option<String> {
        self.item(index)
            .map(|it| it.entry.name.to_string_lossy().into_owned())
    }

    /// The first item of the first line that shows (tests).
    pub fn top_index(&self) -> usize {
        self.lines()
            .iter()
            .skip(self.top)
            .find_map(|l| match *l {
                Line::Cells { start, .. } => Some(start),
                Line::Row(i) => Some(i),
                Line::Gap | Line::Head(_) => None,
            })
            .unwrap_or(0)
    }

    /// The thumbnails asked for and not made yet (tests make them).
    pub fn asked_thumbnails(&self) -> Vec<ThumbKey> {
        self.thumbs_asked.iter().cloned().collect()
    }

    /// Whether the sort menu is open (tests).
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Uses the system's MIME database for icons and descriptions (main.rs; tests pass
    /// their own).
    pub fn with_mime(mut self, mime: mime::Mime) -> Self {
        self.mime = Some(mime);
        self
    }
}

impl FilesApp {
    fn is_menu(&mut self, surface: SurfaceId) -> bool {
        self.menu
            .as_mut()
            .is_some_and(|m| m.panel(surface).is_some())
    }

    /// The widgets on `surface`: the window's, a menu's or a Properties window's.
    fn ui_of(&mut self, surface: SurfaceId) -> &mut Ui {
        if let Some(i) = self.props_at(surface) {
            return self.props[i].ui(surface);
        }
        match self.menu.as_mut().and_then(|m| m.panel(surface)) {
            Some(panel) => &mut panel.ui,
            None => &mut self.ui,
        }
    }
}

impl App for FilesApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        self.ui_of(surface).draw(canvas);
    }

    fn text_cursor(&self, surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        let own = Some(surface) == self.surface;
        self.ui.text_cursor().filter(|_| own)
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => {
                if self.props_at(surface).is_some() || self.is_menu(surface) {
                    View::configure(self.ui_of(surface), size);
                    return;
                }
                let logical = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                self.size = logical;
                self.pixel_scale = ctl.scale(surface) as f32 * self.scale;
                View::configure(&mut self.ui, size);
                self.clamp_top();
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
                if Some(surface) == self.surface {
                    self.close_window(ctl);
                } else if let Some(i) = self.props_at(surface) {
                    if !self.props[i].menu_closed(surface) {
                        self.close_props(i, ctl);
                    }
                } else if self.menu_closed(surface) {
                    self.flush(ctl);
                }
            }
            Event::Input {
                surface,
                input,
                now,
            } => {
                if let Some(i) = self.props_at(surface) {
                    self.props_input(i, surface, input, now, ctl);
                    return;
                }
                if self.is_menu(surface) {
                    self.menu_event(surface, input, now, ctl);
                    return;
                }
                if self.input(&input, now, Some(ctl)) {
                    let damage = View::input(&mut self.ui, input, now);
                    if let Some(surface) = self.surface {
                        for rect in damage.rects() {
                            ctl.damage(surface, *rect);
                        }
                    }
                }
                self.react(Some(ctl));
                // The keyboard left the path field (Tab, a click): the crumbs again.
                if self.path_open && self.ui.focused() != self.path_field {
                    self.close_path_field();
                }
                self.sync_clipboard(ctl);
                self.flush(ctl);
            }
            Event::KeyboardFocus { surface, focused } => {
                if Some(surface) == self.surface || self.props_at(surface).is_some() {
                    self.front = focused;
                }
                // Back in the window: the favourites again (another app may have
                // changed them while the folder could not be watched).
                if focused && Some(surface) == self.surface {
                    self.reread_favourites();
                    self.flush(ctl);
                }
                // Back in the window: read the place again (no folder watching in F1).
                if focused && Some(surface) == self.surface && !self.loading {
                    self.generation += 1;
                    let request = match &self.place {
                        Place::Folder(dir) => Request::Folder {
                            generation: self.generation,
                            dir: dir.clone(),
                            hidden: self.remembered.hidden,
                        },
                        Place::Recent => Request::Recent {
                            generation: self.generation,
                        },
                    };
                    if let Some(io) = &self.io {
                        io.send(request);
                        io.send(Request::Usage {
                            path: PathBuf::from("/"),
                        });
                    }
                }
            }
            Event::Token { tag, token } => self.token(tag, token),
            // The shell opened a folder in Files (sash_files_v1); sash-wm brings the
            // window forward.
            Event::Files(sash_ui::app::FolderToOpen(path)) => {
                // Its window was closed and only work goes on: a window again.
                if std::mem::take(&mut self.closing) {
                    self.open_window(ctl);
                }
                self.open_from_outside(&path);
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            Event::Pasted { tag, data } if tag == actions::PASTE_TAG => {
                self.pasted(data);
                self.flush(ctl);
            }
            Event::DragOver { .. } | Event::Dropped { .. } if self.asking() => {}
            Event::DragOver { surface, x, y } if Some(surface) == self.surface => {
                self.drag_over(x, y, Some(ctl));
                self.flush(ctl);
            }
            Event::DragLeft { surface } if Some(surface) == self.surface => {
                self.drag_left();
                self.flush(ctl);
            }
            Event::Dropped {
                surface,
                x,
                y,
                action,
                data,
            } if Some(surface) == self.surface => {
                self.dropped(x, y, action, data);
                self.flush(ctl);
            }
            Event::DragEnded { .. } => {
                self.drag_ended();
                self.flush(ctl);
            }
            Event::Timer {
                tag: WORK_TIMER, ..
            } => {
                self.work_due();
                self.flush(ctl);
            }
            Event::Timer {
                tag: tabs::TAB_TIMER,
                ..
            } => {
                self.tab_due();
                self.flush(ctl);
            }
            Event::Woken { .. } => {
                self.now = self.now.max(ctl.now());
                self.drain_io();
                self.drain_drives();
                self.drain_favourites();
                self.drain_counts();
                self.drain_chosen();
                self.flush(ctl);
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.leave_recent_if_off();
                self.apply_theme();
                self.rebuild();
                self.refresh_props(false);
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

    fn animating(&self, surface: SurfaceId) -> bool {
        if let Some(i) = self.props_at(surface) {
            return self.props[i].animating(surface);
        }
        match &self.menu {
            Some(menu) if Some(surface) != self.surface => menu.animating(surface),
            _ => self.ui.animating(),
        }
    }

    fn frame(&mut self, surface: SurfaceId, now: Duration, ctl: &mut Ctl) {
        self.now = self.now.max(now);
        for rect in View::frame(self.ui_of(surface), now).rects() {
            ctl.damage(surface, *rect);
        }
        if Some(surface) == self.surface {
            self.settle_rows();
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
    }
}

/// The app as main.rs starts it: the home folder, the system's MIME database, the view
/// remembered under ~/.local/state/sash/.
pub fn system() -> FilesApp {
    system_at(None)
}

/// As `system`, opening `path` (Files started with a folder as its argument: an
/// absolute path, else taken from the working folder) instead of the home folder.
pub fn system_at(path: Option<PathBuf>) -> FilesApp {
    let app = system_home();
    match path.and_then(|p| std::path::absolute(p).ok()) {
        Some(path) => app.at(&path),
        None => app,
    }
}

fn system_home() -> FilesApp {
    let home = places::home();
    let place = Place::Folder(home.clone().unwrap_or_else(|| PathBuf::from("/")));
    let state = remember::state_dir().map(|d| d.join(remember::FILE));
    let data = home.as_deref().map(places::data_home);
    let bookmarks = home.as_deref().map(crate::bookmarks::session_path);
    let app = FilesApp::new(home, place, state)
        .with_mime(mime::Mime::system())
        .with_bookmarks(bookmarks);
    match data {
        Some(data) => app.with_data_home(&data),
        None => app,
    }
}
