// SPDX-License-Identifier: Apache-2.0

//! The desktop's items (owner, 2026-12-15; docs/desktop-investigation.md, docs/design.md
//! "DESKTOP"): the desktop folder (XDG_DESKTOP_DIR, else ~/Desktop) shown on the
//! wallpaper's own surface, on a grid of fixed cells.
//!
//! - What is shown: the folder's items (not hidden ones), each in its cell: its icon
//!   (an app shortcut's app icon, a picture's thumbnail, else its type's icon, as Files
//!   draws them) and its name on at most two lines. An app shortcut names an installed
//!   app only (shortcut.rs).
//! - Where: each item keeps its cell (positions.rs: keyed hashes, never names); a new
//!   item takes the first free cell (top to bottom, then left to right).
//! - Selecting: a click, Ctrl+click, Shift+click (a range in grid order), a box drawn on
//!   empty desktop, Ctrl+A; a click on empty desktop clears. The arrows move the
//!   selection.
//! - Acting: double-click or Enter opens; Delete moves to the Trash (Ctrl+Z undoes); F2
//!   renames in place; Ctrl+C, Ctrl+X, Ctrl+V as in Files; the menus.
//! - Moving: a drag of the selection is a normal drag and drop (with Files' drag
//!   picture); over the desktop the flashlight shows the cells near the pointer and the
//!   one it lands in; dropped on the desktop the items keep their arrangement and glide
//!   into their cells; dropped on a folder they move into it. Drops from Files and other
//!   apps copy into the folder (Shift moves).
//!
//! Damage stays per cell: whatever changed is found by comparing each cell's look before
//! and after (a hover, a selection or a moved icon redraws only its cells). Names and
//! paths are the user's: never logged, recorded, or in any Debug output.

pub mod grid;
pub mod positions;
pub mod shortcut;
pub mod watch;

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    ffi::{OsStr, OsString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
    time::Duration,
};

use sash_files::{
    io::{self, Finished, Io, Job, OpReply, ThumbKey, ThumbPicture},
    listing::{self, Kind},
    mime::{self, Mime},
    ops::{Done, Roots},
    uri,
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, Color, IconName, IconSource, Input, Key, Modifiers, Pointer, Rect, Symbol, Ui,
    app::{DragIcon, DropAction, Received, Transfer},
    icon::{IconLoader, ThemedIcon, loader::SymbolIcon},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
};

use crate::{apps::Apps, dock};
use grid::{Cell, Grid};
use positions::Positions;

/// docs/design.md, "DESKTOP" (logical px; PROPOSAL values marked there).
pub const ICON: i32 = 55;
/// A picture's thumbnail fits this (Files' 64 x 46, scaled to the 55 icon).
const THUMB: (i32, i32) = (55, 40);
const THUMB_RADIUS: f32 = 4.0;
/// The cell's padding: top, sides, bottom; the gap under the icon; a name line.
const PADDING: (i32, i32, i32) = (8, 5, 5);
const ICON_GAP: i32 = 5;
const LINE: i32 = 17;
/// The cell's radius (Files' cells).
pub const RADIUS: f32 = 13.0;
/// The selection box's edge.
const BOX_EDGE: i32 = 1;
/// Files' double-click and drag start.
pub const DOUBLE_CLICK: Duration = sash_files::app::DOUBLE_CLICK;
pub const DRAG_START: f64 = 8.0;
/// The glide into the cell at a drop (docs/design.md, "Motion": things that travel).
pub const GLIDE: Duration = Duration::from_millis(233);
/// Operations kept for Ctrl+Z (as Files).
pub const UNDO_KEPT: usize = 34;
/// The paste's reply tag (the shell's other tags are small or token tags).
pub const PASTE_TAG: u64 = u64::MAX - 1;
/// The MIME type of an app dragged out of the launcher (the shell's own drag; owner,
/// 2026-12-17). Only a marker: what is dropped is the app the shell holds, never what
/// the data says, and no other app takes it.
pub const APP_MIME: &str = "application/x-sash-app";
/// The drag picture: the icon and room for the count badge (Files' rule at 55).
const BADGE_OUT: i32 = 8;
const BADGE_HEIGHT: i32 = 19;
const BADGE_RADIUS: f32 = 10.0;
const BADGE_PADDING: i32 = 5;
/// "Open with" lists at most this many apps.
const OPEN_WITH: usize = 5;
/// The focus ring's reach outside a cell (sash-ui's ring: 3 off, 2 wide, 1 to spare).
const RING_OUT: i32 = 6;

/// An item of the desktop folder.
#[derive(Clone)]
pub struct Item {
    /// The user's: never logged.
    pub name: OsString,
    pub path: PathBuf,
    pub folder: bool,
    pub mime: String,
    /// The installed app this shortcut names (its desktop file id), if it is one.
    pub app: Option<String>,
    pub cell: Cell,
}

/// Never the name or the path.
impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Item")
            .field("folder", &self.folder)
            .field("app", &self.app.is_some())
            .field("cell", &self.cell)
            .finish_non_exhaustive()
    }
}

/// Whether an item is a desktop entry file (by its name in any case, or its type):
/// one that names no installed app is only ever opened as text, never run.
fn desktop_file(item: &Item) -> bool {
    let name = item.name.as_bytes();
    let tail = name.len().checked_sub(8).map_or(&[][..], |at| &name[at..]);
    tail.eq_ignore_ascii_case(b".desktop") || item.mime == "application/x-desktop"
}

/// What opening an item asks the shell for.
#[derive(Clone, PartialEq, Eq)]
pub enum Open {
    Folder(PathBuf),
    /// An app shortcut: the installed app's own entry.
    App(String),
    /// A file, with its type; `desktop_file`: a `.desktop` file that names no installed
    /// app (only ever opened as text).
    File {
        path: PathBuf,
        mime: String,
        desktop_file: bool,
    },
    /// A file with a chosen app (Open with), by desktop file id.
    With {
        path: PathBuf,
        app: String,
    },
}

impl std::fmt::Debug for Open {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Open::Folder(_) => "Open::Folder",
            Open::App(_) => "Open::App",
            Open::File { .. } => "Open::File",
            Open::With { .. } => "Open::With",
        })
    }
}

/// What the desktop asks the shell to do.
#[derive(Debug, PartialEq)]
pub enum Request {
    Open(Open),
    /// The menu at `at` (logical): on the selection, or on the empty desktop.
    Menu {
        at: (i32, i32),
        items: bool,
    },
    /// Start a drag of the selection pressed on `item` at `at`.
    StartDrag {
        item: usize,
        at: (f64, f64),
    },
    /// The selection to the session's clipboard.
    Clipboard(Transfer),
    /// Ask the session's clipboard for files.
    Paste,
    /// Show the desktop folder in Files (Show in Files).
    ShowInFiles,
    /// Open Settings (Wallpaper…).
    Wallpaper,
}

/// A menu row's action (docs/design.md, "DESKTOP": the menus).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Open,
    /// Open with this app (desktop file id).
    OpenWith(String),
    Rename,
    Trash,
    Copy,
    Cut,
    ShowInFiles,
    NewFolder,
    Paste,
    Arrange,
    OpenFolder,
    Wallpaper,
}

/// The flashlight while something is dragged over the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flash {
    /// The cell under the pointer.
    pub pointer: Cell,
    /// Where the held item would land (None over a folder, or with no free cell).
    pub landing: Option<Cell>,
}

/// A drag the desktop started (of its own items).
#[derive(Clone)]
struct OwnDrag {
    /// Where the press was.
    press: (f64, f64),
    /// The item held, by name, and its cell.
    held: OsString,
    from: Cell,
    /// Every item dragged: name and cell.
    items: Vec<(OsString, Cell)>,
}

/// What a cell shows (compared before and after a change: only cells that differ are
/// drawn again).
#[derive(Clone, PartialEq, Eq)]
struct Look {
    name: OsString,
    folder: bool,
    mime: String,
    app: Option<String>,
    selected: bool,
    target: bool,
    renaming: bool,
    thumb: bool,
}

/// The selection box: where it started and where the pointer is (logical), and what
/// was selected before it.
pub type Boxing = ((f64, f64), (f64, f64), BTreeSet<usize>);

