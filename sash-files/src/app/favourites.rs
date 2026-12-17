// SPDX-License-Identifier: Apache-2.0

//! The sidebar's Favourites (owner, 2026-12-17; docs/design.md, "FILES"): Home first
//! and fixed, then the folders of the shared GTK bookmarks file (crate::bookmarks),
//! else, while there is no file, Documents, Downloads and Pictures. Folders are added
//! from an item's menu or by dropping folders between the Favourites' rows, removed
//! from a favourite's menu (with Undo), and moved by dragging a favourite, from its
//! menu (Move up, Move down) or with Alt+Up and Alt+Down. Every change reads the file
//! again, makes that one change and writes it (other apps share it). Paths and labels
//! are client text: never logged.

use std::path::{Path, PathBuf};

use sash_text::ClientText;
use sash_ui::{
    Symbol, Text,
    app::Waker,
    theme::TextLevel,
    tree::{Node, NodeId, Paint, Size, TextStyle},
};

use super::{FilesApp, MenuKind, Message, Place, ROW, SIDEBAR, Target, Undo};
use crate::bookmarks::{self, Bookmarks, Read, WriteError};

/// The wake tag of the bookmarks watch (after drives' DRIVES_WAKE).
pub const FAVOURITES_WAKE: u64 = 5;
/// A drop this close to the edge between two Favourites rows goes between them (adds
/// the folders there); nearer a row's middle it goes into the row's folder
/// (docs/design.md, "FILES", PROPOSAL: the snap edge trigger's 8).
pub const INSERT_BAND: i32 = 8;
/// The insertion marker (PROPOSAL): an accent line 2 high, radius 1, the row's width,
/// centred on the edge between two rows.
const MARKER: i32 = 2;
/// The sidebar's padding (left 13, right 10): the rows' width.
const ROW_WIDTH: i32 = SIDEBAR - 13 - 10;

/// A favourite as the sidebar shows it.
#[derive(Clone, PartialEq)]
pub(super) struct Fav {
    pub path: PathBuf,
    /// The file's label for it.
    pub label: Option<String>,
    pub symbol: Symbol,
    /// A standard folder's own name (shown when there is no label).
    pub name: Option<&'static str>,
    /// Its folder is not there (shown dimmed, with "Missing").
    pub missing: bool,
}

/// What the window knows of the Favourites.
#[derive(Default)]
pub(super) struct FavState {
    /// The bookmarks file (None: kept in memory only; tests that pass none).
    pub file: Option<PathBuf>,
    /// The file as last read (None: there is no file).
    pub book: Option<Bookmarks>,
    /// The file is past the caps or not readable: the defaults show, nothing changes.
    pub unusable: bool,
    /// Shown while there is no file (Documents, Downloads, Pictures).
    pub defaults: Vec<PathBuf>,
    /// The standard folders: their symbols and names.
    pub standard: Vec<(PathBuf, Symbol, &'static str)>,
    pub shown: Vec<Fav>,
    pub watch: Option<bookmarks::Watch>,
    pub waker: Option<Waker>,
    /// A press on a favourite (where, which), until it moves far enough to drag.
    pub press: Option<(f64, f64, usize)>,
    /// The favourite being dragged to another place.
    pub dragging: Option<usize>,
    /// Where the marker shows: the edge before favourite n (the count: after the last).
    pub insert: Option<usize>,
    /// The folder of the favourite whose menu is open (its row may have moved by the
    /// time a row of the menu is chosen: the file changed on disk).
    pub menu_for: Option<PathBuf>,
}

impl FilesApp {
    /// Uses the bookmarks file at `file` (main.rs: the session's; tests: their own).
    pub fn with_bookmarks(mut self, file: Option<PathBuf>) -> Self {
        self.favs.file = file;
        self.favs.watch = None;
        self.reread_favourites();
        self
    }

    /// Starts following the file (the window's loop wakes on changes).
    pub(super) fn watch_favourites(&mut self, waker: Waker) {
        self.favs.waker = Some(waker);
        self.ensure_watch();
    }

