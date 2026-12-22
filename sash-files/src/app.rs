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
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, IconName, IconRaster, IconSource, Input, Key, Modifiers, Pointer, Rect, Symbol, Ui,
    UiEvent, View,
    app::{App, Ctl, Event, SurfaceId, WindowSpec},
    icon::{IconLoader, loader::SymbolIcon},
    sidebar::{Sidebar, SidebarMode},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

mod actions;
mod devices;
mod favourites;
pub mod path_bar;
mod tabs;
pub use tabs::MAX_TABS;

/// A menu row: label, action, checked (a sort choice), enabled.
type MenuOption = (&'static str, MenuAction, Option<bool>, bool);
use actions::Undo;
pub use actions::{Clip, MenuKind, Message, UNDO_KEPT};
pub use favourites::INSERT_BAND;

use crate::{
    format,
    io::{self, Io, Item, Reply, Request, ThumbKey, ThumbPicture},
    listing::{self, Kind, SortBy},
    mime,
    places::{self, Usage},
    remember::{self, Remembered},
};

/// docs/design.md, "FILES" (logical px).
pub const WINDOW: (u32, u32) = (1500, 947);
/// The toolbar's eight buttons (362 with their gaps and padding) and a path bar of 144
/// (the menus' minimum width); the tab row, the toolbar, the status line, a heading and
/// one grid cell high (owner, 2026-12-19: apps shrink further with the sidebar
/// collapsed).
pub const MIN_WINDOW: (u32, u32) = (506, 340);
const WINDOW_RADIUS: u32 = 13;
const TOOLBAR: i32 = 55;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const SIDEBAR: i32 = 233;
/// The narrowest folder beside the docked sidebar (PROPOSAL: 377, the menus' widest);
/// narrower, the sidebar collapses by itself (under 233 + 1 + 377 = 611).
const PAGE_MIN: i32 = 377;
const ROW: i32 = 34;
const STATUS: i32 = 34;
const DETAILS: i32 = 280;
const DETAILS_PADDING: i32 = 21;
/// The narrowest the folder gets beside the details pane (PROPOSAL: the minimum
/// tile's width); narrower, the pane is not shown.
const NARROW_CONTENT: i32 = 233;
/// The narrowest the list's names get beside the details pane (PROPOSAL: the menus'
/// minimum width).
const LIST_NAME_MIN: i32 = 144;
const PREVIEW: i32 = 212;
const PREVIEW_ICON: i32 = 89;
const GAP: i32 = 8;
const CELL_MIN: i32 = 134;
const CELL_ICON: i32 = 64;
const CELL_RADIUS: f32 = 13.0;
const CELL_PADDING: (i32, i32, i32) = (13, 8, 10);
const NAME_LINE: i32 = 17;
const HEADING: i32 = 13 + NAME_LINE + 5;
const LIST_HEADER: i32 = 44;
const LIST_ICON: i32 = 21;
const MODIFIED_WIDTH: i32 = 170;
const SIZE_WIDTH: i32 = 90;
const THUMB: (i32, i32) = (64, 46);
const THUMB_RADIUS: f32 = 4.0;
/// The drag picture (docs/design.md, "FILES", PROPOSAL): the grid's picture with the
/// count badge's top right this far beyond its top right (the grid's gap)...
const DRAG_BADGE_OUT: i32 = GAP;
/// ...and the badge as Software's Updates count: 19 high, radius 10, padding 0 5.
const BADGE_HEIGHT: i32 = 19;
const BADGE_RADIUS: f32 = 10.0;
const BADGE_PADDING: i32 = 5;
const SORT_GLYPH: i32 = 13;
const USAGE_BAR: i32 = 3;
/// docs/design.md, "FILES" (PROPOSAL values).
pub const DOUBLE_CLICK: Duration = Duration::from_millis(400);
pub const SCROLL_LINE: i32 = 34;
pub const THUMBS_KEPT: usize = 256;
const CRUMBS_SHOWN: usize = 4;
const HISTORY: usize = 100;
const MENU_MIN: i32 = 144;
const MENU_MAX: i32 = 377;
const MENU_PADDING: i32 = 8;
const HINT: &str = "Ctrl or Shift click to select more";

/// What the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Folder(PathBuf),
    Recent,
}

/// What a widget does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Back,
    Forward,
    Crumb(PathBuf),
    /// The path bar: a press on it (not on a crumb) or Enter makes it a text field.
    PathBar,
    /// The path bar's text field.
    PathField,
    Search,
    SearchField,
    Grid,
    List,
    Details,
    Menu,
    Go(Place),
    Item(usize),
    Sort(SortBy),
    Open,
    /// The item being renamed's text field.
    RenameField,
    /// The details pane's menu button (the selection's menu).
    ItemMenu,
    /// The message row's buttons.
    Undo,
    Cancel,
    ConfirmYes,
    ConfirmNo,
    /// The tab row (F3): a tab, the shown tab's close button, a new tab.
    Tab(usize),
    CloseTab(usize),
    NewTab,
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
    /// The sidebar's other drives (F3): open one (mounting it), eject one.
    Drive(usize),
    Eject(usize),
    /// A favourite after Home (its place in the shown list).
    Favourite(usize),
}

/// A line of the content: a heading, a row of grid cells, or a list row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Heading { folders: bool, count: usize },
    Cells { start: usize, end: usize },
    Row(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    Sort(SortBy),
    Ascending(bool),
    Open,
    OpenInTab,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    NewFolder,
    Restore,
    DeleteForGood,
    EmptyTrash,
    AddFavourite,
    FavouriteUp(usize),
    FavouriteDown(usize),
    RemoveFavourite(usize),
}

