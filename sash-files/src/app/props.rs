// SPDX-License-Identifier: Apache-2.0

//! Properties (design 88; docs/design.md, "FILES' MENUS AND PROPERTIES"): a small window
//! of its own over Files, so two can be compared. What it is, where, when, what opens it
//! and who can do what. A change counts at once; one to permissions can be undone, in
//! Files or here. What a folder holds is counted off the window's thread. Names and
//! places are client text.

use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

use sash_text::ClientText;
use sash_ui::{
    Input, Key, Modifiers, Pointer, Text, TextLevel, Ui, UiEvent, View,
    app::{Ctl, DialogSpec, PopupSide, PopupSpec, SurfaceId, Transfer, Waker, WindowSpec},
    controls::CONTROL_RADIUS,
    geometry::Rect,
    icon::Symbol,
    theme::{Overlay, Surface},
    tree::{AccessRole, Align, Node, NodeId, Paint, Size, TextStyle},
    window_bar::Row,
};

use super::{
    FilesApp, Place,
    menus::{Outcome, Panel, Piece},
    name_of, space,
};
use crate::{
    format,
    io::{self, Item, Job},
    listing::{self, Kind},
    ops, places,
    rights::{self, Change, Level, Who},
};

const WIDTH: i32 = 377;
/// The sides (the rows' own 10 included), the top and the bottom.
const SIDES: i32 = 21;
const IN_ROW: i32 = 10;
const TOP: i32 = 10;
const BOTTOM: i32 = 21;
const PICTURE: i32 = 89;
/// Several: three pictures, one beside the other by this much.
const PICTURES: (i32, i32) = (72, 34);
const ROW: i32 = 39;
const PRESSED_ROW: i32 = 44;
const TWO_LINES: i32 = 55;
const CHOICE: i32 = 34;
const COPY: i32 = 24;
const COPY_RADIUS: f32 = 6.0;
const GLYPH: i32 = 15;
const ARROW: i32 = 13;
const MENU: i32 = 199;
const MENU_GAP: i32 = 8;
/// Windows open at once, at most: the oldest goes.
const MAX_OPEN: usize = 8;
/// The apps listed, at most.
const MAX_APPS: usize = 8;
const COUNT_EVERY: Duration = Duration::from_millis(100);
const MIXED: &str = "Not the same for all";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    Permissions,
}

/// What a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Copy,
    OpensWith,
    Permissions,
    Back,
    Level(Who),
    Run(bool),
    Inside,
}

/// A row of its menus.
#[derive(Clone)]
enum Choice {
    App(String),
    EveryApp,
    Level(Who, Level),
}

pub(super) struct Props {
    pub surface: SurfaceId,
    ui: Ui,
    subjects: Vec<Item>,
    title: Option<Text>,
    /// Where they are, when it is one place.
    location: Option<PathBuf>,
    created: Option<i64>,
    /// A whole drive: its room instead of a size.
    drive: Option<places::Usage>,
    page: Page,
    controls: Vec<(NodeId, Does)>,
    /// What is in it, and the count going on.
    bytes: u64,
    counting: Option<Receiver<(u64, bool)>>,
    cancel: Arc<AtomicBool>,
    size_row: Option<NodeId>,
    /// The pointer is on Size: the bytes.
    exact: bool,
    copied: bool,
    menu: Option<Panel<Choice>>,
    modifiers: Modifiers,
}

impl Drop for Props {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Props {
    pub fn has(&self, surface: SurfaceId) -> bool {
        self.surface == surface || self.menu.as_ref().is_some_and(|m| m.surface == surface)
    }

    pub fn ui(&mut self, surface: SurfaceId) -> &mut Ui {
        match &mut self.menu {
            Some(m) if m.surface == surface => &mut m.ui,
            _ => &mut self.ui,
        }
    }

    pub fn animating(&self, surface: SurfaceId) -> bool {
        match &self.menu {
            Some(m) if m.surface == surface => m.ui.animating(),
            _ => self.ui.animating(),
        }
    }

    /// The compositor closed its menu; false: the window itself.
    pub fn menu_closed(&mut self, surface: SurfaceId) -> bool {
        self.menu.take_if(|m| m.surface == surface).is_some()
    }

    fn all(&self, kind: Kind) -> bool {
        self.subjects.iter().all(|it| it.entry.kind == kind)
    }

