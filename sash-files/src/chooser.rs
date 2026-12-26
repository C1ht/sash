// SPDX-License-Identifier: Apache-2.0

//! The file dialog (owner, 2026-12-17; docs/file-chooser-investigation.md): Files started
//! by sash-wm with `--file-chooser` in the file dialog role, serving one portal request
//! the shell passes over an inherited socket (wire.rs).
//!
//! Step C2 (owner, 2026-12-18), "Open in full": Files' parts in a view of its own (no
//! rename, Trash, clipboard, drag and drop, tabs, details pane or state file; it launches
//! nothing):
//! - the toolbar: back, forward, the parent folder, the path (crumbs; a click on it or
//!   Ctrl+L types a path, `~` and absolute), search (Ctrl+F), "Show hidden files"
//!   (Ctrl+H; off each time the dialog opens), list and grid (not remembered);
//! - the sidebar: Home, the favourites of the shared GTK bookmarks file (read only;
//!   folders that are not there are left out), Recent (only while
//!   `privacy.recent_files` is on), System and the mounted drives (mounts.rs; nothing is
//!   mounted here);
//! - the folder read on a worker thread (io.rs's listing; a newer request wins), as a
//!   list or a grid, folders first in natural order; several chosen with Ctrl and Shift
//!   when the app allows `multiple`; in folder mode (`directory`) only folders, and the
//!   accept button takes the chosen folders, else the shown one;
//! - the footer: the app's file type filters as a picker (filter.rs; folders always
//!   show), Cancel and the accept button; the app's choices in a row above it
//!   (checkboxes and pickers).
//!
//! Step C3 (owner, 2026-12-18), Save and SaveFiles (save.rs):
//! - Save: the name field in the footer ("Name"; the app's `current_name`, or the name
//!   of its `current_file`, whose folder it starts in), the name without its extension
//!   selected; a file chosen in the folder puts its name there. A name that cannot be
//!   used says why in the footer; an existing file asks "Replace <name>?" (Replace,
//!   Cancel), the only question the dialog asks; an existing folder is refused. The
//!   answer is the one file:// URI: the dialog never makes or writes the file.
//! - SaveFiles: folders only; the answer is the chosen folder (else the shown one) with
//!   each of the app's names, a taken name (in the folder or earlier in the call) made
//!   unique without asking ("name (2).ext").
//! - New folder (Save, SaveFiles and folder mode): a row at the top of the folder with
//!   the name to type; made with Enter (a failure says why in the footer), then entered
//!   (Save, SaveFiles) or chosen (folder mode).
//!
//! The window is a dialog of the asking app's window (an imported xdg-foreign
//! handle), modal when the app asked, and asks for focus with the shell's token when it
//! has one. Everything from the request (title, labels, filters, choices, paths) and
//! every name shown is client text or the user's data: never logged or recorded.

pub mod filter;
pub mod mounts;
pub mod save;
pub mod wire;

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    io,
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Receiver, Sender, channel},
    time::Duration,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Key, Modifiers, Pointer, Rect, Symbol, Ui, UiEvent, View,
    app::{App, Ctl, DialogSpec, Event, SurfaceId, Waker, WindowSpec},
    controls::{self, Dropdown, Menu, MenuItem},
    icon::{IconLoader, loader::SymbolIcon},
    scroll::Go,
    sidebar::{Sidebar, SidebarMode},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, FieldEdit, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use crate::{
    app::{Place, path_bar},
    io::{Item, Reply},
    listing::{self, Kind},
    mime::Mime,
};
use wire::{Answer, Ask, Call, Filter};

/// docs/design.md, "FILE DIALOG" (PROPOSAL; logical px).
pub const WINDOW: (u32, u32) = (987, 610);
/// The toolbar's nine buttons (404 with their gaps and padding, Save's New folder
/// included) and a path bar of 144 (the menus' minimum width); with choices and the
/// footer in two rows, a list row and more under the toolbar (owner, 2026-12-19: apps
/// shrink further with the sidebar collapsed).
pub const MIN_WINDOW: (u32, u32) = (548, 340);
pub const FOOTER: i32 = 55;
/// The narrowest dialog whose footer takes one row (PROPOSAL: Save's name, its filter
/// and the buttons side by side, measured at 700); narrower, the buttons go to a row of
/// their own and the name field takes the width left.
pub const FOOTER_ONE_ROW: i32 = 700;
/// The filter picker's width (PROPOSAL: the sidebar's 233).
pub const FILTER_WIDTH: i32 = 233;
/// A choice's picker width (PROPOSAL: Files' smallest menu, 144).
pub const CHOICE_WIDTH: i32 = 144;
/// Save's name field width (PROPOSAL: the filter picker's 233).
pub const NAME_WIDTH: i32 = 233;
/// As Files (docs/design.md, "FILES").
const TOOLBAR: i32 = 55;
const SIDEBAR: i32 = 233;
/// The narrowest folder beside the docked sidebar (PROPOSAL: 377, as Files); narrower,
/// the sidebar collapses by itself (under 233 + 1 + 377 = 611).
const PAGE_MIN: i32 = 377;
/// The folder's scroll container.
const ITEMS: &str = "chooser.items";
const ROW: i32 = 34;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const SMALL_GLYPH: i32 = 13;
const LIST_ICON: i32 = 21;
const GAP: i32 = 8;
const WINDOW_RADIUS: u32 = 13;
const CELL_MIN: i32 = 134;
const CELL_ICON: i32 = 64;
const CELL_RADIUS: f32 = 13.0;
const CELL_PADDING: (i32, i32, i32) = (13, 8, 10);
const NAME_LINE: i32 = 17;
const HEADING: i32 = 13 + NAME_LINE + 5;
const MODIFIED_WIDTH: i32 = 170;
const SIZE_WIDTH: i32 = 90;
const CRUMBS_SHOWN: usize = 4;
const HISTORY: usize = 100;

/// Texts of Save and New folder (docs/design.md, "FILE DIALOG", C3; PROPOSAL).
const NEW_FOLDER: &str = "New folder";
const FOLDER_HAS_NAME: &str = "A folder has this name";
const NO_FREE_NAME: &str = "No free name was found in this folder";
const TOO_LONG_TO_ANSWER: &str = "Too many files or too long a path to answer";
const REPLACE_MESSAGE: &str =
    "A file with this name is already in this folder. Replacing it writes over its contents.";

/// The argument sash-wm starts Files with for the dialog.
pub const ARGUMENT: &str = "--file-chooser";
/// The variable naming the inherited socket's descriptor number.
pub const SOCKET_VARIABLE: &str = "SASH_FILE_CHOOSER_FD";
/// How long the dialog waits for the shell's request after it starts.
const REQUEST_WAIT: Duration = Duration::from_secs(13);
/// The shell closed its end (Close, or the shell went away): the dialog ends.
const SOCKET_CLOSED: u64 = 1;
/// A folder was read (the worker).
const LISTED: u64 = 2;

/// The socket sash-wm passed, taken once: only a descriptor above stderr that is an
/// open socket and not the Wayland connection's. It is made close-on-exec.
pub fn take_socket() -> io::Result<UnixStream> {
    let refuse = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
    let number: i32 = std::env::var(SOCKET_VARIABLE)
        .map_err(|_| refuse("no socket"))?
        .parse()
        .map_err(|_| refuse("not a descriptor number"))?;
    let wayland: Option<i32> = std::env::var("WAYLAND_SOCKET")
        .ok()
        .and_then(|v| v.parse().ok());
    if number <= 2 || Some(number) == wayland {
        return Err(refuse("not a usable descriptor"));
    }
    // It must be open before it is owned.
    // SAFETY: only borrowed for one fcntl call; F_GETFD on a closed number fails with
    // EBADF and touches nothing.
    let flags = nix::fcntl::fcntl(
        unsafe { std::os::fd::BorrowedFd::borrow_raw(number) },
        nix::fcntl::FcntlArg::F_GETFD,
    );
    if flags.is_err() {
        return Err(refuse("not open"));
    }
    // SAFETY: the descriptor is open (checked above), was inherited for this purpose
    // and nothing else in the process owns it (taken once, before anything connects).
    let fd = unsafe { OwnedFd::from_raw_fd(number) };
    let st = nix::sys::stat::fstat(&fd).map_err(io::Error::from)?;
    let kind = nix::sys::stat::SFlag::from_bits_truncate(st.st_mode);
    if kind & nix::sys::stat::SFlag::S_IFMT != nix::sys::stat::SFlag::S_IFSOCK {
        return Err(refuse("not a socket"));
    }
    nix::fcntl::fcntl(
        &fd,
        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC),
    )
    .map_err(io::Error::from)?;
    Ok(UnixStream::from(fd))
}

/// Reads the shell's request from `socket` (waiting at most REQUEST_WAIT).
pub fn read_request(socket: &mut UnixStream) -> io::Result<Ask> {
    socket.set_read_timeout(Some(REQUEST_WAIT))?;
    let body = wire::read_message(socket)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no request"))?;
    socket.set_read_timeout(None)?;
    Ok(wire::decode_ask(&body)?)
}

/// What a widget does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Back,
    Forward,
    Up,
    Crumb(PathBuf),
    PathBar,
    PathField,
    Search,
    SearchField,
    Hidden,
    List,
    Grid,
    Go(Place),
    Item(usize),
    Filter,
    FilterItem(usize),
    Choice(usize),
    ChoiceItem(usize, usize),
    Cancel,
    Accept,
    NameField,
    NewFolder,
    NewFolderField,
    ReplaceCancel,
    ReplaceConfirm,
    /// The sidebar's toggle (Ctrl+B).
    Sidebar,
}

/// A line of the content: a heading, a row of grid cells, or a list row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Heading { folders: bool, count: usize },
    Cells { start: usize, end: usize },
    Row(usize),
}

/// The picker whose menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Filter,
    Choice(usize),
}

/// The folder reader: the newest request wins; each reply wakes the dialog.
struct Reader {
    requests: Sender<(u64, Place, bool)>,
    replies: Receiver<Reply>,
}

impl Reader {
    fn start(recent: Option<PathBuf>, wake: Waker) -> Option<Self> {
        let (requests, worker_requests) = channel::<(u64, Place, bool)>();
        let (worker_replies, replies) = channel::<Reply>();
        std::thread::Builder::new()
            .name("chooser-io".into())
            .spawn(move || {
                let mime = Mime::system();
                while let Ok(first) = worker_requests.recv() {
                    let (generation, place, hidden) =
                        worker_requests.try_iter().last().unwrap_or(first);
                    let reply = read_place(&mime, generation, &place, hidden, recent.as_deref());
                    if worker_replies.send(reply).is_err() {
                        return;
                    }
                    wake.wake(LISTED);
                }
            })
            .ok()?;
        Some(Self { requests, replies })
    }
}

