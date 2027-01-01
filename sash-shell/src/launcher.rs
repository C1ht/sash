// SPDX-License-Identifier: Apache-2.0

//! The launcher (design 78; docs/design.md, "LAUNCHER"): a panel 843 wide and up to 672
//! high, 8 from the dock, on the overlay layer with the keyboard. A search line with
//! Pinned and All apps at its end; the pinned apps and folders (72 px icons in cells of
//! 136 x 123); the recent files; and the footer with your name and the power button.
//!
//! Its height is set by the pinned apps when it opens (one to three rows, two on a
//! screen under 800 high) and stays while it is open; more apps scroll. Under 900 wide
//! it is 5 or 4 apps across.
//!
//! Typing always goes to the search, wherever the keyboard is, and Enter opens the best
//! match (search.rs); Escape clears the search first, then closes. The arrows move
//! through the apps, the files and the footer, Tab from part to part, Ctrl+1 to 9 open
//! that pinned app. A folder opens over the panel; its name is changed by a click on it
//! or F2.
//!
//! An app is dragged to another place, onto an app (a folder is made) or a folder, or
//! out of the panel to the desktop (`Request::Drag`; the launcher then gets out of the
//! way until the drag ends). By keyboard: Ctrl and an arrow moves it, Ctrl+Shift and
//! Left or Right puts it in a folder with that neighbour; inside a folder Ctrl+Up takes
//! it out; the app's menu adds it to the desktop.
//!
//! The launcher only shows: what needs the shell (starting, looking for files, the
//! menus, saving the arrangement) is a `Request`. What is typed, file names and folder
//! names are the user's: shown, never logged.

pub mod arrangement;
mod drag;
pub mod find;
pub mod forget;
mod held;
mod keys;
pub mod search;
pub mod settings_list;
pub mod sums;
pub mod usage;
mod view;

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use sash_calculator::rates::Rates;
use sash_text::ClientText;
use sash_ui::{
    AccessRole, Align, Damage, Input, Insets, Modifiers, Node, NodeId, Pointer, Rect, Size, Ui,
    UiEvent, View,
    icon::{IconLoader, IconSource, Symbol, SymbolIcon},
    theme::{Surface, Theme},
};

use crate::{apps::Apps, clock, look, recent_files::RecentFile};
use arrangement::{Arrangement, Item};
use find::{Found, StoreApp};
use search::{Hit, Looked, Results};
use usage::Usage;

/// The panel with six apps across, and with three rows of them.
pub const WIDTH: i32 = 843;
pub const HEIGHT: i32 = 672;
pub const RADIUS: f32 = look::PANEL_RADIUS;
/// From the dock, on whichever side it is.
pub const MARGIN: i32 = look::OPEN_GAP;
const PADDING: i32 = look::PANEL_PADDING;
const COLUMNS: usize = 6;
const ROWS: usize = 3;
const CELL: (i32, i32) = (136, 123);
pub(crate) const ICON: i32 = 72;
/// A folder's plate, and the icons on it.
pub(crate) const PLATE_RADIUS: f32 = 17.0;
pub(crate) const FOLDER_ICON: i32 = 24;
pub(crate) const FOLDER_GAP: i32 = 6;
const SEARCH: i32 = 68;
const FOOTER: i32 = 60;
/// The recent files with their line: 1 + 5 + 34 + 2 x 47 + 13.
const RECENT: i32 = 147;
const ROW: i32 = 47;
/// Apps across in an open folder.
const FOLDER_COLUMNS: usize = 3;
/// Under this width fewer apps across, under this height two rows.
const NARROW: i32 = 900;
const LOW: i32 = 800;
/// Moving a pinned app: the others glide to their places (docs/design.md, "Motion").
const GLIDE: Duration = Duration::from_millis(233);

const FIELD: &str = "Search apps and files";
const SCROLL_PINNED: &str = "launcher-pinned";
const SCROLL_ALL: &str = "launcher-all";
const SCROLL_FOUND: &str = "launcher-found";
const SCROLL_FOLDER: &str = "launcher-folder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Pinned,
    All,
}

/// What is asked first, in the footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    Power(Power),
    /// Remove this app from the computer.
    Remove(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Normal,
    Ask(Question),
    /// Something to say, with Undo when it can be taken back.
    Note(&'static str, bool),
}

/// A power action (systemctl or elogind's loginctl, by absolute path, never a shell).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Suspend,
    Restart,
    PowerOff,
    LogOut,
    Lock,
}

/// A file whose menu is asked for.
#[derive(Clone, PartialEq, Eq)]
pub struct FileRef {
    pub path: PathBuf,
    pub mime: String,
    /// It is in the list of recent files.
    pub recent: bool,
}

impl std::fmt::Debug for FileRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FileRef(recent: {})", self.recent)
    }
}