    /// The one type they all have, if files.
    fn mime(&self) -> Option<&str> {
        let first = &self.subjects.first()?.mime;
        (self.all(Kind::File) && self.subjects.iter().all(|it| &it.mime == first)).then_some(first)
    }
}

/// `what` of each of them, when it is the same.
fn common<T: PartialEq>(items: &[Item], what: impl Fn(&Item) -> T) -> Option<T> {
    let mut each = items.iter().map(what);
    let first = each.next()?;
    each.all(|v| v == first).then_some(first)
}

/// What `paths` hold, together: the bytes of the files, each once, never through a link or
/// on another drive. `report` gets the sum so far.
fn count(paths: &[PathBuf], cancel: &AtomicBool, mut report: impl FnMut(u64)) -> u64 {
    let mut total = 0;
    let mut seen = HashSet::new();
    for path in paths {
        let Ok(device) = std::fs::metadata(path).map(|m| m.dev()) else {
            continue;
        };
        let Ok(path) = std::fs::canonicalize(path) else {
            continue;
        };
        let mut left = vec![path];
        while let Some(at) = left.pop() {
            if cancel.load(Ordering::Relaxed) {
                return total;
            }
            let Ok(meta) = std::fs::symlink_metadata(&at) else {
                continue;
            };
            if meta.is_dir() && meta.dev() == device {
                if let Ok(inside) = std::fs::read_dir(&at) {
                    left.extend(inside.flatten().map(|e| e.path()));
                }
            } else if meta.is_file() && (meta.nlink() < 2 || seen.insert((meta.dev(), meta.ino())))
            {
                total += meta.len();
            }
            report(total);
        }
    }
    total
}

/// "2 documents, 1 spreadsheet": the most first; more than three kinds end in "others".
fn kinds(items: &[Item]) -> String {
    let mut counts: Vec<(&'static str, usize)> = Vec::new();
    for it in items {
        let kind = kind(it);
        match counts.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => counts.push((kind, 1)),
        }
    }
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let others: usize = counts.iter().skip(3).map(|(_, n)| n).sum();
    counts.truncate(3);
    if others > 0 {
        counts.push(("other", others));
    }
    let words: Vec<String> = counts
        .into_iter()
        .map(|(kind, n)| format!("{n} {kind}{}", if n == 1 { "" } else { "s" }))
        .collect();
    words.join(", ")
}

fn kind(it: &Item) -> &'static str {
    let m = it.mime.as_str();
    let any = |words: &[&str]| words.iter().any(|w| m.contains(w));
    match it.entry.kind {
        Kind::Folder => "folder",
        Kind::Other => "other",
        _ if m.starts_with("image/") => "picture",
        _ if m.starts_with("video/") => "video",
        _ if m.starts_with("audio/") => "sound",
        _ if any(&["spreadsheet", "excel", "csv"]) => "spreadsheet",
        _ if any(&["presentation", "powerpoint"]) => "presentation",
        _ if any(&["zip", "compress", "x-tar", "archive", "7z", "x-xz"]) => "archive",
        _ if m.starts_with("text/") || any(&["document", "pdf", "msword", "rtf", "epub"]) => {
            "document"
        }
        _ => "file",
    }
}

/// "28 Oct to today", or the one day.
fn days(items: &[Item], now: i64) -> String {
    let day = |secs: i64| {
        let when = format::when(secs, now);
        when.split(", ").next().unwrap_or_default().to_owned()
    };
    let dates = items.iter().map(|it| it.entry.modified);
    let (Some(first), Some(last)) = (dates.clone().min(), dates.max()) else {
        return String::new();
    };
    let (first, last) = (day(first), day(last));
    match last.as_str() {
        _ if first == last => first,
        "Today" | "Yesterday" => format!("{first} to {}", last.to_lowercase()),
        _ => format!("{first} to {last}"),
    }
}