fn read_place(
    mime: &Mime,
    generation: u64,
    place: &Place,
    hidden: bool,
    recent: Option<&Path>,
) -> Reply {
    match place {
        Place::Folder(dir) => crate::io::list_folder(mime, generation, dir, hidden),
        Place::Recent => crate::io::list_recent(mime, generation, recent),
    }
}

/// The dialog.
pub struct ChooserApp {
    pub ui: Ui,
    surface: Option<SurfaceId>,
    ask: Ask,
    theme: Theme,
    loader: Rc<RefCell<IconLoader>>,
    mime_db: Option<Mime>,
    values: HashMap<String, String>,
    blur: bool,
    glass: bool,
    pub scale: f32,
    size: (i32, i32),
    /// The window's content and the layer over it (an open picker's menu).
    main: NodeId,
    layer: NodeId,
    /// The folder shown (the last one, while Recent shows).
    pub folder: PathBuf,
    place: Place,
    back: Vec<Place>,
    forward: Vec<Place>,
    /// The home folder: Home in the sidebar, `~` in the path.
    home: Option<PathBuf>,
    /// The place's items, and those shown (indices into `all`, in order).
    all: Vec<Item>,
    shown: Vec<usize>,
    loading: bool,
    failed: bool,
    generation: u64,
    /// Chosen items (indices into `shown`), the keyboard's item and the range's start.
    pub selected: BTreeSet<usize>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    modifiers: Modifiers,
    /// The first line shown.
    pub top: usize,
    /// How the list gets to `top` when it is built next (a key glides).
    go: Go,
    pub grid: bool,
    search_open: bool,
    search: String,
    search_field: Option<NodeId>,
    path_open: bool,
    path_typed: String,
    path_field: Option<NodeId>,
    /// A message in the footer (a typed path that is not there; no path in it).
    message: Option<&'static str>,
    pub show_hidden: bool,
    /// The filters offered and the chosen one.
    offered: Vec<Filter>,
    pub filter: Option<usize>,
    /// Each choice's value, in the app's order.
    pub choice_values: Vec<String>,
    /// The bookmarks file's folders (existing ones) and their labels.
    favourites: Vec<(PathBuf, Option<String>)>,
    drives: Vec<mounts::Mounted>,
    /// The recent-files list (None: Recent is not offered).
    recent_file: Option<PathBuf>,
    open: Option<Open>,
    menu_rows: Vec<NodeId>,
    targets: Vec<(NodeId, Target)>,
    last_press: Option<(usize, Duration)>,
    now: Duration,
    focus_after: Option<Target>,
    /// The sidebar: docked, hidden or over the folder (docs/plan.md, "Collapsible
    /// sidebars"); the user's choice lasts as long as the dialog.
    pub sidebar: Sidebar,
    reader: Option<Reader>,
    /// Before `start`: read at once (tests); `unread` leaves it to the worker.
    read_now: bool,
    /// A path typed into the path field that is a file: chosen once its folder is read.
    pending_select: Option<PathBuf>,
    /// Where the answer goes (None in tests: kept in `answered`).
    socket: Option<UnixStream>,
    /// The answer given (tests read it; the dialog ends after it).
    pub answered: Option<Answer>,
    /// Save's name: what the field holds and its selection, kept across rebuilds.
    name_typed: String,
    name_edit: FieldEdit,
    name_field: Option<NodeId>,
    /// The name of an existing file Save asks to replace (the question shows).
    replace: Option<String>,
    /// The new folder's name while its row shows, and whether its text is to be
    /// selected once the field is made.
    new_folder: Option<String>,
    new_folder_edit: FieldEdit,
    new_folder_field: Option<NodeId>,
}

impl ChooserApp {
    /// The dialog for `ask`, starting in its current folder when that is an absolute
    /// folder, else in `home`, else at "/". Until `start` the folder is read at once
    /// (tests); after it, on the worker.
    pub fn new(ask: Ask, home: Option<PathBuf>, socket: Option<UnixStream>) -> Self {
        let mut app = Self::unread(ask, home, socket);
        app.read_now = true;
        app.load();
        app
    }