/// What the launcher asks the shell to do.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Launch(usize),
    /// Open a file with app `usize` (its default app).
    OpenFile(PathBuf, usize),
    /// Open a file found by searching (the shell knows its default app).
    OpenFound(PathBuf, String),
    Power(Power),
    /// The power menu, above the power button (the launcher surface's coordinates).
    PowerMenu(Rect),
    /// Your name was pressed: the menu over it.
    AccountMenu(Rect),
    Close,
    /// An app's menu (a right-click or the Menu key), next to its cell.
    Menu(usize, Rect),
    FileMenu(FileRef, Rect),
    /// App `usize` is being dragged out (the pointer still held): the shell starts the
    /// compositor's drag towards the desktop.
    Drag(usize),
    /// Look for files by name, in every folder or not; what was looked for before is
    /// no longer wanted.
    FindFiles(String, bool),
    StopFinding,
    /// Look for an app of this name in the catalogue on the computer.
    FindStore(String),
    /// Open Settings at this page.
    Settings(&'static str),
    /// Open the store at this app.
    Store(String),
    /// Search the web in the default browser (pressed, never while typing).
    Web(String),
    Copy(String),
    Calculator,
    /// The pinned apps changed: save them.
    Arranged,
    /// Remove an app from the computer (asked already).
    Remove(usize),
    /// Undo was pressed on the footer's note.
    Undo,
}

/// Names the request only: some hold what the user typed.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Request::Launch(i) => return write!(f, "Launch({i})"),
            Request::Power(p) => return write!(f, "Power({p:?})"),
            Request::Menu(i, _) => return write!(f, "Menu({i})"),
            Request::Drag(i) => return write!(f, "Drag({i})"),
            Request::Remove(i) => return write!(f, "Remove({i})"),
            Request::Settings(page) => return write!(f, "Settings({page})"),
            Request::OpenFile(..) => "OpenFile",
            Request::OpenFound(..) => "OpenFound",
            Request::PowerMenu(_) => "PowerMenu",
            Request::AccountMenu(_) => "AccountMenu",
            Request::Close => "Close",
            Request::FileMenu(..) => "FileMenu",
            Request::FindFiles(..) => "FindFiles",
            Request::StopFinding => "StopFinding",
            Request::FindStore(_) => "FindStore",
            Request::Store(_) => "Store",
            Request::Web(_) => "Web",
            Request::Copy(_) => "Copy",
            Request::Calculator => "Calculator",
            Request::Arranged => "Arranged",
            Request::Undo => "Undo",
        };
        f.write_str(name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// An app under All apps.
    App(usize),
    /// A pinned app or folder, by its place in the arrangement.
    Item(usize),
    /// An app of the open folder.
    Inside(usize),
    FolderName,
    Show(Screen),
    Clear,
    File(usize),
    /// A search result, by its place among them.
    Hit(usize),
    Power,
    Account,
    Yes(Question),
    Cancel,
    Undo,
    CloseAbout,
}

/// A recent file and the app that opens it.
struct Shown {
    file: RecentFile,
    app: Option<usize>,
}

/// A pinned app, or a folder with its installed apps.
enum Cell {
    App(usize),
    Folder(String, Vec<usize>),
}

pub struct Launcher {
    pub ui: Ui,
    loader: Rc<RefCell<IconLoader>>,
    field: NodeId,
    /// The end of the search line, the part between the lines, the recent files, the
    /// footer, and what lies over them all (rebuilt from the state).
    ends: NodeId,
    content: NodeId,
    files: NodeId,
    footer: NodeId,
    over: NodeId,
    targets: Vec<(NodeId, Target)>,
    /// The content's cells or rows in order, and how many are side by side.
    cells: Vec<NodeId>,
    across: usize,
    /// The open folder's card.
    card: Option<NodeId>,
    screen: Screen,
    footer_state: Footer,
    /// Apps across, and rows of them, set when it opens.
    columns: usize,
    rows: usize,
    /// The output's size (0: not known), and the height there is beside the dock.
    output: (i32, i32),
    room: i32,
    recent: Vec<Shown>,
    recent_shown: bool,
    /// The default browser, for "Search the web".
    browser: Option<usize>,
    /// The launcher's own list (None: the dock's pins, until the first change).
    arrangement: Option<Arrangement>,
    /// The open folder, by its place, and its name while it is being changed (true: all
    /// of it is selected, so typing replaces it).
    folder: Option<usize>,
    renaming: Option<(String, bool)>,
    /// The app whose card is open ("About this app"), and whether the store has it.
    about: Option<(usize, bool)>,
    usage: Usage,
    launched: Vec<String>,
    /// The Calculator's saved rates (none while its online rates are off).
    rates: Option<Rates>,
    results: Results,
    looked: Looked,
    /// The account's display name and initials (set by the shell).
    account: (ClientText, String),
    account_picture: Option<Rc<crate::system::account_picture::AvatarPicture>>,
    login_name: String,
    power_open: bool,
    account_open: bool,
    /// The MIME database for the files' icons, read when first needed.
    mime: Option<sash_files::mime::Mime>,
    modifiers: Modifiers,
    /// An app pressed (where, and what) while it may still become a drag, and the drag.
    press: Option<((f64, f64), Target)>,
    drag: Option<drag::Drag>,
    drag_out: bool,
    animate: bool,
    now: Duration,
    /// Tests: the time of day (seconds since the epoch).
    clock: Option<i64>,
    pending: Vec<Request>,
}

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