impl FilesApp {
    /// Properties of the folder at `path`, else of what is chosen, else of the folder
    /// shown.
    pub(super) fn open_properties(&mut self, path: Option<PathBuf>, ctl: Option<&mut Ctl>) {
        let mut subjects = if path.is_none() {
            self.chosen_items()
        } else {
            Vec::new()
        };
        let mut title = None;
        let mut drive = None;
        if subjects.is_empty() {
            let shown = match &self.place {
                Place::Folder(dir) => Some(dir.clone()),
                Place::Recent => None,
            };
            let Some(path) = path.or(shown) else {
                return;
            };
            let name = path.file_name().unwrap_or(path.as_os_str()).to_owned();
            let entry = listing::entry(&path, name);
            title = Some(self.folder_words(&path));
            let whole = path == Path::new("/")
                || self
                    .devices
                    .list
                    .iter()
                    .any(|d| d.mount.as_deref() == Some(path.as_path()));
            if whole {
                drive = places::usage(&path);
            }
            let count = std::fs::read_dir(&path).ok().map(|d| {
                let shown = d.flatten().filter(|e| !listing::hidden(&e.file_name()));
                shown.take(io::COUNT_CAP + 1).count()
            });
            subjects.push(Item {
                entry,
                path,
                mime: crate::mime::FOLDER.to_owned(),
                count,
            });
        }
        // Something in the Trash: where it was.
        let place = |it: &Item| {
            let parent = it.path.parent()?;
            match (&self.trash, it.path.file_name()) {
                (Some(trash), Some(name)) if parent == trash => {
                    let info = ops::read_info(trash.parent()?, name).ok()?;
                    info.original.parent().map(Path::to_path_buf)
                }
                _ => Some(parent.to_path_buf()),
            }
        };
        let location = common(&subjects, place).flatten();
        let created = match subjects.as_slice() {
            [one] => std::fs::metadata(&one.path)
                .and_then(|m| m.created())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64),
            _ => None,
        };
        let created = created.map(|at| self.created_for_tests.unwrap_or(at));
        let bytes = subjects
            .iter()
            .filter(|it| it.entry.kind == Kind::File)
            .map(|it| it.entry.size)
            .sum();
        let folders: Vec<PathBuf> = subjects
            .iter()
            .filter(|it| it.entry.kind == Kind::Folder)
            .map(|it| it.path.clone())
            .collect();
        let mut props = Props {
            surface: 0,
            ui: Ui::new(Node::column(), self.theme, Surface::Page),
            subjects,
            title,
            location,
            created,
            drive,
            page: Page::Main,
            controls: Vec::new(),
            bytes,
            counting: None,
            cancel: Arc::new(AtomicBool::new(false)),
            size_row: None,
            exact: false,
            copied: false,
            menu: None,
            modifiers: Modifiers::default(),
        };
        if !folders.is_empty() && drive.is_none() {
            match ctl.as_ref().map(|c| c.waker()) {
                Some(waker) => props.start_counting(folders, waker),
                None => props.bytes += count(&folders, &props.cancel, |_| {}),
            }
        }
        let size = self.build_props(&mut props);
        if let Some(ctl) = ctl {
            let size = (WIDTH as u32, size.max(1) as u32);
            props.surface = ctl.create_dialog(
                WindowSpec {
                    title: "Properties".into(),
                    app_id: "sash-files".into(),
                    size,
                    min_size: size,
                    fills_bar: false,
                },
                DialogSpec {
                    within: self.surface,
                    ..DialogSpec::default()
                },
            );
            if self.props.len() >= MAX_OPEN {
                let oldest = self.props.remove(0);
                close(oldest, ctl);
            }
        }
        props.ui.resize(WIDTH, size);
        self.props.push(props);
    }

    pub(super) fn close_all_props(&mut self, ctl: &mut Ctl) {
        for props in std::mem::take(&mut self.props) {
            close(props, ctl);
        }
    }

    pub(super) fn close_props(&mut self, i: usize, ctl: &mut Ctl) {
        close(self.props.remove(i), ctl);
    }

    /// Whose window or menu `surface` is.
    pub(super) fn props_at(&self, surface: SurfaceId) -> Option<usize> {
        self.props.iter().position(|p| p.has(surface))
    }

    /// Changes one with all of the app at hand (its pictures, apps and icons).
    fn with_props(&mut self, i: usize, act: impl FnOnce(&mut Self, &mut Props)) {
        if i < self.props.len() {
            let mut props = self.props.remove(i);
            act(self, &mut props);
            self.props.insert(i, props);
        }
    }

    /// Everything about them again: after work, a count, another look.
    pub(super) fn refresh_props(&mut self, again: bool) {
        for i in 0..self.props.len() {
            self.with_props(i, |app, props| {
                if again {
                    for it in &mut props.subjects {
                        if let Ok(m) = std::fs::metadata(&it.path) {
                            it.entry.mode = m.mode();
                            it.entry.modified = m.mtime();
                            if m.is_file() {
                                it.entry.size = m.len();
                            }
                        }
                    }
                }
                app.build_props(props);
            });
        }
    }

    /// What the counts say now.
    pub(super) fn drain_counts(&mut self) {
        for i in 0..self.props.len() {
            self.with_props(i, |app, props| {
                let Some(from) = &props.counting else {
                    return;
                };
                let Some((bytes, done)) = from.try_iter().last() else {
                    return;
                };
                let files = props.subjects.iter();
                let files = files.filter(|it| it.entry.kind == Kind::File);
                props.bytes = bytes + files.map(|it| it.entry.size).sum::<u64>();
                if done {
                    props.counting = None;
                }
                app.build_props(props);
            });
        }
    }

    pub(super) fn damage_props(&mut self, ctl: &mut Ctl) {
        for props in &mut self.props {
            for rect in props.ui.take_damage().rects() {
                ctl.damage(props.surface, *rect);
            }
        }
    }

    // ---- Building ------------------------------------------------------------------

    /// Builds the page again; the height it would have.
    fn build_props(&mut self, props: &mut Props) -> i32 {
        let focused = props.ui.focused().and_then(|f| {
            let found = props.controls.iter().find(|(n, _)| *n == f);
            found.map(|(_, d)| *d)
        });
        let ring = props.ui.focus_visible();
        let size = props.ui.logical_size();
        let scale = props.ui.scale();
        let mut ui = Ui::new(
            Node::column().align(Align::Stretch).named("Properties"),
            self.theme,
            Surface::Page,
        );
        ui.set_scale(scale);
        ui.resize(size.0, size.1);
        ui.begin_batch();
        props.ui = ui;
        props.controls.clear();
        props.size_row = None;
        let root = props.ui.root();
        let edge = SIDES - IN_ROW;
        let page = Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .align(Align::Stretch)
            .padding(super::insets(TOP, edge, BOTTOM, edge))
            .scrolls("files.properties");
        let page = props.ui.add(root, page);
        match props.page {
            Page::Main => self.main_page(props, page),
            Page::Permissions => self.permissions_page(props, page),
        }
        props.ui.end_batch();
        let keep = focused.and_then(|d| {
            let found = props.controls.iter().find(|(_, c)| same(*c, d));
            found.map(|(n, _)| *n)
        });
        if ring {
            props.ui.set_focus(keep);
        } else {
            props.ui.focus_quietly(keep);
        }
        props.ui.natural_size_of(page).1
    }

    fn main_page(&mut self, props: &mut Props, page: NodeId) {
        self.props_picture(props, page);
        props.ui.add(page, space(13));
        let one = match props.subjects.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        };
        let title: Text = match (&props.title, &one) {
            (Some(t), _) => t.clone(),
            (None, Some(one)) => name_of(one).into(),
            _ => format::items(props.subjects.len()).into(),
        };
        let text = match title {
            Text::Client(c) => c,
            Text::Own(s) => ClientText::from(s.as_ref()),
        };
        let lines = props
            .ui
            .wrap(&text, TextStyle::SUBTITLE, WIDTH - 2 * SIDES, 2);
        for line in lines {
            let line = Node::label(line).text_style(TextStyle::SUBTITLE);
            middle(&mut props.ui, page, line, 22);
        }
        let words = match &one {
            None => kinds(&props.subjects),
            Some(one) => {
                let kind = self.kind_words(one);
                let more = match one.entry.kind {
                    Kind::Folder => self.detail(one),
                    _ => self
                        .dimensions
                        .get(&one.path)
                        .map(|(w, h)| format!("{w} x {h}"))
                        .unwrap_or_default(),
                };
                if more.is_empty() {
                    kind
                } else {
                    format!("{kind}, {more}")
                }
            }
        };
        let words = Node::label(ClientText::from(words.as_str()));
        let words = words
            .text_style(TextStyle::SMALL)
            .level(TextLevel::Secondary);
        middle(&mut props.ui, page, words, 17);
        props.ui.add(page, space(21));

        let size = match props.drive {
            Some(u) => format!("{} free of {}", format::size(u.free), format::size(u.total)),
            None if props.exact => format!("{} bytes", format::thousands(props.bytes as usize)),
            None => format::size(props.bytes),
        };
        props.size_row = Some(fact(&mut props.ui, page, "Size", size));
        if let Some(dir) = props.location.clone() {
            let text = places::display(&dir, self.home.as_deref());
            let text = ClientText::from(text.as_str());
            let row = fact(&mut props.ui, page, "Location", text);
            let (glyph, level) = if props.copied {
                (Symbol::Check, TextLevel::Accent)
            } else {
                (Symbol::Restore, TextLevel::Secondary)
            };
            let button = Node::row()
                .width(Size::Fixed(COPY))
                .height(Size::Fixed(COPY))
                .radius(COPY_RADIUS)
                .align(Align::Center)
                .padding(super::insets(0, 0, 0, (COPY - GLYPH) / 2))
                .pressable("Copy the location");
            let button = props.ui.add(row, button);
            let glyph = Node::icon(self.symbol(glyph)).icon_size(GLYPH);
            props.ui.add(button, glyph.level(level));
            props.controls.push((button, Does::Copy));
        }
        let now = sash_ui::clock::epoch_now();
        if let Some(at) = props.created {
            fact(&mut props.ui, page, "Created", format::when(at, now));
        }
        let modified = match &one {
            Some(one) => format::when(one.entry.modified, now),
            None => days(&props.subjects, now),
        };
        fact(&mut props.ui, page, "Modified", modified);
        if let Some(mime) = props.mime().map(str::to_owned) {
            let (usual, _) = self.openers(&[mime]);
            let name: Text = match usual {
                Some(i) => self.apps().name(i).into(),
                None => "Choose an app".into(),
            };
            let row = row(&mut props.ui, page, "Opens with", PRESSED_ROW);
            self.choice(props, row, "Opens with", name, false, Does::OpensWith);
        }
        self.permissions_row(props, page);
    }

    fn permissions_row(&mut self, props: &mut Props, page: NodeId) {
        let words = common(&props.subjects, |it| {
            let folder = it.entry.kind == Kind::Folder;
            rights::words(it.entry.mode, folder, it.entry.uid == self.me)
        })
        .unwrap_or(MIXED);
        line(&mut props.ui, page);
        let row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(PRESSED_ROW))
            .padding(super::insets(0, IN_ROW, 0, IN_ROW))
            .spacing(IN_ROW)
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .pressable("Permissions")
            .description(words);
        let row = props.ui.add(page, row);
        props
            .ui
            .add(row, Node::label("Permissions").text_style(TextStyle::LABEL));
        let value = Node::label(words)
            .text_style(TextStyle::SMALL)
            .level(TextLevel::Secondary);
        props.ui.add(row, value.width(Size::Flex(1)).text_end());
        let arrow = Node::icon(self.symbol(Symbol::ChevronRight)).icon_size(ARROW);
        props.ui.add(row, arrow.level(TextLevel::Secondary));
        props.controls.push((row, Does::Permissions));
    }

    /// A value that opens a menu: its words and an arrow.
    fn choice(
        &mut self,
        props: &mut Props,
        row: NodeId,
        name: &'static str,
        value: Text,
        disabled: bool,
        does: Does,
    ) {
        let button = Node::row()
            .height(Size::Fixed(CHOICE))
            .padding(super::insets(0, IN_ROW, 0, IN_ROW))
            .spacing(MENU_GAP)
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .pressable(name)
            .value_text(value.clone())
            .disabled(disabled)
            .access_role(AccessRole::ComboBox);
        let button = props.ui.add(row, button);
        let level = if disabled {
            TextLevel::Secondary
        } else {
            TextLevel::Primary
        };
        let value = Node::label(value).text_style(TextStyle::LABEL).level(level);
        props.ui.add(button, value);
        let arrow = Node::icon(self.symbol(Symbol::ChevronDown)).icon_size(ARROW);
        props.ui.add(button, arrow.level(TextLevel::Secondary));
        props.controls.push((button, does));
    }

    fn permissions_page(&mut self, props: &mut Props, page: NodeId) {
        let top = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(CHOICE))
            .spacing(5)
            .align(Align::Center);
        let top = props.ui.add(page, top);
        let back = Node::row()
            .width(Size::Fixed(CHOICE))
            .height(Size::Fixed(CHOICE))
            .radius(CONTROL_RADIUS)
            .align(Align::Center)
            .padding(super::insets(0, 0, 0, (CHOICE - 17) / 2))
            .pressable("Back");
        let back = props.ui.add(top, back);
        let glyph = Node::icon(self.symbol(Symbol::ChevronLeft)).icon_size(17);
        props.ui.add(back, glyph.level(TextLevel::Secondary));
        props.controls.push((back, Does::Back));
        let title = Node::label("Permissions")
            .text_style(TextStyle::new(15.0, 600))
            .access_role(AccessRole::Heading(1));
        props.ui.add(top, title);

        let mine = props.subjects.iter().all(|it| it.entry.uid == self.me);
        for who in Who::ALL {
            let level = common(&props.subjects, |it| rights::level(it.entry.mode, who));
            let words = level.map_or(MIXED, Level::words);
            let height = PRESSED_ROW;
            let row = if who == Who::You {
                plain_row(&mut props.ui, page, who.words(), height)
            } else {
                row(&mut props.ui, page, who.words(), height)
            };
            self.choice(
                props,
                row,
                who.words(),
                words.into(),
                !mine,
                Does::Level(who),
            );
        }
        if props.all(Kind::File) {
            let on = props.subjects.iter().all(|it| rights::runs(it.entry.mode));
            line(&mut props.ui, page);
            let row = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TWO_LINES))
                .padding(super::insets(0, IN_ROW, 0, IN_ROW))
                .align(Align::Center);
            let row = props.ui.add(page, row);
            let words = props.ui.add(row, Node::column().width(Size::Flex(1)));
            let text = |text, level| {
                Node::label(text)
                    .text_style(TextStyle::SMALL)
                    .level(level)
                    .height(Size::Fixed(17))
            };
            props
                .ui
                .add(words, text("Can run as a program", TextLevel::Primary));
            props.ui.add(
                words,
                text("For scripts and apps you trust", TextLevel::Secondary),
            );
            let switch = Node::toggle(on)
                .named("Can run as a program")
                .description("For scripts and apps you trust")
                .disabled(!mine);
            let switch = props.ui.add(row, switch);
            props.controls.push((switch, Does::Run(!on)));
        }
        if props.all(Kind::Folder) {
            line(&mut props.ui, page);
            let row = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(PRESSED_ROW))
                .padding(super::insets(0, IN_ROW, 0, IN_ROW))
                .align(Align::Center)
                .radius(CONTROL_RADIUS)
                .pressable("Do the same for everything inside")
                .disabled(!mine || !self.work.is_empty());
            let row = props.ui.add(page, row);
            let level = if mine {
                TextLevel::Primary
            } else {
                TextLevel::Secondary
            };
            let words = Node::label("Do the same for everything inside");
            props
                .ui
                .add(row, words.text_style(TextStyle::LABEL).level(level));
            props.controls.push((row, Does::Inside));
        }
        if !mine {
            props.ui.add(page, space(8));
            let note = Node::row().padding(super::insets(0, IN_ROW, 0, IN_ROW));
            let note = props.ui.add(page, note);
            let words = Node::label("Only its owner can change this.")
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary);
            props.ui.add(note, words);
        }
    }

    /// The picture in the middle: the thumbnail or the type's; of several the first three.
    fn props_picture(&mut self, props: &mut Props, page: NodeId) {
        let several = props.subjects.len() > 1;
        let shown = props.subjects.iter().take(3).cloned();
        let shown: Vec<Item> = shown.collect();
        let (each, step) = if several { PICTURES } else { (PICTURE, 0) };
        let width = each + step * (shown.len() as i32 - 1);
        let around = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Fixed(PICTURE))
            .align(Align::Center);
        let around = props.ui.add(page, around);
        let room = Node::stack()
            .width(Size::Fixed(width))
            .height(Size::Fixed(each));
        let room = props.ui.add(around, room);
        // The first one on top, in the middle of three.
        let mut order: Vec<(i32, &Item)> = shown
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let place = if shown.len() == 3 { [1, 0, 2][i] } else { i };
                (place as i32, it)
            })
            .collect();
        order.reverse();
        for (place, it) in order {
            let at = Node::stack()
                .at(place * step, 0)
                .width(Size::Fixed(each))
                .height(Size::Fixed(each))
                .align(Align::Center);
            let at = props.ui.add(room, at);
            let picture = io::has_thumbnail(&it.mime)
                .then(|| self.picture(&it.path, (each, each)))
                .flatten();
            match picture {
                Some((p, (w, h))) => {
                    let node = Node::stack().width(Size::Fixed(w)).height(Size::Fixed(h));
                    props.ui.add(at, node.radius(4.0).picture(p));
                }
                None => {
                    let icon = Node::icon(self.type_icon(it)).icon_size(each);
                    props.ui.add(at, icon);
                }
            }
        }
    }

    // ---- What is done in it --------------------------------------------------------

    pub(super) fn props_input(
        &mut self,
        i: usize,
        surface: SurfaceId,
        input: Input,
        now: Duration,
        ctl: &mut Ctl,
    ) {
        let Some(props) = self.props.get_mut(i) else {
            return;
        };
        if let Some(menu) = props.menu.as_mut().filter(|m| m.surface == surface) {
            match menu.input(input, now, ctl) {
                Outcome::Nothing => {}
                Outcome::Close => props.close_menu(ctl),
                Outcome::Chosen(choice) => {
                    props.close_menu(ctl);
                    self.props_choice(i, choice, Some(ctl));
                }
            }
            self.flush(ctl);
            return;
        }
        match &input {
            Input::Modifiers(m) => props.modifiers = *m,
            Input::Key(Key::Escape) | Input::Shortcut('w') => {
                self.close_props(i, ctl);
                return;
            }
            Input::Shortcut('z') => self.undo_last(),
            Input::Pointer(Pointer::Motion { y, .. }) => self.props_pointed(i, Some(*y)),
            Input::Pointer(Pointer::Leave) => self.props_pointed(i, None),
            _ => {}
        }
        if let Some(props) = self.props.get_mut(i) {
            for rect in View::input(&mut props.ui, input, now).rects() {
                ctl.damage(props.surface, *rect);
            }
        }
        self.props_react(i, Some(ctl));
        self.flush(ctl);
    }

    /// Size says the bytes while it is pointed at.
    fn props_pointed(&mut self, i: usize, y: Option<f64>) {
        let Some(props) = self.props.get_mut(i) else {
            return;
        };
        let row = props.size_row.and_then(|n| props.ui.tree().get(n));
        let on = match (row, y) {
            (Some(row), Some(y)) => {
                let r = row.rect();
                y >= f64::from(r.y) && y < f64::from(r.y + r.h)
            }
            _ => false,
        };
        if props.exact != on {
            props.exact = on;
            self.with_props(i, |app, props| {
                app.build_props(props);
            });
        }
    }

    fn props_react(&mut self, i: usize, mut ctl: Option<&mut Ctl>) {
        let Some(props) = self.props.get_mut(i) else {
            return;
        };
        for event in props.ui.take_events() {
            let UiEvent::Activated(node) = event else {
                continue;
            };
            let Some(props) = self.props.get(i) else {
                return;
            };
            if let Some((_, does)) = props.controls.iter().find(|(n, _)| *n == node) {
                self.props_do(i, *does, node, ctl.as_deref_mut());
            }
        }
    }

    fn props_do(&mut self, i: usize, does: Does, node: NodeId, ctl: Option<&mut Ctl>) {
        let Some(props) = self.props.get_mut(i) else {
            return;
        };
        match does {
            Does::Copy => {
                if let (Some(dir), Some(ctl)) = (&props.location, ctl) {
                    let text = std::os::unix::ffi::OsStrExt::as_bytes(dir.as_os_str()).to_vec();
                    ctl.set_clipboard(Transfer {
                        data: vec![
                            ("text/plain;charset=utf-8".to_owned(), text.clone()),
                            ("text/plain".to_owned(), text),
                        ],
                    });
                }
                props.copied = true;
            }
            Does::Permissions => props.page = Page::Permissions,
            Does::Back => props.page = Page::Main,
            Does::OpensWith | Does::Level(_) => {
                let pieces = self.props_pieces(i, does);
                self.props_menu(i, node, pieces, ctl);
                return;
            }
            Does::Run(on) => self.change_rights(i, Change::Run(on)),
            Does::Inside => self.change_rights(i, Change::Inside),
        }
        self.with_props(i, |app, props| {
            app.build_props(props);
        });
    }

    fn props_pieces(&mut self, i: usize, does: Does) -> Vec<Piece<Choice>> {
        let Some(props) = self.props.get(i) else {
            return Vec::new();
        };
        if let Does::Level(who) = does {
            let now = common(&props.subjects, |it| rights::level(it.entry.mode, who));
            let row = |l: Level| {
                Piece::Row(Row::new(l.words(), Choice::Level(who, l)).checked(now == Some(l)))
            };
            return Level::ALL.into_iter().map(row).collect();
        }
        let Some(mime) = props.mime().map(str::to_owned) else {
            return Vec::new();
        };
        let kind = self.kind_words(&props.subjects[0]);
        let every = format!("For every {kind}");
        let mut out = vec![Piece::Title(ClientText::from(every.as_str()).into())];
        let (usual, found) = self.openers(&[mime]);
        for app in found.into_iter().take(MAX_APPS) {
            let mut row = self.app_row(app, Choice::App).checked(Some(app) == usual);
            // A tick instead of the picture, as the design has it.
            row.glyph = None;
            out.push(Piece::Row(row));
        }
        out.push(Piece::Line);
        out.push(Piece::Row(Row::new("Another app", Choice::EveryApp)));
        out
    }

    fn props_menu(
        &mut self,
        i: usize,
        button: NodeId,
        pieces: Vec<Piece<Choice>>,
        ctl: Option<&mut Ctl>,
    ) {
        let mut panel = self.panel("Choices", MENU, pieces, |_| false);
        panel.start_on_first();
        let size = panel.size();
        let (Some(props), Some(ctl)) = (self.props.get_mut(i), ctl) else {
            return;
        };
        props.close_menu(ctl);
        let r = props.ui.tree().get(button).map(|n| n.rect());
        let r = r.unwrap_or_default();
        // Its right edge on the button's.
        panel.surface = ctl.create_popup(PopupSpec {
            parent: props.surface,
            anchor: Rect::new(r.x + r.w - MENU, r.y, MENU, r.h),
            side: PopupSide::Below,
            gap: MENU_GAP,
            size,
        });
        props.menu = Some(panel);
    }

    fn props_choice(&mut self, i: usize, choice: Choice, ctl: Option<&mut Ctl>) {
        match choice {
            Choice::EveryApp => {
                let found = self.props.get(i).and_then(|p| {
                    let button = p.controls.iter().find(|(_, d)| *d == Does::OpensWith);
                    button.map(|(n, _)| *n)
                });
                if let Some(button) = found {
                    let pieces = self.every_app(Choice::App);
                    self.props_menu(i, button, pieces, ctl);
                }
            }
            Choice::App(id) => {
                let mime = self.props.get(i).and_then(|p| p.mime()).map(str::to_owned);
                if let Some(mime) = mime {
                    self.make_usual(&mime, &id);
                }
            }
            Choice::Level(who, level) => self.change_rights(i, Change::Level(who, level)),
        }
        self.refresh_props(false);
    }

    fn change_rights(&mut self, i: usize, change: Change) {
        let Some(props) = self.props.get(i) else {
            return;
        };
        let paths = props.subjects.iter().map(|it| it.path.clone()).collect();
        self.run(Job::Permissions { paths, change });
    }

    /// Gives a type to another app, by Settings' own code.
    fn make_usual(&mut self, mime: &str, id: &str) {
        let list = match &self.lists {
            Some(lists) => lists.first().cloned(),
            None => sash_ui::user_files::user_mimeapps(),
        };
        let done = list.is_some_and(|l| sash_ui::user_files::set_default(&l, &[mime], id).is_ok());
        if !done {
            self.message = super::Message::Error {
                text: "The app could not be changed",
            };
            self.rebuild();
        }
    }

    // ---- Tests ---------------------------------------------------------------------

    /// The Properties windows (tests): each one's widgets.
    pub fn properties(&mut self) -> Vec<&mut Ui> {
        self.refresh_props(false);
        self.props.iter_mut().map(|p| &mut p.ui).collect()
    }

    /// Presses the control `name` of the newest Properties window (tests).
    pub fn properties_press(&mut self, name: &str) {
        let Some(i) = self.props.len().checked_sub(1) else {
            return;
        };
        let props = &self.props[i];
        // The control of that name: a label may say the same.
        let named: Vec<_> = props
            .ui
            .semantics()
            .into_iter()
            .filter(|s| matches!(s.name, Some(Text::Own(o)) if o == name) && !s.disabled)
            .map(|s| s.id)
            .collect();
        let found = props.controls.iter().find(|(n, _)| named.contains(n));
        if let Some((node, does)) = found.copied() {
            self.props_do(i, does, node, None);
        }
    }

    /// Chooses in the menu of the control `control` (tests): an app by its desktop id, a
    /// level by its words.
    pub fn properties_choose(&mut self, control: &str, choice: &str) {
        let i = self.props.len() - 1;
        let level = Level::ALL.into_iter().find(|l| l.words() == choice);
        let who = Who::ALL.into_iter().find(|w| w.words() == control);
        let choice = match (who, level) {
            (Some(who), Some(level)) => Choice::Level(who, level),
            _ => Choice::App(choice.to_owned()),
        };
        self.props_choice(i, choice, None);
    }

    /// The menu "Opens with" opens in the newest window, or a level's (tests: its look).
    pub fn properties_menu(&mut self, who: Option<Who>) -> Ui {
        let does = who.map_or(Does::OpensWith, Does::Level);
        let pieces = self.props_pieces(self.props.len() - 1, does);
        let mut panel = self.panel("Choices", MENU, pieces, |_| false);
        let (w, h) = panel.size();
        panel.ui.resize(w as i32, h as i32);
        panel.ui
    }

    /// The pointer at this height of the newest window (tests).
    pub fn properties_point(&mut self, y: Option<f64>) {
        self.props_pointed(self.props.len() - 1, y);
    }
}