    /// As `new`, but nothing is read before `start` (then on the worker): `run`.
    pub fn unread(ask: Ask, home: Option<PathBuf>, socket: Option<UnixStream>) -> Self {
        let theme = Theme::dark();
        let mut ui = Ui::new(
            Node::stack().named(dialog_name(&ask)),
            theme,
            Surface::Chrome,
        );
        let window = ui.root();
        let main = ui.add(
            window,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let layer = ui.add(
            window,
            Node::stack().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        // Save: an existing file's folder and name (current_file), else the folder and
        // the suggested name the app gives.
        let current_file = ask
            .current_file
            .as_ref()
            .filter(|_| ask.call == Call::Save)
            .map(|b| PathBuf::from(std::ffi::OsStr::from_bytes(b)))
            .filter(|p| p.is_absolute() && p.parent().is_some_and(Path::is_dir))
            .and_then(|p| Some((p.parent()?.to_path_buf(), p.file_name()?.to_owned())));
        let start = current_file
            .as_ref()
            .map(|(dir, _)| dir.clone())
            .or_else(|| {
                ask.current_folder
                    .as_ref()
                    .map(|b| PathBuf::from(std::ffi::OsStr::from_bytes(b)))
                    .filter(|p| p.is_absolute() && p.is_dir())
            })
            .or_else(|| home.clone())
            .unwrap_or_else(|| PathBuf::from("/"));
        let name_typed = match (&current_file, &ask.current_name) {
            (Some((_, name)), _) => name.to_string_lossy().into_owned(),
            (None, Some(name)) if ask.call == Call::Save => name.clone(),
            _ => String::new(),
        };
        let name_edit = FieldEdit {
            all_selected: !name_typed.is_empty() && save::stem_len(&name_typed) == name_typed.len(),
            selected_prefix: Some(save::stem_len(&name_typed))
                .filter(|&n| n > 0 && n < name_typed.len()),
            caret: None,
        };
        let offered = filter::offered(&ask.filters, ask.current_filter.as_ref());
        let chosen_filter = filter::first_choice(&offered, ask.current_filter.as_ref());
        let choice_values = ask.choices.iter().map(initial_value).collect();
        // Without a bookmarks file: Documents, Downloads and Pictures (as Files).
        let favourites = home
            .as_deref()
            .map(|h| {
                let text = crate::places::user_dirs_text(h);
                crate::places::FAVOURITES
                    .iter()
                    .filter_map(|(key, default)| {
                        crate::places::user_dir(text.as_deref(), h, key, default)
                    })
                    .filter(|p| p.is_dir())
                    .map(|p| (p, None))
                    .collect()
            })
            .unwrap_or_default();
        let mut app = Self {
            ui,
            surface: None,
            ask,
            theme,
            loader: Rc::new(RefCell::new(IconLoader::system())),
            mime_db: None,
            values: HashMap::new(),
            blur: false,
            glass: false,
            scale: 1.0,
            size: (WINDOW.0 as i32, WINDOW.1 as i32),
            main,
            layer,
            folder: start.clone(),
            place: Place::Folder(start),
            back: Vec::new(),
            forward: Vec::new(),
            home,
            all: Vec::new(),
            shown: Vec::new(),
            loading: false,
            failed: false,
            generation: 0,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            modifiers: Modifiers::default(),
            top: 0,
            go: Go::Keep,
            grid: false,
            search_open: false,
            search: String::new(),
            search_field: None,
            path_open: false,
            path_typed: String::new(),
            path_field: None,
            message: None,
            show_hidden: false,
            offered,
            filter: chosen_filter,
            choice_values,
            favourites,
            drives: Vec::new(),
            recent_file: None,
            open: None,
            menu_rows: Vec::new(),
            targets: Vec::new(),
            last_press: None,
            now: Duration::ZERO,
            focus_after: None,
            sidebar: Sidebar::new(),
            reader: None,
            read_now: false,
            pending_select: None,
            socket,
            answered: None,
            name_typed,
            name_edit,
            name_field: None,
            replace: None,
            new_folder: None,
            new_folder_edit: FieldEdit::default(),
            new_folder_field: None,
        };
        app.loading = true;
        if app.ask.call == Call::Save {
            app.focus_after = Some(Target::NameField);
        }
        app.rebuild();
        app
    }

    pub fn with_loader(mut self, loader: IconLoader) -> Self {
        self.loader = Rc::new(RefCell::new(loader));
        self.rebuild();
        self
    }

    /// The favourites from the GTK bookmarks file at `file` (read only; a missing or
    /// unusable file keeps the defaults). Only folders that are there show.
    pub fn with_bookmarks(mut self, file: &Path) -> Self {
        if let crate::bookmarks::Read::Found(book) = crate::bookmarks::read(file) {
            self.favourites = book
                .folders(self.home.as_deref())
                .into_iter()
                .filter(|(p, _)| p.is_dir())
                .collect();
        }
        self.rebuild();
        self
    }

    /// The mounted drives of the mount table at `table` (mounts.rs).
    pub fn with_mounts(mut self, table: &Path) -> Self {
        self.drives = mounts::read(table);
        self.rebuild();
        self
    }

    /// Offers Recent from the recent-files list at `file` (while `privacy.recent_files`
    /// is on).
    pub fn with_recent(mut self, file: Option<PathBuf>) -> Self {
        self.recent_file = file;
        self.rebuild();
        self
    }

    /// Files' type database for the icons and the MIME filters (the system's in
    /// `run`; the worker loads its own).
    pub fn with_mime(mut self, mime: Mime) -> Self {
        self.mime_db = Some(mime);
        if self.read_now {
            self.load();
        } else {
            self.rebuild();
        }
        self
    }

    /// Opens the dialog window, starts the folder reader and watches the socket.
    pub fn start(&mut self, ctl: &mut Ctl) {
        let title = if self.ask.title.is_empty() {
            dialog_name(&self.ask).to_owned()
        } else {
            self.ask.title.clone()
        };
        self.surface = Some(ctl.create_dialog(
            WindowSpec {
                title,
                app_id: "sash-files".into(),
                size: WINDOW,
                min_size: MIN_WINDOW,
                fills_bar: false,
            },
            DialogSpec {
                parent: self.ask.parent.clone(),
                modal: self.ask.modal,
                token: self.ask.token.clone(),
                within: None,
            },
        ));
        self.blur = ctl.has_blur();
        self.apply_theme();
        // From now on the folder is read off the UI thread.
        let recent = self.recent_file.clone();
        self.reader = Reader::start(recent, ctl.waker());
        self.load();
        // The shell's end closing (Close, the session locking, the shell gone) ends the
        // dialog.
        if let Some(watch) = self.socket.as_ref().and_then(|s| s.try_clone().ok()) {
            let waker = ctl.waker();
            let spawned = std::thread::Builder::new()
                .name("sash-chooser-watch".into())
                .spawn(move || {
                    let mut watch = watch;
                    let mut byte = [0u8; 1];
                    // Nothing more is ever sent: any return is the end.
                    let _ = io::Read::read(&mut watch, &mut byte);
                    waker.wake(SOCKET_CLOSED);
                });
            if spawned.is_err() {
                ctl.quit();
            }
        }
    }

    // ---- State -------------------------------------------------------------------

    /// Recent is offered in Open only (there is no folder to save into).
    fn recent_on(&self) -> bool {
        self.ask.call == Call::Open
            && self.recent_file.is_some()
            && self.value("privacy.recent_files") != "off"
    }

    /// Only folders show and are chosen: folder mode, and SaveFiles.
    fn folders_only(&self) -> bool {
        self.ask.directory || self.ask.call == Call::SaveFiles
    }

    /// Whether New folder is offered: Save, SaveFiles and folder mode.
    fn offers_new_folder(&self) -> bool {
        self.ask.call != Call::Open || self.ask.directory
    }

    /// Asks for the place's items: the worker after `start`, else at once.
    fn load(&mut self) {
        self.generation += 1;
        if let Place::Recent = self.place
            && !self.recent_on()
        {
            self.place = Place::Folder(self.folder.clone());
        }
        match &self.reader {
            Some(reader) => {
                self.loading = true;
                let _ =
                    reader
                        .requests
                        .send((self.generation, self.place.clone(), self.show_hidden));
                self.rebuild();
            }
            None if self.read_now => {
                let fallback = Mime::default();
                let mime = self.mime_db.as_ref().unwrap_or(&fallback);
                let reply = read_place(
                    mime,
                    self.generation,
                    &self.place,
                    self.show_hidden,
                    self.recent_file.as_deref(),
                );
                self.listed(reply);
            }
            // `start` asks the worker.
            None => self.loading = true,
        }
    }

    /// A reply from the reader (an older generation is dropped).
    fn listed(&mut self, reply: Reply) {
        let Reply::Listed {
            generation,
            items,
            failed,
            ..
        } = reply
        else {
            return;
        };
        if generation != self.generation {
            return;
        }
        self.all = items;
        self.failed = failed;
        self.loading = false;
        self.reshow();
        if let Some(path) = self.pending_select.take()
            && let Some(i) =
                (0..self.shown.len()).find(|&i| self.item(i).is_some_and(|it| it.path == path))
        {
            self.selected = BTreeSet::from([i]);
            self.cursor = Some(i);
            self.anchor = Some(i);
            self.reveal();
        }
        self.rebuild();
    }

    fn drain_reader(&mut self) {
        let replies: Vec<Reply> = self
            .reader
            .as_ref()
            .map(|r| r.replies.try_iter().collect())
            .unwrap_or_default();
        for reply in replies {
            self.listed(reply);
        }
    }

    /// What shows of `all`: folders always (only folders in folder mode); files that the
    /// chosen filter lets through; all of it matching the search. Folders first in
    /// natural order (Recent keeps its newest-first order).
    fn reshow(&mut self) {
        let filter = self.filter.and_then(|i| self.offered.get(i));
        let mut shown: Vec<usize> = (0..self.all.len())
            .filter(|&i| {
                let item = &self.all[i];
                let folder = item.entry.kind == Kind::Folder;
                if self.folders_only() && !folder {
                    return false;
                }
                let through = folder
                    || filter.is_none_or(|f| {
                        filter::lets_through(f, item.entry.name.as_bytes(), &item.mime)
                    });
                through && listing::matches(&item.entry.name, &self.search)
            })
            .collect();
        if let Place::Folder(_) = self.place {
            shown.sort_by(|&a, &b| {
                let (a, b) = (&self.all[a].entry, &self.all[b].entry);
                (b.kind == Kind::Folder)
                    .cmp(&(a.kind == Kind::Folder))
                    .then_with(|| listing::natural(a.name.as_bytes(), b.name.as_bytes()))
            });
        }
        self.shown = shown;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.top = 0;
        self.go = Go::Jump;
        self.last_press = None;
    }

    fn item(&self, index: usize) -> Option<&Item> {
        self.shown.get(index).and_then(|&i| self.all.get(i))
    }

    /// The names shown (tests).
    pub fn names(&self) -> Vec<String> {
        (0..self.shown.len())
            .filter_map(|i| self.item(i))
            .map(|it| it.entry.name.to_string_lossy().into_owned())
            .collect()
    }

    /// Whether the folder is still being read.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// Goes to `place` (a new step in the history).
    pub fn go(&mut self, place: Place) {
        if place == self.place {
            return;
        }
        self.back.push(self.place.clone());
        if self.back.len() > HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
        self.enter(place);
    }

    fn enter(&mut self, place: Place) {
        if let Place::Folder(dir) = &place {
            self.folder = dir.clone();
        }
        self.place = place;
        self.close_path_field();
        self.new_folder = None;
        self.message = None;
        self.all.clear();
        self.shown.clear();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.top = 0;
        self.go = Go::Jump;
        self.load();
    }

    pub fn go_back(&mut self) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place.clone());
            self.enter(place);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place.clone());
            self.enter(place);
        }
    }

    pub fn go_up(&mut self) {
        let parent = match &self.place {
            Place::Folder(dir) => dir.parent().map(Path::to_path_buf),
            Place::Recent => None,
        };
        if let Some(parent) = parent {
            self.go(Place::Folder(parent));
        }
    }

    /// Shows or hides hidden files (read again).
    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.focus_after = Some(Target::Hidden);
        self.load();
    }

    pub fn set_grid(&mut self, grid: bool) {
        self.grid = grid;
        self.top = 0;
        self.go = Go::Jump;
        self.focus_after = Some(if grid { Target::Grid } else { Target::List });
        self.rebuild();
    }

    pub fn toggle_search(&mut self) {
        self.close_path_field();
        self.search_open = !self.search_open;
        if self.search_open {
            self.focus_after = Some(Target::SearchField);
        } else {
            self.search.clear();
            self.reshow();
            self.focus_after = Some(Target::Search);
        }
        self.rebuild();
    }

    /// Sets the search text (as typed in the field).
    pub fn set_search(&mut self, text: &str) {
        if text != self.search {
            self.search = text.to_owned();
            self.reshow();
            self.rebuild();
        }
    }

    /// Chooses filter `index` of those offered.
    pub fn choose_filter(&mut self, index: usize) {
        if index < self.offered.len() {
            self.filter = Some(index);
            self.reshow();
            self.focus_after = Some(Target::Filter);
            self.rebuild();
        }
    }

    // ---- The path field ------------------------------------------------------------

    fn path_shown(&self) -> String {
        let Place::Folder(dir) = &self.place else {
            return String::new();
        };
        if let Some(home) = &self.home
            && let Ok(rest) = dir.strip_prefix(home)
        {
            return if rest.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                format!("~/{}", rest.to_string_lossy())
            };
        }
        dir.to_string_lossy().into_owned()
    }

    /// The path bar becomes a field holding the current path, all selected (Ctrl+L).
    pub fn open_path_field(&mut self) {
        self.search_open = false;
        self.search.clear();
        self.path_open = true;
        self.path_typed = self.path_shown();
        self.focus_after = Some(Target::PathField);
        self.rebuild();
        if let Some(field) = self.path_field {
            self.ui.select_all_field(field);
        }
    }

    fn close_path_field(&mut self) {
        self.path_open = false;
        self.path_typed.clear();
        self.path_field = None;
    }

    /// Enter in the field: a folder is entered, a file's folder is entered with it
    /// chosen; else a message and the field stays.
    ///
    /// In Save a path to a file (there or not) in an existing folder fills both: the
    /// folder is entered and the last part becomes the name.
    pub fn commit_path(&mut self, typed: &str) {
        let Some(path) = path_bar::expand(typed, self.home.as_deref()) else {
            return self.path_failed(path_bar::NOT_A_PATH);
        };
        if self.ask.call == Call::Save
            && !std::fs::metadata(&path).is_ok_and(|m| m.is_dir())
            && let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && parent.is_dir()
        {
            let name = name.to_string_lossy().into_owned();
            self.close_path_field();
            let place = Place::Folder(parent.to_path_buf());
            if place != self.place {
                self.go(place);
            }
            self.focus_after = Some(Target::NameField);
            self.set_name(&name);
            return;
        }
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => {
                self.close_path_field();
                self.focus_after = Some(Target::PathBar);
                self.go(Place::Folder(path));
                self.rebuild();
            }
            Ok(_) => match path.parent() {
                Some(parent) => {
                    self.close_path_field();
                    self.focus_after = Some(Target::PathBar);
                    self.pending_select = Some(path.clone());
                    let place = Place::Folder(parent.to_path_buf());
                    if place == self.place {
                        self.load();
                    } else {
                        self.go(place);
                    }
                }
                None => self.path_failed(path_bar::NOT_THERE),
            },
            Err(_) => self.path_failed(path_bar::NOT_THERE),
        }
    }

    fn path_failed(&mut self, text: &'static str) {
        self.message = Some(text);
        self.focus_after = Some(Target::PathField);
        self.rebuild();
    }

    /// The path field's text (tests).
    pub fn path_text(&self) -> Option<String> {
        self.path_field
            .and_then(|f| self.ui.field_text(f))
            .map(str::to_owned)
    }

    /// The footer's message (tests).
    pub fn message(&self) -> Option<&'static str> {
        self.message
    }

    // ---- Choosing ------------------------------------------------------------------

    /// What the accept button gives: the chosen files (folders in folder mode; there
    /// with nothing chosen, the shown folder). In Open several only when `multiple`.
    pub fn chosen(&self) -> Vec<PathBuf> {
        let picked: Vec<&Item> = self.selected.iter().filter_map(|&i| self.item(i)).collect();
        let mut out: Vec<PathBuf> = if self.folders_only() {
            let folders: Vec<PathBuf> = picked
                .iter()
                .filter(|it| it.entry.kind == Kind::Folder)
                .map(|it| it.path.clone())
                .collect();
            if folders.is_empty() {
                match &self.place {
                    Place::Folder(dir) => vec![dir.clone()],
                    Place::Recent => Vec::new(),
                }
            } else {
                folders
            }
        } else {
            picked
                .iter()
                .filter(|it| it.entry.kind == Kind::File)
                .map(|it| it.path.clone())
                .collect()
        };
        if !self.ask.multiple || self.ask.call != Call::Open {
            out.truncate(1);
        }
        out.truncate(wire::MAX_URIS);
        out
    }

    /// The one folder chosen in Open (the accept button then goes into it).
    fn folder_to_enter(&self) -> Option<PathBuf> {
        if self.folders_only() || self.selected.len() != 1 {
            return None;
        }
        self.selected
            .first()
            .and_then(|&i| self.item(i))
            .filter(|it| it.entry.kind == Kind::Folder)
            .map(|it| it.path.clone())
    }

    fn can_accept(&self) -> bool {
        match self.ask.call {
            Call::Open => !self.chosen().is_empty() || self.folder_to_enter().is_some(),
            // A name that cannot be used says why when Save is pressed.
            Call::Save => {
                matches!(self.place, Place::Folder(_))
                    && (!self.name_typed.is_empty() || self.folder_to_enter().is_some())
            }
            Call::SaveFiles => matches!(self.place, Place::Folder(_)),
        }
    }

    /// Opens item `index`: a folder is entered; a file is chosen.
    pub fn open(&mut self, index: usize, ctl: Option<&mut Ctl>) {
        let Some(item) = self.item(index).cloned() else {
            return;
        };
        match item.entry.kind {
            Kind::Folder => self.go(Place::Folder(item.path)),
            Kind::File if self.ask.call == Call::Save => {
                self.selected = BTreeSet::from([index]);
                self.take_name_of(index);
                self.accept(ctl);
            }
            Kind::File if !self.folders_only() => {
                self.selected = BTreeSet::from([index]);
                self.accept(ctl);
            }
            _ => {}
        }
    }

    pub fn accept(&mut self, ctl: Option<&mut Ctl>) {
        match self.ask.call {
            Call::Open => self.accept_open(ctl),
            Call::Save => self.accept_save(ctl),
            Call::SaveFiles => self.accept_save_files(ctl),
        }
    }

    /// The chosen filter and the choices' values, as an answer gives them.
    fn answer_with(&self, uris: Vec<String>) -> Answer {
        let current_filter = self.filter.and_then(|i| self.offered.get(i)).cloned();
        let choices = self
            .ask
            .choices
            .iter()
            .zip(&self.choice_values)
            .map(|(c, v)| (c.id.clone(), v.clone()))
            .collect();
        Answer::Chosen {
            uris,
            current_filter,
            choices,
        }
    }

    fn accept_open(&mut self, ctl: Option<&mut Ctl>) {
        if self.chosen().is_empty()
            && let Some(dir) = self.folder_to_enter()
        {
            self.go(Place::Folder(dir));
            return;
        }
        let paths = self.chosen();
        if paths.is_empty() {
            return;
        }
        let uris = paths.iter().map(|p| crate::uri::to_uri(p)).collect();
        let answer = self.answer_with(uris);
        self.finish(answer, ctl);
    }

    // ---- Save ----------------------------------------------------------------------

    /// Save's name (what the field holds).
    pub fn name(&self) -> String {
        self.name_field
            .and_then(|f| self.ui.field_text(f))
            .map_or_else(|| self.name_typed.clone(), str::to_owned)
    }

    /// The name field's selection (tests).
    pub fn name_edit(&self) -> FieldEdit {
        self.name_field
            .and_then(|f| self.ui.field_edit(f))
            .unwrap_or(self.name_edit)
    }

    /// Puts `name` in the name field with the part before its extension selected.
    pub fn set_name(&mut self, name: &str) {
        self.name_typed = name.to_owned();
        let stem = save::stem_len(name);
        self.name_edit = FieldEdit {
            all_selected: !name.is_empty() && stem == name.len(),
            selected_prefix: Some(stem).filter(|&n| n > 0 && n < name.len()),
            caret: None,
        };
        self.message = None;
        // The old field's text is not read back over the new name.
        self.name_field = None;
        self.rebuild();
    }

    /// A file chosen in Save gives the name field its name.
    fn take_name_of(&mut self, index: usize) {
        if let Some(item) = self.item(index)
            && item.entry.kind == Kind::File
        {
            let name = item.entry.name.to_string_lossy().into_owned();
            self.set_name(&name);
        }
    }

    /// Whether "Replace <name>?" shows (tests).
    pub fn asks_to_replace(&self) -> bool {
        self.replace.is_some()
    }

    fn save_failed(&mut self, text: &'static str) {
        self.message = Some(text);
        self.focus_after = Some(Target::NameField);
        self.rebuild();
    }

    /// Save: the typed name in the shown folder, after its checks; an existing file asks
    /// first, an existing folder is refused. With no name and one folder chosen, the
    /// folder is entered.
    fn accept_save(&mut self, ctl: Option<&mut Ctl>) {
        let name = self.name();
        self.name_typed = name.clone();
        if name.is_empty()
            && let Some(dir) = self.folder_to_enter()
        {
            self.go(Place::Folder(dir));
            return;
        }
        let Place::Folder(dir) = self.place.clone() else {
            return;
        };
        if let Err(problem) = save::check_name(name.as_bytes()) {
            return self.save_failed(problem.text());
        }
        let target = dir.join(&name);
        // A folder (or a link to one) is refused; anything else there (a file, a link,
        // a broken link) asks first.
        if std::fs::metadata(&target).is_ok_and(|m| m.is_dir()) {
            return self.save_failed(FOLDER_HAS_NAME);
        }
        match std::fs::symlink_metadata(&target) {
            Ok(_) => {
                self.replace = Some(name);
                self.focus_after = Some(Target::ReplaceCancel);
                self.rebuild();
            }
            Err(_) => self.save_to(&target, ctl),
        }
    }

    fn save_to(&mut self, target: &Path, ctl: Option<&mut Ctl>) {
        let answer = self.answer_with(vec![crate::uri::to_uri(target)]);
        if wire::encode_answer(&answer).is_err() {
            return self.save_failed(TOO_LONG_TO_ANSWER);
        }
        self.finish(answer, ctl);
    }

    /// "Replace <name>?": Replace answers with the file; Cancel goes back to the name.
    pub fn answer_replace(&mut self, replace: bool, ctl: Option<&mut Ctl>) {
        let Some(name) = self.replace.take() else {
            return;
        };
        if replace && let Place::Folder(dir) = self.place.clone() {
            self.save_to(&dir.join(name), ctl);
        } else {
            self.focus_after = Some(Target::NameField);
            self.rebuild();
        }
    }

    /// SaveFiles: the chosen folder (else the shown one) with each name, a taken one
    /// made unique.
    fn accept_save_files(&mut self, ctl: Option<&mut Ctl>) {
        let Some(dir) = self.chosen().into_iter().next() else {
            return;
        };
        if self.ask.files.iter().any(|n| save::check_name(n).is_err()) {
            // The shell refuses such a request; never answered here either.
            return self.cancel(ctl);
        }
        let taken = |name: &[u8]| {
            std::fs::symlink_metadata(dir.join(std::ffi::OsStr::from_bytes(name))).is_ok()
        };
        let Some(names) = save::unique_names(&self.ask.files, taken) else {
            self.message = Some(NO_FREE_NAME);
            self.rebuild();
            return;
        };
        let uris = names
            .iter()
            .map(|n| crate::uri::to_uri(&dir.join(std::ffi::OsStr::from_bytes(n))))
            .collect();
        let answer = self.answer_with(uris);
        if wire::encode_answer(&answer).is_err() {
            self.message = Some(TOO_LONG_TO_ANSWER);
            self.rebuild();
            return;
        }
        self.finish(answer, ctl);
    }

    // ---- New folder ----------------------------------------------------------------

    /// New folder: a row at the top of the folder with a free name to type.
    pub fn start_new_folder(&mut self) {
        let Place::Folder(dir) = &self.place else {
            return;
        };
        if !self.offers_new_folder() {
            return;
        }
        let name = crate::ops::free_path(dir, std::ffi::OsStr::new(NEW_FOLDER), true)
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| NEW_FOLDER.to_owned());
        self.new_folder = Some(name);
        self.new_folder_edit = FieldEdit {
            all_selected: true,
            ..FieldEdit::default()
        };
        self.message = None;
        self.focus_after = Some(Target::NewFolderField);
        self.rebuild();
    }

    /// Whether the new folder's row shows (tests).
    pub fn new_folder_open(&self) -> bool {
        self.new_folder.is_some()
    }

    /// Escape in the row: no folder is made.
    pub fn cancel_new_folder(&mut self) {
        if self.new_folder.take().is_some() {
            self.message = None;
            self.focus_after = Some(Target::NewFolder);
            self.rebuild();
        }
    }

    /// Enter in the row: the folder is made in the shown folder (a failure says why and
    /// the row stays), then entered (Save, SaveFiles) or chosen (folder mode).
    pub fn commit_new_folder(&mut self, typed: &str) {
        let Place::Folder(dir) = self.place.clone() else {
            return;
        };
        self.new_folder = Some(typed.to_owned());
        let fail = |app: &mut Self, text: &'static str| {
            app.message = Some(text);
            app.focus_after = Some(Target::NewFolderField);
            app.rebuild();
        };
        if let Err(problem) = save::check_name(typed.as_bytes()) {
            return fail(self, problem.text());
        }
        let path = dir.join(typed);
        if let Err(e) = std::fs::create_dir(&path) {
            return fail(self, crate::ops::Error::from(e).text());
        }
        self.new_folder = None;
        self.message = None;
        if self.ask.call == Call::Open {
            self.pending_select = Some(path);
            self.focus_after = Some(Target::NewFolder);
            self.load();
        } else {
            self.go(Place::Folder(path));
        }
    }

    pub fn cancel(&mut self, ctl: Option<&mut Ctl>) {
        self.finish(Answer::Cancelled, ctl);
    }

    /// Sends the answer (once) and ends the dialog.
    fn finish(&mut self, answer: Answer, ctl: Option<&mut Ctl>) {
        if self.answered.is_some() {
            return;
        }
        if let Some(socket) = &mut self.socket {
            // A URI the wire refuses (a path too long): nothing is sent; the shell
            // sees the end and answers "other".
            if let Ok(framed) = wire::encode_answer(&answer) {
                let _ = wire::write_message(socket, &framed);
            }
        }
        self.answered = Some(answer);
        if let Some(ctl) = ctl {
            ctl.quit();
        }
    }

    /// A press on item `index` at `now` with the held modifiers (Ctrl and Shift choose
    /// more only when the app allows several).
    pub fn press_item(&mut self, index: usize, now: Duration, ctl: Option<&mut Ctl>) {
        let double = self.last_press.is_some_and(|(i, at)| {
            i == index && now.saturating_sub(at) <= crate::app::DOUBLE_CLICK
        });
        if double {
            self.last_press = None;
            self.selected = BTreeSet::from([index]);
            self.cursor = Some(index);
            self.open(index, ctl);
            return;
        }
        self.last_press = Some((index, now));
        let several = self.ask.multiple;
        if several && self.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(index);
            if !self.modifiers.ctrl {
                self.selected.clear();
            }
            self.selected.extend(anchor.min(index)..=anchor.max(index));
            self.anchor = Some(anchor);
        } else if several && self.modifiers.ctrl {
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
            self.anchor = Some(index);
        } else {
            self.selected = BTreeSet::from([index]);
            self.anchor = Some(index);
        }
        if self.ask.call == Call::Save {
            self.take_name_of(index);
        }
        self.cursor = Some(index);
        self.focus_after = Some(Target::Item(index));
        self.rebuild();
    }

    /// Moves the keyboard's item to `to`: Shift extends the choice from the anchor
    /// (several allowed), else only `to` is chosen.
    fn move_cursor(&mut self, to: usize) {
        if self.shown.is_empty() {
            return;
        }
        let to = to.min(self.shown.len() - 1);
        if self.ask.multiple && self.modifiers.shift {
            let anchor = self.anchor.or(self.cursor).unwrap_or(to);
            self.selected = (anchor.min(to)..=anchor.max(to)).collect();
            self.anchor = Some(anchor);
        } else {
            self.selected = BTreeSet::from([to]);
            self.anchor = Some(to);
        }
        self.cursor = Some(to);
        self.reveal();
        self.go = Go::Glide;
        self.focus_after = Some(Target::Item(to));
        self.rebuild();
    }

    pub fn select_all(&mut self) {
        if self.ask.multiple {
            self.selected = (0..self.shown.len()).collect();
            self.rebuild();
        }
    }

    /// The keyboard's move for an arrow, Home, End or a page key.
    fn step(&self, key: Key) -> Option<usize> {
        let n = self.shown.len();
        if n == 0 {
            return None;
        }
        // Nothing chosen yet: End takes the last, every other key the first.
        let Some(at) = self.cursor else {
            return Some(if key == Key::End { n - 1 } else { 0 });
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
            Key::Left if self.grid => at.saturating_sub(1),
            Key::Right if self.grid => (at + 1).min(n - 1),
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

    // ---- Layout --------------------------------------------------------------------

    fn footer_height(&self) -> i32 {
        let rows = 1 + i32::from(!self.ask.choices.is_empty()) + i32::from(self.footer_split());
        rows * FOOTER
    }

    /// Whether the footer takes two rows: Save's name and filter on the first, the
    /// buttons on the second (a dialog narrower than one row needs). Open's and
    /// SaveFiles' footers fit one row from the minimum width up.
    fn footer_split(&self) -> bool {
        self.ask.call == Call::Save && self.size.0 < FOOTER_ONE_ROW
    }

    fn content_size(&self) -> (i32, i32) {
        let w = self.size.0 - self.side_width();
        let h = self.size.1 - TOOLBAR - 1 - 1 - self.footer_height();
        (w.max(1), h.max(1))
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

    /// Whether a press at (x, y) lands on the folder beside the sidebar shown over it
    /// (between the toolbar and the footer, right of the sidebar).
    fn beside_over(&self, x: f64, y: f64) -> bool {
        let bottom = self.size.1 - 1 - self.footer_height();
        x >= f64::from(SIDEBAR + 1) && y >= f64::from(TOOLBAR + 1) && y < f64::from(bottom)
    }

    /// The sidebar's toggle button and Ctrl+B: hides or shows it, or in a narrow dialog
    /// shows it over the folder (the focus on the shown place's row, else Home's).
    pub fn toggle_sidebar(&mut self) {
        let in_sidebar = self.sidebar.shown()
            && matches!(
                self.ui.focused().and_then(|f| self.target_of(f)),
                Some(Target::Go(_))
            );
        self.sidebar.toggle();
        self.focus_after = if self.sidebar.mode() == SidebarMode::Over {
            Some(Target::Go(self.place.clone()))
        } else if in_sidebar && !self.sidebar.shown() {
            Some(Target::Sidebar)
        } else {
            None
        };
        self.rebuild();
        if self.sidebar.mode() == SidebarMode::Over
            && self
                .ui
                .focused()
                .and_then(|f| self.target_of(f))
                .is_none_or(|t| !matches!(t, Target::Go(_)))
        {
            let first = self
                .targets
                .iter()
                .find(|(_, t)| matches!(t, Target::Go(_)))
                .map(|(n, _)| *n);
            self.ui.set_focus(first);
        }
    }

    fn columns(&self) -> (usize, i32) {
        let inner = (self.content_size().0 - 2 * 13).max(1);
        let cols = ((inner + GAP) / (CELL_MIN + GAP)).max(1);
        let width = (inner - GAP * (cols - 1)) / cols;
        (cols as usize, width.max(1))
    }

    fn cell_height(&self) -> i32 {
        let (top, _, bottom) = CELL_PADDING;
        top + CELL_ICON + GAP + 2 * NAME_LINE + GAP + NAME_LINE + bottom
    }

    fn lines(&self) -> Vec<Line> {
        let n = self.shown.len();
        if !self.grid {
            return (0..n).map(Line::Row).collect();
        }
        let folders = (0..n)
            .take_while(|&i| self.item(i).is_some_and(|it| it.entry.kind == Kind::Folder))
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

    /// The room over the first line that scrolls away with it: the lines go under the bar
    /// (a new folder's row stays above them, with its own).
    fn room_above(&self) -> i32 {
        if self.new_folder.is_some() { 0 } else { GAP }
    }

    /// Line `i`'s height, the first one's with the room above it.
    fn height_of(&self, lines: &[Line], i: usize) -> i32 {
        self.line_height(lines[i]) + if i == 0 { self.room_above() } else { 0 }
    }

    /// The height the lines are drawn in, and how much of it the last one keeps to.
    fn drawn_height(&self) -> i32 {
        let row = if self.new_folder.is_some() {
            GAP + ROW + GAP
        } else {
            0
        };
        self.content_size().1 - row
    }

    fn available(&self) -> i32 {
        self.drawn_height() - GAP
    }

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
        n.max(1)
    }

    fn line_of(&self, lines: &[Line], index: usize) -> Option<usize> {
        lines.iter().position(|l| match *l {
            Line::Cells { start, end } => (start..end).contains(&index),
            Line::Row(i) => i == index,
            Line::Heading { .. } => false,
        })
    }

    fn clamp_top(&mut self) {
        self.top = self.top.min(self.last_top(&self.lines()));
    }

    /// The last line that can be at the top.
    fn last_top(&self, lines: &[Line]) -> usize {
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

    fn reveal(&mut self) {
        let Some(cursor) = self.cursor else {
            return;
        };
        let lines = self.lines();
        let Some(line) = self.line_of(&lines, cursor) else {
            return;
        };
        if line < self.top {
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

    /// As far as a page in any other app goes, not by the rows (as Files).
    pub fn scroll(&mut self, dy: i32) {
        self.ui.scroll_rows(ITEMS, dy);
        self.settle_rows();
    }

    /// `top` follows what scrolled; the lines that came to show are built, the ones
    /// behind a glide that is over go.
    fn settle_rows(&mut self) {
        if let Some(top) = self.ui.row_at_top(ITEMS) {
            self.top = top;
        }
        if self.ui.rows_stale(ITEMS) {
            self.rebuild();
            self.ui.point_again();
        }
    }

    pub fn set_size(&mut self, size: (i32, i32)) {
        self.size = size;
        self.ui.resize(size.0, size.1);
        self.clamp_top();
        self.rebuild();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        self.rebuild();
    }

    fn symbol(&self, symbol: Symbol) -> Rc<dyn sash_ui::IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    fn target_of(&self, node: NodeId) -> Option<Target> {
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

    pub fn rebuild(&mut self) {
        let focused = self.ui.focused().and_then(|f| self.target_of(f));
        // What is typed in a field survives the build.
        if let Some(f) = self.path_field {
            self.path_typed = self.ui.field_text(f).unwrap_or_default().to_owned();
        }
        if let Some(f) = self.name_field {
            self.name_typed = self.ui.field_text(f).unwrap_or_default().to_owned();
            self.name_edit = self.ui.field_edit(f).unwrap_or_default();
        }
        if let Some(f) = self.new_folder_field
            && self.new_folder.is_some()
        {
            self.new_folder = self.ui.field_text(f).map(str::to_owned);
            self.new_folder_edit = self.ui.field_edit(f).unwrap_or_default();
        }
        self.ui.begin_batch();
        self.rebuild_now();
        self.ui.end_batch();
        // The layer after the layout (a menu needs its picker's place).
        self.ui.begin_batch();
        self.build_layer();
        self.ui.end_batch();
        let wanted = self.focus_after.take();
        if self.replace.is_some() {
            // The question holds the keyboard (Cancel first: the safe answer).
            let in_question = [Target::ReplaceCancel, Target::ReplaceConfirm]
                .iter()
                .filter_map(|t| self.node_of(t))
                .any(|n| self.ui.focused() == Some(n));
            if !in_question || wanted.is_some() {
                let t =
                    wanted.filter(|t| matches!(t, Target::ReplaceCancel | Target::ReplaceConfirm));
                let node = self.node_of(&t.unwrap_or(Target::ReplaceCancel));
                self.ui.set_focus(node);
            }
            return;
        }
        if let Some(open) = self.open {
            let in_menu = self
                .ui
                .focused()
                .is_some_and(|f| self.menu_rows.contains(&f));
            if !in_menu {
                let chosen = match open {
                    Open::Filter => self.filter.unwrap_or(0),
                    Open::Choice(c) => self.choice_index(c).unwrap_or(0),
                };
                let row = self
                    .menu_rows
                    .get(chosen)
                    .or(self.menu_rows.first())
                    .copied();
                self.ui.set_focus(row);
            }
            return;
        }
        if let Some(t) = wanted.or(focused) {
            let node = self.node_of(&t).filter(|n| !self.ui.tree().is_disabled(*n));
            self.ui.set_focus(node);
        }
    }

    fn rebuild_now(&mut self) {
        self.targets.clear();
        self.menu_rows.clear();
        self.search_field = None;
        self.path_field = None;
        self.name_field = None;
        self.new_folder_field = None;
        for root in [self.main, self.layer] {
            let children = self
                .ui
                .tree()
                .get(root)
                .map(|n| n.children().to_vec())
                .unwrap_or_default();
            for c in children {
                self.ui.remove(c);
            }
        }
        let main = self.main;
        self.sidebar
            .set_fits(Sidebar::fits(self.size.0, SIDEBAR + 1, PAGE_MIN));
        self.build_toolbar(main);
        self.ui.add(main, hairline());
        // The body, and the sidebar over it when a narrow dialog shows it there.
        let area = self.ui.add(
            main,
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
        self.ui.add(main, hairline());
        if !self.ask.choices.is_empty() {
            self.build_choices(main);
        }
        self.build_footer(main);
        self.ui
            .set_inert(self.main, self.open.is_some() || self.replace.is_some());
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
        let level = if enabled {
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

    fn build_toolbar(&mut self, parent: NodeId) {
        let bar = self.ui.add(
            parent,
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
        let (back, forward) = (!self.back.is_empty(), !self.forward.is_empty());
        self.tool_button(bar, Symbol::Back, "Back", Target::Back, false, back);
        self.tool_button(
            bar,
            Symbol::Forward,
            "Forward",
            Target::Forward,
            false,
            forward,
        );
        let up = matches!(&self.place, Place::Folder(d) if d.parent().is_some());
        self.tool_button(bar, Symbol::ArrowUp, "Parent folder", Target::Up, false, up);
        if self.offers_new_folder() {
            let here = matches!(self.place, Place::Folder(_));
            self.tool_button(
                bar,
                Symbol::Plus,
                NEW_FOLDER,
                Target::NewFolder,
                false,
                here,
            );
        }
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
            let field = self.ui.add(
                bar,
                Node::text_field(path_bar::PATH_NAME, None)
                    .small()
                    .limit(path_bar::PATH_CHARS),
            );
            let text = self.path_typed.clone();
            self.ui.set_field_text(field, &text);
            self.path_field = Some(field);
            self.targets.push((field, Target::PathField));
        } else {
            self.build_path(bar);
        }
        let search = self.search_open;
        self.tool_button(bar, Symbol::Search, "Search", Target::Search, search, true);
        let hidden = self.show_hidden;
        self.tool_button(
            bar,
            Symbol::Eye,
            "Show hidden files",
            Target::Hidden,
            hidden,
            true,
        );
        let grid = self.grid;
        self.tool_button(bar, Symbol::List, "List view", Target::List, !grid, true);
        self.tool_button(bar, Symbol::Apps, "Grid view", Target::Grid, grid, true);
    }

    /// The crumbs of the current place (label, the folder it opens; None for the
    /// current one), as Files' path bar.
    fn crumbs(&self) -> Vec<(sash_ui::Text, Option<PathBuf>)> {
        let dir = match &self.place {
            Place::Recent => return vec![("Recent".into(), None)],
            Place::Folder(dir) => dir,
        };
        let (root_label, root, rest): (&'static str, PathBuf, &Path) = match &self.home {
            Some(home) if dir.starts_with(home) => {
                ("Home", home.clone(), dir.strip_prefix(home).unwrap_or(dir))
            }
            _ => (
                "System",
                PathBuf::from("/"),
                dir.strip_prefix("/").unwrap_or(dir),
            ),
        };
        let mut out: Vec<(sash_ui::Text, Option<PathBuf>)> =
            vec![(root_label.into(), Some(root.clone()))];
        let mut at = root;
        for part in rest.iter() {
            at = at.join(part);
            out.push((ClientText::new(part.as_bytes()).into(), Some(at.clone())));
        }
        if let Some(last) = out.last_mut() {
            last.1 = None;
        }
        if out.len() > CRUMBS_SHOWN + 1 {
            let cut = out.len() - (CRUMBS_SHOWN + 1);
            let to = out[cut]
                .1
                .clone()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            out.drain(..cut);
            out.insert(0, ("…".into(), to));
        }
        out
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
                        .icon_size(SMALL_GLYPH)
                        .level(TextLevel::Tertiary),
                );
            }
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
                    let style = if i + 1 == n {
                        TextStyle::HEADER
                    } else {
                        TextStyle::SMALL
                    };
                    self.ui.add(path, Node::label(label).text_style(style));
                }
            }
        }
    }

    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: impl Into<sash_ui::Text>,
        place: Place,
    ) {
        let label: sash_ui::Text = label.into();
        let selected = self.place == place;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(label.clone())
            .checked(selected);
        if selected {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.ui.add(parent, row);
        let level = if selected {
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
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        self.targets.push((id, Target::Go(place)));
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
                // Scrolls when the dialog is too short.
                .scrolls("chooser.sidebar")
                .named("Places")
                .group(),
        );
        self.side_header(side, "Favourites", 8);
        if let Some(home) = self.home.clone() {
            self.side_row(side, Symbol::Home, "Home", Place::Folder(home));
        }
        let standard: Vec<(PathBuf, Symbol, &'static str)> = self
            .home
            .as_deref()
            .map(|h| {
                let text = crate::places::user_dirs_text(h);
                let symbols = [Symbol::FileText, Symbol::Download, Symbol::Photo];
                crate::places::FAVOURITES
                    .iter()
                    .zip(symbols)
                    .filter_map(|((key, default), symbol)| {
                        crate::places::user_dir(text.as_deref(), h, key, default)
                            .map(|p| (p, symbol, *default))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (path, label) in self.favourites.clone() {
            let known = standard.iter().find(|(p, ..)| *p == path);
            let text: sash_ui::Text = match (label, known) {
                (Some(l), _) => ClientText::new(l.as_bytes()).into(),
                (None, Some((_, _, name))) => (*name).into(),
                (None, None) => match path.file_name() {
                    Some(n) => ClientText::new(n.as_bytes()).into(),
                    None => "/".into(),
                },
            };
            let symbol = known.map_or(Symbol::Folder, |k| k.1);
            self.side_row(side, symbol, text, Place::Folder(path));
        }
        if self.recent_on() {
            self.side_row(side, Symbol::Clock, "Recent", Place::Recent);
        }
        self.side_header(side, "Devices", 16);
        self.side_row(
            side,
            Symbol::Drive,
            "System",
            Place::Folder(PathBuf::from("/")),
        );
        for drive in self.drives.clone() {
            let name: sash_ui::Text = match drive.path.file_name() {
                Some(n) => ClientText::new(n.as_bytes()).into(),
                None => "/".into(),
            };
            self.side_row(side, Symbol::Removable, name, Place::Folder(drive.path));
        }
    }

    fn build_content(&mut self, body: NodeId) {
        let grid = self.grid;
        let content = self.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0)
                .padding({
                    let side = if grid { 13 } else { 8 };
                    insets(GAP - self.room_above(), side, 0, side)
                }),
        );
        if let Some(name) = self.new_folder.clone() {
            self.new_folder_row(content, &name);
        }
        let empty = if self.failed {
            Some("This folder cannot be opened")
        } else if self.loading && self.shown.is_empty() {
            Some("Loading")
        } else if self.shown.is_empty() {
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
                .scrolls(ITEMS)
                .named("Folder contents")
                .group(),
        );
        let lines = self.lines();
        // Every line that shows at all, the first and the last one cut by the edges.
        let heights: Vec<i32> = (0..lines.len())
            .map(|i| self.height_of(&lines, i))
            .collect();
        let last = self.last_top(&lines);
        let view = self.drawn_height();
        let (shown, before) = self.ui.place_rows(
            ITEMS,
            heights.into_iter(),
            last,
            view,
            self.top,
            std::mem::take(&mut self.go),
        );
        self.ui
            .add(items, super::app::space(before.max(self.room_above())));
        for &line in &lines[shown] {
            match line {
                Line::Heading { folders, count } => self.heading(items, folders, count),
                Line::Cells { start, end } => self.cells(items, start, end),
                Line::Row(i) => self.row(items, i),
            }
        }
    }

    /// The new folder's row: the folder symbol and its name to type (as a list row).
    fn new_folder_row(&mut self, parent: NodeId, name: &str) {
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW + GAP))
                .padding(insets(0, 13, GAP, 13))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::icon(self.symbol(Symbol::Folder)).icon_size(LIST_ICON),
        );
        let field = self.ui.add(
            row,
            Node::text_field("New folder name", None)
                .small()
                .limit(wire::MAX_NAME)
                .width(Size::Fixed(NAME_WIDTH)),
        );
        self.ui.set_field_text(field, name);
        self.ui.set_field_edit(field, self.new_folder_edit);
        self.new_folder_field = Some(field);
        self.targets.push((field, Target::NewFolderField));
    }

    fn heading(&mut self, parent: NodeId, folders: bool, count: usize) {
        let h = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(HEADING))
                .padding(insets(13, 8, 5, 8))
                .spacing(GAP)
                .align(Align::Center),
        );
        self.ui.add(
            h,
            Node::label(if folders { "Folders" } else { "Files" }).text_style(TextStyle::HEADER),
        );
        self.ui.add(
            h,
            Node::label(count.to_string())
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Tertiary),
        );
    }

    fn icon_of(&self, item: &Item) -> Rc<dyn sash_ui::IconSource> {
        crate::app::type_icon(
            &self.loader,
            self.mime_db.as_ref(),
            item.entry.kind == Kind::Folder,
            &item.mime,
        )
    }

    fn detail(&self, item: &Item) -> String {
        match item.entry.kind {
            Kind::Folder => match item.count {
                Some(n) if n > crate::io::COUNT_CAP => format!("{}+ items", crate::io::COUNT_CAP),
                Some(n) => crate::format::items(n),
                None => String::new(),
            },
            Kind::File => crate::format::size(item.entry.size),
            Kind::Other => String::new(),
        }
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
        for index in start..end {
            let Some(item) = self.item(index).cloned() else {
                continue;
            };
            let name = ClientText::new(item.entry.name.as_bytes());
            let selected = self.selected.contains(&index);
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
            let icon = self.icon_of(&item);
            self.ui.add(id, Node::icon(icon).icon_size(CELL_ICON));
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

    fn row(&mut self, parent: NodeId, index: usize) {
        let Some(item) = self.item(index).cloned() else {
            return;
        };
        let name = ClientText::new(item.entry.name.as_bytes());
        let selected = self.selected.contains(&index);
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
        let icon = self.icon_of(&item);
        self.ui.add(id, Node::icon(icon).icon_size(LIST_ICON));
        self.ui.add(
            id,
            Node::label(name)
                .text_style(TextStyle::LABEL)
                .width(Size::Flex(1)),
        );
        let year = sash_ui::clock::now().map_or(0, |n| n.year);
        self.ui.add(
            id,
            Node::label(crate::format::date(item.entry.modified, year))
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

    /// The app's choices: a checkbox for a boolean one, a label and a picker else.
    fn build_choices(&mut self, parent: NodeId) {
        let bar = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(FOOTER))
                .padding(insets(0, 21, 0, 21))
                .spacing(21)
                .align(Align::Center)
                .named("Options")
                .group(),
        );
        for c in 0..self.ask.choices.len() {
            let choice = self.ask.choices[c].clone();
            let label: sash_ui::Text = ClientText::from(choice.label.as_str()).into();
            if choice.options.is_empty() {
                let on = self.choice_values[c] == "true";
                let id = controls::add_checkbox(&mut self.ui, bar, label, on, &self.loader);
                self.targets.push((id, Target::Choice(c)));
            } else {
                let group = self
                    .ui
                    .add(bar, Node::row().spacing(GAP).align(Align::Center));
                self.ui.add(
                    group,
                    Node::label(label.clone()).text_style(TextStyle::LABEL),
                );
                let value: sash_ui::Text = match self.choice_index(c) {
                    Some(i) => ClientText::from(choice.options[i].1.as_str()).into(),
                    None => "".into(),
                };
                let id = controls::add_dropdown(
                    &mut self.ui,
                    group,
                    Dropdown {
                        name: label,
                        value,
                        icon: None,
                        width: CHOICE_WIDTH,
                        open: self.open == Some(Open::Choice(c)),
                        bare: false,
                    },
                    &self.loader,
                );
                self.targets.push((id, Target::Choice(c)));
            }
        }
    }

    fn choice_index(&self, c: usize) -> Option<usize> {
        let choice = self.ask.choices.get(c)?;
        let value = self.choice_values.get(c)?;
        choice.options.iter().position(|(id, _)| id == value)
    }

    fn build_footer(&mut self, parent: NodeId) {
        let bar = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(FOOTER))
                .padding(insets(0, 21, 0, 21))
                .spacing(GAP)
                .align(Align::Center),
        );
        let split = self.footer_split();
        if self.ask.call == Call::Save {
            self.ui
                .add(bar, Node::label("Name").text_style(TextStyle::LABEL));
            let field = self.ui.add(
                bar,
                Node::text_field("Name", None)
                    .small()
                    .limit(wire::MAX_NAME)
                    .width(if split {
                        Size::Flex(1)
                    } else {
                        Size::Fixed(NAME_WIDTH)
                    }),
            );
            let name = self.name_typed.clone();
            self.ui.set_field_text(field, &name);
            self.ui.set_field_edit(field, self.name_edit);
            self.name_field = Some(field);
            self.targets.push((field, Target::NameField));
        }
        if self.ask.call == Call::SaveFiles {
            let n = self.ask.files.len();
            let text = if n == 1 {
                "1 file to save".to_owned()
            } else {
                format!("{n} files to save")
            };
            self.ui
                .add(bar, Node::label(text).level(TextLevel::Secondary));
        }
        if let Some(chosen) = self.filter {
            let value: sash_ui::Text = ClientText::from(self.offered[chosen].name.as_str()).into();
            let id = controls::add_dropdown(
                &mut self.ui,
                bar,
                Dropdown {
                    name: "File type".into(),
                    value,
                    icon: None,
                    width: FILTER_WIDTH,
                    open: self.open == Some(Open::Filter),
                    bare: false,
                },
                &self.loader,
            );
            self.targets.push((id, Target::Filter));
        }
        // Narrow: the buttons (and a message) on a row of their own.
        let bar = if split {
            self.ui.add(
                parent,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(FOOTER))
                    .padding(insets(0, 21, 0, 21))
                    .spacing(GAP)
                    .align(Align::Center),
            )
        } else {
            bar
        };
        if let Some(text) = self.message {
            self.ui
                .add(bar, Node::label(text).level(TextLevel::Secondary));
        }
        self.ui.add(bar, Node::spacer());
        let cancel = self.ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 13, 0, 13))
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable("Cancel"),
        );
        self.ui
            .add(cancel, Node::label("Cancel").text_style(TextStyle::LABEL));
        self.targets.push((cancel, Target::Cancel));
        let label: sash_ui::Text = match &self.ask.accept_label {
            Some(l) if !l.is_empty() => ClientText::from(l.as_str()).into(),
            _ if self.ask.call != Call::Open => "Save".into(),
            _ if self.ask.directory => "Select".into(),
            _ => "Open".into(),
        };
        let accept = self.ui.add(
            bar,
            Node::button(label)
                .accent()
                .height(Size::Fixed(BUTTON))
                .disabled(!self.can_accept()),
        );
        self.targets.push((accept, Target::Accept));
    }

    /// The open picker's menu over the window.
    fn build_layer(&mut self) {
        if let Some(name) = self.replace.clone() {
            // The only question the dialog asks (docs/design.md, "FILE DIALOG", C3).
            let layer = self.layer;
            let d = controls::add_dialog(
                &mut self.ui,
                layer,
                sash_ui::Text::Client(
                    ClientText::from(name.as_str())
                        .prefixed("Replace")
                        .suffixed("?"),
                ),
                Some(REPLACE_MESSAGE.into()),
            );
            let (cancel, replace) = controls::add_dialog_buttons(
                &mut self.ui,
                &d,
                "Cancel",
                "Replace",
                controls::Tone::Danger,
            );
            self.targets.push((cancel, Target::ReplaceCancel));
            self.targets.push((replace, Target::ReplaceConfirm));
            return;
        }
        let Some(open) = self.open else {
            return;
        };
        let (anchor_target, name, items): (Target, sash_ui::Text, Vec<MenuItem>) = match open {
            Open::Filter => (
                Target::Filter,
                "File type".into(),
                self.offered
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        MenuItem::new(ClientText::from(f.name.as_str()))
                            .chosen(self.filter == Some(i))
                    })
                    .collect(),
            ),
            Open::Choice(c) => {
                let Some(choice) = self.ask.choices.get(c) else {
                    return;
                };
                let now = self.choice_index(c);
                (
                    Target::Choice(c),
                    ClientText::from(choice.label.as_str()).into(),
                    choice
                        .options
                        .iter()
                        .enumerate()
                        .map(|(i, (_, label))| {
                            MenuItem::new(ClientText::from(label.as_str())).chosen(now == Some(i))
                        })
                        .collect(),
                )
            }
        };
        let Some(anchor) = self
            .node_of(&anchor_target)
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
        else {
            return;
        };
        let width = match open {
            Open::Filter => FILTER_WIDTH,
            Open::Choice(_) => CHOICE_WIDTH,
        };
        let layer = self.layer;
        let nodes = controls::add_menu(
            &mut self.ui,
            layer,
            anchor,
            Menu {
                name,
                items: &items,
                search: None,
                search_name: "".into(),
                first: 0,
                rows: items.len(),
                width,
            },
            &self.loader,
        );
        for (node, i) in nodes.rows {
            let target = match open {
                Open::Filter => Target::FilterItem(i),
                Open::Choice(c) => Target::ChoiceItem(c, i),
            };
            self.targets.push((node, target));
            self.menu_rows.push(node);
        }
    }

    fn open_menu(&mut self, which: Open) {
        self.open = Some(which);
        self.rebuild();
    }

    fn close_menu(&mut self) {
        if let Some(open) = self.open.take() {
            self.focus_after = Some(match open {
                Open::Filter => Target::Filter,
                Open::Choice(c) => Target::Choice(c),
            });
            self.rebuild();
        }
    }

    /// Whether a picker's menu is open (tests).
    pub fn menu_open(&self) -> bool {
        self.open.is_some()
    }

    // ---- Settings ------------------------------------------------------------------

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }

    /// The appearance, accent and glass from the settings (dark, no blur while none
    /// came), as Files.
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
        if sash_ui::theme::apply_transparency(self.value("transparency")) {
            self.ui.redraw_all();
        }
    }

    /// Sets a setting as sash-wm would send it (tests: the light theme, Recent off).
    pub fn set_value_for_tests(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_owned(), value.to_owned());
        self.settings_changed();
    }

    /// The settings changed: the theme; Recent leaves when it was turned off.
    fn settings_changed(&mut self) {
        self.apply_theme();
        if !self.recent_on() {
            self.back.retain(|p| *p != Place::Recent);
            self.forward.retain(|p| *p != Place::Recent);
            if self.place == Place::Recent {
                let dir = self.folder.clone();
                self.enter(Place::Folder(dir));
                return;
            }
        }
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

    // ---- Input ---------------------------------------------------------------------

    /// Keys and presses the dialog handles itself; true when the widgets should see
    /// the input.
    pub fn input(&mut self, input: &Input, now: Duration, ctl: Option<&mut Ctl>) -> bool {
        self.now = now;
        if let Input::Modifiers(m) = input {
            self.modifiers = *m;
            return true;
        }
        // "Replace <name>?" holds the window: its buttons and Escape only.
        if self.replace.is_some() {
            return true;
        }
        // The sidebar shown over the folder closes first: on Escape (not cancelling the
        // dialog), or a press on the folder beside it (which reaches nothing: the folder
        // is inert meanwhile).
        if self.open.is_none() && self.sidebar.mode() == SidebarMode::Over {
            let close = match input {
                Input::Key(Key::Escape) => true,
                Input::Pointer(Pointer::Press { x, y }) => self.beside_over(*x, *y),
                _ => false,
            };
            if close && self.sidebar.close_over() {
                self.focus_after = Some(Target::Sidebar);
                self.rebuild();
                return false;
            }
        }
        let focused = self.ui.focused();
        // An open menu: arrows move in it, a press outside closes it.
        if self.open.is_some() {
            match input {
                Input::Key(k @ (Key::Up | Key::Down)) => {
                    let at = focused.and_then(|f| self.menu_rows.iter().position(|n| *n == f));
                    let n = self.menu_rows.len();
                    if n > 0 {
                        let to = match (at, k) {
                            (None, _) => 0,
                            (Some(i), Key::Down) => (i + 1).min(n - 1),
                            (Some(i), _) => i.saturating_sub(1),
                        };
                        self.ui.set_focus(Some(self.menu_rows[to]));
                    }
                    return false;
                }
                Input::Key(Key::Escape) => {
                    self.close_menu();
                    return false;
                }
                Input::Pointer(Pointer::Press { x, y }) => {
                    let inside = self
                        .ui
                        .hit(*x, *y)
                        .is_some_and(|n| self.menu_rows.iter().any(|r| self.ui.is_within(n, *r)));
                    if !inside {
                        self.close_menu();
                        return false;
                    }
                    return true;
                }
                _ => return true,
            }
        }
        let in_path = focused.is_some() && focused == self.path_field;
        let in_search = focused.is_some() && focused == self.search_field;
        let in_name = focused.is_some() && focused == self.name_field;
        let in_new = focused.is_some() && focused == self.new_folder_field;
        if in_name && let Input::Key(Key::Enter) = input {
            self.accept(ctl);
            return false;
        }
        if in_new {
            match input {
                Input::Key(Key::Enter) => {
                    let typed = self
                        .new_folder_field
                        .and_then(|f| self.ui.field_text(f))
                        .unwrap_or_default()
                        .to_owned();
                    self.commit_new_folder(&typed);
                    return false;
                }
                Input::Key(Key::Escape) => {
                    self.cancel_new_folder();
                    return false;
                }
                _ => {}
            }
        }
        if in_path {
            match input {
                Input::Key(Key::Enter) => {
                    let typed = self.path_text().unwrap_or_default();
                    self.commit_path(&typed);
                    return false;
                }
                Input::Key(Key::Escape) => {
                    self.close_path_field();
                    self.message = None;
                    self.focus_after = Some(Target::PathBar);
                    self.rebuild();
                    return false;
                }
                _ => {}
            }
        }
        if in_search && let Input::Key(Key::Escape) = input {
            self.toggle_search();
            return false;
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
            self.message = None;
            self.rebuild();
        }
        // Shortcuts, from anywhere.
        match input {
            Input::Shortcut('b') if self.open.is_none() => {
                self.toggle_sidebar();
                return false;
            }
            Input::Shortcut('l') => {
                self.open_path_field();
                return false;
            }
            Input::Shortcut('f') => {
                if !self.search_open {
                    self.toggle_search();
                }
                return false;
            }
            Input::Shortcut('h') => {
                self.toggle_hidden();
                return false;
            }
            Input::Shortcut('a') if !in_path && !in_search && !in_name && !in_new => {
                self.select_all();
                return false;
            }
            Input::Key(Key::Left) if self.modifiers.alt => {
                self.go_back();
                return false;
            }
            Input::Key(Key::Right) if self.modifiers.alt => {
                self.go_forward();
                return false;
            }
            Input::Key(Key::Up) if self.modifiers.alt => {
                self.go_up();
                return false;
            }
            _ => {}
        }
        if in_path || in_search || in_name || in_new {
            return true;
        }
        // The content's keys: with the keyboard on an item, or nowhere yet.
        let target = focused.and_then(|f| self.target_of(f));
        let on_items = matches!(target, None | Some(Target::Item(_)));
        if !on_items {
            return true;
        }
        match input {
            Input::Key(
                k @ (Key::Up
                | Key::Down
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown),
            ) => {
                if let Some(to) = self.step(*k) {
                    self.move_cursor(to);
                    false
                } else {
                    true
                }
            }
            Input::Key(Key::Space) if self.ask.multiple && self.modifiers.ctrl => {
                if let Some(c) = self.cursor {
                    if !self.selected.remove(&c) {
                        self.selected.insert(c);
                    }
                    self.focus_after = Some(Target::Item(c));
                    self.rebuild();
                }
                false
            }
            Input::Key(Key::Enter) => {
                match self.cursor {
                    // Several chosen: Enter answers with them.
                    Some(_) if self.selected.len() > 1 => self.accept(ctl),
                    Some(i) => self.open(i, ctl),
                    None => self.accept(ctl),
                }
                false
            }
            Input::Key(Key::Backspace) => {
                self.go_up();
                false
            }
            _ => true,
        }
    }

    /// What the widgets reported.
    pub fn react(&mut self, mut ctl: Option<&mut Ctl>) {
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    let Some(target) = self.target_of(node) else {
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
                        Target::Up => self.go_up(),
                        Target::Crumb(dir) => self.go(Place::Folder(dir)),
                        Target::PathBar => self.open_path_field(),
                        Target::PathField | Target::SearchField => {}
                        Target::Search => self.toggle_search(),
                        Target::Hidden => self.toggle_hidden(),
                        Target::List => self.set_grid(false),
                        Target::Grid => self.set_grid(true),
                        Target::Go(place) => {
                            self.focus_after = Some(Target::Go(place.clone()));
                            self.go(place);
                        }
                        Target::Item(i) => {
                            let now = self.now;
                            self.press_item(i, now, ctl.as_deref_mut());
                        }
                        Target::Filter => self.open_menu(Open::Filter),
                        Target::FilterItem(i) => {
                            self.open = None;
                            self.choose_filter(i);
                        }
                        Target::Choice(c) => {
                            let boolean = self
                                .ask
                                .choices
                                .get(c)
                                .is_some_and(|x| x.options.is_empty());
                            if boolean {
                                let v = &mut self.choice_values[c];
                                *v = if v == "true" { "false" } else { "true" }.to_owned();
                                self.focus_after = Some(Target::Choice(c));
                                self.rebuild();
                            } else {
                                self.open_menu(Open::Choice(c));
                            }
                        }
                        Target::ChoiceItem(c, i) => {
                            if let Some(id) = self.ask.choices.get(c).and_then(|x| x.options.get(i))
                            {
                                self.choice_values[c] = id.0.clone();
                            }
                            self.open = None;
                            self.focus_after = Some(Target::Choice(c));
                            self.rebuild();
                        }
                        Target::Cancel => self.cancel(ctl.as_deref_mut()),
                        Target::Accept => self.accept(ctl.as_deref_mut()),
                        Target::NameField | Target::NewFolderField => {}
                        Target::NewFolder => self.start_new_folder(),
                        Target::ReplaceCancel => self.answer_replace(false, ctl.as_deref_mut()),
                        Target::ReplaceConfirm => self.answer_replace(true, ctl.as_deref_mut()),
                    }
                }
                UiEvent::TextChanged(node) if Some(node) == self.search_field => {
                    let text = self.ui.field_text(node).unwrap_or_default().to_owned();
                    self.set_search(&text);
                }
                UiEvent::TextChanged(node) if Some(node) == self.path_field => {
                    if self.message.take().is_some() {
                        self.rebuild();
                    }
                }
                // Typed by the user (a rebuild putting the same text back is not): the
                // footer's reason goes, and Save follows whether there is a name.
                UiEvent::TextChanged(node) if Some(node) == self.name_field => {
                    let text = self.ui.field_text(node).unwrap_or_default().to_owned();
                    if text != self.name_typed {
                        let emptied = text.is_empty() != self.name_typed.is_empty();
                        self.name_typed = text;
                        if self.message.take().is_some() || emptied {
                            self.rebuild();
                        }
                    }
                }
                UiEvent::TextChanged(node) if Some(node) == self.new_folder_field => {
                    let text = self.ui.field_text(node).map(str::to_owned);
                    if text != self.new_folder {
                        self.new_folder = text;
                        if self.message.take().is_some() {
                            self.rebuild();
                        }
                    }
                }
                UiEvent::Escape => {
                    if self.replace.is_some() {
                        self.answer_replace(false, ctl.as_deref_mut());
                    } else if self.new_folder.is_some() {
                        self.cancel_new_folder();
                    } else if self.open.is_some() {
                        self.close_menu();
                    } else {
                        self.cancel(ctl.as_deref_mut());
                    }
                }
                UiEvent::Scroll(dy) if self.open.is_none() => self.scroll(dy),
                _ => {}
            }
        }
    }
}

