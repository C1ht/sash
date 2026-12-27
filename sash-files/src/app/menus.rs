// SPDX-License-Identifier: Apache-2.0

//! The menus (design 88; docs/design.md, "FILES' MENUS AND PROPERTIES"): what a file, a
//! folder, several, empty space, the Trash, a place, a drive and a tab offer. What cannot
//! be done is dimmed, never left out. "Open with" opens a menu beside it with the apps
//! that open the type, the usual one marked. Each is a popup; the look is the shell's
//! ("SHARED PANEL AND MENU LOOK"). Names are client text.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use nix::unistd::{AccessFlags, access};
use sash_ui::{
    Input, Key, Text, TextLevel, Ui, UiEvent, View,
    app::{Ctl, PopupSide, PopupSpec, SurfaceId},
    controls::{MENU_DIVIDER, MENU_PADDING, MENU_RADIUS},
    geometry::Rect,
    icon::Symbol,
    theme::Surface,
    tree::{AccessRole, Align, Insets, Node, NodeId, Size, TextStyle},
    window_bar::{self, Glyph, Row},
};

use super::{FilesApp, Place, Target, insets};
use crate::{
    drives::DriveId,
    listing::{Kind, SortBy},
    pack::{self, Pack},
};

/// A menu's width, "Open with"'s beside it, and what they are made of.
pub(super) const WIDTH: i32 = 233;
const SUB_WIDTH: i32 = 199;
const TO_WIDTH: i32 = 178;
const ROW: i32 = 34;
const ROW_RADIUS: f32 = 8.0;
const ROW_GAP: i32 = 10;
const TITLE: i32 = 25;
const GLYPH: i32 = 17;
const APP: i32 = 21;
const ARROW: i32 = 13;
/// How far under the bar the three dots' menu is.
const UNDER_BAR: i32 = 4;
/// How far the second menu lies over the first.
const OVER: i32 = 5;
/// The apps that open a type listed, at most; a list with more pieces than this scrolls.
const MAX_APPS: usize = 8;
const LONG: usize = 21;
const LONG_ROWS: i32 = 13;
/// As many files as Open and "Open with" open at once, at most.
pub(super) const MAX_OPENED: usize = 13;

/// Which menu: the three dots' and the empty space's (the folder's), the chosen items', a
/// favourite's (its place after Home), Home's, a drive's (None: the system's) or a tab's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Toolbar,
    Background,
    Items,
    Favourite(usize),
    Home,
    Drive(Option<usize>),
    Tab(usize),
    /// The kinds of archive, in Compress.
    Pack,
}

#[derive(Clone, PartialEq)]
pub(super) enum MenuAction {
    /// What did not fit in the bar.
    Bar(Target),
    Sort(SortBy),
    Reverse,
    Groups,
    Hidden,
    Places,
    Terminal,
    Open,
    /// Opens the menu beside it; an app there, by its desktop id; every app.
    With,
    App(String),
    AnotherApp,
    OpenInTab,
    /// Archives: taken apart here; the menu beside with the places, one of them, and
    /// one chosen in the file dialog.
    Extract,
    ExtractTo,
    ExtractAt(PathBuf),
    ExtractChoose,
    Compress,
    Pack(Pack),
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    NewFolder,
    NewTab,
    PutBack,
    DeleteForGood,
    EmptyTrash,
    AddFavourite,
    /// A tab at this folder, behind.
    TabAt(PathBuf),
    FavouriteUp(usize),
    FavouriteDown(usize),
    RemoveFavourite(usize),
    OpenSystem,
    OpenDrive(DriveId),
    Eject(DriveId),
    DuplicateTab(usize),
    LeaveTab(usize),
    AddTab(usize),
    CloseTab(usize),
    CloseOtherTabs(usize),
    /// Of the chosen items; of a folder.
    Properties,
    PropertiesOf(PathBuf),
}

/// What a menu is made of, from the top.
pub(super) enum Piece<T> {
    Row(Row<T>),
    Line,
    Title(Text),
}

/// One popup of rows.
pub(super) struct Panel<T> {
    pub ui: Ui,
    pub surface: SurfaceId,
    pub rows: Vec<(NodeId, T)>,
}

pub(super) struct Menu {
    pub kind: MenuKind,
    pub main: Panel<MenuAction>,
    pub beside: Option<Panel<MenuAction>>,
    /// The row it is beside.
    beside_of: Option<MenuAction>,
}

impl Menu {
    pub fn panel(&mut self, surface: SurfaceId) -> Option<&mut Panel<MenuAction>> {
        if self.main.surface == surface {
            return Some(&mut self.main);
        }
        self.beside.as_mut().filter(|p| p.surface == surface)
    }
}

impl Menu {
    pub fn animating(&self, surface: SurfaceId) -> bool {
        let mut panels = std::iter::once(&self.main).chain(&self.beside);
        panels.any(|p| p.surface == surface && p.ui.animating())
    }
}

/// What a key or the pointer did in a panel.
pub(super) enum Outcome<T> {
    Nothing,
    Close,
    Chosen(T),
}