    fn ensure_watch(&mut self) {
        if self.favs.watch.is_some() {
            return;
        }
        if let (Some(file), Some(waker)) = (&self.favs.file, &self.favs.waker) {
            let waker = waker.clone();
            self.favs.watch = bookmarks::Watch::start(file, move || waker.wake(FAVOURITES_WAKE));
        }
    }

    /// The watch saw the file change: read it again.
    pub(super) fn drain_favourites(&mut self) {
        if self.favs.watch.as_ref().is_some_and(|w| w.take_changed()) {
            self.reread_favourites();
        }
    }

    /// Reads the file again (a change on disk, the window gaining focus).
    pub fn reread_favourites(&mut self) {
        if let Some(file) = &self.favs.file {
            match bookmarks::read(file) {
                Read::Missing => {
                    self.favs.book = None;
                    self.favs.unusable = false;
                }
                Read::Found(b) => {
                    self.favs.book = Some(b);
                    self.favs.unusable = false;
                }
                Read::Unusable => {
                    self.favs.book = None;
                    self.favs.unusable = true;
                }
            }
        }
        self.ensure_watch();
        self.refresh_favourites();
    }

    /// The shown list from the file (or the defaults), with which folders are gone;
    /// redrawn only when it changed (a drag of a favourite then stops).
    fn refresh_favourites(&mut self) {
        let list: Vec<(PathBuf, Option<String>)> = match &self.favs.book {
            Some(b) => b.folders(self.home.as_deref()),
            None => self
                .favs
                .defaults
                .iter()
                .map(|p| (p.clone(), None))
                .collect(),
        };
        let shown: Vec<Fav> = list
            .into_iter()
            .map(|(path, label)| {
                let standard = self.favs.standard.iter().find(|(p, ..)| *p == path);
                Fav {
                    symbol: standard.map_or(Symbol::Folder, |s| s.1),
                    name: standard.map(|s| s.2),
                    missing: !path.is_dir(),
                    path,
                    label,
                }
            })
            .collect();
        if shown == self.favs.shown {
            return;
        }
        self.favs.shown = shown;
        if self.favs.dragging.take().is_some() || self.favs.press.is_some() {
            self.favs.press = None;
            self.favs.insert = None;
        }
        self.rebuild();
    }

    /// The favourite a menu's row acts on: the one the menu was opened for, where it
    /// is now (None: it is gone).
    pub(super) fn menu_favourite(&mut self, i: usize) -> Option<usize> {
        match self.favs.menu_for.take() {
            Some(path) => self.favs.shown.iter().position(|f| f.path == path),
            None => (i < self.favs.shown.len()).then_some(i),
        }
    }

    /// Reads the file, makes one change and writes it. False when nothing changed or
    /// it could not be saved (the message row says why).
    fn edit_favourites(&mut self, change: impl FnOnce(&mut Bookmarks) -> bool) -> bool {
        let fresh = match &self.favs.file {
            Some(file) => match bookmarks::read(file) {
                Read::Missing => None,
                Read::Found(b) => Some(b),
                Read::Unusable => {
                    self.favs.unusable = true;
                    self.favs.book = None;
                    self.refresh_favourites();
                    return self.favourites_error(
                        "Favourites cannot be changed: the bookmarks file is too large",
                    );
                }
            },
            None => self.favs.book.clone(),
        };
        if self.favs.unusable && self.favs.file.is_none() {
            return false;
        }
        self.favs.unusable = false;
        let mut book = fresh
            .clone()
            .unwrap_or_else(|| Bookmarks::of(&self.favs.defaults));
        if !change(&mut book) {
            self.favs.book = fresh;
            self.refresh_favourites();
            return false;
        }
        if let Some(file) = &self.favs.file {
            match bookmarks::write(file, &book) {
                Ok(_) => {}
                Err(WriteError::Link) => {
                    self.favs.book = fresh;
                    self.refresh_favourites();
                    return self.favourites_error(
                        "Favourites cannot be changed: the bookmarks file is a link",
                    );
                }
                Err(err) => {
                    if let WriteError::Io(kind) = err {
                        eprintln!("sash-files: the favourites were not saved: {kind}");
                    }
                    self.favs.book = fresh;
                    self.refresh_favourites();
                    return self.favourites_error("The favourites could not be saved.");
                }
            }
        }
        self.favs.book = Some(book);
        // The folder may have just been made: follow it from now on.
        self.ensure_watch();
        self.refresh_favourites();
        true
    }