/// A choice's value at the start: the app's, when it is one of its options (or "true"
/// or "false" for a boolean), else the first option (false).
fn initial_value(choice: &wire::Choice) -> String {
    if choice.options.is_empty() {
        return if choice.initial == "true" {
            "true"
        } else {
            "false"
        }
        .to_owned();
    }
    if choice.options.iter().any(|(id, _)| *id == choice.initial) {
        return choice.initial.clone();
    }
    choice.options[0].0.clone()
}

fn dialog_name(ask: &Ask) -> &'static str {
    match (ask.call, ask.directory) {
        (Call::Open, true) => "Select a folder",
        (Call::Open, false) => "Open a file",
        (Call::Save, _) => "Save a file",
        (Call::SaveFiles, _) => "Save files",
    }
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
    Node::column()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

impl App for ChooserApp {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        self.ui.draw(canvas);
    }

    fn text_cursor(&self, _surface: SurfaceId) -> Option<sash_ui::app::TextCursor> {
        self.ui.text_cursor()
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } if Some(surface) == self.surface => {
                self.size = (
                    (size.0 as f32 / self.scale) as i32,
                    (size.1 as f32 / self.scale) as i32,
                );
                View::configure(&mut self.ui, size);
                self.clamp_top();
                self.rebuild();
                self.apply_blur(ctl);
                self.ui.take_damage();
            }
            // The window closed by its bar: cancelled.
            Event::Closed { surface } if Some(surface) == self.surface => {
                self.cancel(Some(ctl));
                ctl.quit();
            }
            Event::Input {
                surface,
                input,
                now,
            } if Some(surface) == self.surface => {
                if self.input(&input, now, Some(ctl)) {
                    let damage = View::input(&mut self.ui, input, now);
                    for rect in damage.rects() {
                        ctl.damage(surface, *rect);
                    }
                }
                self.react(Some(ctl));
                self.settle_rows();
                ctl.damage_all(surface);
            }
            Event::Woken { tag: SOCKET_CLOSED } => {
                // Closed by the portal (or the shell went away): nothing more is said.
                self.socket = None;
                ctl.quit();
            }
            Event::Woken { tag: LISTED } => {
                self.drain_reader();
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
            }
            Event::Setting { key, value } => {
                self.values.insert(key, value);
            }
            Event::SettingsDone => {
                let glass = self.glass;
                self.settings_changed();
                if glass != self.glass {
                    self.apply_blur(ctl);
                }
                if let Some(surface) = self.surface {
                    ctl.damage_all(surface);
                }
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

/// The dialog as main.rs starts it (`sash-files --file-chooser`): the socket, the
/// request, then the window until the user answers or the shell closes the call.
/// Errors carry no content.
pub fn run() -> Result<(), String> {
    let mut socket = take_socket().map_err(|e| e.to_string())?;
    let ask = read_request(&mut socket).map_err(|e| e.to_string())?;
    let home = crate::places::home();
    let bookmarks = home.as_deref().map(crate::bookmarks::session_path);
    let mut app = ChooserApp::unread(ask, home, Some(socket))
        .with_mime(Mime::system())
        .with_mounts(Path::new(mounts::TABLE))
        .with_recent(sash_ui::recent_files::path());
    if let Some(file) = bookmarks {
        app = app.with_bookmarks(&file);
    }
    sash_ui::app::Runtime::connect_env(app, |a, ctl| a.start(ctl))
        .and_then(sash_ui::app::Runtime::run)
        .map_err(|e| e.to_string())
}