impl<T: Clone> Panel<T> {
    /// Its size on the screen.
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// The rows that can be chosen.
    fn on(&self) -> Vec<NodeId> {
        let rows = self.rows.iter().map(|(n, _)| *n);
        rows.filter(|n| !self.ui.tree().is_disabled(*n)).collect()
    }

    fn focused_action(&self) -> Option<&T> {
        let f = self.ui.focused()?;
        self.rows.iter().find(|(n, _)| *n == f).map(|(_, a)| a)
    }

    /// The keys, the pointer, and a letter: the next row that starts with it.
    pub fn input(&mut self, input: Input, now: Duration, ctl: &mut Ctl) -> Outcome<T> {
        let key = matches!(input, Input::Key(_) | Input::Text(_));
        match &input {
            Input::Text(typed) => self.go_to_letter(typed),
            // Nothing has the keyboard yet: from the first, or the last.
            Input::Key(key @ (Key::Up | Key::Down)) if self.ui.focused().is_none() => {
                let on = self.on();
                let to = if *key == Key::Down {
                    on.first()
                } else {
                    on.last()
                };
                self.ui.set_focus(to.copied());
            }
            _ => {
                for rect in View::input(&mut self.ui, input, now).rects() {
                    ctl.damage(self.surface, *rect);
                }
            }
        }
        if let Some(f) = self.ui.focused().filter(|_| key) {
            self.ui.scroll_into_view(f);
        }
        let mut out = Outcome::Nothing;
        for event in self.ui.take_events() {
            match event {
                UiEvent::Activated(node) => {
                    if let Some((_, action)) = self.rows.iter().find(|(n, _)| *n == node) {
                        out = Outcome::Chosen(action.clone());
                    }
                }
                UiEvent::Escape => out = Outcome::Close,
                _ => {}
            }
        }
        for rect in self.ui.take_damage().rects() {
            ctl.damage(self.surface, *rect);
        }
        out
    }

    pub(super) fn go_to_letter(&mut self, typed: &str) {
        let small = |c: char| c.to_lowercase().next();
        let Some(letter) = typed.chars().next().filter(|c| c.is_alphanumeric()) else {
            return;
        };
        let begins: Vec<NodeId> = self
            .ui
            .semantics()
            .iter()
            .filter(|s| {
                let first = match s.name {
                    Some(Text::Own(o)) => o.chars().next(),
                    Some(Text::Client(c)) => c.for_assistive_technology().chars().next(),
                    None => None,
                };
                first.and_then(small) == small(letter)
            })
            .map(|s| s.id)
            .collect();
        let rows = self.on();
        let at = self
            .ui
            .focused()
            .and_then(|f| rows.iter().position(|n| *n == f))
            .map_or(0, |i| i + 1);
        let next = (0..rows.len())
            .map(|i| rows[(at + i) % rows.len()])
            .find(|n| begins.contains(n));
        if next.is_some() {
            self.ui.set_focus(next);
        }
    }

    /// Opened with the keyboard: it starts on the first row.
    pub fn start_on_first(&mut self) {
        let first = self.on().first().copied();
        self.ui.set_focus(first);
    }
}

fn row<T>(name: impl Into<Text>, glyph: Symbol, action: T, can: bool) -> Piece<T> {
    keyed(name, glyph, "", action, can)
}

fn keyed<T>(
    name: impl Into<Text>,
    glyph: Symbol,
    keys: &'static str,
    action: T,
    can: bool,
) -> Piece<T> {
    let row = Row::new(name, action).glyph(glyph).keys(keys);
    Piece::Row(row.disabled(!can))
}

impl<T> Piece<T> {
    fn danger(mut self) -> Self {
        if let Piece::Row(r) = &mut self {
            r.danger = true;
        }
        self
    }
}