impl Launcher {
    pub fn new(theme: Theme, loader: Rc<RefCell<IconLoader>>) -> Self {
        let mut ui = Ui::new(Node::stack().named("Launcher"), theme, Surface::Chrome);
        look::panel(&mut ui, sash_theme::Glass::Panel, false);
        ui.set_flush();
        let root = ui.root();
        let flex = Size::Flex(1);
        let parts = ui.add(
            root,
            Node::column()
                .width(flex)
                .height(flex)
                .align(Align::Stretch),
        );
        let line = ui.add(
            parts,
            Node::row()
                .width(flex)
                .height(Size::Fixed(SEARCH))
                // The field has 21 of its own before the glyph.
                .padding(insets(0, 17, 0, 5))
                .align(Align::Center),
        );
        let search = SymbolIcon::new(loader.clone(), Symbol::Search);
        let field = ui.add(
            line,
            Node::text_field(FIELD, Some(search))
                .bare()
                .height(Size::Fixed(FOOTER))
                .access_role(AccessRole::SearchField),
        );
        let ends = ui.add(line, Node::row().spacing(2).align(Align::Center).group());
        look::line(&mut ui, parts, 0, 0, PADDING);
        let content = ui.add(parts, Node::column().width(flex).height(flex));
        let files = ui.add(
            parts,
            Node::column()
                .width(flex)
                .height(Size::Fixed(0))
                .align(Align::Stretch),
        );
        look::line(&mut ui, parts, 0, 0, PADDING);
        let footer = ui.add(
            parts,
            Node::row()
                .width(flex)
                .height(Size::Fixed(FOOTER))
                .align(Align::Center),
        );
        let over = ui.add(root, Node::stack().width(flex).height(flex));
        let mut launcher = Self {
            ui,
            loader,
            field,
            ends,
            content,
            files,
            footer,
            over,
            targets: Vec::new(),
            cells: Vec::new(),
            across: COLUMNS,
            card: None,
            screen: Screen::Pinned,
            footer_state: Footer::Normal,
            columns: COLUMNS,
            rows: ROWS,
            output: (0, 0),
            room: 0,
            recent: Vec::new(),
            recent_shown: true,
            browser: None,
            arrangement: None,
            folder: None,
            renaming: None,
            about: None,
            usage: Usage::default(),
            launched: Vec::new(),
            rates: None,
            results: Results::default(),
            looked: Looked::default(),
            account: (ClientText::from(""), String::new()),
            account_picture: None,
            login_name: String::new(),
            power_open: false,
            account_open: false,
            mime: None,
            modifiers: Modifiers::default(),
            press: None,
            drag: None,
            drag_out: false,
            animate: false,
            now: Duration::ZERO,
            clock: None,
            pending: Vec::new(),
        };
        launcher.ui.set_focus(Some(field));
        launcher
    }

    /// The account shown in the footer: a display name (the passwd entry's full name,
    /// else the login name).
    pub fn set_account(&mut self, name: &str) {
        self.account = (ClientText::from(name), initials(name));
    }

    /// Your login name, on the button (else the display name).
    pub fn set_login_name(&mut self, name: &str) {
        self.login_name = name.to_owned();
    }

    /// Your picture in the footer's avatar (None: the initials). Takes effect at the
    /// next `reset` or `rebuild`.
    pub fn set_account_picture(
        &mut self,
        picture: Option<std::sync::Arc<crate::system::media::Art>>,
    ) {
        self.account_picture =
            picture.map(|art| Rc::new(crate::system::account_picture::AvatarPicture::new(art)));
    }

    /// Whether the footer's avatar shows a picture (tests).
    pub fn shows_account_picture(&self) -> bool {
        self.account_picture.is_some()
    }

    /// The output it opens on (0 x 0: not known), and the height left for it beside the
    /// dock; before `reset`.
    pub fn set_output(&mut self, size: (i32, i32), room: i32) {
        (self.output, self.room) = (size, room);
    }

    /// The launcher's own pinned apps (None: it shows the dock's).
    pub fn set_arrangement(&mut self, arrangement: Option<Arrangement>) {
        self.arrangement = arrangement;
    }

    pub fn arrangement(&self) -> Option<&Arrangement> {
        self.arrangement.as_ref()
    }

    /// The apps launched lately, newest first, and how often each was started.
    pub fn set_usage(&mut self, launched: Vec<String>, usage: Usage) {
        (self.launched, self.usage) = (launched, usage);
    }

    pub fn set_rates(&mut self, rates: Option<Rates>, apps: &Apps) {
        self.rates = rates;
        if !self.query().is_empty() {
            self.look(apps);
            self.rebuild(apps);
        }
    }

    /// The app that opens web pages.
    pub fn set_browser(&mut self, browser: Option<usize>, apps: &Apps) {
        if self.browser != browser {
            self.browser = browser;
            self.rebuild(apps);
        }
    }

    /// What the search shows.
    pub fn results(&self) -> &Results {
        &self.results
    }

    pub fn browser(&self) -> Option<usize> {
        self.browser
    }

    pub fn set_animations(&mut self, on: bool) {
        self.animate = on;
    }

    /// The time of day for the files' "yesterday" and new apps (tests).
    pub fn set_clock(&mut self, now: i64) {
        self.clock = Some(now);
    }

    fn clock_now(&self) -> i64 {
        self.clock.unwrap_or_else(crate::recents::now)
    }