    fn favourites_error(&mut self, text: &'static str) -> bool {
        self.message = Message::Error { text };
        self.rebuild();
        false
    }

    /// Whether `path` is a favourite (Home counts: it is always first).
    pub fn is_favourite(&self, path: &Path) -> bool {
        self.home.as_deref() == Some(path) || self.favs.shown.iter().any(|f| f.path == path)
    }

    /// The favourites shown after Home: each folder and whether it is missing (tests).
    pub fn favourites(&self) -> Vec<(PathBuf, bool)> {
        self.favs
            .shown
            .iter()
            .map(|f| (f.path.clone(), f.missing))
            .collect()
    }

    /// The path of the favourite shown at `at` (None: after the last).
    fn fav_path(&self, at: usize) -> Option<PathBuf> {
        self.favs.shown.get(at).map(|f| f.path.clone())
    }

    /// Adds the folders in `paths` that are not favourites yet before favourite `at`
    /// (None: after the last), in their order.
    pub fn add_favourites(&mut self, paths: Vec<PathBuf>, at: Option<usize>) {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.is_dir() && !self.is_favourite(p))
            .collect();
        if paths.is_empty() {
            return;
        }
        let before = at.and_then(|i| self.fav_path(i));
        let n = paths.len();
        if self.edit_favourites(|b| {
            let mut any = false;
            for p in &paths {
                any |= b.insert(p, before.as_deref());
            }
            any
        }) {
            self.message = Message::Done {
                text: if n == 1 {
                    "Added to Favourites".into()
                } else {
                    format!("Added {n} folders to Favourites")
                },
                undo: false,
            };
            self.rebuild();
        }
    }

    /// Removes favourite `i` (Undo puts it back where it was).
    pub fn remove_favourite(&mut self, i: usize) {
        let Some(path) = self.fav_path(i) else {
            return;
        };
        let before = self.fav_path(i + 1);
        let mut taken = None;
        if self.edit_favourites(|b| {
            taken = b.take(&path);
            taken.is_some()
        }) && let Some(taken) = taken
        {
            self.undo.push(Undo::Favourite { taken, before });
            if self.undo.len() > super::UNDO_KEPT {
                self.undo.remove(0);
            }
            self.message = Message::Done {
                text: "Removed from Favourites".into(),
                undo: true,
            };
            self.focus_after = Some(if i < self.favs.shown.len() {
                Target::Favourite(i)
            } else if i > 0 {
                Target::Favourite(i - 1)
            } else {
                Target::Go(Place::Folder(self.home.clone().unwrap_or_default()))
            });
            self.rebuild();
        }
    }

    /// Undo of a removal: the line goes back before the favourite that followed it.
    pub(super) fn put_back_favourite(&mut self, taken: bookmarks::Taken, before: Option<PathBuf>) {
        if self.edit_favourites(|b| b.put(taken, before.as_deref())) {
            self.message = Message::Done {
                text: "Put back in Favourites".into(),
                undo: false,
            };
            self.rebuild();
        }
    }

    /// Moves favourite `i` to the edge before favourite `to` (the count: after the
    /// last); the keyboard stays on it.
    pub fn move_favourite(&mut self, i: usize, to: usize) {
        let n = self.favs.shown.len();
        let to = to.min(n);
        if i >= n || to == i || to == i + 1 {
            return;
        }
        let Some(path) = self.fav_path(i) else {
            return;
        };
        let before = self.fav_path(to);
        if self.edit_favourites(|b| b.move_before(&path, before.as_deref())) {
            let now = self.favs.shown.iter().position(|f| f.path == path);
            self.focus_after = now.map(Target::Favourite);
            self.rebuild();
        }
    }