impl FilesApp {
    /// A panel of `pieces`. The row `arrow` says opens another beside it.
    pub(super) fn panel<T: Clone>(
        &self,
        name: &'static str,
        width: i32,
        pieces: Vec<Piece<T>>,
        arrow: impl Fn(&T) -> bool,
    ) -> Panel<T> {
        let root = Node::column()
            .width(Size::Fixed(width))
            .padding(Insets::all(MENU_PADDING))
            .align(Align::Stretch);
        let mut ui = Ui::new(root, self.theme, Surface::Raised);
        ui.set_panel(MENU_RADIUS);
        ui.set_glass_kind(sash_theme::Glass::MenuOnPanel);
        ui.set_glass(self.glass);
        ui.set_flush();
        let mut list = Node::column()
            .width(Size::Flex(1))
            .group()
            .named(name)
            .access_role(AccessRole::Menu);
        if pieces.len() > LONG {
            list = list
                .height(Size::Fixed(LONG_ROWS * ROW))
                .scrolls("files.menu");
        }
        let root = ui.root();
        let list = ui.add(root, list);
        // A glyph's place is kept where another row has one.
        let glyphs = pieces
            .iter()
            .any(|p| matches!(p, Piece::Row(r) if r.glyph.is_some() || r.checked.is_some()));
        // Under apps' pictures a glyph has a picture's place, so the names line up.
        let pictures = pieces
            .iter()
            .any(|p| matches!(p, Piece::Row(r) if matches!(r.glyph, Some(Glyph::Own(_)))));
        let side = if pictures { APP } else { GLYPH };
        let mut rows = Vec::new();
        for piece in pieces {
            let r = match piece {
                Piece::Line => {
                    let (y, x) = MENU_DIVIDER;
                    let around = Node::row().width(Size::Flex(1)).padding(insets(y, x, y, x));
                    let around = ui.add(list, around);
                    ui.add(around, super::hairline().radius(0.0));
                    continue;
                }
                Piece::Title(text) => {
                    let title = Node::row()
                        .width(Size::Flex(1))
                        .height(Size::Fixed(TITLE))
                        .padding(insets(0, ROW_GAP, 0, ROW_GAP))
                        .align(Align::Center);
                    let title = ui.add(list, title);
                    let text = Node::label(text).text_style(TextStyle::LABEL);
                    ui.add(title, text.level(TextLevel::Secondary).width(Size::Flex(1)));
                    continue;
                }
                Piece::Row(r) => r,
            };
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .padding(insets(0, ROW_GAP, 0, ROW_GAP))
                .spacing(ROW_GAP)
                .align(Align::Center)
                .radius(ROW_RADIUS)
                .pressable(r.name.clone())
                .disabled(r.disabled)
                .access_role(AccessRole::MenuItem);
            if let Some(on) = r.checked {
                node = node.checked(on).access_role(AccessRole::MenuItemRadio);
            }
            if !r.keys.is_empty() {
                node = node.description(r.keys);
            }
            let id = ui.add(list, node);
            let level = match (r.disabled, r.danger) {
                (true, _) => TextLevel::Secondary,
                (_, true) => TextLevel::Danger,
                _ => TextLevel::Primary,
            };
            match (r.checked, r.glyph) {
                (Some(true), _) => {
                    let tick = Node::icon(self.symbol(Symbol::Check)).icon_size(GLYPH);
                    ui.add(id, tick.level(TextLevel::Accent));
                }
                (_, Some(Glyph::Symbol(s))) => {
                    let level = if r.danger {
                        level
                    } else {
                        TextLevel::Secondary
                    };
                    let glyph = Node::icon(self.symbol(s)).icon_size(GLYPH);
                    let place = Node::stack()
                        .width(Size::Fixed(side))
                        .height(Size::Fixed(side))
                        .align(Align::Center);
                    let place = ui.add(id, place);
                    ui.add(place, glyph.level(level));
                }
                (_, Some(Glyph::Own(picture))) => {
                    ui.add(id, Node::icon(picture).icon_size(APP));
                }
                (_, None) if glyphs => {
                    let room = Node::row().width(Size::Fixed(GLYPH));
                    ui.add(id, room.height(Size::Fixed(GLYPH)));
                }
                _ => {}
            }
            let label = Node::label(r.name).text_style(TextStyle::LABEL);
            ui.add(id, label.level(level).width(Size::Flex(1)));
            if !r.keys.is_empty() {
                let keys = Node::label(r.keys).text_style(TextStyle::SMALL);
                ui.add(id, keys.level(TextLevel::Secondary));
            }
            if arrow(&r.action) {
                let next = Node::icon(self.symbol(Symbol::ChevronRight)).icon_size(ARROW);
                ui.add(id, next.level(TextLevel::Secondary));
            }
            rows.push((id, r.action));
        }
        Panel {
            ui,
            surface: 0,
            rows,
        }
    }

    // ---- What each menu says -------------------------------------------------------

    /// Whether every chosen item's folder can be changed.
    fn can_change_chosen(&self, chosen: &[PathBuf]) -> bool {
        let mut folders: Vec<_> = chosen.iter().filter_map(|p| p.parent()).collect();
        folders.dedup();
        folders.into_iter().take(MAX_OPENED).all(can_change)
    }

    /// The folder a terminal, Paste and New folder act in.
    fn here(&self) -> Option<PathBuf> {
        self.folder().filter(|_| !self.in_trash())
    }

    pub(super) fn tab_room(&self) -> bool {
        self.tabs.len() < super::MAX_TABS
    }

    fn tab_piece(&self, folder: Option<PathBuf>) -> Piece<MenuAction> {
        let can = folder.is_some() && self.tab_room();
        let at = MenuAction::TabAt(folder.unwrap_or_default());
        row("Open in a new tab", Symbol::Plus, at, can)
    }

    fn place_pieces(
        &self,
        folder: Option<PathBuf>,
        i: usize,
        up: bool,
        down: bool,
        remove: bool,
    ) -> Vec<Piece<MenuAction>> {
        use MenuAction as A;
        vec![
            self.tab_piece(folder),
            Piece::Line,
            row("Move up", Symbol::ChevronUp, A::FavouriteUp(i), up),
            row("Move down", Symbol::ChevronDown, A::FavouriteDown(i), down),
            Piece::Line,
            row(
                "Remove from places",
                Symbol::Close,
                A::RemoveFavourite(i),
                remove,
            ),
        ]
    }