/// A pointer press on the desktop.
#[derive(Clone, Copy, Debug)]
struct Press {
    at: (f64, f64),
    item: Option<usize>,
}

pub struct Desktop {
    pub ui: Ui,
    loader: Rc<RefCell<IconLoader>>,
    mime: Mime,
    /// The folder shown.
    folder: PathBuf,
    pub grid: Grid,
    size: (i32, i32),
    side: dock::Side,
    /// The dock's zone the grid leaves out.
    zone: i32,
    /// In the grid's filling order.
    pub items: Vec<Item>,
    pub selected: BTreeSet<usize>,
    pub cursor: Option<usize>,
    anchor: Option<usize>,
    positions: Positions,
    modifiers: Modifiers,
    press: Option<Press>,
    /// A press on one of several selected items: it alone is selected at the release
    /// (kept until then so a drag carries them all).
    collapse: Option<usize>,
    /// The last press on an item: (item, when) for a double-click.
    last_click: Option<(usize, Duration)>,
    /// The selection box: where it started and where the pointer is (logical), and
    /// what was selected before it (Ctrl adds to it).
    pub boxing: Option<Boxing>,
    pub flash: Option<Flash>,
    /// The folder item a drop would go into.
    pub drop_target: Option<usize>,
    own_drag: Option<OwnDrag>,
    /// The desktop's own drag was dropped on the desktop (and handled there).
    landed: bool,
    /// An app from the launcher is being dragged: folders are no drop targets (it
    /// lands on the grid).
    app_drag: bool,
    /// The item being renamed and its field.
    renaming: Option<(usize, NodeId)>,
    rename_text: String,
    nodes: Vec<NodeId>,
    looks: HashMap<Cell, Look>,
    last_pointer: Option<(f64, f64)>,
    /// Logical rectangles drawn again (the box, the flashlight, cells that changed).
    damage: Vec<Rect>,
    has_keyboard: bool,
    thumbs: HashMap<ThumbKey, Option<Rc<Vec<u8>>>>,
    thumbs_asked: HashSet<ThumbKey>,
    io: Option<Io>,
    roots: Option<Roots>,
    undo: Vec<Done>,
    busy: bool,
    /// After a drop or paste from elsewhere: the cell the made items start from.
    pending_cell: Option<Cell>,
    /// Moves glide (effects.animations).
    pub animated: bool,
    now: Duration,
    requests: Vec<Request>,
}

/// Never names, paths or the selection's contents.
impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Desktop({} items, {} selected)",
            self.items.len(),
            self.selected.len()
        )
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

/// The logical rectangle grown by `by` on every side.
fn grow(r: Rect, by: i32) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + 2 * by, r.h + 2 * by)
}