    pub fn favourite_up(&mut self, i: usize) {
        if i > 0 {
            self.move_favourite(i, i - 1);
        }
    }

    pub fn favourite_down(&mut self, i: usize) {
        self.move_favourite(i, i + 2);
    }

    /// The favourite with the keyboard (Alt+Up and Alt+Down, the Menu key).
    pub(super) fn focused_favourite(&self) -> Option<usize> {
        match self.ui.focused().and_then(|f| self.target(f)) {
            Some(Target::Favourite(i)) => Some(i),
            _ => None,
        }
    }

    // ---- Drawing -----------------------------------------------------------------

    /// Home and the favourites, with the insertion marker over them while something
    /// would go between two rows.
    pub(super) fn build_favourites(&mut self, side: NodeId) {
        let stack = self.ui.add(side, Node::stack().width(Size::Flex(1)));
        let rows = self.ui.add(stack, Node::column().width(Size::Flex(1)));
        let has_home = self.home.is_some();
        if let Some(home) = self.home.clone() {
            let place = Place::Folder(home);
            let selected = self.place == place;
            self.side_row(
                rows,
                Symbol::Home,
                "Home",
                Target::Go(place),
                selected,
                false,
            );
        }
        let shown = self.favs.shown.clone();
        for (i, fav) in shown.into_iter().enumerate() {
            let label: Text = match (&fav.label, fav.name) {
                (Some(l), _) => ClientText::new(l.as_bytes()).into(),
                (None, Some(name)) => name.into(),
                (None, None) => match fav.path.file_name() {
                    Some(n) => ClientText::new(std::os::unix::ffi::OsStrExt::as_bytes(n)).into(),
                    None => "/".into(),
                },
            };
            let selected =
                self.favs.dragging == Some(i) || self.place == Place::Folder(fav.path.clone());
            self.side_row(
                rows,
                fav.symbol,
                label,
                Target::Favourite(i),
                selected,
                fav.missing,
            );
        }
        if let Some(at) = self.favs.insert {
            let edge = (at + usize::from(has_home)) as i32 * ROW;
            self.ui.add(
                stack,
                Node::row()
                    .width(Size::Fixed(ROW_WIDTH))
                    .height(Size::Fixed(MARKER))
                    .radius(MARKER as f32 / 2.0)
                    .fill(Paint::Accent)
                    .at(0, (edge - MARKER / 2).max(0)),
            );
        }
    }