    fn pieces(&mut self, kind: MenuKind) -> Vec<Piece<MenuAction>> {
        use MenuAction as A;
        let line = || Piece::Line;
        match kind {
            MenuKind::Items if self.in_trash() => {
                let any = !self.chosen().is_empty();
                let delete = row("Delete for good", Symbol::Trash, A::DeleteForGood, any);
                vec![
                    row("Put back", Symbol::PutBack, A::PutBack, any),
                    delete.danger(),
                    line(),
                    properties(A::Properties, any),
                ]
            }
            MenuKind::Items => self.item_pieces(),
            MenuKind::Toolbar | MenuKind::Background => self.folder_pieces(kind),
            MenuKind::Favourite(i) => {
                let n = self.favs.shown.len();
                let can = !self.favs.unusable;
                let path = self.favs.shown.get(i).map(|f| f.path.clone());
                self.place_pieces(path, i, can && i > 0, can && i + 1 < n, can)
            }
            // Always the first, and always there.
            MenuKind::Home => self.place_pieces(self.home.clone(), 0, false, false, false),
            MenuKind::Drive(None) => vec![
                row("Open", Symbol::FolderOpen, A::OpenSystem, true),
                row("Eject", Symbol::Eject, A::OpenSystem, false),
                line(),
                properties(A::PropertiesOf(PathBuf::from("/")), true),
            ],
            MenuKind::Drive(Some(i)) => {
                let Some(d) = self.devices.list.get(i) else {
                    return Vec::new();
                };
                let there = d.mount.is_some();
                vec![
                    row("Open", Symbol::FolderOpen, A::OpenDrive(d.id.clone()), true),
                    row(
                        "Eject",
                        Symbol::Eject,
                        A::Eject(d.id.clone()),
                        d.can_eject && there,
                    ),
                    line(),
                    properties(A::PropertiesOf(d.mount.clone().unwrap_or_default()), there),
                ]
            }
            MenuKind::Pack => self.pack_pieces(),
            MenuKind::Tab(i) => {
                let many = self.tabs.len() > 1;
                let folder = matches!(self.tab_place(i), Place::Folder(d)
                    if !self.favs.unusable && !self.is_favourite(d)
                        && Some(d) != self.home.as_ref() && Some(d) != self.trash.as_ref());
                vec![
                    row(
                        "Duplicate",
                        Symbol::Plus,
                        A::DuplicateTab(i),
                        self.tab_room(),
                    ),
                    row(
                        "Move to its own window",
                        Symbol::ExternalLink,
                        A::LeaveTab(i),
                        self.can_leave(i),
                    ),
                    row("Add to places", Symbol::StarOutline, A::AddTab(i), folder),
                    line(),
                    keyed("Close", Symbol::Close, "Ctrl+W", A::CloseTab(i), true),
                    Piece::Row(Row::new("Close the others", A::CloseOtherTabs(i)).disabled(!many)),
                ]
            }
        }
    }

    fn item_pieces(&mut self) -> Vec<Piece<MenuAction>> {
        use MenuAction as A;
        let chosen = self.chosen_items();
        let paths: Vec<PathBuf> = chosen.iter().map(|it| it.path.clone()).collect();
        let any = !chosen.is_empty();
        let several = chosen.len() > 1;
        let folders = chosen
            .iter()
            .filter(|it| it.entry.kind == Kind::Folder)
            .count();
        let files = chosen
            .iter()
            .filter(|it| it.entry.kind == Kind::File)
            .count();
        let one_folder = !several && folders == 1;
        let few = any && folders + files == chosen.len() && chosen.len() <= MAX_OPENED;
        // One folder opens here; of several each needs a tab.
        let opens = few && (!several || folders + self.tabs.len() <= super::MAX_TABS);
        let movable =
            any && matches!(self.place, Place::Folder(_)) && self.can_change_chosen(&paths);
        let mut out = Vec::new();
        if several {
            out.push(Piece::Title(self.selection_text().into()));
        }
        let open = if one_folder {
            Symbol::FolderOpen
        } else {
            Symbol::ExternalLink
        };
        let archive = !several && chosen.iter().all(is_archive) && any;
        if archive {
            let here = paths[0].parent().is_some_and(can_change);
            out.extend([
                keyed("Extract here", Symbol::Archive, "Enter", A::Extract, here),
                row("Extract to", Symbol::CornerDownRight, A::ExtractTo, true),
            ]);
        } else {
            out.push(keyed("Open", open, "Enter", A::Open, opens));
        }
        if one_folder {
            out.push(row(
                "Open in a new tab",
                Symbol::Plus,
                A::OpenInTab,
                self.tab_room(),
            ));
            out.push(row(
                "Add to places",
                Symbol::StarOutline,
                A::AddFavourite,
                self.can_add_favourites(),
            ));
        } else {
            out.push(row("Open with", Symbol::Apps, A::With, few && folders == 0));
        }
        let rename = if several { "" } else { "F2" };
        let compresses = self.compress_dest().is_some_and(|d| can_change(&d));
        out.extend([
            Piece::Line,
            keyed("Cut", Symbol::Scissors, "Ctrl+X", A::Cut, movable),
            keyed("Copy", Symbol::Restore, "Ctrl+C", A::Copy, any),
            keyed(
                "Rename",
                Symbol::CursorText,
                rename,
                A::Rename,
                movable && !several,
            ),
            row("Compress", Symbol::FileZip, A::Compress, any && compresses),
            Piece::Line,
            keyed("Move to Trash", Symbol::Trash, "Delete", A::Trash, movable),
            properties(A::Properties, any),
        ]);
        out
    }