/// A logical rectangle in device pixels (outward).
fn to_device(r: Rect, scale: f32) -> Rect {
    let x0 = (r.x as f32 * scale).floor() as i32;
    let y0 = (r.y as f32 * scale).floor() as i32;
    let x1 = (r.right() as f32 * scale).ceil() as i32;
    let y1 = (r.bottom() as f32 * scale).ceil() as i32;
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Desktop {
    /// The desktop of `folder`, remembering positions in `positions` (None: nothing
    /// kept), the Trash under `data_home` (None: no Trash).
    pub fn new(
        theme: Theme,
        loader: Rc<RefCell<IconLoader>>,
        folder: PathBuf,
        positions: Option<&Path>,
        data_home: Option<&Path>,
    ) -> Self {
        let mut ui = Ui::new(Node::stack().named("Desktop"), theme, Surface::Chrome);
        // Drawn over the wallpaper: no background of its own.
        ui.set_overlay();
        Self {
            ui,
            loader,
            mime: Mime::default(),
            folder,
            grid: Grid::default(),
            size: (0, 0),
            side: dock::Side::Bottom,
            zone: dock::ZONE,
            items: Vec::new(),
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            positions: positions.map_or_else(Positions::none, Positions::load),
            modifiers: Modifiers::default(),
            press: None,
            collapse: None,
            last_click: None,
            boxing: None,
            flash: None,
            drop_target: None,
            own_drag: None,
            landed: false,
            app_drag: false,
            renaming: None,
            rename_text: String::new(),
            nodes: Vec::new(),
            looks: HashMap::new(),
            last_pointer: None,
            damage: Vec::new(),
            has_keyboard: false,
            thumbs: HashMap::new(),
            thumbs_asked: HashSet::new(),
            io: None,
            roots: data_home.and_then(|d| {
                let me = std::fs::metadata("/proc/self").ok()?;
                Some(Roots {
                    home_trash: sash_files::places::trash(d),
                    uid: std::os::unix::fs::MetadataExt::uid(&me),
                })
            }),
            undo: Vec::new(),
            busy: false,
            pending_cell: None,
            animated: true,
            now: Duration::ZERO,
            requests: Vec::new(),
        }
    }

    /// The system's MIME database (main.rs; tests keep the empty one).
    pub fn with_mime(mut self, mime: Mime) -> Self {
        self.mime = mime;
        self
    }

    /// File operations and thumbnails on worker threads (the real shell); `wake` is
    /// called after each reply. Without it they run at once (tests: no thumbnails).
    pub fn start_io(&mut self, wake: impl Fn() + Send + Clone + 'static) {
        self.io = Some(Io::start(move |_| wake()));
        self.positions.write_in_background();
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The output's size (logical), the dock's edge and its zone: the grid; items keep
    /// their remembered cells where the grid still has them.
    pub fn set_area(&mut self, size: (i32, i32), side: dock::Side, zone: i32, apps: &Apps) {
        if (size, side, zone) == (self.size, self.side, self.zone) {
            return;
        }
        self.size = size;
        self.side = side;
        self.zone = zone;
        self.grid = Grid::new(size, side, zone);
        self.ui.resize(size.0, size.1);
        self.ui.take_damage();
        self.looks.clear();
        self.reload(apps);
        self.damage.push(Rect::sized(size.0, size.1));
    }

    /// The look changed (`theme`), or the icon theme or the interface font did
    /// (`restyle`): everything is drawn again.
    pub fn set_theme(&mut self, theme: Theme, restyle: bool, apps: &Apps) {
        if *self.ui.theme() == theme && !restyle {
            return;
        }
        self.ui.set_theme(theme);
        if restyle {
            self.ui.text_changed();
        }
        self.looks.clear();
        self.rebuild(apps);
        self.damage.push(Rect::sized(self.size.0, self.size.1));
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.ui.set_scale(scale);
    }

    /// Reads the folder again and places its items: remembered cells first, then the
    /// others (by name) in the first free cells. The selection follows the names.
    pub fn reload(&mut self, apps: &Apps) {
        let names = |set: &BTreeSet<usize>, items: &[Item]| -> HashSet<OsString> {
            set.iter()
                .filter_map(|i| items.get(*i).map(|it| it.name.clone()))
                .collect()
        };
        let selected = names(&self.selected, &self.items);
        let cursor = self
            .cursor
            .and_then(|i| self.items.get(i))
            .map(|it| it.name.clone());
        let anchor = self
            .anchor
            .and_then(|i| self.items.get(i))
            .map(|it| it.name.clone());
        let renaming = self
            .renaming
            .and_then(|(i, _)| self.items.get(i))
            .map(|it| it.name.clone());
        // The last click follows its item's name too (indices change on reading, and
        // a press on another item must never count as a double-click).
        let last_click = self
            .last_click
            .and_then(|(i, t)| self.items.get(i).map(|it| (it.name.clone(), t)));
        let mut entries = listing::read(&self.folder, self.grid.len().max(1) * 4).entries;
        entries.sort_by(|a, b| listing::natural(a.name.as_bytes(), b.name.as_bytes()));
        let grid = self.grid;
        let mut taken: HashSet<Cell> = HashSet::new();
        let mut placed: Vec<Item> = Vec::new();
        let mut later = Vec::new();
        for entry in entries {
            let path = listing::child(&self.folder, &entry.name);
            let folder = entry.kind == Kind::Folder;
            let mime = if folder {
                mime::FOLDER.to_owned()
            } else {
                self.mime.of_name(&entry.name.to_string_lossy()).to_owned()
            };
            let app = (!folder)
                .then(|| shortcut::resolve(apps, &entry.name, &path))
                .flatten();
            let item = Item {
                name: entry.name,
                path,
                folder,
                mime,
                app,
                cell: Cell::new(0, 0),
            };
            match self.positions.get(&item.name) {
                Some(c) if grid.contains(c) && !taken.contains(&c) => {
                    taken.insert(c);
                    placed.push(Item { cell: c, ..item });
                }
                _ => later.push(item),
            }
        }
        for item in later {
            let Some(c) = grid.first_free(|c| taken.contains(&c)) else {
                break;
            };
            taken.insert(c);
            self.positions.set(&item.name, c);
            placed.push(Item { cell: c, ..item });
        }
        placed.sort_by_key(|it| grid.order(it.cell));
        let all: Vec<&OsStr> = placed.iter().map(|it| it.name.as_os_str()).collect();
        self.positions.keep_only(all.into_iter());
        self.positions.save();
        let index = |name: &Option<OsString>| {
            name.as_ref()
                .and_then(|n| placed.iter().position(|it| &it.name == n))
        };
        self.selected = placed
            .iter()
            .enumerate()
            .filter(|(_, it)| selected.contains(&it.name))
            .map(|(i, _)| i)
            .collect();
        self.cursor = index(&cursor);
        self.anchor = index(&anchor);
        self.last_click = last_click
            .and_then(|(name, t)| placed.iter().position(|it| it.name == name).map(|i| (i, t)));
        let renaming = index(&renaming);
        self.items = placed;
        if renaming.is_none() {
            self.renaming = None;
        }
        self.drop_target = None;
        self.rebuild(apps);
    }

    // ---- Drawing -------------------------------------------------------------------

    fn look(&self, i: usize, item: &Item) -> Look {
        Look {
            name: item.name.clone(),
            folder: item.folder,
            mime: item.mime.clone(),
            app: item.app.clone(),
            selected: self.selected.contains(&i),
            target: self.drop_target == Some(i),
            renaming: self.renaming.is_some_and(|(r, _)| r == i),
            thumb: self
                .thumb_key(item)
                .is_some_and(|k| self.thumbs.contains_key(&k)),
        }
    }

    fn thumb_key(&self, item: &Item) -> Option<ThumbKey> {
        (!item.folder && item.app.is_none() && io::has_thumbnail(&item.mime)).then(|| {
            let s = self.ui.scale();
            ThumbKey {
                path: item.path.clone(),
                width: (THUMB.0 as f32 * s).round() as u32,
                height: (THUMB.1 as f32 * s).round() as u32,
            }
        })
    }

    /// The item's name as shown: an app shortcut's installed app's name.
    fn label(&self, item: &Item, apps: &Apps) -> ClientText {
        match item.app.as_deref().and_then(|id| apps.by_id(id)) {
            Some(i) => apps.entries[i].name.clone(),
            None => ClientText::new(item.name.as_bytes()),
        }
    }

    fn icon(&self, item: &Item, apps: &Apps) -> Rc<dyn IconSource> {
        if let Some(index) = item.app.as_deref().and_then(|id| apps.by_id(id)) {
            if let Some(own) = sash_ui::icon::AppIcon::of(apps, index) {
                return own.source();
            }
            return match apps.entries[index]
                .icon
                .as_deref()
                .filter(|n| !n.starts_with('/'))
                .and_then(|n| IconName::parse(n.as_bytes()).ok())
            {
                Some(name) => ThemedIcon::new(self.loader.clone(), name),
                None => SymbolIcon::new(self.loader.clone(), Symbol::App),
            };
        }
        sash_files::app::type_icon(&self.loader, Some(&self.mime), item.folder, &item.mime)
    }

    /// The item's picture node (a thumbnail, else the icon) under `parent`.
    fn picture(&mut self, ui: &mut Ui, parent: NodeId, item: &Item, apps: &Apps) {
        let thumb = self
            .thumb_key(item)
            .and_then(|key| match self.thumbs.get(&key) {
                Some(found) => found.clone().map(|p| (p, key)),
                None => {
                    if self.thumbs_asked.insert(key.clone())
                        && let Some(io) = &self.io
                    {
                        io.thumb(key);
                    }
                    None
                }
            });
        match thumb {
            Some((pixels, key)) => {
                let frame = ui.add(
                    parent,
                    Node::stack()
                        .width(Size::Fixed(ICON))
                        .height(Size::Fixed(ICON))
                        .align(Align::Center),
                );
                ui.add(
                    frame,
                    Node::stack()
                        .width(Size::Fixed(THUMB.0))
                        .height(Size::Fixed(THUMB.1))
                        .radius(THUMB_RADIUS)
                        .picture(Rc::new(ThumbPicture(pixels, (key.width, key.height)))),
                );
            }
            None => {
                ui.add(parent, Node::icon(self.icon(item, apps)).icon_size(ICON));
            }
        }
    }

    /// Builds the widgets again and marks the cells whose look changed.
    fn rebuild(&mut self, apps: &Apps) {
        let ring_before = self.ui.drawn_ring();
        let mut ui = std::mem::replace(
            &mut self.ui,
            Ui::new(Node::stack(), Theme::dark(), Surface::Chrome),
        );
        ui.begin_batch();
        for child in ui
            .tree()
            .get(ui.root())
            .map(|n| n.children().to_vec())
            .unwrap_or_default()
        {
            ui.remove(child);
        }
        let root = ui.root();
        let mut nodes = Vec::with_capacity(self.items.len());
        let items = self.items.clone();
        for (i, item) in items.iter().enumerate() {
            let r = self.grid.rect(item.cell);
            let holder = ui.add(
                root,
                Node::stack()
                    .width(Size::Fixed(r.right()))
                    .height(Size::Fixed(r.bottom()))
                    .padding(insets(r.y, 0, 0, r.x))
                    .align(Align::Start),
            );
            let selected = self.selected.contains(&i) || self.drop_target == Some(i);
            let name = self.label(item, apps);
            let (top, side, bottom) = PADDING;
            let mut cell = Node::column()
                .width(Size::Fixed(grid::CELL.0))
                .height(Size::Fixed(grid::CELL.1))
                .padding(insets(top, side, bottom, side))
                .spacing(ICON_GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name.clone())
                .checked(self.selected.contains(&i));
            if selected {
                cell = cell.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = ui.add(holder, cell);
            nodes.push(id);
            self.picture(&mut ui, id, item, apps);
            if self.renaming.is_some_and(|(r, _)| r == i) {
                let field = ui.add(id, Node::text_field("New name", None).small());
                ui.set_field_text(field, &self.rename_text);
                self.renaming = Some((i, field));
                continue;
            }
            let lines = ui.wrap(&name, TextStyle::LABEL, grid::CELL.0 - 2 * side, 2);
            let names = ui.add(
                id,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(2 * LINE))
                    .align(Align::Center),
            );
            for line in lines {
                ui.add(
                    names,
                    Node::label(line)
                        .text_style(TextStyle::LABEL)
                        .level(TextLevel::Primary)
                        .height(Size::Fixed(LINE)),
                );
            }
        }
        ui.end_batch();
        self.ui = ui;
        self.nodes = nodes;
        // The holders cover the screen from its corner: what changed is found by
        // comparing each cell's look, not by what the widgets marked.
        self.ui.take_damage();
        let mut looks = HashMap::new();
        for (i, item) in self.items.iter().enumerate() {
            looks.insert(item.cell, self.look(i, item));
        }
        let mut cells: HashSet<Cell> = self.looks.keys().copied().collect();
        cells.extend(looks.keys().copied());
        for cell in cells {
            if self.looks.get(&cell) != looks.get(&cell) {
                self.damage.push(grow(self.grid.rect(cell), RING_OUT));
            }
        }
        self.looks = looks;
        // The focus: the field being renamed, else the cursor (the ring only when it
        // was shown, or the desktop has the keyboard).
        let focus = match self.renaming {
            Some((_, field)) => Some(field),
            None => self.cursor.and_then(|c| self.nodes.get(c).copied()),
        };
        if self.has_keyboard && self.renaming.is_none() {
            self.ui.set_focus(focus);
        } else {
            self.ui.refocus(focus);
        }
        if let Some((x, y)) = self.last_pointer {
            self.ui.pointer(Pointer::Motion { x, y }, self.now);
        }
        for ring in [ring_before, self.ui.drawn_ring()].into_iter().flatten() {
            self.damage.push(grow(ring, 1));
        }
        let ui_damage = self.ui.take_damage();
        self.push_device(ui_damage.rects());
    }

    /// Device rectangles from the widgets, kept as logical ones.
    fn push_device(&mut self, rects: &[Rect]) {
        let s = self.ui.scale();
        for r in rects {
            let x0 = (r.x as f32 / s).floor() as i32;
            let y0 = (r.y as f32 / s).floor() as i32;
            let x1 = (r.right() as f32 / s).ceil() as i32;
            let y1 = (r.bottom() as f32 / s).ceil() as i32;
            self.damage.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
        }
    }

    /// What to draw again, device pixels.
    pub fn take_damage(&mut self) -> Vec<Rect> {
        let d = self.ui.take_damage();
        self.push_device(d.rects());
        let s = self.ui.scale();
        let bounds = Rect::sized(
            (self.size.0 as f32 * s).ceil() as i32,
            (self.size.1 as f32 * s).ceil() as i32,
        );
        std::mem::take(&mut self.damage)
            .into_iter()
            .map(|r| to_device(r, s).intersect(&bounds))
            .filter(|r| !r.is_empty())
            .collect()
    }

    /// Draws the flashlight (under the items), the items and the selection box (over
    /// them), inside the canvas's clip, over what is there (the wallpaper).
    pub fn draw(&mut self, canvas: &mut Canvas) {
        let s = canvas.scale();
        // The output's scale (the surface is drawn again whole when it changes).
        if (s - self.ui.scale()).abs() > f32::EPSILON {
            self.ui.set_scale(s);
            self.ui.take_damage();
        }
        let device = |r: Rect| sash_ui::canvas::to_device(r, s);
        if let Some(flash) = self.flash {
            let light = self.ui.paint(Paint::Overlay(Overlay::Strong));
            for (cell, alpha) in grid::lit(&self.grid, flash.pointer) {
                let r = device(self.grid.rect(cell));
                if r.intersect(&canvas.clip()).is_empty() {
                    continue;
                }
                let a = f32::from(light.a) / 255.0 * alpha;
                canvas.fill_squircle(r, light.with_alpha(a));
            }
            if let Some(cell) = flash.landing {
                let accent = self.ui.paint(Paint::AccentAt(12));
                canvas.fill_squircle(device(self.grid.rect(cell)), accent);
            }
        }
        self.ui.draw(canvas);
        if let Some((from, to, _)) = &self.boxing {
            let r = box_rect(*from, *to);
            if !r.is_empty() {
                let r = device(r);
                let fill = self.ui.paint(Paint::AccentAt(12));
                let edge = self.ui.paint(Paint::AccentAt(60));
                canvas.fill(r, fill);
                canvas.ring(r, 0.0, (s.round() as i32).max(BOX_EDGE), edge);
            }
        }
    }

    // ---- Hit-testing and selection ------------------------------------------------

    /// The item at (x, y) (logical): inside its cell.
    pub fn item_at(&self, x: f64, y: f64) -> Option<usize> {
        let cell = self.grid.at(x, y)?;
        self.items.iter().position(|it| it.cell == cell)
    }

    /// Selects exactly `set`, the cursor on `cursor`.
    fn select(&mut self, set: BTreeSet<usize>, cursor: Option<usize>, apps: &Apps) {
        self.selected = set;
        self.cursor = cursor;
        self.rebuild(apps);
    }

    pub fn select_all(&mut self, apps: &Apps) {
        let all = (0..self.items.len()).collect();
        let cursor = self.cursor.or((!self.items.is_empty()).then_some(0));
        self.select(all, cursor, apps);
    }

    pub fn clear_selection(&mut self, apps: &Apps) {
        self.anchor = None;
        self.select(BTreeSet::new(), self.cursor, apps);
    }

    /// A click on `i`: alone, Ctrl adds or removes, Shift a range from the anchor (in
    /// grid order).
    pub fn click(&mut self, i: usize, apps: &Apps) {
        let mut set = self.selected.clone();
        if self.modifiers.shift {
            let from = self.anchor.unwrap_or(i);
            let (a, b) = (from.min(i), from.max(i));
            if !self.modifiers.ctrl {
                set.clear();
            }
            set.extend(a..=b);
        } else if self.modifiers.ctrl {
            if !set.remove(&i) {
                set.insert(i);
            }
            self.anchor = Some(i);
        } else {
            set = BTreeSet::from([i]);
            self.anchor = Some(i);
        }
        self.select(set, Some(i), apps);
    }

    /// The items whose cells the box (logical corners) touches.
    pub fn in_box(&self, from: (f64, f64), to: (f64, f64)) -> BTreeSet<usize> {
        let r = box_rect(from, to);
        if r.is_empty() {
            return BTreeSet::new();
        }
        self.items
            .iter()
            .enumerate()
            .filter(|(_, it)| !self.grid.rect(it.cell).intersect(&r).is_empty())
            .map(|(i, _)| i)
            .collect()
    }

    /// The selected items' paths (the cursor's when nothing is selected).
    pub fn chosen(&self) -> Vec<PathBuf> {
        let mut indices: Vec<usize> = self.selected.iter().copied().collect();
        if indices.is_empty() {
            indices.extend(self.cursor);
        }
        indices
            .into_iter()
            .filter_map(|i| self.items.get(i).map(|it| it.path.clone()))
            .collect()
    }

    /// The item an arrow key moves to from `from`: the nearest in that direction by
    /// grid distance (the same row or column first).
    fn step(&self, from: usize, key: Key) -> Option<usize> {
        let at = self.items.get(from)?.cell;
        let (c, r) = (i32::from(at.col), i32::from(at.row));
        self.items
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != from)
            .filter_map(|(i, it)| {
                let (dc, dr) = (i32::from(it.cell.col) - c, i32::from(it.cell.row) - r);
                let (main, cross) = match key {
                    Key::Left if dc < 0 => (-dc, dr.abs()),
                    Key::Right if dc > 0 => (dc, dr.abs()),
                    Key::Up if dr < 0 => (-dr, dc.abs()),
                    Key::Down if dr > 0 => (dr, dc.abs()),
                    _ => return None,
                };
                Some(((cross, main), i))
            })
            .min()
            .map(|(_, i)| i)
    }

    /// The cursor moves to `to`: alone selected, Shift extends from the anchor, Ctrl
    /// moves the cursor only.
    fn move_cursor(&mut self, to: usize, apps: &Apps) {
        if self.modifiers.ctrl && !self.modifiers.shift {
            self.cursor = Some(to);
            self.rebuild(apps);
        } else if self.modifiers.shift {
            let from = self.anchor.or(self.cursor).unwrap_or(to);
            self.anchor = Some(from);
            let (a, b) = (from.min(to), from.max(to));
            self.select((a..=b).collect(), Some(to), apps);
        } else {
            self.anchor = Some(to);
            self.select(BTreeSet::from([to]), Some(to), apps);
        }
    }

    // ---- Input ---------------------------------------------------------------------

    /// The keyboard came or went (a click on the desktop, mod+D; a window clicked).
    pub fn keyboard(&mut self, focused: bool, apps: &Apps) {
        self.has_keyboard = focused;
        if focused && self.cursor.is_none() && !self.items.is_empty() {
            self.cursor = Some(0);
        }
        if focused {
            let node = self.cursor.and_then(|c| self.nodes.get(c).copied());
            if self.renaming.is_none() && self.press.is_none() {
                self.ui.set_focus(node);
            }
        } else {
            self.cancel_rename(apps);
            self.ui.focus_quietly(None);
        }
        let d = self.ui.take_damage();
        self.push_device(d.rects());
    }

    /// Input on the wallpaper surface.
    pub fn input(&mut self, input: Input, now: Duration, apps: &Apps) {
        self.now = now;
        match input {
            Input::Modifiers(m) => self.modifiers = m,
            Input::Pointer(p) => self.pointer(p, now, apps),
            Input::Key(key) => self.key(key, now, apps),
            Input::Text(text) => {
                if self.renaming.is_some() {
                    self.ui.type_text(&text, now);
                }
            }
            Input::Shortcut(c) => self.shortcut(c, apps),
        }
    }

    fn pointer(&mut self, p: Pointer, now: Duration, apps: &Apps) {
        match p {
            Pointer::Motion { x, y } => self.last_pointer = Some((x, y)),
            Pointer::Leave => self.last_pointer = None,
            _ => {}
        }
        // Hover and the pressed look (no activation: the desktop acts itself).
        self.ui.pointer(p, now);
        self.ui.take_events();
        match p {
            Pointer::Press { x, y } => {
                let item = self.item_at(x, y);
                if let Some((r, _)) = self.renaming
                    && item != Some(r)
                {
                    self.commit_rename(apps);
                }
                self.press = Some(Press { at: (x, y), item });
                self.collapse = None;
                match item {
                    Some(i) => {
                        let double = self
                            .last_click
                            .is_some_and(|(j, t)| j == i && now.saturating_sub(t) <= DOUBLE_CLICK);
                        if double {
                            self.last_click = None;
                            self.press = None;
                            if !self.selected.contains(&i) {
                                self.click(i, apps);
                            }
                            self.open_chosen();
                            return;
                        }
                        self.last_click = Some((i, now));
                        if self.selected.contains(&i)
                            && !self.modifiers.ctrl
                            && !self.modifiers.shift
                        {
                            // Kept until the release: a drag carries them all.
                            self.collapse = (self.selected.len() > 1).then_some(i);
                            self.cursor = Some(i);
                            self.anchor = Some(i);
                            self.rebuild(apps);
                        } else {
                            self.click(i, apps);
                        }
                    }
                    None => {
                        self.last_click = None;
                        let before = if self.modifiers.ctrl || self.modifiers.shift {
                            self.selected.clone()
                        } else {
                            BTreeSet::new()
                        };
                        self.boxing = Some(((x, y), (x, y), before.clone()));
                        if before != self.selected {
                            self.anchor = None;
                            self.select(before, self.cursor, apps);
                        }
                    }
                }
            }
            Pointer::Motion { x, y } => {
                if let Some((from, to, base)) = self.boxing.clone() {
                    self.damage.push(grow(box_rect(from, to), 1));
                    self.boxing = Some((from, (x, y), base.clone()));
                    self.damage.push(grow(box_rect(from, (x, y)), 1));
                    let mut set = base;
                    set.extend(self.in_box(from, (x, y)));
                    if set != self.selected {
                        self.select(set, self.cursor, apps);
                    }
                    return;
                }
                if let Some(Press { at, item: Some(i) }) = self.press
                    && (x - at.0).hypot(y - at.1) >= DRAG_START
                    && self.selected.contains(&i)
                {
                    self.press = None;
                    self.collapse = None;
                    self.requests.push(Request::StartDrag { item: i, at });
                }
            }
            Pointer::Release { .. } => {
                if let Some((from, to, _)) = self.boxing.take() {
                    self.damage.push(grow(box_rect(from, to), 1));
                }
                self.press = None;
                if let Some(i) = self.collapse.take() {
                    self.anchor = Some(i);
                    self.select(BTreeSet::from([i]), Some(i), apps);
                }
            }
            Pointer::Leave => {}
            Pointer::Menu { x, y } => {
                if self.renaming.is_some() {
                    self.commit_rename(apps);
                }
                let at = (x.round() as i32, y.round() as i32);
                match self.item_at(x, y) {
                    Some(i) => {
                        if !self.selected.contains(&i) {
                            self.anchor = Some(i);
                            self.select(BTreeSet::from([i]), Some(i), apps);
                        }
                        self.requests.push(Request::Menu { at, items: true });
                    }
                    None => {
                        if !self.selected.is_empty() {
                            self.clear_selection(apps);
                        }
                        self.requests.push(Request::Menu { at, items: false });
                    }
                }
            }
            Pointer::Scroll { .. } | Pointer::ScrollSideways { .. } | Pointer::Middle { .. } => {}
        }
    }

    fn key(&mut self, key: Key, now: Duration, apps: &Apps) {
        if self.renaming.is_some() {
            match key {
                Key::Enter => self.commit_rename(apps),
                Key::Escape => self.cancel_rename(apps),
                other => {
                    self.ui.key(other, now);
                    self.ui.take_events();
                }
            }
            return;
        }
        match key {
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let to = match self.cursor {
                    Some(c) => self.step(c, key),
                    None => (!self.items.is_empty()).then_some(0),
                };
                if let Some(to) = to {
                    self.move_cursor(to, apps);
                }
                self.ui
                    .set_focus(self.cursor.and_then(|c| self.nodes.get(c).copied()));
            }
            Key::Tab | Key::BackTab | Key::Home | Key::End => {
                let n = self.items.len();
                if n == 0 {
                    return;
                }
                let to = match (key, self.cursor) {
                    (Key::Home, _) | (Key::Tab, None) => 0,
                    (Key::Tab, Some(c)) => (c + 1).min(n - 1),
                    (Key::BackTab, Some(c)) => c.saturating_sub(1),
                    _ => n - 1,
                };
                if matches!(key, Key::Tab | Key::BackTab) {
                    self.cursor = Some(to);
                    self.rebuild(apps);
                } else {
                    self.move_cursor(to, apps);
                }
                self.ui
                    .set_focus(self.cursor.and_then(|c| self.nodes.get(c).copied()));
            }
            Key::Space => {
                if let Some(c) = self.cursor {
                    let mut set = self.selected.clone();
                    if self.modifiers.ctrl {
                        if !set.remove(&c) {
                            set.insert(c);
                        }
                    } else {
                        set = BTreeSet::from([c]);
                    }
                    self.anchor = Some(c);
                    self.select(set, Some(c), apps);
                }
            }
            Key::Enter => self.open_chosen(),
            Key::Delete => self.trash_chosen(),
            Key::F2 => self.start_rename(apps),
            Key::Escape => {
                if let Some((from, to, _)) = self.boxing.take() {
                    self.damage.push(grow(box_rect(from, to), 1));
                }
                self.clear_selection(apps);
            }
            Key::Menu => {
                let at = match self.cursor.and_then(|c| self.items.get(c)) {
                    Some(it) => {
                        let r = self.grid.rect(it.cell);
                        (r.x + r.w / 2, r.y + r.h / 2)
                    }
                    None => (self.grid.origin.0, self.grid.origin.1),
                };
                if let Some(c) = self.cursor
                    && !self.selected.contains(&c)
                {
                    self.anchor = Some(c);
                    self.select(BTreeSet::from([c]), Some(c), apps);
                }
                let items = !self.chosen().is_empty();
                self.requests.push(Request::Menu { at, items });
            }
            Key::Backspace | Key::F3 | Key::F6 | Key::PageUp | Key::PageDown => {}
        }
    }

    fn shortcut(&mut self, c: char, apps: &Apps) {
        if self.renaming.is_some() {
            return;
        }
        match c {
            'a' => self.select_all(apps),
            'c' => self.copy(false),
            'x' => self.copy(true),
            'v' => self.requests.push(Request::Paste),
            'z' => self.undo_last(apps),
            'n' if self.modifiers.shift => self.new_folder(apps),
            _ => {}
        }
    }

    /// What the desktop asked the shell for since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    // ---- Actions -------------------------------------------------------------------

    /// What opening `i` asks for.
    pub fn open_of(&self, i: usize) -> Option<Open> {
        let item = self.items.get(i)?;
        Some(if item.folder {
            Open::Folder(item.path.clone())
        } else if let Some(app) = &item.app {
            Open::App(app.clone())
        } else {
            Open::File {
                path: item.path.clone(),
                mime: item.mime.clone(),
                desktop_file: desktop_file(item),
            }
        })
    }

    /// Opens the selection (the cursor's item when nothing is selected).
    pub fn open_chosen(&mut self) {
        let mut indices: Vec<usize> = self.selected.iter().copied().collect();
        if indices.is_empty() {
            indices.extend(self.cursor);
        }
        for i in indices {
            if let Some(open) = self.open_of(i) {
                self.requests.push(Request::Open(open));
            }
        }
    }

    /// The menu's rows: label, action, enabled (docs/design.md, "DESKTOP").
    pub fn menu_rows(
        &self,
        items: bool,
        apps: &Apps,
        clipboard: bool,
    ) -> Vec<(String, MenuAction, bool)> {
        use MenuAction as A;
        if items {
            let one = self.chosen().len() == 1;
            let mut rows = vec![("Open".to_owned(), A::Open, true)];
            // Open with: the apps that take the type (one plain file chosen).
            let file = self
                .selected
                .iter()
                .next()
                .or(self.cursor.as_ref())
                .and_then(|i| self.items.get(*i))
                .filter(|it| one && !it.folder && it.app.is_none());
            if let Some(item) = file
                && !desktop_file(item)
            {
                let mut n = 0;
                for e in &apps.entries {
                    if n >= OPEN_WITH {
                        break;
                    }
                    if !e.no_display && e.mime_types.iter().any(|m| m == &item.mime) {
                        rows.push(("Open with".to_owned(), A::OpenWith(e.id.clone()), true));
                        n += 1;
                    }
                }
            }
            rows.extend([
                ("Rename".to_owned(), A::Rename, one),
                ("Move to Trash".to_owned(), A::Trash, self.roots.is_some()),
                ("Copy".to_owned(), A::Copy, true),
                ("Cut".to_owned(), A::Cut, true),
                ("Show in Files".to_owned(), A::ShowInFiles, true),
            ]);
            rows
        } else {
            vec![
                ("New folder".to_owned(), A::NewFolder, true),
                ("Paste".to_owned(), A::Paste, clipboard),
                ("Arrange".to_owned(), A::Arrange, !self.items.is_empty()),
                ("Open desktop folder".to_owned(), A::OpenFolder, true),
                ("Wallpaper…".to_owned(), A::Wallpaper, true),
            ]
        }
    }

    /// A menu row was chosen.
    pub fn menu_action(&mut self, action: MenuAction, apps: &Apps) {
        match action {
            MenuAction::Open => self.open_chosen(),
            MenuAction::OpenWith(app) => {
                if let Some(path) = self.chosen().into_iter().next() {
                    self.requests.push(Request::Open(Open::With { path, app }));
                }
            }
            MenuAction::Rename => self.start_rename(apps),
            MenuAction::Trash => self.trash_chosen(),
            MenuAction::Copy => self.copy(false),
            MenuAction::Cut => self.copy(true),
            MenuAction::ShowInFiles => self.requests.push(Request::ShowInFiles),
            MenuAction::NewFolder => self.new_folder(apps),
            MenuAction::Paste => self.requests.push(Request::Paste),
            MenuAction::Arrange => self.arrange(apps),
            MenuAction::OpenFolder => self
                .requests
                .push(Request::Open(Open::Folder(self.folder.clone()))),
            MenuAction::Wallpaper => self.requests.push(Request::Wallpaper),
        }
    }

    /// The selection to the session's clipboard (copied or cut).
    pub fn copy(&mut self, cut: bool) {
        let paths = self.chosen();
        if paths.is_empty() {
            return;
        }
        self.requests
            .push(Request::Clipboard(clip_transfer(&paths, cut)));
    }

    /// The clipboard's reply: its paths copied or moved into the folder.
    pub fn pasted(&mut self, data: Option<Received>, apps: &Apps) {
        let from = data.and_then(|d| match d.mime.as_str() {
            uri::GNOME_COPIED => uri::parse_gnome_copied(&d.bytes),
            uri::URI_LIST => Some((uri::parse_uri_list(&d.bytes), false)),
            _ => None,
        });
        let Some((sources, cut)) = from else {
            return;
        };
        let sources = self.movable(sources);
        if sources.is_empty() || !self.ensure_folder() {
            return;
        }
        self.pending_cell = self.free_cell_after_cursor();
        let dest = self.folder.clone();
        self.run(
            if cut {
                Job::Move { sources, dest }
            } else {
                Job::Copy { sources, dest }
            },
            apps,
        );
    }

    fn free_cell_after_cursor(&self) -> Option<Cell> {
        let taken = |c: Cell| self.items.iter().any(|it| it.cell == c);
        match self.cursor.and_then(|c| self.items.get(c)) {
            Some(it) => self.grid.free_from(it.cell, taken),
            None => self.grid.first_free(taken),
        }
    }

    /// Paths that may leave where they are: never what is inside the Trash.
    fn movable(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let trash = self.roots.as_ref().map(|r| r.home_trash.clone());
        paths
            .into_iter()
            .filter(|p| !trash.as_ref().is_some_and(|t| p.starts_with(t)))
            .collect()
    }

    /// The folder exists (made when missing: the desktop is the user's own).
    fn ensure_folder(&self) -> bool {
        self.folder.is_dir() || std::fs::create_dir_all(&self.folder).is_ok()
    }

    pub fn new_folder(&mut self, apps: &Apps) {
        if !self.ensure_folder() {
            return;
        }
        self.pending_cell = self
            .grid
            .first_free(|c| self.items.iter().any(|it| it.cell == c));
        let dir = self.folder.clone();
        self.run(Job::NewFolder { dir }, apps);
    }

    pub fn trash_chosen(&mut self) {
        let paths = self.chosen();
        if paths.is_empty() {
            return;
        }
        // Without apps the reload waits for the job (the shell reloads after).
        self.run_quiet(Job::Trash { paths });
    }

    /// Every item placed again by name from the first cell.
    pub fn arrange(&mut self, apps: &Apps) {
        let mut names: Vec<OsString> = self.items.iter().map(|it| it.name.clone()).collect();
        names.sort_by(|a, b| listing::natural(a.as_bytes(), b.as_bytes()));
        for (k, name) in names.iter().enumerate() {
            if let Some(cell) = self.grid.cell(k) {
                self.positions.set(name, cell);
            }
        }
        self.positions.save();
        self.reload(apps);
    }

    pub fn start_rename(&mut self, apps: &Apps) {
        let Some(i) = self.cursor.or_else(|| self.selected.first().copied()) else {
            return;
        };
        let Some(item) = self.items.get(i) else {
            return;
        };
        self.rename_text = item.name.to_string_lossy().into_owned();
        self.renaming = Some((i, self.ui.root()));
        self.rebuild(apps);
    }

    pub fn commit_rename(&mut self, apps: &Apps) {
        let Some((i, field)) = self.renaming.take() else {
            return;
        };
        let text = self
            .ui
            .field_text(field)
            .map(str::to_owned)
            .unwrap_or_else(|| self.rename_text.clone());
        let Some(item) = self.items.get(i).cloned() else {
            self.rebuild(apps);
            return;
        };
        if text.is_empty() || OsStr::new(&text) == item.name {
            self.rebuild(apps);
            return;
        }
        // The new name keeps the old one's cell.
        self.positions.set(OsStr::new(&text), item.cell);
        self.positions.save();
        self.run(
            Job::Rename {
                path: item.path,
                name: OsString::from(text),
            },
            apps,
        );
    }

    pub fn cancel_rename(&mut self, apps: &Apps) {
        if self.renaming.take().is_some() {
            self.rebuild(apps);
        }
    }

    pub fn renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// Ctrl+Z: the last operation undone.
    pub fn undo_last(&mut self, apps: &Apps) {
        if self.busy {
            return;
        }
        if let Some(done) = self.undo.pop() {
            self.run(Job::Undo(done), apps);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    // ---- Operations ----------------------------------------------------------------

    /// Starts a job (on the operations thread, or at once without one); the folder is
    /// read again when it finishes.
    fn run(&mut self, job: Job, apps: &Apps) {
        if self.run_quiet(job) {
            self.reload(apps);
        }
    }

    /// Starts a job; true when it already finished (no thread).
    fn run_quiet(&mut self, job: Job) -> bool {
        let Some(roots) = self.roots.clone() else {
            return false;
        };
        match &self.io {
            Some(io) => {
                io.job(job, roots);
                self.busy = true;
                false
            }
            None => {
                let cancel = AtomicBool::new(false);
                let finished = io::run_job(job, &roots, now_secs(), &cancel, |_, _| {});
                self.finished(finished);
                true
            }
        }
    }

    /// A job finished: the undo stack, and made items placed from the pending cell.
    fn finished(&mut self, f: Finished) {
        self.busy = false;
        let undoing = matches!(f.job, Job::Undo(_));
        if let (Some(done), false) = (f.done, undoing) {
            self.undo.push(done);
            if self.undo.len() > UNDO_KEPT {
                self.undo.remove(0);
            }
        }
        if f.error.is_some() {
            eprintln!(
                "sash-shell: a desktop operation failed ({})",
                f.error.map_or("", |e| e.text())
            );
        }
        if let Some(start) = self.pending_cell.take() {
            let mut taken: HashSet<Cell> = self.items.iter().map(|it| it.cell).collect();
            for path in &f.made {
                if path.parent() != Some(self.folder.as_path()) {
                    continue;
                }
                let Some(name) = path.file_name() else {
                    continue;
                };
                if let Some(cell) = self.grid.free_from(start, |c| taken.contains(&c)) {
                    taken.insert(cell);
                    self.positions.set(name, cell);
                }
            }
            self.positions.save();
        }
    }

    /// Replies from the worker threads; true when the folder should be read again.
    pub fn drain(&mut self, apps: &Apps) {
        let Some(io) = &self.io else {
            return;
        };
        let replies = io.op_replies();
        let thumbs = io.thumbs();
        let mut reload = false;
        for reply in replies {
            if let OpReply::Finished(f) = reply {
                self.finished(f);
                reload = true;
            }
        }
        let mut changed = false;
        for thumb in thumbs {
            self.thumbs_asked.remove(&thumb.key);
            self.thumbs.insert(thumb.key, thumb.pixels.map(Rc::new));
            changed = true;
        }
        if reload {
            self.reload(apps);
        } else if changed {
            self.rebuild(apps);
        }
    }

    // ---- Drag and drop -------------------------------------------------------------

    /// The data of a drag of the selection (both formats file managers read, as Files).
    pub fn drag_transfer(&self) -> Transfer {
        clip_transfer(&self.movable(self.chosen()), false)
    }

    /// A drag of the selection started from `item` pressed at `at` (the shell started
    /// the compositor's drag).
    pub fn drag_started(&mut self, item: usize, at: (f64, f64)) {
        let Some(held) = self.items.get(item) else {
            return;
        };
        let mut indices: Vec<usize> = self.selected.iter().copied().collect();
        if indices.is_empty() {
            indices.push(item);
        }
        self.own_drag = Some(OwnDrag {
            press: at,
            held: held.name.clone(),
            from: held.cell,
            items: indices
                .into_iter()
                .filter_map(|i| self.items.get(i).map(|it| (it.name.clone(), it.cell)))
                .collect(),
        });
    }

    pub fn dragging(&self) -> bool {
        self.own_drag.is_some()
    }

    /// The folder item under (x, y) that is not being dragged.
    fn folder_at(&self, x: f64, y: f64) -> Option<usize> {
        let i = self.item_at(x, y)?;
        let item = &self.items[i];
        let dragged = self
            .own_drag
            .as_ref()
            .is_some_and(|d| d.items.iter().any(|(n, _)| *n == item.name));
        (item.folder && !dragged && !self.app_drag).then_some(i)
    }

    /// An app from the launcher is dragged (true) or that drag ended (false).
    pub fn set_app_drag(&mut self, on: bool, apps: &Apps) {
        self.app_drag = on;
        if !on {
            self.drag_left(apps);
        }
    }

    /// The app at `index` (launcher) was dropped at (x, y): a shortcut to it, placed at
    /// the cell under the pointer or the next free one (what Add to desktop makes).
    /// Returns whether it was made.
    pub fn app_dropped(&mut self, x: f64, y: f64, index: usize, apps: &Apps) -> bool {
        self.set_flash(None);
        if self.drop_target.take().is_some() {
            self.rebuild(apps);
        }
        if !self.ensure_folder() {
            return false;
        }
        let cell = self.grid.nearest(x, y).and_then(|c| {
            self.grid
                .free_from(c, |c| self.items.iter().any(|it| it.cell == c))
        });
        let path = match shortcut::add(&self.folder, apps, index) {
            Ok(path) => path,
            Err(e) => {
                eprintln!("sash-shell: the shortcut was not added ({})", e.kind());
                return false;
            }
        };
        if let (Some(cell), Some(name)) = (cell, path.file_name()) {
            self.positions.set(name, cell);
            self.positions.save();
        }
        self.reload(apps);
        true
    }

    /// The picture that follows the pointer while app `index` is dragged out of the
    /// launcher: its icon as a shortcut shows it (55), held by its middle.
    pub fn app_drag_picture(&mut self, index: usize, apps: &Apps) -> Option<DragIcon> {
        let id = apps.entries.get(index)?.id.clone();
        let item = Item {
            name: OsString::from(&id),
            path: self.folder.join(&id),
            folder: false,
            mime: String::new(),
            app: Some(id),
            cell: Cell::new(0, 0),
        };
        let mut ui = Ui::new(
            Node::stack().named("Drag picture"),
            *self.ui.theme(),
            Surface::Chrome,
        );
        let root = ui.root();
        let holder = ui.add(
            root,
            Node::stack()
                .width(Size::Fixed(ICON))
                .height(Size::Fixed(ICON))
                .align(Align::Center),
        );
        self.picture(&mut ui, holder, &item, apps);
        let scale = (self.ui.scale().ceil() as i32).max(1);
        DragIcon::from_ui(&mut ui, (ICON, ICON), scale, (ICON / 2, ICON / 2))
    }

    /// Where the held item lands for a pointer at `cell` (own drags: the group's
    /// arrangement; others: the cell or the next free one).
    fn landing(&self, cell: Cell) -> Option<Cell> {
        match &self.own_drag {
            Some(d) => {
                let moving: Vec<(usize, Cell)> = d
                    .items
                    .iter()
                    .enumerate()
                    .map(|(k, (_, c))| (k, *c))
                    .collect();
                let names: HashSet<&OsString> = d.items.iter().map(|(n, _)| n).collect();
                let stays = |c: Cell| {
                    self.items
                        .iter()
                        .any(|it| it.cell == c && !names.contains(&it.name))
                };
                let held = d.items.iter().position(|(n, _)| *n == d.held)?;
                self.grid
                    .land(d.from, cell, &moving, stays)
                    .into_iter()
                    .find(|(k, _)| *k == held)
                    .map(|(_, c)| c)
            }
            None => self
                .grid
                .free_from(cell, |c| self.items.iter().any(|it| it.cell == c)),
        }
    }

    /// A drag over the desktop: the flashlight and the folder under it, and what a
    /// drop would do (None: nothing).
    pub fn drag_over(&mut self, x: f64, y: f64, apps: &Apps) -> Option<DropAction> {
        let target = self.folder_at(x, y);
        let pointer = self.grid.nearest(x, y);
        let flash = pointer.map(|p| Flash {
            pointer: p,
            landing: if target.is_some() {
                None
            } else {
                self.landing(p)
            },
        });
        self.set_flash(flash);
        if target != self.drop_target {
            self.drop_target = target;
            self.rebuild(apps);
        }
        let own = self.own_drag.is_some();
        if pointer.is_none() && !own {
            return None;
        }
        Some(if own && target.is_none() {
            // Moving on the grid.
            DropAction::Move
        } else if self.modifiers.ctrl {
            DropAction::Copy
        } else if self.modifiers.shift || own {
            DropAction::Move
        } else {
            DropAction::Copy
        })
    }

    fn set_flash(&mut self, flash: Option<Flash>) {
        if flash == self.flash {
            return;
        }
        for f in [self.flash, flash].into_iter().flatten() {
            for (cell, _) in grid::lit(&self.grid, f.pointer) {
                self.damage.push(grow(self.grid.rect(cell), 1));
            }
            if let Some(c) = f.landing {
                self.damage.push(grow(self.grid.rect(c), 1));
            }
        }
        self.flash = flash;
    }

    pub fn drag_left(&mut self, apps: &Apps) {
        self.set_flash(None);
        if self.drop_target.take().is_some() {
            self.rebuild(apps);
        }
    }

    /// Something was dropped on the desktop at (x, y).
    pub fn dropped(
        &mut self,
        x: f64,
        y: f64,
        action: DropAction,
        data: Option<Received>,
        now: Duration,
        apps: &Apps,
    ) {
        self.set_flash(None);
        let target = self.folder_at(x, y);
        if self.drop_target.take().is_some() {
            self.rebuild(apps);
        }
        if let Some(d) = self.own_drag.clone() {
            self.landed = true;
            let sources: Vec<PathBuf> = d
                .items
                .iter()
                .map(|(n, _)| listing::child(&self.folder, n))
                .collect();
            match target {
                Some(t) => {
                    let dest = self.items[t].path.clone();
                    let sources = self.movable(sources);
                    self.run(
                        if action == DropAction::Copy {
                            Job::Copy { sources, dest }
                        } else {
                            Job::Move { sources, dest }
                        },
                        apps,
                    );
                }
                None => {
                    if let Some(cell) = self.grid.nearest(x, y) {
                        self.move_on_grid(&d, cell, (x - d.press.0, y - d.press.1), now, apps);
                    }
                }
            }
            return;
        }
        let paths = data
            .filter(|d| d.mime == uri::URI_LIST)
            .map(|d| uri::parse_uri_list(&d.bytes))
            .unwrap_or_default();
        let paths = self.movable(paths);
        if paths.is_empty() {
            return;
        }
        let dest = match target {
            Some(t) => self.items[t].path.clone(),
            None => {
                if !self.ensure_folder() {
                    return;
                }
                self.pending_cell = self.grid.nearest(x, y).and_then(|c| self.landing(c));
                self.folder.clone()
            }
        };
        // Nothing dropped where it already is.
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.parent() != Some(dest.as_path()) && *p != dest)
            .collect();
        if paths.is_empty() {
            return;
        }
        self.run(
            if action == DropAction::Move {
                Job::Move {
                    sources: paths,
                    dest,
                }
            } else {
                Job::Copy {
                    sources: paths,
                    dest,
                }
            },
            apps,
        );
    }

    /// The dragged items move on the grid: the held one to `cell`, the others keeping
    /// their places relative to it; each glides from where the drop left it.
    fn move_on_grid(
        &mut self,
        d: &OwnDrag,
        cell: Cell,
        delta: (f64, f64),
        now: Duration,
        apps: &Apps,
    ) {
        let names: HashSet<&OsString> = d.items.iter().map(|(n, _)| n).collect();
        let moving: Vec<(usize, Cell)> = d
            .items
            .iter()
            .enumerate()
            .map(|(k, (_, c))| (k, *c))
            .collect();
        let stays = |c: Cell| {
            self.items
                .iter()
                .any(|it| it.cell == c && !names.contains(&it.name))
        };
        let landed = self.grid.land(d.from, cell, &moving, stays);
        for (k, c) in &landed {
            self.positions.set(&d.items[*k].0, *c);
        }
        self.positions.save();
        // Where each was drawn at the drop: its old cell moved by the pointer's travel.
        let from: Vec<(OsString, Rect)> = d
            .items
            .iter()
            .map(|(n, c)| {
                let r = self.grid.rect(*c);
                (
                    n.clone(),
                    Rect::new(
                        r.x + delta.0.round() as i32,
                        r.y + delta.1.round() as i32,
                        r.w,
                        r.h,
                    ),
                )
            })
            .collect();
        self.now = now;
        self.reload(apps);
        if self.animated {
            for (name, rect) in from {
                if let Some(i) = self.items.iter().position(|it| it.name == name)
                    && let Some(node) = self.nodes.get(i).copied()
                {
                    self.ui.slide_from(node, rect, now, GLIDE);
                }
            }
            let d = self.ui.take_damage();
            self.push_device(d.rects());
        }
    }

    /// A drag the desktop started ended (dropped anywhere, or not).
    pub fn drag_ended(&mut self, apps: &Apps) {
        let landed = std::mem::take(&mut self.landed);
        self.own_drag = None;
        self.set_flash(None);
        // Another app may have moved the items away (its folder's watch reads that
        // too); a drop on the desktop itself was read already, and reading again
        // would end its glide.
        if !landed {
            self.reload(apps);
        }
    }

    /// The picture that follows the pointer in a drag of `count` items held on `item`
    /// at `at` (logical, on the desktop): the item's icon (or thumbnail) and, for two
    /// or more, the count on an accent badge (Files' drag picture at the desktop's
    /// icon size).
    pub fn drag_picture(
        &mut self,
        item: usize,
        at: (f64, f64),
        count: usize,
        apps: &Apps,
    ) -> Option<DragIcon> {
        let entry = self.items.get(item)?.clone();
        let size = ICON + BADGE_OUT;
        let mut ui = Ui::new(
            Node::stack().named("Drag picture"),
            *self.ui.theme(),
            Surface::Chrome,
        );
        let root = ui.root();
        let holder = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size))
                .padding(insets(BADGE_OUT, BADGE_OUT, 0, 0))
                .align(Align::Center),
        );
        self.picture(&mut ui, holder, &entry, apps);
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
        // The pointer keeps its place on the icon (the icon's middle when the press
        // was off it).
        let cell = self.grid.rect(entry.cell);
        let icon = Rect::new(cell.x + (cell.w - ICON) / 2, cell.y + PADDING.0, ICON, ICON);
        let inside = icon.contains(at.0.floor() as i32, at.1.floor() as i32);
        let hotspot = if inside {
            (
                (at.0 - f64::from(icon.x)).round() as i32,
                BADGE_OUT + (at.1 - f64::from(icon.y)).round() as i32,
            )
        } else {
            (ICON / 2, BADGE_OUT + ICON / 2)
        };
        let scale = (self.ui.scale().ceil() as i32).max(1);
        DragIcon::from_ui(&mut ui, (size, size), scale, hotspot)
    }

    // ---- Tests and the shell -------------------------------------------------------

    /// The item's cell widget (tests).
    pub fn node(&self, i: usize) -> Option<NodeId> {
        self.nodes.get(i).copied()
    }

    /// The index of the item named `name` (tests).
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.items.iter().position(|it| it.name == OsStr::new(name))
    }

    /// The cell of the item named `name` (tests).
    pub fn cell_of(&self, name: &str) -> Option<Cell> {
        self.index_of(name).map(|i| self.items[i].cell)
    }

    /// Whether a glide or another animation runs.
    pub fn animating(&self) -> bool {
        self.ui.animating()
    }

    /// A frame of a running glide.
    pub fn frame(&mut self, now: Duration) {
        self.now = now;
        self.ui.advance(now);
    }

    /// Sets the modifiers held (tests; the shell passes them as input).
    pub fn set_modifiers(&mut self, m: Modifiers) {
        self.modifiers = m;
    }
}

/// The rectangle between two points (logical, whole pixels).
pub fn box_rect(a: (f64, f64), b: (f64, f64)) -> Rect {
    let (x0, x1) = (a.0.min(b.0).floor() as i32, a.0.max(b.0).ceil() as i32);
    let (y0, y1) = (a.1.min(b.1).floor() as i32, a.1.max(b.1).ceil() as i32);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Files on the clipboard or in a drag: both formats file managers read.
pub fn clip_transfer(paths: &[PathBuf], cut: bool) -> Transfer {
    Transfer {
        data: vec![
            (uri::GNOME_COPIED.into(), uri::gnome_copied(paths, cut)),
            (uri::URI_LIST.into(), uri::uri_list(paths)),
        ],
    }
}

/// The colour of a squircle in the flashlight (tests).
pub fn flash_color(theme: &Theme, alpha: f32) -> Color {
    let c = sash_ui::theme::color(theme.tokens.overlay(Overlay::Strong));
    c.with_alpha(f32::from(c.a) / 255.0 * alpha)
}

#[cfg(test)]
mod tests;