    /// A sidebar row's trailing "Missing" (a favourite whose folder is gone: the
    /// label dimmed too, so it never shows by colour alone).
    pub(super) fn missing_mark(&mut self, row: NodeId) {
        self.ui.add(
            row,
            Node::label("Missing")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Tertiary),
        );
    }

    // ---- Pointer -----------------------------------------------------------------

    /// The rows' rectangles: Home (when there is one), then each favourite.
    fn fav_rects(&self) -> (Option<sash_ui::Rect>, Vec<sash_ui::Rect>) {
        let rect = |t: &Target| {
            self.node_of(t)
                .and_then(|n| self.ui.tree().get(n))
                .map(|n| n.rect())
        };
        let home = self
            .home
            .clone()
            .and_then(|h| rect(&Target::Go(Place::Folder(h))));
        let favs = (0..self.favs.shown.len())
            .filter_map(|i| rect(&Target::Favourite(i)))
            .collect();
        (home, favs)
    }

    /// The edge a drop at (x, y) would go to: near the edge between two rows of
    /// Home and the favourites (within INSERT_BAND), else None (a row's middle drops
    /// into its folder).
    pub(super) fn fav_band(&self, x: f64, y: f64) -> Option<usize> {
        if self.favs.unusable {
            return None;
        }
        let (home, favs) = self.fav_rects();
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let inside_x = |r: &sash_ui::Rect| x >= r.x && x < r.x + r.w;
        // Each edge: the favourite after it, and its y.
        let mut edges: Vec<(usize, i32)> = Vec::new();
        if let Some(h) = home.filter(inside_x) {
            edges.push((0, h.y + h.h));
        }
        for (i, r) in favs.iter().enumerate().filter(|(_, r)| inside_x(r)) {
            edges.push((i, r.y));
            edges.push((i + 1, r.y + r.h));
        }
        if edges.is_empty() {
            return None;
        }
        edges
            .into_iter()
            .filter(|(_, e)| (y - e).abs() < INSERT_BAND)
            .min_by_key(|(_, e)| (y - e).abs())
            .map(|(at, _)| at)
    }

    /// While a favourite is dragged: the edge nearest the pointer (None: off the
    /// sidebar's Favourites).
    fn fav_drop_edge(&self, x: f64, y: f64) -> Option<usize> {
        let (home, favs) = self.fav_rects();
        let first = favs.first()?;
        let last = favs.last()?;
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let top = home.map_or(first.y, |h| h.y) - ROW / 2;
        let bottom = last.y + last.h + ROW / 2;
        if x < first.x || x >= first.x + first.w || y < top || y >= bottom {
            return None;
        }
        Some(
            favs.iter()
                .position(|r| y < r.y + r.h / 2)
                .unwrap_or(favs.len()),
        )
    }

    /// A press on favourite `i` may start moving it.
    pub(super) fn fav_press(&mut self, x: f64, y: f64, i: Option<usize>) {
        self.favs.press = i.map(|i| (x, y, i));
        self.favs.dragging = None;
        if self.favs.insert.take().is_some() {
            self.rebuild();
        }
    }

    /// Motion with a favourite held: past the drag distance it follows, with the
    /// marker where it would go. True while a favourite is dragged.
    pub(super) fn fav_motion(&mut self, x: f64, y: f64) -> bool {
        let started = self.favs.dragging.is_none();
        if started {
            let Some((px, py, i)) = self.favs.press else {
                return false;
            };
            if (x - px).hypot(y - py) < super::actions::DRAG_START || self.favs.unusable {
                return false;
            }
            self.favs.press = None;
            self.favs.dragging = Some(i);
        }
        let i = self.favs.dragging.unwrap_or(0);
        let edge = self.fav_drop_edge(x, y).filter(|&e| e != i && e != i + 1);
        // The first motion redraws the dragged row chosen; then only a new edge.
        if started || edge != self.favs.insert {
            self.favs.insert = edge;
            self.rebuild();
        }
        true
    }

    /// The release: a dragged favourite goes where the marker is. True when the
    /// release ended a drag (the widgets do not see it).
    pub(super) fn fav_release(&mut self) -> bool {
        self.favs.press = None;
        let Some(i) = self.favs.dragging.take() else {
            return false;
        };
        if let Some(to) = self.favs.insert.take() {
            self.move_favourite(i, to);
        }
        self.rebuild();
        true
    }

    /// Escape or the pointer leaving: a favourite drag stops where it was.
    pub(super) fn fav_cancel(&mut self) -> bool {
        self.favs.press = None;
        let was = self.favs.dragging.take().is_some();
        if was || self.favs.insert.is_some() {
            self.favs.insert = None;
            self.rebuild();
        }
        was
    }

    /// Whether a favourite is being dragged (tests).
    pub fn dragging_favourite(&self) -> bool {
        self.favs.dragging.is_some()
    }

    /// Where the insertion marker shows (tests).
    pub fn favourite_marker(&self) -> Option<usize> {
        self.favs.insert
    }

    /// A favourite's row (tests).
    pub fn favourite_node(&self, i: usize) -> Option<NodeId> {
        self.node_of(&Target::Favourite(i))
    }

    /// A favourite's menu (the right button on its row, the Menu key on it).
    pub(super) fn favourite_menu(&mut self, i: usize, ctl: &mut sash_ui::app::Ctl) {
        let anchor = self
            .node_of(&Target::Favourite(i))
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
            .unwrap_or_default();
        self.favs.menu_for = self.fav_path(i);
        self.open_menu_at(MenuKind::Favourite(i), anchor, ctl);
    }
}