    fn folder_pieces(&mut self, kind: MenuKind) -> Vec<Piece<MenuAction>> {
        use MenuAction as A;
        let mut out = Vec::new();
        // What did not fit in the bar comes first.
        if kind == MenuKind::Toolbar && !self.moved.is_empty() {
            out.extend(self.moved.iter().map(|r| {
                Piece::Row(Row {
                    action: A::Bar(r.action.clone()),
                    name: r.name.clone(),
                    glyph: r.glyph.clone(),
                    keys: r.keys,
                    checked: r.checked,
                    disabled: r.disabled,
                    danger: r.danger,
                })
            }));
            out.push(Piece::Line);
        }
        let here = self.here();
        let tab_moved =
            kind == MenuKind::Toolbar && self.moved.iter().any(|r| r.action == Target::NewTab);
        if self.in_trash() {
            let full = !self.shown.is_empty();
            out.push(row("Empty Trash", Symbol::Trash, A::EmptyTrash, full).danger());
        } else {
            let can = here.as_deref().is_some_and(can_change);
            let paste = can && self.clip.is_some();
            out.extend([
                keyed(
                    "New folder",
                    Symbol::FolderPlus,
                    "Ctrl+Shift+N",
                    A::NewFolder,
                    can,
                ),
                keyed(
                    "New tab",
                    Symbol::Plus,
                    "Ctrl+T",
                    A::NewTab,
                    self.tab_room(),
                ),
                keyed("Paste", Symbol::Clipboard, "Ctrl+V", A::Paste, paste),
            ]);
            // Not twice: the bar's own row has the same name.
            if tab_moved {
                out.retain(|p| !matches!(p, Piece::Row(r) if r.action == A::NewTab));
            }
        }
        let r = &self.remembered;
        let sort = |name: &'static str, by: SortBy| {
            Piece::Row(Row::new(name, A::Sort(by)).checked(r.sort == by))
        };
        // Turned round from how a sorting starts; by date it says which end is first.
        let turned = r.ascending != r.sort.starts_ascending();
        let (order, on) = if r.sort == SortBy::Modified {
            ("Newest first", !turned)
        } else {
            ("Reverse order", turned)
        };
        let hidden = Row::new("Show hidden files", A::Hidden).keys("Ctrl+H");
        out.extend([
            Piece::Line,
            Piece::Title("Sort by".into()),
            sort("Name", SortBy::Name),
            sort("Date", SortBy::Modified),
            sort("Size", SortBy::Size),
            sort("Kind", SortBy::Kind),
            Piece::Line,
            Piece::Row(Row::new(order, A::Reverse).checked(on)),
            Piece::Row(Row::new("Show in groups", A::Groups).checked(r.groups)),
            Piece::Row(hidden.checked(r.hidden)),
        ]);
        let places = if self.sidebar.shown() {
            "Hide places"
        } else {
            "Show places"
        };
        out.push(keyed(places, Symbol::Sidebar, "Ctrl+B", A::Places, true));
        let terminal = here.is_some_and(|d| d.to_str().is_some()) && self.terminal().is_some();
        let folder = self.folder();
        let any = folder.is_some();
        out.extend([
            row("Open in Terminal", Symbol::Terminal, A::Terminal, terminal),
            Piece::Line,
            properties(A::PropertiesOf(folder.unwrap_or_default()), any),
        ]);
        out
    }

    /// "Open with"'s rows: the apps that open all the chosen files, the usual one first and
    /// marked; then every app.
    fn app_pieces(&mut self) -> Vec<Piece<MenuAction>> {
        let mut mimes: Vec<String> = Vec::new();
        for it in self.chosen_items() {
            if !mimes.contains(&it.mime) {
                mimes.push(it.mime);
            }
        }
        let (usual, found) = self.openers(&mimes);
        let mut out = Vec::new();
        for i in found.into_iter().take(MAX_APPS) {
            let r = self.app_row(i, MenuAction::App);
            out.push(Piece::Row(if Some(i) == usual {
                r.keys("Usual")
            } else {
                r
            }));
        }
        if !out.is_empty() {
            out.push(Piece::Line);
        }
        let every = MenuAction::AnotherApp;
        out.push(row("Another app", Symbol::Apps, every, true));
        out
    }

    /// "Extract to"'s rows: Home, Downloads, Pictures, and any folder.
    fn place_rows(&self) -> Vec<Piece<MenuAction>> {
        let home = self.home.as_deref();
        let place = |name, glyph, dir: Option<PathBuf>| {
            let can = dir.as_deref().is_some_and(|d| d.is_dir() && can_change(d));
            let at = MenuAction::ExtractAt(dir.unwrap_or_default());
            row(name, glyph, at, can)
        };
        let text = home.and_then(crate::places::user_dirs_text);
        let known = |key, name| crate::places::user_dir(text.as_deref(), home?, key, name);
        vec![
            place("Home", Symbol::Home, self.home.clone()),
            place(
                "Downloads",
                Symbol::Download,
                known("XDG_DOWNLOAD_DIR", "Downloads"),
            ),
            place(
                "Pictures",
                Symbol::Photo,
                known("XDG_PICTURES_DIR", "Pictures"),
            ),
            Piece::Line,
            row(
                "Choose a folder",
                Symbol::Folder,
                MenuAction::ExtractChoose,
                true,
            ),
        ]
    }

    /// An app as a row: its picture and its name.
    pub(super) fn app_row<T>(&mut self, index: usize, action: impl Fn(String) -> T) -> Row<T> {
        let loader = self.loader.clone();
        let apps = self.apps();
        let picture = sash_ui::icon::app_icon(&loader, apps, index);
        let id = apps.entries[index].id.clone();
        Row::new(apps.name(index), action(id)).glyph(picture)
    }

    /// Every app as a row (Another app).
    pub(super) fn every_app<T>(&mut self, action: impl Fn(String) -> T + Copy) -> Vec<Piece<T>> {
        let listed = self.apps().listed();
        listed
            .into_iter()
            .map(|i| Piece::Row(self.app_row(i, action)))
            .collect()
    }

    // ---- Opening and closing -------------------------------------------------------

    /// The three dots: opens their menu, or closes it.
    pub(super) fn open_menu(&mut self, ctl: &mut Ctl) {
        if self.menu.is_some() {
            self.close_menu(ctl);
            return;
        }
        let button = self.node_of(&Target::Menu);
        let node = button.and_then(|b| self.ui.tree().get(b));
        if let Some(dots) = node.map(|n| n.rect()) {
            // Ending where the dots end, 4 under the bar.
            let bottom = window_bar::HEIGHT + UNDER_BAR - MENU_PADDING;
            let x = dots.right() - WIDTH;
            let anchor = Rect::new(x, dots.y, WIDTH, bottom - dots.y);
            self.open_menu_at(MenuKind::Toolbar, anchor, ctl);
        }
    }

    fn build_menu(&mut self, kind: MenuKind) -> Panel<MenuAction> {
        let name = match kind {
            MenuKind::Toolbar | MenuKind::Background => "Folder actions",
            MenuKind::Items => "Item actions",
            MenuKind::Favourite(_) | MenuKind::Home => "Place actions",
            MenuKind::Drive(_) => "Drive actions",
            MenuKind::Tab(_) => "Tab actions",
            MenuKind::Pack => "Kind of archive",
        };
        let pieces = self.pieces(kind);
        self.panel(name, WIDTH, pieces, opens_beside)
    }

    /// Opens a menu at `anchor` (window coordinates; a single point is the pointer).
    pub(super) fn open_menu_at(&mut self, kind: MenuKind, anchor: Rect, ctl: &mut Ctl) {
        self.close_menu(ctl);
        // The place it is for, by its folder: its row may move while the menu is open.
        self.favs.menu_for = match kind {
            MenuKind::Favourite(i) => self.fav_path(i),
            _ => None,
        };
        let Some(parent) = self.surface else {
            return;
        };
        let mut main = self.build_menu(kind);
        let point = (anchor.w, anchor.h) == (1, 1);
        if self.ring {
            main.start_on_first();
        }
        let size = main.size();
        let (side, gap) = if point {
            (PopupSide::Corner, 0)
        } else {
            (PopupSide::Below, MENU_PADDING)
        };
        main.surface = ctl.create_popup(PopupSpec {
            parent,
            anchor,
            side,
            gap,
            size,
        });
        self.menu = Some(Menu {
            kind,
            main,
            beside: None,
            beside_of: None,
        });
        if kind == MenuKind::Toolbar {
            // The three dots stay pressed.
            self.rebuild();
        }
    }

    pub(super) fn close_menu(&mut self, ctl: &mut Ctl) {
        self.close_beside(ctl);
        if let Some(menu) = self.menu.take() {
            ctl.destroy(menu.main.surface);
            if menu.kind == MenuKind::Toolbar {
                self.rebuild();
            }
        }
    }

    fn close_beside(&mut self, ctl: &mut Ctl) {
        if let Some(panel) = self.menu.as_mut().and_then(|m| m.beside.take()) {
            ctl.destroy(panel.surface);
        }
    }

    /// The compositor closed a popup: whether it was one of the menu's.
    pub(super) fn menu_closed(&mut self, surface: SurfaceId) -> bool {
        let Some(menu) = &mut self.menu else {
            return false;
        };
        if menu.beside.as_ref().is_some_and(|p| p.surface == surface) {
            menu.beside = None;
            return true;
        }
        if menu.main.surface != surface {
            return false;
        }
        let toolbar = menu.kind == MenuKind::Toolbar;
        self.menu = None;
        if toolbar {
            self.rebuild();
        }
        true
    }

    /// The menu beside `row`, "Open with" or "Extract to"; for Another app the one with
    /// every app in its place.
    fn open_beside(&mut self, row: &MenuAction, ctl: &mut Ctl) {
        self.close_beside(ctl);
        let (name, width, pieces) = match row {
            MenuAction::ExtractTo => ("Extract to", TO_WIDTH, self.place_rows()),
            MenuAction::AnotherApp => ("Open with", SUB_WIDTH, self.every_app(MenuAction::App)),
            _ => ("Open with", SUB_WIDTH, self.app_pieces()),
        };
        let mut panel = self.panel(name, width, pieces, |_| false);
        panel.start_on_first();
        let size = panel.size();
        let Some(menu) = &mut self.menu else {
            return;
        };
        let rows = &menu.main.rows;
        let row = match row {
            MenuAction::AnotherApp => &MenuAction::With,
            row => row,
        };
        let with = rows.iter().find(|(_, a)| a == row);
        let Some(row) = with.and_then(|(n, _)| menu.main.ui.tree().get(*n)) else {
            return;
        };
        // Level with its row, over the menu's edge.
        panel.surface = ctl.create_popup(PopupSpec {
            parent: menu.main.surface,
            anchor: Rect::new(0, row.rect().y - 1, WIDTH, 1),
            side: PopupSide::Corner,
            gap: -OVER,
            size,
        });
        menu.beside = Some(panel);
    }

    pub(super) fn menu_event(
        &mut self,
        surface: SurfaceId,
        input: Input,
        now: Duration,
        ctl: &mut Ctl,
    ) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        let beside = menu.beside.as_ref().map(|p| p.surface);
        // Left goes back to the menu it came from; Right opens the one beside.
        if beside == Some(surface) && matches!(input, Input::Key(Key::Left | Key::Escape)) {
            self.close_beside(ctl);
            return;
        }
        let right = matches!(input, Input::Key(Key::Right));
        let Some(panel) = menu.panel(surface) else {
            return;
        };
        let mut outcome = panel.input(input, now, ctl);
        if right && let Some(a) = panel.focused_action().filter(|a| opens_beside(a)) {
            outcome = Outcome::Chosen(a.clone());
        }
        match outcome {
            Outcome::Nothing => return,
            Outcome::Close => self.close_menu(ctl),
            Outcome::Chosen(a) if opens_beside(&a) => {
                let open = menu.beside_of.as_ref() == Some(&a) && beside.is_some();
                if !open {
                    menu.beside_of = Some(a.clone());
                    self.open_beside(&a, ctl);
                } else if !right {
                    self.close_beside(ctl);
                }
                return;
            }
            Outcome::Chosen(MenuAction::AnotherApp) => {
                self.open_beside(&MenuAction::AnotherApp, ctl);
                return;
            }
            Outcome::Chosen(action) => {
                self.close_menu(ctl);
                self.menu_action(action, Some(ctl));
            }
        }
        self.sync_clipboard(ctl);
        self.flush(ctl);
    }

    /// Does what a row says.
    pub(super) fn menu_action(&mut self, action: MenuAction, ctl: Option<&mut Ctl>) {
        use MenuAction as A;
        match action {
            A::Bar(target) => self.act(target, ctl),
            A::Sort(by) => {
                if by != self.remembered.sort {
                    self.sort_by(by, by.starts_ascending());
                }
                self.resort();
            }
            A::Reverse => {
                self.sort_by(self.remembered.sort, !self.remembered.ascending);
                self.resort();
            }
            A::Groups => {
                self.remembered.groups = !self.remembered.groups;
                self.folded.clear();
                self.save_folder_view();
                self.resort();
            }
            A::Hidden => self.toggle_hidden(),
            A::Places => self.toggle_sidebar(),
            A::Terminal => {
                if let Some(dir) = self.here() {
                    self.open_terminal(dir, ctl);
                }
            }
            A::Open => self.open_chosen(None, ctl),
            A::App(id) => self.open_chosen(Some(&id), ctl),
            // They open the menu beside.
            A::With | A::AnotherApp | A::ExtractTo => {}
            A::Extract => self.extract(self.chosen(), None),
            A::ExtractAt(dir) => self.extract(self.chosen(), Some(&dir)),
            A::ExtractChoose => self.choose_folder(ctl),
            A::Compress => self.compress_chosen(),
            A::Pack(kind) => self.set_pack(kind),
            A::OpenInTab => {
                if let [path] = self.chosen().as_slice() {
                    self.open_behind(Place::Folder(path.clone()));
                }
            }
            A::TabAt(path) => self.open_behind(Place::Folder(path)),
            A::DuplicateTab(i) => self.duplicate_tab(i),
            A::LeaveTab(i) => self.leave_tab(i, false, ctl),
            A::AddTab(i) => {
                if let Some(Place::Folder(d)) = self.tabs.get(i).map(|_| self.tab_place(i).clone())
                {
                    self.add_favourites(vec![d], None);
                }
            }
            A::CloseTab(i) => self.close_tab(i),
            A::CloseOtherTabs(i) => self.close_other_tabs(i),
            A::Cut => self.copy_selection(true),
            A::Copy => self.copy_selection(false),
            A::Paste => self.paste(ctl),
            A::Rename => self.start_rename(),
            A::Trash => self.trash_selection(false),
            A::NewFolder => self.new_folder(),
            A::NewTab => self.new_tab(None),
            A::PutBack => self.restore_selection(),
            A::DeleteForGood => self.trash_selection(true),
            A::EmptyTrash => self.empty_trash(),
            A::AddFavourite => self.add_favourites(self.chosen(), None),
            A::FavouriteUp(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.favourite_up(i);
                }
            }
            A::FavouriteDown(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.favourite_down(i);
                }
            }
            A::RemoveFavourite(i) => {
                if let Some(i) = self.menu_favourite(i) {
                    self.remove_favourite(i);
                }
            }
            A::OpenSystem => self.go(Place::Folder(PathBuf::from("/"))),
            A::OpenDrive(id) => {
                if let Some(i) = self.devices.list.iter().position(|d| d.id == id) {
                    self.open_drive(i);
                }
            }
            A::Eject(id) => {
                if let Some(i) = self.devices.list.iter().position(|d| d.id == id) {
                    self.eject_drive(i);
                }
            }
            A::Properties => self.open_properties(None, ctl),
            A::PropertiesOf(path) => self.open_properties(Some(path), ctl),
        }
    }

    /// Whether "Add to places" can act: every chosen item is a folder and one at least is
    /// not a favourite yet (never in the Trash or Recent).
    fn can_add_favourites(&self) -> bool {
        if self.favs.unusable || self.in_trash() {
            return false;
        }
        let chosen = self.chosen_items();
        !chosen.is_empty()
            && chosen.iter().all(|it| it.entry.kind == Kind::Folder)
            && chosen.iter().any(|it| !self.is_favourite(&it.path))
    }

    // ---- Tests ---------------------------------------------------------------------

    /// The rows of a menu as it would open now: label and enabled (tests).
    pub fn menu_labels(&mut self, kind: MenuKind) -> Vec<(&'static str, bool)> {
        let rows = self.pieces(kind).into_iter().filter_map(|p| match p {
            Piece::Row(r) => Some(r),
            _ => None,
        });
        rows.filter_map(|r| match r.name {
            Text::Own(std::borrow::Cow::Borrowed(name)) => Some((name, !r.disabled)),
            _ => None,
        })
        .collect()
    }

    /// Does the action of the menu row `label` of a menu of `kind` (tests).
    pub fn menu_choose(&mut self, kind: MenuKind, label: &str) {
        let action = self.pieces(kind).into_iter().find_map(|p| match p {
            Piece::Row(r) if !r.disabled && matches!(&r.name, Text::Own(o) if o == label) => {
                Some(r.action)
            }
            _ => None,
        });
        if let Some(action) = action {
            self.menu_action(action, None);
        }
    }

    /// Opens what is chosen with the app `id` (tests).
    pub fn open_with_for_tests(&mut self, id: &str) {
        self.menu_action(MenuAction::App(id.to_owned()), None);
    }

    /// A menu of this kind as it would open now, or the one "Open with" opens (tests: what
    /// it looks like), after `typed` letters.
    pub fn menu_for_tests(&mut self, kind: MenuKind, with: bool, typed: &str) -> Ui {
        let mut panel = if with {
            let pieces = self.app_pieces();
            self.panel("Open with", SUB_WIDTH, pieces, |_| false)
        } else {
            self.build_menu(kind)
        };
        for c in typed.chars() {
            panel.go_to_letter(&c.to_string());
        }
        let (w, h) = panel.size();
        panel.ui.resize(w as i32, h as i32);
        panel.ui
    }

    /// The menu beside "Extract to" (tests).
    pub fn places_menu_for_tests(&mut self) -> Ui {
        let rows = self.place_rows();
        let mut panel = self.panel("Extract to", TO_WIDTH, rows, |_| false);
        let (w, h) = panel.size();
        panel.ui.resize(w as i32, h as i32);
        panel.ui
    }

    /// Takes the chosen archives apart in `dir`, as its rows do (tests).
    pub fn extract_to_for_tests(&mut self, dir: &Path) {
        self.menu_action(MenuAction::ExtractAt(dir.to_path_buf()), None);
    }

    /// The accessibility issues of a menu of this kind as it would open now (tests: every
    /// row named).
    pub fn menu_issues(&mut self, kind: MenuKind) -> String {
        let issues = self.menu_for_tests(kind, false, "").issues();
        if issues.is_empty() {
            String::new()
        } else {
            format!("{issues:?}")
        }
    }
}

/// Whether something can be put into, renamed in and taken out of `folder`.
/// The rows that open a menu beside this one.
fn opens_beside(action: &MenuAction) -> bool {
    matches!(action, MenuAction::With | MenuAction::ExtractTo)
}

/// An archive Files opens itself.
pub(super) fn is_archive(it: &crate::io::Item) -> bool {
    it.entry.kind == Kind::File && pack::stem(&it.entry.name).is_some()
}

fn can_change(folder: &Path) -> bool {
    access(folder, AccessFlags::W_OK | AccessFlags::X_OK).is_ok()
}

fn properties(action: MenuAction, can: bool) -> Piece<MenuAction> {
    keyed("Properties", Symbol::About, "Alt+Enter", action, can)
}