struct Menu {
    ui: Ui,
    surface: SurfaceId,
    rows: Vec<(NodeId, MenuAction)>,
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
    pub loading: bool,
    pub failed: bool,
    truncated: bool,
    generation: u64,
    /// Into `shown`.
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    pub top: usize,
    scrolled: i32,
    pub remembered: Remembered,
    /// The sidebar: docked, hidden or over the folder (docs/plan.md, "Collapsible
    /// sidebars"); hidden by hand is remembered with the view.
    pub sidebar: Sidebar,
    state_path: Option<PathBuf>,
    pub search_open: bool,
    search: String,
    search_field: Option<NodeId>,
    /// The path bar is a text field (path_bar.rs): what is typed in it, whether all of
    /// it is selected, the field, and whether the message row shows its error.
    path_open: bool,
    path_typed: String,
    path_all: bool,
    path_field: Option<NodeId>,
    path_error: bool,
    targets: Vec<(NodeId, Target)>,
    menu_button: Option<NodeId>,
    menu: Option<Menu>,
    last_press: Option<(usize, Duration)>,
    pub modifiers: Modifiers,
    io: Option<Io>,
    thumbs: HashMap<ThumbKey, Option<Rc<Vec<u8>>>>,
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
    opening: HashMap<u64, usize>,
    next_tag: u64,
    focus_after: Option<Target>,
    /// The keyboard was used last (the focus ring shows), else the pointer.
    ring: bool,
    /// What tests saw opened (path) and with which token.
    pub opened: Vec<(PathBuf, Option<String>)>,
    /// Opening goes through the app (false in tests: recorded only).
    pub launch: bool,
    /// Tests without the disk thread: folders are read at once, on this thread.
    pub inline: bool,
    // F2: file operations (actions.rs).
    undo: Vec<Undo>,
    clip: Option<Clip>,
    /// The clipboard changed and the session's selection should follow.
    clip_changed: bool,
    message: Message,
    /// A job runs on the operations thread.
    busy: bool,
    renaming: Option<usize>,
    rename_text: String,
    rename_field: Option<NodeId>,
    /// Paths to select once the folder has been read again.
    pending_select: Vec<PathBuf>,
    content_node: Option<NodeId>,
    item_menu_button: Option<NodeId>,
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
    /// Where a tab shown again was scrolled, until its listing arrives.
    pending_top: Option<usize>,
    // F3: other drives (devices.rs).
    devices: devices::DeviceState,
    // The Favourites (favourites.rs).
    favs: favourites::FavState,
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

fn space(height: i32) -> Node {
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
        let ui = Ui::new(Node::column().named("Files"), theme, Surface::Chrome);
        let remembered = state_path
            .as_deref()
            .map(Remembered::load)
            .unwrap_or_default();
        let mut favs = favourites::FavState::default();
        let mut trash = None;
        if let Some(home) = &home {
            let text = places::user_dirs_text(home);
            let symbols = [Symbol::FileText, Symbol::Download, Symbol::Photo];
            for ((key, default), symbol) in places::FAVOURITES.iter().zip(symbols) {
                if let Some(path) = places::user_dir(text.as_deref(), home, key, default) {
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
            loading: true,
            failed: false,
            truncated: false,
            generation: 0,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            top: 0,
            scrolled: 0,
            sidebar: Sidebar::hidden_by_hand_from(!remembered.sidebar),
            remembered,
            state_path,
            search_open: false,
            search: String::new(),
            search_field: None,
            path_open: false,
            path_typed: String::new(),
            path_all: false,
            path_field: None,
            path_error: false,
            targets: Vec::new(),
            menu_button: None,
            menu: None,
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
            launch: true,
            inline: false,
            undo: Vec::new(),
            clip: None,
            clip_changed: false,
            message: Message::Idle,
            busy: false,
            renaming: None,
            rename_text: String::new(),
            rename_field: None,
            pending_select: Vec::new(),
            content_node: None,
            item_menu_button: None,
            press: None,
            dragging: None,
            drop_target: None,
            collapse: None,
            clear_session: false,
            tabs: Vec::new(),
            active_tab: 0,
            pending_top: None,
            devices: devices::DeviceState::default(),
            favs,
        };
        app.tabs.push(tabs::Tab::at(app.place.clone()));
        app.reread_favourites();
        app.rebuild();
        app
    }

    /// Opens the window and starts the disk work.
    pub fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Files".into(),
            app_id: "sash-files".into(),
            size: WINDOW,
            min_size: MIN_WINDOW,
            own_bar: false,
        }));
        ctl.accept_drops(&[crate::uri::URI_LIST]);
        let waker = ctl.waker();
        let drives_waker = waker.clone();
        let favourites_waker = waker.clone();
        self.io = Some(Io::start(move |tag| waker.wake(tag)));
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
        let Reply::Listed {
            generation,
            items,
            truncated,
            failed,
        } = reply
        else {
            if let Reply::Usage { path, usage } = reply {
                if path == Path::new("/") {
                    self.usage = usage;
                } else {
                    self.drive_usage(path, usage);
                }
                self.rebuild();
            }
            return;
        };
        if generation != self.generation {
            return;
        }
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
        self.all = items;
        self.loading = false;
        self.failed = failed;
        self.truncated = truncated;
        self.reshow();
        self.selected = self
            .shown
            .iter()
            .enumerate()
            .filter(|&(_, &a)| keep.contains(&self.all[a].path))
            .map(|(i, _)| i)
            .collect();
        self.cursor = cursor.and_then(|c| self.shown.iter().position(|&a| self.all[a].path == c));
        if let Some(top) = self.pending_top.take() {
            self.top = top;
        }
        self.clamp_top();
        if !pending.is_empty() {
            self.anchor = self.cursor;
            self.reveal();
        }
        self.rebuild();
    }

    /// Sorts and filters `all` into `shown` (the selection is cleared).
    fn reshow(&mut self) {
        let (by, ascending) = (self.remembered.sort, self.remembered.ascending);
        let all = &self.all;
        let mut shown: Vec<usize> = (0..all.len())
            .filter(|&i| listing::matches(&all[i].entry.name, &self.search))
            .collect();
        shown.sort_by(|&a, &b| listing::compare(&all[a].entry, &all[b].entry, by, ascending));
        self.shown = shown;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
    }

    fn item(&self, shown: usize) -> Option<&Item> {
        self.shown.get(shown).map(|&a| &self.all[a])
    }

    fn save_view(&self) {
        if let Some(path) = &self.state_path
            && let Err(err) = self.remembered.save(path)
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
        self.rebuild();
        self
    }

    fn entered(&mut self) {
        self.close_path_field();
        self.all.clear();
        self.shown.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.top = 0;
        self.search.clear();
        self.search_open = false;
        self.failed = false;
        self.truncated = false;
        self.load();
    }

    // ---- Geometry ----------------------------------------------------------------

    /// Whether the window is wide enough for the sidebar, the folder (at least a
    /// minimum tile, 233) and the details pane.
    fn details_fit(&self) -> bool {
        self.size.0 >= self.side_width() + self.narrow_content() + 1 + DETAILS
    }

    /// The narrowest the folder gets beside the details pane: a minimum tile, and in
    /// the list its header's fixed part (padding, Modified and Size) with names of at
    /// least LIST_NAME_MIN (with the sidebar hidden the list could otherwise get
    /// narrower than its own columns).
    fn narrow_content(&self) -> i32 {
        if self.remembered.grid {
            NARROW_CONTENT
        } else {
            NARROW_CONTENT.max(47 + 13 + 2 * 13 + MODIFIED_WIDTH + SIZE_WIDTH + LIST_NAME_MIN)
        }
    }

    /// The width the sidebar takes from the folder: its own and its edge line while
    /// docked; none hidden or over the folder.
    fn side_width(&self) -> i32 {
        if self.sidebar.docked() {
            SIDEBAR + 1
        } else {
            0
        }
    }

    /// Whether a press at (x, y) lands on the window beside the sidebar shown over the
    /// folder (below the toolbar, right of the sidebar).
    fn beside_over(&self, x: f64, y: f64) -> bool {
        x >= f64::from(SIDEBAR + 1) && y >= f64::from(tabs::TAB_ROW + TOOLBAR + 1)
    }

    /// The sidebar's toggle button and Ctrl+B: hides or shows it (the user's choice,
    /// remembered), or in a narrow window shows it over the folder; shown over the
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

    fn content_size(&self) -> (i32, i32) {
        let details = if self.details_shown() { 1 + DETAILS } else { 0 };
        let w = self.size.0 - self.side_width() - details;
        let h = self.size.1 - tabs::TAB_ROW - TOOLBAR - 1 - 1 - STATUS;
        (w.max(1), h.max(1))
    }

    fn cell_min(&self) -> i32 {
        CELL_MIN
    }

    fn cell_icon(&self) -> i32 {
        CELL_ICON
    }

    /// The grid's columns and each cell's width.
    pub fn columns(&self) -> (usize, i32) {
        let inner = (self.content_size().0 - 2 * 13).max(1);
        let cols = ((inner + GAP) / (self.cell_min() + GAP)).max(1);
        let width = (inner - GAP * (cols - 1)) / cols;
        (cols as usize, width.max(1))
    }

    fn cell_height(&self) -> i32 {
        let (top, _, bottom) = CELL_PADDING;
        top + self.cell_icon() + GAP + 2 * NAME_LINE + GAP + NAME_LINE + bottom
    }

    /// Every line of the content, in order.
    pub fn lines(&self) -> Vec<Line> {
        let n = self.shown.len();
        if !self.remembered.grid {
            return (0..n).map(Line::Row).collect();
        }
        let folders = self
            .shown
            .iter()
            .take_while(|&&a| self.all[a].entry.kind == Kind::Folder)
            .count();
        let (cols, _) = self.columns();
        let mut out = Vec::new();
        for (start, end, is_folders) in [(0, folders, true), (folders, n, false)] {
            if start == end {
                continue;
            }
            out.push(Line::Heading {
                folders: is_folders,
                count: end - start,
            });
            let mut at = start;
            while at < end {
                let stop = (at + cols).min(end);
                out.push(Line::Cells {
                    start: at,
                    end: stop,
                });
                at = stop;
            }
        }
        out
    }

    fn line_height(&self, line: Line) -> i32 {
        match line {
            Line::Heading { .. } => HEADING,
            Line::Cells { .. } => self.cell_height() + GAP,
            Line::Row(_) => ROW,
        }
    }

    fn available(&self) -> i32 {
        let h = self.content_size().1 - 13;
        if self.remembered.grid {
            h
        } else {
            h - LIST_HEADER - 1 - 5
        }
    }

    /// How many lines from `top` fit (at least one).
    fn fitting(&self, lines: &[Line], top: usize) -> usize {
        let avail = self.available();
        let mut used = 0;
        let mut n = 0;
        for line in lines.iter().skip(top) {
            let h = self.line_height(*line);
            if n > 0 && used + h > avail {
                break;
            }
            used += h;
            n += 1;
        }
        // A heading alone shows nothing: its first line comes too (cut if need be).
        let heading_first = matches!(lines.get(top), Some(Line::Heading { .. }));
        let least = if heading_first { 2 } else { 1 };
        n.max(least).min(lines.len().saturating_sub(top).max(1))
    }

    fn line_of(&self, lines: &[Line], index: usize) -> Option<usize> {
        lines.iter().position(|l| match *l {
            Line::Cells { start, end } => (start..end).contains(&index),
            Line::Row(i) => i == index,
            Line::Heading { .. } => false,
        })
    }

    fn clamp_top(&mut self) {
        let lines = self.lines();
        // The last screen ends at the last line.
        let mut last_top = lines.len();
        let mut used = 0;
        while last_top > 0 {
            let h = self.line_height(lines[last_top - 1]);
            if used + h > self.available() && used > 0 {
                break;
            }
            used += h;
            last_top -= 1;
        }
        self.top = self.top.min(last_top);
    }

    /// Scrolls so the cursor's line shows.
    fn reveal(&mut self) {
        let Some(cursor) = self.cursor else {
            return;
        };
        let lines = self.lines();
        let Some(line) = self.line_of(&lines, cursor) else {
            return;
        };
        if line < self.top {
            // A heading just above the cursor's first line shows with it.
            self.top = if line > 0 && matches!(lines[line - 1], Line::Heading { .. }) {
                line - 1
            } else {
                line
            };
        }
        while line >= self.top + self.fitting(&lines, self.top) {
            self.top += 1;
        }
    }

    pub fn scroll(&mut self, dy: i32) {
        self.scrolled += dy;
        let steps = self.scrolled / SCROLL_LINE;
        if steps == 0 {
            return;
        }
        self.scrolled -= steps * SCROLL_LINE;
        self.top = if steps < 0 {
            self.top.saturating_sub(steps.unsigned_abs() as usize)
        } else {
            self.top + steps as usize
        };
        self.clamp_top();
        self.rebuild();
    }

    // ---- Selection and keys --------------------------------------------------------

    /// A press on item `index` at `now` (with the held modifiers).
    pub fn press_item(&mut self, index: usize, now: Duration, ctl: Option<&mut Ctl>) {
        self.collapse = None;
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
            self.selected.extend(a..=b);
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
        if self.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(to);
            self.selected = (anchor.min(to)..=anchor.max(to)).collect();
            self.anchor = Some(anchor);
        } else if !self.modifiers.ctrl {
            self.selected = BTreeSet::from([to]);
            self.anchor = Some(to);
        }
        self.cursor = Some(to);
        self.reveal();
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
            return Some(0);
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
            Key::Home => 0,
            Key::End => n - 1,
            Key::PageDown => page(true),
            Key::PageUp => page(false),
            Key::Left if self.remembered.grid => at.saturating_sub(1),
            Key::Right if self.remembered.grid => (at + 1).min(n - 1),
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
                    if !matches!(lines[next], Line::Heading { .. }) {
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
                Some(Line::Heading { .. }) => {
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
        // A file the Text Editor opens goes to it through sash-wm (CLAUDE.md, "Text
        // Editor"): it is started there, with its own role, and brought forward.
        if let Some((gallery, editor)) = self.through_sash_wm.take() {
            // Tests: as if sash-wm offered both.
            let (mut gallery, mut editor) = (gallery, editor);
            let routed = if self.editor_opens(&item.mime) {
                editor.push(item.path.clone());
                true
            } else if self.gallery_opens(&item.mime) {
                gallery.push(item.path.clone());
                true
            } else {
                false
            };
            self.through_sash_wm = Some((gallery, editor));
            if routed {
                return;
            }
        }
        let can = ctl.as_deref().is_some_and(Ctl::has_text_editor);
        if can
            && let Some(path) = item.path.to_str()
            && self.editor_opens(&item.mime)
            && let Some(ctl) = ctl
        {
            ctl.open_in_text_editor(path);
            return;
        }
        // A picture or video Gallery shows goes to it the same way (CLAUDE.md,
        // "Gallery").
        let can = ctl.as_deref().is_some_and(Ctl::has_gallery);
        if can
            && let Some(path) = item.path.to_str()
            && self.gallery_opens(&item.mime)
            && let Some(ctl) = ctl
        {
            ctl.open_in_gallery(path);
            return;
        }
        self.next_tag += 1;
        self.opening.insert(self.next_tag, index);
        match ctl {
            Some(ctl) => ctl.token(self.next_tag, self.surface),
            None => self.opened.push((item.path, None)),
        }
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

    /// Whether the default app for `mime` is the Text Editor.
    fn editor_opens(&mut self, mime: &str) -> bool {
        let lists = self.lists();
        let apps = self.apps();
        apps.text_editor.is_some()
            && sash_ui::recent_files::default_app(apps, mime, &lists) == apps.text_editor
    }

    /// Whether the default app for `mime` is Gallery.
    fn gallery_opens(&mut self, mime: &str) -> bool {
        let lists = self.lists();
        let apps = self.apps();
        apps.gallery.is_some()
            && sash_ui::recent_files::default_app(apps, mime, &lists) == apps.gallery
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
        let Some(index) = self.opening.remove(&tag) else {
            return;
        };
        let Some(item) = self.item(index).cloned() else {
            return;
        };
        if !self.launch {
            self.opened.push((item.path, Some(token)));
            return;
        }
        let Some(path) = item.path.to_str() else {
            // A path that is not UTF-8 cannot be passed through the Exec field codes
            // (known limit).
            return;
        };
        let lists = self.lists();
        let apps = self.apps();
        if let Some(app) = sash_ui::recent_files::default_app(apps, &item.mime, &lists) {
            sash_ui::apps::launch_with(&apps.entries[app], &[path], Some(&token));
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

    fn named_icon(&self, names: &[&str]) -> Rc<dyn IconSource> {
        named_icon(&self.loader, names)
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
        // One layout for the whole page (sash-ui's batch), not one per widget.
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
    }

    fn rebuild_now(&mut self) {
        let focused = self.ui.focused();
        let focused_target = focused.and_then(|f| self.target(f));
        let search_focused = focused.is_some() && focused == self.search_field;
        let path_focused = focused.is_some() && focused == self.path_field;
        self.keep_path_field();
        self.targets.clear();
        self.search_field = None;
        self.path_field = None;
        self.menu_button = None;
        self.rename_field = None;
        self.content_node = None;
        self.item_menu_button = None;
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
        // The sidebar first (from the window's width alone), then the details pane
        // from what is left.
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        self.build_tabs(root);
        self.build_toolbar(root);
        self.ui.add(root, hairline());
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
            self.ui.add(body, vline());
        }
        self.build_content(body);
        if self.details_shown() {
            self.ui.add(body, vline());
            self.build_details(body);
        }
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
        self.ui.add(root, hairline());
        self.build_status(root);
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
            if self.ring {
                self.ui.set_focus(node);
            } else {
                self.ui.focus_quietly(node);
            }
        }
    }

    fn tool_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &'static str,
        target: Target,
        chosen: bool,
        enabled: bool,
    ) -> NodeId {
        let mut node = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .radius(RADIUS)
            .fill(Paint::Overlay(if chosen {
                Overlay::Strong
            } else {
                Overlay::Pressed
            }))
            .pressable(name)
            .disabled(!enabled);
        if chosen {
            node = node
                .ring(Paint::Token(self.theme.tokens.outline_focused), 1.0)
                .checked(true);
        }
        let id = self.ui.add(parent, node);
        let level = if chosen
            || enabled && !matches!(target, Target::Grid | Target::List | Target::Details)
        {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.targets.push((id, target));
        id
    }

    fn build_toolbar(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .padding(insets(0, 13, 0, 13))
                .spacing(GAP)
                .align(Align::Center),
        );
        // The sidebar's toggle, first in the row (shown or not, it stays here).
        let shown = self.sidebar.shown();
        let name = self.sidebar.button_name();
        let toggle = self.tool_button(bar, Symbol::Sidebar, name, Target::Sidebar, shown, true);
        self.ui.set_checked(toggle, shown);
        let can_back = !self.back.is_empty();
        let can_forward = !self.forward.is_empty();
        self.tool_button(bar, Symbol::Back, "Back", Target::Back, false, can_back);
        self.tool_button(
            bar,
            Symbol::Forward,
            "Forward",
            Target::Forward,
            false,
            can_forward,
        );
        if self.search_open {
            let field = self.ui.add(
                bar,
                Node::text_field("Search this folder", Some(self.symbol(Symbol::Search))).small(),
            );
            if !self.search.is_empty() {
                let text = self.search.clone();
                self.ui.set_field_text(field, &text);
            }
            self.search_field = Some(field);
            self.targets.push((field, Target::SearchField));
        } else if self.path_open {
            self.build_path_field(bar);
        } else {
            self.build_path(bar);
        }
        self.tool_button(
            bar,
            Symbol::Search,
            "Search",
            Target::Search,
            self.search_open,
            true,
        );
        let grid = self.remembered.grid;
        self.tool_button(bar, Symbol::List, "List view", Target::List, !grid, true);
        self.tool_button(bar, Symbol::Apps, "Grid view", Target::Grid, grid, true);
        let details = self.details_shown();
        // Too narrow for the folder and the pane: the pane waits (shown unavailable).
        let fits = self.details_fit();
        self.tool_button(
            bar,
            Symbol::DetailsPane,
            "Details pane",
            Target::Details,
            details,
            fits,
        );
        let menu = self.tool_button(
            bar,
            Symbol::More,
            "Folder actions",
            Target::Menu,
            false,
            true,
        );
        self.menu_button = Some(menu);
    }

    /// The crumbs of the current place: (label, the folder it opens; None for the
    /// current one or a label only).
    pub fn crumbs(&self) -> Vec<(sash_ui::Text, Option<PathBuf>)> {
        let dir = match &self.place {
            Place::Recent => return vec![("Recent".into(), None)],
            Place::Folder(dir) => dir,
        };
        let mut out: Vec<(sash_ui::Text, PathBuf)> = Vec::new();
        let (root_label, root, rest): (&'static str, PathBuf, &Path) =
            match (&self.trash, &self.home) {
                (Some(trash), _) if dir.starts_with(trash) => (
                    "Trash",
                    trash.clone(),
                    dir.strip_prefix(trash).unwrap_or(dir),
                ),
                (_, Some(home)) if dir.starts_with(home) => {
                    ("Home", home.clone(), dir.strip_prefix(home).unwrap_or(dir))
                }
                _ => (
                    "System",
                    PathBuf::from("/"),
                    dir.strip_prefix("/").unwrap_or(dir),
                ),
            };
        out.push((root_label.into(), root.clone()));
        let mut at = root;
        for part in rest.iter() {
            at = at.join(part);
            let text = ClientText::new(std::os::unix::ffi::OsStrExt::as_bytes(part));
            out.push((text.into(), at.clone()));
        }
        let mut crumbs: Vec<(sash_ui::Text, Option<PathBuf>)> =
            out.into_iter().map(|(t, p)| (t, Some(p))).collect();
        if let Some(last) = crumbs.last_mut() {
            last.1 = None;
        }
        if crumbs.len() > CRUMBS_SHOWN + 1 {
            let cut = crumbs.len() - (CRUMBS_SHOWN + 1);
            let to = crumbs[cut]
                .1
                .clone()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            crumbs.drain(..cut);
            crumbs.insert(0, ("…".into(), to));
        }
        crumbs
    }

    fn build_path(&mut self, bar: NodeId) {
        let path = self.ui.add(
            bar,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .spacing(GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                // A press on it (not on a crumb), Enter or Ctrl+L: a field to type a
                // path in (path_bar.rs).
                .pressable("Path"),
        );
        self.targets.push((path, Target::PathBar));
        let crumbs = self.crumbs();
        let n = crumbs.len();
        for (i, (label, to)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                self.ui.add(
                    path,
                    Node::icon(self.symbol(Symbol::ChevronRight))
                        .icon_size(SORT_GLYPH)
                        .level(TextLevel::Tertiary),
                );
            }
            let last = i + 1 == n;
            match to {
                Some(to) => {
                    let crumb = self.ui.add(
                        path,
                        Node::row()
                            .height(Size::Fixed(BUTTON))
                            .align(Align::Center)
                            .radius(RADIUS)
                            .pressable(label.clone()),
                    );
                    self.ui.add(
                        crumb,
                        Node::label(label)
                            .text_style(TextStyle::SMALL)
                            .level(TextLevel::Secondary),
                    );
                    self.targets.push((crumb, Target::Crumb(to)));
                }
                None => {
                    let style = if last {
                        TextStyle::HEADER
                    } else {
                        TextStyle::SMALL
                    };
                    self.ui.add(path, Node::label(label).text_style(style));
                }
            }
        }
    }

    /// A sidebar row; `missing` (a favourite whose folder is gone): the label at the
    /// tertiary level and "Missing" after it.
    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: impl Into<sash_ui::Text>,
        target: Target,
        selected: bool,
        missing: bool,
    ) -> NodeId {
        let label: sash_ui::Text = label.into();
        // Its name says it is missing too (the row shows "Missing").
        let name = match (&label, missing) {
            (sash_ui::Text::Own(s), true) => format!("{s}, missing").into(),
            (sash_ui::Text::Client(c), true) => c.suffixed(", missing").into(),
            _ => label.clone(),
        };
        let selected = selected
            || self.drop_target.is_some() && self.target_folder(&target) == self.drop_target;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name)
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        let level = if selected {
            TextLevel::Primary
        } else if missing {
            TextLevel::Tertiary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(GLYPH)
                .level(level),
        );
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        if missing {
            self.missing_mark(id);
        }
        self.targets.push((id, target));
        id
    }

    /// The folder a sidebar target opens (a drop goes into it).
    fn target_folder(&self, target: &Target) -> Option<PathBuf> {
        match target {
            Target::Go(Place::Folder(p)) | Target::Crumb(p) => Some(p.clone()),
            Target::Favourite(i) => self
                .favs
                .shown
                .get(*i)
                .filter(|f| !f.missing)
                .map(|f| f.path.clone()),
            _ => None,
        }
    }

    fn side_header(&mut self, parent: NodeId, text: &'static str, top: i32) {
        let h = self
            .ui
            .add(parent, Node::row().padding(insets(top, 10, 6, 10)));
        self.ui.add(
            h,
            Node::label(text)
                .text_style(TextStyle::HEADER)
                .level(TextLevel::Tertiary),
        );
    }

    fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(5, 10, 13, 13))
                // Scrolls when the window is too short.
                .scrolls("files.sidebar")
                .named("Places")
                .group(),
        );
        self.side_header(side, "Favourites", 8);
        self.build_favourites(side);
        if self.recent_on() {
            let recent = self.place == Place::Recent;
            self.side_row(
                side,
                Symbol::Clock,
                "Recent",
                Target::Go(Place::Recent),
                recent,
                false,
            );
        }
        self.side_header(side, "Devices", 16);
        let system = Place::Folder(PathBuf::from("/"));
        let selected = self.place == system;
        let drive = self.ui.add(
            side,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 10, 8, 0)),
        );
        self.side_row(
            drive,
            Symbol::Drive,
            "System",
            Target::Go(system),
            selected,
            false,
        );
        if let Some(usage) = self.usage {
            self.usage_bar(drive, usage);
        }
        self.build_devices(side);
        self.ui.add(side, Node::spacer());
        if let Some(trash) = self.trash.clone() {
            let place = Place::Folder(trash);
            let selected = self.place == place;
            self.side_row(
                side,
                Symbol::Trash,
                "Trash",
                Target::Go(place),
                selected,
                false,
            );
        }
    }

    fn build_content(&mut self, body: NodeId) {
        let grid = self.remembered.grid;
        let content = self.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .padding(if grid {
                    insets(0, 13, 13, 13)
                } else {
                    insets(0, 8, 13, 8)
                }),
        );
        self.content_node = Some(content);
        if !grid {
            self.list_header(content);
        }
        let empty = if self.failed {
            Some("This folder cannot be opened")
        } else if !self.loading && self.shown.is_empty() {
            Some(if self.search.is_empty() {
                "This folder is empty"
            } else {
                "Nothing here matches"
            })
        } else {
            None
        };
        if let Some(text) = empty {
            let middle = self.ui.add(
                content,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .align(Align::Center),
            );
            self.ui.add(middle, Node::spacer());
            self.ui
                .add(middle, Node::label(text).level(TextLevel::Secondary));
            self.ui.add(middle, Node::spacer());
            return;
        }
        let items = self.ui.add(
            content,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .named("Folder contents")
                .group(),
        );
        let lines = self.lines();
        let fit = self.fitting(&lines, self.top);
        let shown: Vec<Line> = lines.iter().skip(self.top).take(fit).copied().collect();
        for line in shown {
            match line {
                Line::Heading { folders, count } => self.heading(items, folders, count),
                Line::Cells { start, end } => self.cells(items, start, end),
                Line::Row(i) => self.row(items, i),
            }
        }
    }

    fn heading(&mut self, parent: NodeId, folders: bool, count: usize) {
        let h = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(HEADING))
                .padding(insets(13, 8, 5, 8))
                .spacing(GAP)
                .align(Align::End),
        );
        self.ui.add(
            h,
            Node::label(if folders { "Folders" } else { "Files" }).text_style(TextStyle::HEADER),
        );
        self.ui
            .add(h, Node::label(count.to_string()).level(TextLevel::Tertiary));
    }

    /// What a cell or row says under or after the name.
    fn detail(&self, item: &Item) -> String {
        match item.entry.kind {
            Kind::Folder => match item.count {
                Some(n) if n > io::COUNT_CAP => format!("{}+ items", io::COUNT_CAP),
                Some(n) => format::items(n),
                None => String::new(),
            },
            Kind::File => format::size(item.entry.size),
            Kind::Other => String::new(),
        }
    }

    fn thumb(
        &mut self,
        path: &Path,
        size: (i32, i32),
    ) -> Option<Rc<dyn sash_ui::tree::PictureSource>> {
        let key = ThumbKey {
            path: path.to_path_buf(),
            width: (size.0 as f32 * self.pixel_scale).round() as u32,
            height: (size.1 as f32 * self.pixel_scale).round() as u32,
        };
        if let Some(found) = self.thumbs.get(&key) {
            return found
                .clone()
                .map(|p| Rc::new(ThumbPicture::new(p, (key.width, key.height))) as Rc<_>);
        }
        if self.thumbs_asked.insert(key.clone())
            && let Some(io) = &self.io
        {
            io.thumb(key);
        }
        None
    }

    /// A thumbnail came back (tests call it with `io`'s thumbnail).
    pub fn thumbnail(&mut self, thumb: io::Thumb) {
        if let Some(d) = thumb.dimensions {
            self.dimensions.insert(thumb.key.path.clone(), d);
        }
        self.thumbs_asked.remove(&thumb.key);
        self.thumbs
            .insert(thumb.key.clone(), thumb.pixels.map(Rc::new));
        self.thumb_order.push_back(thumb.key);
        while self.thumb_order.len() > THUMBS_KEPT {
            if let Some(old) = self.thumb_order.pop_front() {
                self.thumbs.remove(&old);
            }
        }
    }

    /// The picture that follows the pointer in a drag of `count` items pressed on
    /// `item` at `at` (window coordinates): the item's grid picture (the thumbnail, else
    /// its type's icon, CELL_ICON) and, for two or more, the count on an accent badge
    /// at its top right. The pointer keeps the place it held on the item's picture
    /// (its middle when the press was off the picture).
    pub fn drag_picture(
        &mut self,
        item: usize,
        at: (f64, f64),
        count: usize,
    ) -> Option<sash_ui::app::DragIcon> {
        let entry = self.item(item)?.clone();
        let size = CELL_ICON + DRAG_BADGE_OUT;
        let mut ui = Ui::new(
            Node::stack().named("Drag picture"),
            *self.ui.theme(),
            Surface::Chrome,
        );
        let root = ui.root();
        let holder = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(CELL_ICON + DRAG_BADGE_OUT))
                .height(Size::Fixed(size))
                .padding(insets(DRAG_BADGE_OUT, DRAG_BADGE_OUT, 0, 0))
                .align(Align::Center),
        );
        let picture = io::has_thumbnail(&entry.mime)
            .then(|| self.thumb(&entry.path, THUMB))
            .flatten();
        match picture {
            Some(p) => {
                let frame = ui.add(
                    holder,
                    Node::stack()
                        .width(Size::Fixed(CELL_ICON))
                        .height(Size::Fixed(CELL_ICON))
                        .align(Align::Center),
                );
                ui.add(
                    frame,
                    Node::stack()
                        .width(Size::Fixed(THUMB.0))
                        .height(Size::Fixed(THUMB.1))
                        .radius(THUMB_RADIUS)
                        .picture(p),
                );
            }
            None => {
                ui.add(
                    holder,
                    Node::icon(self.type_icon(&entry)).icon_size(CELL_ICON),
                );
            }
        }
        if count > 1 {
            let line = ui.add(
                root,
                Node::row()
                    .width(Size::Fixed(size))
                    .height(Size::Fixed(BADGE_HEIGHT)),
            );
            ui.add(line, Node::stack().width(Size::Flex(1)));
            let badge = ui.add(
                line,
                Node::row()
                    .height(Size::Fixed(BADGE_HEIGHT))
                    .padding(insets(0, BADGE_PADDING, 0, BADGE_PADDING))
                    .align(Align::Center)
                    .radius(BADGE_RADIUS)
                    .fill(Paint::Accent),
            );
            ui.add(
                badge,
                Node::label(count.to_string())
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::OnAccent),
            );
        }
        // Where the press was on the item's picture, scaled to the drag picture.
        let node = self.item_node(item)?;
        let tree = self.ui.tree();
        let held = tree.get(node)?;
        let shown = held
            .children()
            .first()
            .and_then(|c| tree.get(*c))
            .map_or(held.rect(), |c| c.rect());
        // Off the picture (a press on the name, a list row's text): its middle.
        let inside = at.0 >= f64::from(shown.x)
            && at.1 >= f64::from(shown.y)
            && at.0 < f64::from(shown.x + shown.w)
            && at.1 < f64::from(shown.y + shown.h);
        let along = |p: f64, start: i32, len: i32| -> i32 {
            let f = if inside {
                ((p - f64::from(start)) / f64::from(len.max(1))).clamp(0.0, 1.0)
            } else {
                0.5
            };
            (f * f64::from(CELL_ICON)).round() as i32
        };
        let hotspot = (
            along(at.0, shown.x, shown.w),
            DRAG_BADGE_OUT + along(at.1, shown.y, shown.h),
        );
        let scale = f64::from(self.pixel_scale);
        sash_ui::app::DragIcon::from_ui(&mut ui, (size, size), scale, hotspot)
    }

    fn cells(&mut self, parent: NodeId, start: usize, end: usize) {
        let (_, width) = self.columns();
        let height = self.cell_height();
        let row = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(height + GAP))
                .padding(insets(0, 0, GAP, 0))
                .spacing(GAP),
        );
        let icon_size = self.cell_icon();
        for index in start..end {
            let Some(item) = self.item(index).cloned() else {
                continue;
            };
            let name = name_of(&item);
            let selected =
                self.selected.contains(&index) || self.drop_target.as_ref() == Some(&item.path);
            let (top, side, bottom) = CELL_PADDING;
            let mut cell = Node::column()
                .width(Size::Fixed(width))
                .height(Size::Fixed(height))
                .padding(insets(top, side, bottom, side))
                .spacing(GAP)
                .align(Align::Center)
                .radius(CELL_RADIUS)
                .pressable(name.clone())
                .checked(selected);
            if selected {
                cell = cell.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(row, cell);
            self.targets.push((id, Target::Item(index)));
            let picture = io::has_thumbnail(&item.mime)
                .then(|| self.thumb(&item.path, THUMB))
                .flatten();
            match picture {
                Some(p) => {
                    let frame = self.ui.add(
                        id,
                        Node::stack()
                            .width(Size::Fixed(icon_size))
                            .height(Size::Fixed(icon_size))
                            .align(Align::Center),
                    );
                    self.ui.add(
                        frame,
                        Node::stack()
                            .width(Size::Fixed(THUMB.0))
                            .height(Size::Fixed(THUMB.1))
                            .radius(THUMB_RADIUS)
                            .picture(p),
                    );
                }
                None => {
                    let icon = self.type_icon(&item);
                    self.ui.add(id, Node::icon(icon).icon_size(icon_size));
                }
            }
            if self.renaming == Some(index) {
                self.rename_box(id);
                let detail = self.detail(&item);
                self.ui.add(
                    id,
                    Node::label(detail)
                        .level(TextLevel::Secondary)
                        .height(Size::Fixed(NAME_LINE)),
                );
                continue;
            }
            let lines = self.ui.wrap(&name, TextStyle::LABEL, width - 2 * side, 2);
            let names = self.ui.add(
                id,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(2 * NAME_LINE))
                    .align(Align::Center),
            );
            for line in lines {
                self.ui.add(
                    names,
                    Node::label(line)
                        .text_style(TextStyle::LABEL)
                        .height(Size::Fixed(NAME_LINE)),
                );
            }
            let detail = self.detail(&item);
            self.ui.add(
                id,
                Node::label(detail)
                    .level(TextLevel::Secondary)
                    .height(Size::Fixed(NAME_LINE)),
            );
        }
    }

    /// The rename field in an item's place (docs/design.md, "FILES": the compact text
    /// field), holding the name as typed so far.
    fn rename_box(&mut self, parent: NodeId) {
        let field = self
            .ui
            .add(parent, Node::text_field("New name", None).small());
        let text = self.rename_text.clone();
        self.ui.set_field_text(field, &text);
        self.rename_field = Some(field);
        self.targets.push((field, Target::RenameField));
    }

    fn list_header(&mut self, parent: NodeId) {
        let header = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_HEADER))
                .padding(insets(0, 13, 0, 47))
                .spacing(13)
                .align(Align::Center),
        );
        for (by, label, width) in [
            (SortBy::Name, "Name", Size::Flex(1)),
            (SortBy::Modified, "Modified", Size::Fixed(MODIFIED_WIDTH)),
            (SortBy::Size, "Size", Size::Fixed(SIZE_WIDTH)),
        ] {
            let name: &'static str = match by {
                SortBy::Name => "Sort by name",
                SortBy::Modified => "Sort by modified",
                SortBy::Size => "Sort by size",
            };
            let cell = self.ui.add(
                header,
                Node::row()
                    .width(width)
                    .height(Size::Fixed(LIST_HEADER))
                    .spacing(GAP)
                    .align(Align::Center)
                    .pressable(name)
                    .checked(self.remembered.sort == by),
            );
            if by == SortBy::Size {
                self.ui.add(cell, Node::spacer());
            }
            self.ui
                .add(cell, Node::label(label).text_style(TextStyle::HEADER));
            if self.remembered.sort == by {
                let arrow = if self.remembered.ascending {
                    Symbol::ArrowUp
                } else {
                    Symbol::ArrowDown
                };
                self.ui.add(
                    cell,
                    Node::icon(self.symbol(arrow))
                        .icon_size(SORT_GLYPH)
                        .level(TextLevel::Secondary),
                );
            }
            self.targets.push((cell, Target::Sort(by)));
        }
        self.ui.add(parent, hairline());
        self.ui.add(parent, space(5));
    }

    fn row(&mut self, parent: NodeId, index: usize) {
        let Some(item) = self.item(index).cloned() else {
            return;
        };
        let name = name_of(&item);
        let selected =
            self.selected.contains(&index) || self.drop_target.as_ref() == Some(&item.path);
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 13, 0, 13))
            .spacing(13)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name.clone())
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        self.targets.push((id, Target::Item(index)));
        let icon = self.type_icon(&item);
        self.ui.add(id, Node::icon(icon).icon_size(LIST_ICON));
        if self.renaming == Some(index) {
            self.rename_box(id);
        } else {
            self.ui.add(
                id,
                Node::label(name)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
        }
        let year = sash_ui::clock::now().map_or(0, |n| n.year);
        self.ui.add(
            id,
            Node::label(format::date(item.entry.modified, year))
                .level(TextLevel::Secondary)
                .width(Size::Fixed(MODIFIED_WIDTH)),
        );
        let size = self.ui.add(
            id,
            Node::row()
                .width(Size::Fixed(SIZE_WIDTH))
                .align(Align::Center),
        );
        self.ui.add(size, Node::spacer());
        let detail = self.detail(&item);
        self.ui
            .add(size, Node::label(detail).level(TextLevel::Secondary));
    }

    fn fact(&mut self, parent: NodeId, label: &'static str, value: impl Into<sash_ui::Text>) {
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(8, 0, 8, 0))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(label).level(TextLevel::Secondary));
        self.ui.add(row, Node::spacer());
        self.ui.add(row, Node::label(value));
    }

    fn build_details(&mut self, body: NodeId) {
        let pane = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(DETAILS))
                .height(Size::Flex(1))
                .padding(Insets::all(DETAILS_PADDING))
                .scrolls("files.details")
                .named("Details"),
        );
        let preview_w = DETAILS - 2 * DETAILS_PADDING;
        let preview = self.ui.add(
            pane,
            Node::stack()
                .width(Size::Fixed(preview_w))
                .height(Size::Fixed(PREVIEW))
                .align(Align::Center)
                .radius(CELL_RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed)),
        );
        let single = if self.selected.len() == 1 {
            self.selected.first().and_then(|&i| self.item(i).cloned())
        } else if self.selected.is_empty() {
            self.cursor.and_then(|i| self.item(i).cloned())
        } else {
            None
        };
        if self.selected.len() > 1 {
            self.ui.add(
                preview,
                Node::icon(self.named_icon(&["folder"])).icon_size(PREVIEW_ICON),
            );
            self.ui.add(pane, space(16));
            let n = self.selected.len();
            self.ui.add(
                pane,
                Node::label(format!("{n} items selected")).text_style(TextStyle::SUBTITLE),
            );
            self.ui.add(pane, space(2));
            let total: u64 = self
                .selected
                .iter()
                .filter_map(|&i| self.item(i))
                .filter(|it| it.entry.kind == Kind::File)
                .map(|it| it.entry.size)
                .sum();
            self.ui.add(
                pane,
                Node::label(format::size(total)).level(TextLevel::Secondary),
            );
            return;
        }
        let Some(item) = single else {
            // Nothing chosen: the place itself.
            self.ui.add(
                preview,
                Node::icon(self.named_icon(&["folder"])).icon_size(PREVIEW_ICON),
            );
            self.ui.add(pane, space(16));
            let title: sash_ui::Text = match &self.place {
                Place::Recent => "Recent".into(),
                Place::Folder(dir) => match self.crumbs().pop() {
                    Some((label, _)) if dir.parent().is_some() => label,
                    _ => "System".into(),
                },
            };
            self.ui
                .add(pane, Node::label(title).text_style(TextStyle::SUBTITLE));
            self.ui.add(pane, space(2));
            self.ui.add(
                pane,
                Node::label(format::items(self.shown.len())).level(TextLevel::Secondary),
            );
            return;
        };
        let picture = io::has_thumbnail(&item.mime)
            .then(|| self.thumb(&item.path, (preview_w, PREVIEW)))
            .flatten();
        match picture {
            Some(p) => {
                self.ui.add(
                    preview,
                    Node::stack()
                        .width(Size::Fixed(preview_w))
                        .height(Size::Fixed(PREVIEW))
                        .radius(CELL_RADIUS)
                        .picture(p),
                );
            }
            None => {
                let icon = self.type_icon(&item);
                self.ui
                    .add(preview, Node::icon(icon).icon_size(PREVIEW_ICON));
            }
        }
        self.ui.add(pane, space(16));
        self.ui.add(
            pane,
            Node::label(name_of(&item)).text_style(TextStyle::SUBTITLE),
        );
        self.ui.add(pane, space(2));
        let kind = match item.entry.kind {
            Kind::Folder => "Folder".to_owned(),
            _ => self
                .mime
                .as_ref()
                .and_then(|m| m.describe(&item.mime))
                .unwrap_or_else(|| "File".to_owned()),
        };
        let detail = self.detail(&item);
        let line = if detail.is_empty() {
            kind
        } else {
            format!("{kind}, {detail}")
        };
        self.ui.add(
            pane,
            Node::label(ClientText::from(line.as_str())).level(TextLevel::Secondary),
        );
        self.ui.add(pane, space(16));
        self.ui.add(pane, hairline());
        self.ui.add(pane, space(8));
        let location = item
            .path
            .parent()
            .map(|p| places::display(p, self.home.as_deref()))
            .unwrap_or_default();
        self.fact(pane, "Location", ClientText::from(location.as_str()));
        let year = sash_ui::clock::now().map_or(0, |n| n.year);
        self.fact(pane, "Modified", format::date(item.entry.modified, year));
        if let Some((w, h)) = self.dimensions.get(&item.path) {
            self.fact(pane, "Dimensions", format!("{w} x {h}"));
        }
        self.fact(pane, "Permissions", format::permissions(item.entry.mode));
        self.fact(pane, "Owner", format::owner(item.entry.uid, self.me));
        self.ui.add(pane, space(13));
        let buttons = self.ui.add(
            pane,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .spacing(GAP),
        );
        let open = self.ui.add(
            buttons,
            Node::button("Open")
                .accent()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON)),
        );
        self.targets.push((open, Target::Open));
        let menu = self.tool_button(
            buttons,
            Symbol::More,
            "More actions",
            Target::ItemMenu,
            false,
            true,
        );
        self.item_menu_button = Some(menu);
    }

    fn build_status(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(STATUS))
                .padding(insets(0, 21, 0, 21))
                .spacing(GAP)
                .align(Align::Center),
        );
        if self.message_row(bar) {
            return;
        }
        let mut text = if self.truncated {
            "Showing the first 100 000".to_owned()
        } else {
            format::items(self.shown.len())
        };
        if !self.selected.is_empty() {
            text.push_str(&format!(", {} selected", self.selected.len()));
            let total: u64 = self
                .selected
                .iter()
                .filter_map(|&i| self.item(i))
                .filter(|it| it.entry.kind == Kind::File)
                .map(|it| it.entry.size)
                .sum();
            if total > 0 {
                text.push_str(&format!(", {}", format::size(total)));
            }
        }
        self.ui
            .add(bar, Node::label(text).level(TextLevel::Secondary));
        self.ui.add(bar, Node::spacer());
        self.ui
            .add(bar, Node::label(HINT).level(TextLevel::Tertiary));
    }

    /// The message row in the status bar (docs/design.md, "FILES", file operations);
    /// false when there is no message (the folder's counts show).
    fn message_row(&mut self, bar: NodeId) -> bool {
        let message = self.message.clone();
        match message {
            Message::Idle => return false,
            Message::Done { text, undo } => {
                self.ui.add(bar, Node::label(text));
                self.ui.add(bar, Node::spacer());
                if undo && self.can_undo() {
                    self.text_button(bar, "Undo", Target::Undo, false);
                }
            }
            Message::Busy { text, done, total } => {
                self.ui.add(bar, Node::label(text));
                let width = SIDEBAR;
                let track = self.ui.add(
                    bar,
                    Node::row()
                        .width(Size::Fixed(width))
                        .height(Size::Fixed(USAGE_BAR))
                        .radius(2.0)
                        .fill(Paint::Overlay(Overlay::Strong)),
                );
                if total > 0 {
                    let part = ((width as f64 * done as f64 / total as f64).round() as i32)
                        .clamp(0, width);
                    if part > 0 {
                        self.ui.add(
                            track,
                            Node::row()
                                .width(Size::Fixed(part))
                                .height(Size::Fixed(USAGE_BAR))
                                .radius(2.0)
                                .fill(Paint::Accent),
                        );
                    }
                }
                self.ui.add(bar, Node::spacer());
                if self.io.is_some() {
                    self.text_button(bar, "Cancel", Target::Cancel, false);
                }
            }
            Message::Confirm { text, .. } => {
                self.ui.add(bar, Node::label(text).width(Size::Flex(1)));
                self.text_button(bar, "Cancel", Target::ConfirmNo, false);
                let yes = self.ui.add(
                    bar,
                    Node::button("Delete").accent().height(Size::Fixed(BUTTON)),
                );
                self.targets.push((yes, Target::ConfirmYes));
            }
            Message::Error { text } => {
                self.ui.add(bar, Node::label(text));
                self.ui.add(bar, Node::spacer());
            }
        }
        true
    }

    /// A text button (34 high, radius 8, white 8%, padding 0 13, 13/500).
    fn text_button(&mut self, parent: NodeId, label: &'static str, target: Target, on: bool) {
        let id = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(if on {
                    Overlay::Strong
                } else {
                    Overlay::Pressed
                }))
                .pressable(label),
        );
        self.ui
            .add(id, Node::label(label).text_style(TextStyle::LABEL));
        self.targets.push((id, target));
    }

    // ---- The menus -----------------------------------------------------------------

    fn open_menu(&mut self, ctl: &mut Ctl) {
        if self.menu.is_some() {
            self.close_menu(ctl);
            return;
        }
        let Some(button) = self.menu_button else {
            return;
        };
        let anchor = self
            .ui
            .tree()
            .get(button)
            .map(|n| n.rect())
            .unwrap_or_default();
        self.open_menu_at(MenuKind::Toolbar, anchor, ctl);
    }

    fn build_menu(&self, kind: MenuKind) -> Menu {
        let mut ui = Ui::new(
            Node::column()
                .padding(Insets::all(MENU_PADDING))
                .align(Align::Stretch)
                .named(match kind {
                    MenuKind::Toolbar => "Folder actions",
                    MenuKind::Items => "Item actions",
                    MenuKind::Background => "Folder actions",
                    MenuKind::Favourite(_) => "Favourite actions",
                }),
            self.theme,
            Surface::Raised,
        );
        let root = ui.root();
        let mut rows = Vec::new();
        // None separates.
        let mut options: Vec<Option<MenuOption>> = self
            .menu_rows(kind)
            .into_iter()
            .map(|(l, a, on)| Some((l, a, None, on)))
            .collect();
        let sorting = kind == MenuKind::Toolbar;
        if sorting {
            let r = &self.remembered;
            options.push(None);
            for (label, by) in [
                ("Sort by name", SortBy::Name),
                ("Sort by modified", SortBy::Modified),
                ("Sort by size", SortBy::Size),
            ] {
                options.push(Some((
                    label,
                    MenuAction::Sort(by),
                    Some(r.sort == by),
                    true,
                )));
            }
            options.push(None);
            options.push(Some((
                "Ascending",
                MenuAction::Ascending(true),
                Some(r.ascending),
                true,
            )));
            options.push(Some((
                "Descending",
                MenuAction::Ascending(false),
                Some(!r.ascending),
                true,
            )));
        }
        for option in options {
            let Some((label, action, checked, enabled)) = option else {
                let around = ui.add(root, Node::column().padding(insets(4, 0, 4, 0)));
                ui.add(
                    around,
                    Node::separator(1)
                        .width(Size::Flex(1))
                        .height(Size::Fixed(1)),
                );
                continue;
            };
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(sash_ui::tree::BUTTON_HEIGHT))
                .padding(insets(
                    0,
                    sash_ui::tree::BUTTON_PADDING,
                    0,
                    sash_ui::tree::BUTTON_PADDING,
                ))
                .spacing(GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(label)
                .disabled(!enabled);
            if let Some(on) = checked {
                node = node.checked(on);
            }
            let row = ui.add(root, node);
            if sorting {
                let mark = if checked == Some(true) {
                    Node::icon(self.symbol(Symbol::Check)).icon_size(15)
                } else {
                    Node::row().width(Size::Fixed(15)).height(Size::Fixed(15))
                };
                ui.add(row, mark);
            }
            let mut text = Node::label(label).text_style(TextStyle::SMALL);
            if !enabled {
                text = text.level(TextLevel::Secondary);
            }
            ui.add(row, text);
            rows.push((row, action));
        }
        Menu {
            ui,
            surface: 0,
            rows,
        }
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
                    close = true;
                }
                UiEvent::Escape => close = true,
                _ => {}
            }
        }
        if close {
            self.close_menu(ctl);
        }
        if let Some(action) = chosen {
            self.menu_action(action, Some(ctl));
        }
        self.sync_clipboard(ctl);
        self.flush(ctl);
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
                    match target {
                        Target::Sidebar => self.toggle_sidebar(),
                        Target::Back => self.go_back(),
                        Target::Forward => self.go_forward(),
                        Target::Crumb(path) => self.go(Place::Folder(path)),
                        Target::Go(place) => self.go(place),
                        Target::Search => self.toggle_search(),
                        Target::SearchField | Target::PathField => {}
                        Target::PathBar => self.open_path_field(),
                        Target::Grid | Target::List => {
                            self.remembered.grid = target == Target::Grid;
                            self.save_view();
                            self.top = 0;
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
                            if let Some(ctl) = ctl.as_deref_mut() {
                                self.open_menu(ctl);
                            }
                        }
                        Target::Sort(by) => {
                            if self.remembered.sort == by {
                                self.remembered.ascending = !self.remembered.ascending;
                            } else {
                                self.remembered.sort = by;
                                self.remembered.ascending = true;
                            }
                            self.save_view();
                            self.focus_after = Some(Target::Sort(by));
                            self.resort();
                        }
                        Target::Open => {
                            let index = self.selected.first().copied().or(self.cursor);
                            if let Some(i) = index {
                                self.open(i, ctl.as_deref_mut());
                            }
                        }
                        // Items act on the press (selection, double-click) and Enter.
                        Target::Item(_) => {}
                        Target::RenameField => {}
                        Target::ItemMenu => {
                            if let (Some(ctl), Some(button)) =
                                (ctl.as_deref_mut(), self.item_menu_button)
                            {
                                let anchor = self
                                    .ui
                                    .tree()
                                    .get(button)
                                    .map(|n| n.rect())
                                    .unwrap_or_default();
                                self.open_menu_at(MenuKind::Items, anchor, ctl);
                            }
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
                        Target::NewTab => {
                            self.new_tab(None);
                            self.focus_after = Some(Target::NewTab);
                            self.rebuild();
                        }
                    }
                }
                UiEvent::TextChanged(node) if Some(node) == self.rename_field => {
                    self.rename_text = self.ui.field_text(node).unwrap_or_default().to_owned();
                }
                UiEvent::TextChanged(node) if Some(node) == self.path_field => {
                    self.path_typed_changed(node);
                }
                UiEvent::TextChanged(node) if Some(node) == self.search_field => {
                    self.search = self.ui.field_text(node).unwrap_or_default().to_owned();
                    self.reshow();
                    self.top = 0;
                    self.focus_after = Some(Target::SearchField);
                    self.rebuild();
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
    }

    pub fn toggle_search(&mut self) {
        if self.path_open {
            self.path_open = false;
            self.path_typed.clear();
            self.path_all = false;
        }
        self.search_open = !self.search_open;
        if self.search_open {
            self.focus_after = Some(Target::SearchField);
        } else {
            self.search.clear();
            self.reshow();
            self.focus_after = Some(Target::Search);
        }
        self.top = 0;
        self.rebuild();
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
            Input::Shortcut('l') => {
                self.ring = true;
                self.open_path_field();
                return false;
            }
            Input::Shortcut('t') => {
                self.new_tab(None);
                return false;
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
                self.step_tab(matches!(input, Input::Key(Key::PageDown)));
                return false;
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
            && self.fav_cancel()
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
                if !self.search_open {
                    self.toggle_search();
                } else {
                    self.focus_after = Some(Target::SearchField);
                    self.rebuild();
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
                self.move_cursor(self.cursor.unwrap_or(0));
                false
            }
            Input::Key(key) => {
                let in_content = self.focused_item().is_some() || self.ui.focused().is_none();
                if !in_content {
                    return true;
                }
                match key {
                    Key::Enter => {
                        if let Some(i) = self.cursor.or(self.focused_item()) {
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
                let hit = self.ui.hit(*x, *y).and_then(|n| self.target(n));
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
                self.note_press(*x, *y, item);
                self.fav_press(*x, *y, favourite);
                true
            }
            Input::Pointer(Pointer::Motion { x, y }) => {
                if self.fav_motion(*x, *y) {
                    return false;
                }
                if let (Some(ctl), Some(surface)) = (ctl, self.surface) {
                    self.maybe_drag(*x, *y, surface, ctl);
                }
                true
            }
            Input::Pointer(Pointer::Release { .. }) => {
                self.note_release();
                // A favourite moved: the release is not a click on what is under it.
                !self.fav_release()
            }
            Input::Pointer(Pointer::Leave) => {
                self.note_release();
                self.fav_cancel();
                true
            }
            _ => true,
        }
    }

    /// The right button or the Menu key: an item's menu (the item selected first if it
    /// was not), else the folder background's.
    fn context_menu(&mut self, at: Option<(f64, f64)>, ctl: &mut Ctl) {
        let item = match at {
            Some((x, y)) => match self.ui.hit(x, y).and_then(|n| self.target(n)) {
                Some(Target::Item(i)) => Some(i),
                Some(Target::Favourite(i)) => {
                    self.favourite_menu(i, ctl);
                    return;
                }
                Some(_) => return,
                None => None,
            },
            None => {
                if let Some(i) = self.focused_favourite() {
                    self.favourite_menu(i, ctl);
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
        if let Some(surface) = self.surface {
            for rect in self.ui.take_damage().rects() {
                ctl.damage(surface, *rect);
            }
        }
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
            for t in thumbs {
                self.thumbnail(t);
            }
            self.rebuild();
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
                Line::Heading { .. } => None,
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

impl App for FilesApp {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        if let Some(menu) = &mut self.menu
            && menu.surface == surface
        {
            menu.ui.draw(canvas);
            return;
        }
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
            }
            Event::Closed { surface } => {
                if self.menu.as_ref().is_some_and(|m| m.surface == surface) {
                    self.menu = None;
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
                self.show(&path);
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
                self.flush(ctl);
            }
            Event::Pasted { tag, data } if tag == actions::PASTE_TAG => {
                self.pasted(data);
                self.flush(ctl);
            }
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
            Event::Woken { .. } => {
                self.drain_io();
                self.drain_drives();
                self.drain_favourites();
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
        match &self.menu {
            Some(menu) if menu.surface == surface => menu.ui.animating(),
            _ => self.ui.animating(),
        }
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