impl Props {
    fn close_menu(&mut self, ctl: &mut Ctl) {
        if let Some(menu) = self.menu.take() {
            ctl.destroy(menu.surface);
        }
    }

    fn start_counting(&mut self, folders: Vec<PathBuf>, waker: Waker) {
        let (tell, counting) = channel();
        let cancel = self.cancel.clone();
        let started = std::thread::Builder::new()
            .name("files-count".into())
            .spawn(move || {
                let mut last = Instant::now();
                let total = count(&folders, &cancel, |sum| {
                    if last.elapsed() >= COUNT_EVERY {
                        last = Instant::now();
                        let _ = tell.send((sum, false));
                        waker.wake(io::LIST_WAKE);
                    }
                });
                let _ = tell.send((total, true));
                waker.wake(io::LIST_WAKE);
            });
        if started.is_ok() {
            self.counting = Some(counting);
        }
    }
}

/// The same control on a page built again (a switch says the other thing by then).
fn same(a: Does, b: Does) -> bool {
    a == b
        || matches!((a, b), (Does::Run(_), Does::Run(_)))
        || matches!(
            (a, b),
            (Does::Back, Does::Permissions) | (Does::Permissions, Does::Back)
        )
}

/// Its window goes, a menu of it first.
fn close(mut props: Props, ctl: &mut Ctl) {
    props.close_menu(ctl);
    ctl.destroy(props.surface);
}