    fn icon(&self, apps: &Apps, index: usize) -> Rc<dyn IconSource> {
        // The shared resolver (owner, 2026-12-15 and 2026-12-20).
        sash_ui::icon::app_icon(&self.loader, apps, index)
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    /// What is in the search field.
    pub fn search_text(&self) -> String {
        self.ui
            .field_text(self.field)
            .unwrap_or_default()
            .to_owned()
    }

    fn query(&self) -> String {
        self.search_text().trim().to_owned()
    }

    /// The pinned list to change: the dock's pins become the launcher's own.
    fn arranged(&mut self, apps: &Apps) -> &mut Arrangement {
        self.arrangement
            .get_or_insert_with(|| Arrangement::of_pins(&apps.pinned_ids()))
    }

    /// The pinned apps and folders to show, each with its place in the arrangement
    /// (what is not installed is kept there and not shown).
    fn items(&self, apps: &Apps) -> Vec<(usize, Cell)> {
        let pins;
        let arrangement = match &self.arrangement {
            Some(a) => a,
            None => {
                pins = Arrangement::of_pins(&apps.pinned_ids());
                &pins
            }
        };
        arrangement
            .items
            .iter()
            .enumerate()
            .filter_map(|(at, item)| {
                let cell = match item {
                    Item::App(id) => Cell::App(apps.by_id(id)?),
                    Item::Folder { name, apps: ids } => {
                        let inside: Vec<usize> = ids.iter().filter_map(|i| apps.by_id(i)).collect();
                        if inside.is_empty() {
                            return None;
                        }
                        Cell::Folder(name.clone(), inside)
                    }
                };
                Some((at, cell))
            })
            .collect()
    }

    /// Whether the launcher shows this app as pinned (its menu's Unpin).
    pub fn is_pinned(&self, index: usize, apps: &Apps) -> bool {
        let Some(id) = apps.entries.get(index).map(|e| &e.id) else {
            return false;
        };
        match &self.arrangement {
            Some(a) => a.contains(id),
            None => apps.pinned_ids().contains(id),
        }
    }

    /// Pins an app here, or takes it off.
    pub fn set_pinned(&mut self, index: usize, on: bool, apps: &Apps) {
        let Some(id) = apps.entries.get(index).map(|e| e.id.clone()) else {
            return;
        };
        let list = self.arranged(apps);
        if on {
            list.add(&id);
        } else {
            list.remove(&id);
        }
        self.changed(apps);
    }

    /// The pinned apps changed: saved, and a folder that is gone is closed.
    fn changed(&mut self, apps: &Apps) {
        self.pending.push(Request::Arranged);
        if let Some(at) = self.folder
            && !matches!(self.arranged(apps).items.get(at), Some(Item::Folder { .. }))
        {
            self.folder = None;
            self.renaming = None;
        }
        self.rebuild(apps);
    }

    /// Resets for opening: an empty search, the pinned apps, the normal footer, the
    /// keyboard in the search field, and the size for what is pinned now. `files` are
    /// the recent files to show, each with the app that opens it.
    pub fn reset(&mut self, apps: &Apps, files: Vec<(RecentFile, Option<usize>)>) {
        self.ui.clear_field(self.field);
        self.screen = Screen::Pinned;
        self.footer_state = Footer::Normal;
        self.power_open = false;
        self.account_open = false;
        self.folder = None;
        self.renaming = None;
        self.about = None;
        self.results = Results::default();
        self.looked = Looked::default();
        self.recent = files
            .into_iter()
            .filter(|_| self.recent_shown)
            .take(crate::recent_files::SHOWN)
            .map(|(file, app)| Shown { file, app })
            .collect();
        self.modifiers = Modifiers::default();
        self.press = None;
        self.drag = None;
        self.ui.lift(None);
        self.pending.clear();
        self.measure(apps);
        self.scroll_to_top();
        self.rebuild(apps);
        self.ui.set_focus(Some(self.field));
        let _ = self.ui.take_events();
    }

    /// How many apps across and how many rows, for the output and what is pinned.
    fn measure(&mut self, apps: &Apps) {
        let (w, h) = self.output;
        self.columns = COLUMNS;
        if w > 0 && w < NARROW {
            let fit = (w - 2 * look::EDGE_GAP - 2 * PADDING) / CELL.0;
            self.columns = fit.clamp(1, COLUMNS as i32 - 1) as usize;
        }
        let mut most = if h > 0 && h < LOW { ROWS - 1 } else { ROWS };
        while most > 1 && self.room > 0 && self.height_with(most) > self.room {
            most -= 1;
        }
        self.rows = self.items(apps).len().div_ceil(self.columns).clamp(1, most);
    }

    fn height_with(&self, rows: usize) -> i32 {
        let recent = if self.recent.is_empty() { 0 } else { RECENT };
        SEARCH + 1 + 2 * PADDING + rows as i32 * CELL.1 + recent + 1 + FOOTER
    }

    /// The panel's size, set when it opens.
    pub fn size(&self) -> (u32, u32) {
        let w = 2 * PADDING + 1 + self.columns as i32 * CELL.0;
        (w as u32, self.height_with(self.rows) as u32)
    }

    fn scroll_to_top(&mut self) {
        for key in [SCROLL_PINNED, SCROLL_ALL, SCROLL_FOUND, SCROLL_FOLDER] {
            self.ui.set_scroll_offset(key, 0);
        }
    }

    /// Whether an app may be dragged out onto the desktop (it shows its items).
    pub fn set_drag_out(&mut self, on: bool) {
        self.drag_out = on;
    }

    /// Input for the launcher's surface; returns what changed (then `handle`).
    pub fn input(&mut self, input: Input, now: Duration, apps: &Apps) -> Damage {
        self.now = self.now.max(now);
        let left = match input {
            Input::Modifiers(m) => {
                self.modifiers = m;
                Some(Input::Modifiers(m))
            }
            Input::Shortcut(c) => {
                self.shortcut(c, apps);
                None
            }
            Input::Key(key) => (!self.key(key, apps)).then_some(Input::Key(key)),
            Input::Text(text) => self.typed(text, apps).map(Input::Text),
            Input::Pointer(pointer) => self.pointer(pointer, apps).map(Input::Pointer),
        };
        match left {
            Some(input) => View::input(&mut self.ui, input, now),
            None => self.ui.take_damage(),
        }
    }

    /// Ctrl+1 to 9: that pinned app (or folder).
    fn shortcut(&mut self, c: char, apps: &Apps) {
        let Some(n) = c.to_digit(10).filter(|n| (1..=9).contains(n)) else {
            return;
        };
        if let Some((at, cell)) = self.items(apps).into_iter().nth(n as usize - 1) {
            match cell {
                Cell::App(i) => self.pending.push(Request::Launch(i)),
                Cell::Folder(..) => {
                    self.ui.clear_field(self.field);
                    self.screen = Screen::Pinned;
                    self.open_folder(at, apps);
                }
            }
        }
    }

    /// Typed text goes to a folder's name while that is changed, else to the search,
    /// wherever the keyboard is.
    fn typed(&mut self, text: String, apps: &Apps) -> Option<String> {
        if let Some((name, all)) = &mut self.renaming {
            if std::mem::take(all) {
                name.clear();
            }
            let room = arrangement::MAX_NAME.saturating_sub(name.chars().count());
            name.extend(text.chars().filter(|c| !c.is_control()).take(room));
            self.rebuild(apps);
            return None;
        }
        if self.ui.focused() == Some(self.field) && self.folder.is_none() {
            return Some(text);
        }
        let query = self.search_text() + &text;
        self.close_folder(apps);
        self.about = None;
        self.ui.set_focus(Some(self.field));
        self.ui.set_field_text(self.field, &query);
        None
    }

    fn open_folder(&mut self, at: usize, apps: &Apps) {
        // (Its place is the arrangement's; the list may still be the dock's.)
        self.arranged(apps);
        self.folder = Some(at);
        self.renaming = None;
        self.ui.set_scroll_offset(SCROLL_FOLDER, 0);
        self.rebuild(apps);
        let first = self
            .targets
            .iter()
            .find(|(_, t)| matches!(t, Target::Inside(_)))
            .map(|(n, _)| *n);
        self.ui.refocus(first);
    }

    /// Closes the open folder (keeping a name typed); the keyboard goes to its cell.
    fn close_folder(&mut self, apps: &Apps) {
        let Some(at) = self.folder else {
            return;
        };
        self.keep_name(apps);
        self.folder = None;
        self.rebuild(apps);
        let cell = self.node_of(Target::Item(at)).unwrap_or(self.field);
        self.ui.refocus(Some(cell));
    }

    fn start_renaming(&mut self, apps: &Apps) {
        let Some(Item::Folder { name, .. }) = self
            .folder
            .and_then(|at| self.arranged(apps).items.get(at).cloned())
        else {
            return;
        };
        self.renaming = Some((name, true));
        self.rebuild(apps);
        let node = self.node_of(Target::FolderName);
        self.ui.refocus(node);
    }

    /// Takes the name being typed as the folder's.
    fn keep_name(&mut self, apps: &Apps) {
        if let (Some((name, _)), Some(at)) = (self.renaming.take(), self.folder) {
            if self.arranged(apps).rename(at, &name) {
                self.pending.push(Request::Arranged);
            }
            self.rebuild(apps);
        }
    }

    fn node_of(&self, target: Target) -> Option<NodeId> {
        self.targets
            .iter()
            .find(|(_, t)| *t == target)
            .map(|(n, _)| *n)
    }

    fn target(&self, node: NodeId) -> Option<Target> {
        self.targets
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, t)| *t)
    }

    /// Shows the recent files section, or hides it (`privacy.recent_files` off: nothing
    /// read). Takes effect at the next `reset`.
    pub fn set_recent_shown(&mut self, shown: bool) {
        self.recent_shown = shown;
        if !shown {
            self.recent.clear();
        }
    }

    /// Whether the recent files may show (tests).
    pub fn recent_shown(&self) -> bool {
        self.recent_shown
    }

    /// The recent files changed while it is open (Undo): the size stays.
    pub fn set_recent(&mut self, files: Vec<(RecentFile, Option<usize>)>, apps: &Apps) {
        self.recent = files
            .into_iter()
            .filter(|_| self.recent_shown)
            .take(crate::recent_files::SHOWN)
            .map(|(file, app)| Shown { file, app })
            .collect();
        self.rebuild(apps);
    }

    /// A file was taken off the list of recent files.
    pub fn drop_recent(&mut self, path: &std::path::Path, apps: &Apps) {
        self.recent.retain(|s| s.file.path != path);
        self.rebuild(apps);
    }

    /// The MIME database for the files' icons (read on the finder's thread; tests use a
    /// made-up one).
    pub fn set_mime(&mut self, mime: sash_files::mime::Mime) {
        self.mime = Some(mime);
    }

    pub fn has_mime(&self) -> bool {
        self.mime.is_some()
    }

    /// The power menu opened or closed (the shell owns it): the button shows it.
    pub fn set_power_open(&mut self, open: bool, apps: &Apps) {
        if self.power_open != open {
            self.power_open = open;
            self.rebuild(apps);
        }
    }

    /// The menu on your name opened or closed: the name keeps its fill while it is open.
    pub fn set_account_open(&mut self, open: bool, apps: &Apps) {
        if self.account_open != open {
            self.account_open = open;
            self.rebuild(apps);
        }
    }

    /// Restart or Shut down was chosen in the power menu: the footer asks first.
    /// Every other action needs no question (the shell runs it).
    pub fn ask(&mut self, action: Power, apps: &Apps) {
        self.question(Question::Power(action), apps);
    }

    /// Remove was chosen in an app's menu: the footer asks first.
    pub fn ask_remove(&mut self, index: usize, apps: &Apps) {
        self.question(Question::Remove(index), apps);
    }

    fn question(&mut self, question: Question, apps: &Apps) {
        self.footer_state = Footer::Ask(question);
        self.power_open = false;
        self.rebuild(apps);
        // The question opens with the focus on Cancel.
        let cancel = self.node_of(Target::Cancel);
        self.ui.set_focus(cancel);
    }

    /// What an app is, on a card over the content.
    pub fn about(&mut self, index: usize, store: bool, apps: &Apps) {
        self.close_folder(apps);
        self.about = Some((index, store));
        self.rebuild(apps);
        let close = self.node_of(Target::CloseAbout);
        self.ui.set_focus(close);
    }

    /// Says `text` in the footer, with Undo when what it says can be taken back.
    pub fn note(&mut self, text: &'static str, undo: bool, apps: &Apps) {
        self.footer_state = Footer::Note(text, undo);
        self.rebuild(apps);
    }

    /// The search text changed: the apps, settings and sums are known at once; files
    /// are asked for.
    fn searched(&mut self, apps: &Apps) {
        let query = self.query();
        self.close_folder(apps);
        self.looked = Looked::default();
        self.look(apps);
        let sum = matches!(self.results.best, Some(Hit::Sum(_)));
        if sum || query.chars().count() < find::MIN_CHARS {
            self.looked.done = true;
            self.pending.push(Request::StopFinding);
            self.look(apps);
        } else {
            self.pending.push(Request::FindFiles(query, false));
        }
        self.ui.set_scroll_offset(SCROLL_FOUND, 0);
        self.rebuild(apps);
    }

    /// Works the results out again from what is known.
    fn look(&mut self, apps: &Apps) {
        let query = self.query();
        self.results = if query.is_empty() {
            Results::default()
        } else {
            let sum = sums::answer(&query, self.rates.as_ref());
            search::results(apps, &query, &self.launched, &self.usage, sum, &self.looked)
        };
    }

    /// A change to the list of recent files stopped the search under way: it is asked
    /// for again.
    pub fn find_again(&mut self) {
        let query = self.query();
        if !self.looked.done && query.chars().count() >= find::MIN_CHARS {
            self.pending
                .push(Request::FindFiles(query, self.looked.wide));
        }
    }

    /// Files the search thread found for the newest question.
    pub fn files_found(&mut self, files: Vec<Found>, done: bool, apps: &Apps) {
        if self.query().is_empty() {
            return;
        }
        self.looked.files = files;
        self.looked.done = done;
        self.refresh(apps);
        if self.results.nothing && self.looked.store.is_none() && !self.looked.wide {
            self.pending.push(Request::FindStore(self.query()));
        }
    }

    pub fn store_found(&mut self, app: Option<StoreApp>, apps: &Apps) {
        if app.is_some() && self.results.nothing {
            self.looked.store = app;
            self.refresh(apps);
        }
    }

    /// Shows what was found since, keeping the keyboard on the same result.
    fn refresh(&mut self, apps: &Apps) {
        let at = self.ui.focused().and_then(|n| self.target(n));
        let on = match at {
            Some(Target::Hit(i)) => self.results.hits().nth(i).cloned(),
            _ => None,
        };
        self.look(apps);
        self.rebuild(apps);
        if let Some(on) = on {
            let again = self.results.hits().position(|h| same(h, &on));
            let node = again.and_then(|i| self.node_of(Target::Hit(i)));
            self.ui.refocus(Some(node.unwrap_or(self.field)));
        }
    }

    /// The app list was read again (`old`: the one before): everything kept by an app's
    /// place in it follows the app, and what is about an app that is gone goes. The
    /// search is made again; the keyboard stays on what it was on.
    pub fn apps_changed(&mut self, old: &Apps, apps: &Apps) {
        let new = |i: usize| apps.moved(old, i);
        let focused = self.ui.focused().and_then(|n| self.target(n));
        let hits: Vec<Hit> = self.results.hits().cloned().collect();
        // The pinned items' places: they shift when a pin of the dock's is gone.
        let list = |apps: &Apps| match &self.arrangement {
            Some(a) => a.clone(),
            None => Arrangement::of_pins(&apps.pinned_ids()),
        };
        let (were, are) = (list(old), list(apps));
        self.browser = self.browser.and_then(new);
        for shown in &mut self.recent {
            shown.app = shown.app.and_then(new);
        }
        self.about = self.about.and_then(|(i, store)| Some((new(i)?, store)));
        self.pending = std::mem::take(&mut self.pending)
            .into_iter()
            .filter_map(|request| {
                Some(match request {
                    Request::Launch(i) => Request::Launch(new(i)?),
                    Request::OpenFile(path, i) => Request::OpenFile(path, new(i)?),
                    Request::Menu(i, at) => Request::Menu(new(i)?, at),
                    Request::Drag(i) => Request::Drag(new(i)?),
                    Request::Remove(i) => Request::Remove(new(i)?),
                    other => other,
                })
            })
            .collect();
        self.look(apps);
        let shown = self.items(apps);
        let moved = |target: Target| {
            Some(match target {
                Target::App(i) => Target::App(new(i)?),
                Target::Inside(i) => Target::Inside(new(i)?),
                Target::Item(at) => {
                    let item = were.items.get(at)?;
                    let at = are.items.iter().position(|i| i == item)?;
                    shown.iter().find(|(a, _)| *a == at)?;
                    Target::Item(at)
                }
                Target::Hit(n) => {
                    let hit = match hits.get(n)? {
                        Hit::App(i) => Hit::App(new(*i)?),
                        other => other.clone(),
                    };
                    Target::Hit(self.results.hits().position(|h| same(h, &hit))?)
                }
                Target::Yes(Question::Remove(i)) => Target::Yes(Question::Remove(new(i)?)),
                other => other,
            })
        };
        let focused = focused.map(moved);
        let press = self.press.and_then(|(at, what)| Some((at, moved(what)?)));
        let dragged = self.drag.as_ref().map(|d| moved(d.what));
        self.press = press;
        if let Footer::Ask(Question::Remove(i)) = self.footer_state {
            self.footer_state = match new(i) {
                Some(i) => Footer::Ask(Question::Remove(i)),
                None => Footer::Normal,
            };
        }
        match dragged {
            Some(Some(what)) => {
                if let Some(drag) = &mut self.drag {
                    drag.follow_app(what, new);
                }
                self.rebuild(apps);
            }
            // What was held is gone.
            Some(None) => self.cancel_drag(apps),
            None => self.rebuild(apps),
        }
        if let Some(target) = focused {
            let node = target.and_then(|t| self.node_of(t));
            self.ui.refocus(Some(node.unwrap_or(self.field)));
        }
    }

    /// Opens a search result.
    fn open_hit(&mut self, hit: Hit, apps: &Apps, out: &mut Vec<Request>) {
        out.push(match hit {
            Hit::App(i) => Request::Launch(i),
            Hit::Setting(h) => Request::Settings(settings_list::PAGES[h.page].key),
            Hit::File(f) => {
                let mime = self.mime_of(&f);
                Request::OpenFound(f.path, mime)
            }
            Hit::Sum(a) => Request::Copy(a.copied),
            Hit::Calculator => Request::Calculator,
            Hit::Store(a) => Request::Store(a.id),
            Hit::Web => Request::Web(self.query()),
            Hit::Everywhere => {
                self.looked.wide = true;
                self.looked.done = false;
                self.refresh(apps);
                self.ui.set_focus(Some(self.field));
                Request::FindFiles(self.query(), true)
            }
        });
    }

    /// The type of a file by its name ("" while the database is not here).
    fn mime_of(&self, file: &Found) -> String {
        let name = file.path.file_name().unwrap_or_default().to_string_lossy();
        let mime = self.mime.as_ref().map(|m| m.of_name(&name).to_owned());
        mime.unwrap_or_default()
    }

    /// Handles what the widgets reported; returns what the shell must do.
    pub fn handle(&mut self, apps: &Apps) -> Vec<Request> {
        let mut out = Vec::new();
        for event in self.ui.take_events() {
            match event {
                UiEvent::Escape => self.escape(apps, &mut out),
                UiEvent::TextChanged(_) => self.searched(apps),
                UiEvent::Menu(node) => {
                    let rect = self.ui.drawn_rect(node).unwrap_or_default();
                    out.extend(self.menu_for(node, rect, apps));
                }
                UiEvent::Activated(node) if node == self.field => {
                    if let Some(best) = self.results.best.clone() {
                        self.open_hit(best, apps, &mut out);
                    } else if let Some((_, hits)) = self.results.sections.first()
                        && let Some(store @ Hit::Store(_)) = hits.first().cloned()
                    {
                        self.open_hit(store, apps, &mut out);
                    }
                }
                UiEvent::Activated(node) => {
                    if let Some(target) = self.target(node) {
                        self.activate(target, node, apps, &mut out);
                    }
                }
                UiEvent::Changed(_) | UiEvent::Scroll(_) => {}
            }
        }
        let mut all = std::mem::take(&mut self.pending);
        all.extend(out);
        all
    }

    /// Escape takes the last thing back: a name being typed, a question, an open
    /// folder, the search; then it closes the launcher.
    fn escape(&mut self, apps: &Apps, out: &mut Vec<Request>) {
        if self.renaming.take().is_some() {
            self.rebuild(apps);
        } else if matches!(self.footer_state, Footer::Ask(_)) {
            self.footer_state = Footer::Normal;
            self.rebuild(apps);
        } else if self.about.take().is_some() {
            self.rebuild(apps);
        } else if self.folder.is_some() {
            self.close_folder(apps);
        } else if !self.search_text().is_empty() {
            self.clear_search(apps);
        } else {
            out.push(Request::Close);
        }
    }

    fn clear_search(&mut self, apps: &Apps) {
        self.ui.clear_field(self.field);
        let _ = self.ui.take_events();
        self.ui.set_focus(Some(self.field));
        self.results = Results::default();
        self.looked = Looked::default();
        self.pending.push(Request::StopFinding);
        self.rebuild(apps);
    }

    fn activate(&mut self, target: Target, node: NodeId, apps: &Apps, out: &mut Vec<Request>) {
        let rect = self.ui.drawn_rect(node).unwrap_or_default();
        match target {
            Target::App(i) | Target::Inside(i) => out.push(Request::Launch(i)),
            Target::Item(at) => match self.items(apps).into_iter().find(|(a, _)| *a == at) {
                Some((_, Cell::App(i))) => out.push(Request::Launch(i)),
                Some((_, Cell::Folder(..))) => self.open_folder(at, apps),
                None => {}
            },
            Target::FolderName => self.start_renaming(apps),
            Target::Show(screen) => {
                self.screen = screen;
                self.scroll_to_top();
                self.close_folder(apps);
                self.rebuild(apps);
            }
            Target::Clear => self.clear_search(apps),
            Target::File(i) => {
                if let Some(Shown {
                    file,
                    app: Some(app),
                }) = self.recent.get(i)
                {
                    out.push(Request::OpenFile(file.path.clone(), *app));
                }
            }
            Target::Hit(i) => {
                let hit = self.results.hits().nth(i).cloned();
                if let Some(hit) = hit {
                    self.open_hit(hit, apps, out);
                }
            }
            Target::Account => out.push(Request::AccountMenu(rect)),
            Target::Power => out.push(Request::PowerMenu(rect)),
            Target::Yes(question) => {
                self.footer_state = Footer::Normal;
                self.rebuild(apps);
                out.push(match question {
                    Question::Power(action) => Request::Power(action),
                    Question::Remove(i) => Request::Remove(i),
                });
            }
            Target::Cancel => {
                self.footer_state = Footer::Normal;
                self.rebuild(apps);
            }
            Target::CloseAbout => {
                self.about = None;
                self.rebuild(apps);
            }
            Target::Undo => {
                self.footer_state = Footer::Normal;
                self.rebuild(apps);
                out.push(Request::Undo);
            }
        }
    }

    /// The menu of what is at `node`.
    fn menu_for(&mut self, node: NodeId, rect: Rect, apps: &Apps) -> Option<Request> {
        match self.target(node)? {
            Target::App(i) | Target::Inside(i) => Some(Request::Menu(i, rect)),
            Target::Item(at) => match self.items(apps).into_iter().find(|(a, _)| *a == at)?.1 {
                Cell::App(i) => Some(Request::Menu(i, rect)),
                Cell::Folder(..) => None,
            },
            Target::File(i) => {
                let file = &self.recent.get(i)?.file;
                let file = FileRef {
                    path: file.path.clone(),
                    mime: file.mime.clone(),
                    recent: true,
                };
                Some(Request::FileMenu(file, rect))
            }
            Target::Hit(i) => {
                let hit = self.results.hits().nth(i).cloned()?;
                match hit {
                    Hit::App(i) => Some(Request::Menu(i, rect)),
                    Hit::File(f) => {
                        let mime = self.mime_of(&f);
                        let file = FileRef {
                            path: f.path,
                            mime,
                            recent: false,
                        };
                        Some(Request::FileMenu(file, rect))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// Whether two results are the same thing.
fn same(a: &Hit, b: &Hit) -> bool {
    match (a, b) {
        (Hit::App(a), Hit::App(b)) => a == b,
        (Hit::Setting(a), Hit::Setting(b)) => a == b,
        (Hit::File(a), Hit::File(b)) => a.path == b.path,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Up to two initials of a display name, upper case ("Alex Doe" is "AD").
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The display name of the user running the shell: the full name in the passwd
/// entry of $USER (its GECOS field, up to the first comma), else the login name.
pub fn account_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            Some((f.next()?, f.nth(3)?))
        })
        .find(|(name, _)| !user.is_empty() && *name == user)
        .and_then(|(_, gecos)| gecos.split(',').next())
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map_or(user.clone(), str::to_owned)
}

/// When a file was last used, after its folder's name (design 78): the time today,
/// "yesterday", a weekday within the week, "last week", else "12 October" (with the year
/// when it is another).
pub fn when(at: i64, now: i64) -> String {
    const DAY: i64 = 86_400;
    let (Some(then), Some(today)) = (clock::local(at), clock::local(now)) else {
        return String::new();
    };
    // Days apart by the local midnight before each.
    let midnight = |t: i64, l: &clock::Local| {
        t - i64::from(l.hour) * 3600 - i64::from(l.minute) * 60 - i64::from(l.second)
    };
    let days = (midnight(now, &today) - midnight(at, &then) + DAY / 2).div_euclid(DAY);
    let date = then.day_and_month();
    let (weekday, date) = date.split_once(' ').unwrap_or(("", &date));
    match days {
        ..=0 => then.time(),
        1 => "yesterday".to_owned(),
        2..=6 => weekday.to_owned(),
        7..=13 => "last week".to_owned(),
        _ if then.year == today.year => date.to_owned(),
        _ => format!("{date} {}", then.year),
    }
}