/// The line above a row.
fn line(ui: &mut Ui, page: NodeId) {
    let around = Node::row()
        .width(Size::Flex(1))
        .padding(super::insets(0, IN_ROW, 0, IN_ROW));
    let around = ui.add(page, around);
    ui.add(
        around,
        super::hairline()
            .fill(Paint::Overlay(Overlay::Hover))
            .radius(0.0),
    );
}

/// A row with its quiet name, for a control at its end (whose own padding ends it).
fn plain_row(ui: &mut Ui, page: NodeId, name: &'static str, height: i32) -> NodeId {
    let row = Node::row()
        .width(Size::Flex(1))
        .height(Size::Fixed(height))
        .padding(super::insets(0, 0, 0, IN_ROW))
        .spacing(IN_ROW)
        .align(Align::Center);
    let row = ui.add(page, row);
    let name = Node::label(name)
        .text_style(TextStyle::SMALL)
        .level(TextLevel::Secondary);
    ui.add(row, name.width(Size::Flex(1)));
    row
}

fn row(ui: &mut Ui, page: NodeId, name: &'static str, height: i32) -> NodeId {
    line(ui, page);
    plain_row(ui, page, name, height)
}

/// A row with a value.
fn fact(ui: &mut Ui, page: NodeId, name: &'static str, value: impl Into<Text>) -> NodeId {
    line(ui, page);
    let row = Node::row()
        .width(Size::Flex(1))
        .height(Size::Fixed(ROW))
        .padding(super::insets(0, IN_ROW, 0, IN_ROW))
        .spacing(IN_ROW)
        .align(Align::Center);
    let row = ui.add(page, row);
    let name = Node::label(name)
        .text_style(TextStyle::SMALL)
        .level(TextLevel::Secondary);
    ui.add(row, name);
    let value = Node::label(value).text_style(TextStyle::SMALL);
    ui.add(row, value.width(Size::Flex(1)).text_end());
    row
}

/// A line of text in the middle.
fn middle(ui: &mut Ui, page: NodeId, text: Node, height: i32) {
    let around = Node::stack()
        .width(Size::Flex(1))
        .height(Size::Fixed(height))
        .align(Align::Center);
    let around = ui.add(page, around);
    ui.add(around, text);
}
