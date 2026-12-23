// SPDX-License-Identifier: Apache-2.0

//! The Disk Map, a sub-page of Storage (design 69; docs/design.md, "DISK
//! MAP"): a map of a disk where every box is a folder or a file and its size is the
//! space it takes, the way to the folder shown, the five kinds (click one to see only
//! that), what the chosen box is with what can be done to it, and the same folder as a
//! list.
//!
//! Counting (crate::count) starts when the page opens and stops when it is left; a
//! finished count is kept in memory until Settings closes, never on disk. What moves to
//! the Trash or is opened goes through crate::disk. Names and paths are client text:
//! never logged, no Debug output.

use std::{
    cell::Cell,
    ffi::OsStr,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use sash_files::ops::Trashed;
use sash_ui::{Input, Key, Pointer, anim, controls, input::Modifiers, tree::Painter};

use super::storage::{Action, PIECES};
use super::*;
use crate::{
    count::{Count, Counter, Disk, Item, Kind},
    disk::{Backend, Belongs, Change, Changed, Facts, Open, Wake, belongs},
    sources::size,
    treemap::{self, Area},
};

/// The wake of the count and of what moved to the Trash.
pub(super) const WAKE: u64 = 7;
/// The activation token for what is opened.
pub(super) const TOKEN: u64 = 7;

/// The map (docs/design.md, "DISK MAP"): its height, and the least it gets in a
/// short window before the list goes.
const HIGH: i32 = 480;
const LEAST_HIGH: i32 = 233;
/// The page's most width (the map grows with the window; PROPOSAL).
const WIDEST: i32 = 1220;
/// Between boxes, a folder's padding and its name's row.
const GAP: i32 = 2;
const PAD: i32 = 2;
const NAME_ROW: i32 = 24;
/// A box is no narrower; smaller ones are joined.
const LEAST: f64 = 8.0;
/// A folder shows what is in it from this size (PROPOSAL).
const OPENS: i32 = 55;
/// Levels of boxes at a time.
const LEVELS: u8 = 3;
const LIST_ROW: i32 = 39;
const LIST_NAME: i32 = 210;
const LIST_SHARE: i32 = 44;
const LIST_SIZE: i32 = 66;
/// Rows in the list at most, and those it needs room for to show at all (PROPOSAL).
const LIST_ROWS: usize = 34;
const LIST_LEAST: i32 = 2;
/// Everything of the page but the map and the list, from the window's top to its
/// bottom, and what the list wants under a full map (six rows).
const REST_HIGH: i32 = 258;
const LIST_WANTS: i32 = 6 * LIST_ROW + 8;
const INFO: i32 = 60;
const LEVEL_1_RADIUS: f32 = 8.0;
const INNER_RADIUS: f32 = 5.0;
const GLYPH_17: i32 = 17;
const CRUMB_WIDEST: i32 = 144;
const MENU: i32 = 233;
const ZOOM: Duration = anim::TRAVEL;
const DOUBLE: Duration = Duration::from_millis(400);

/// "Show all files": in the header from this width (PROPOSAL), else in the row under the
/// map; always in the grey box's row.
const ALL: &str = "Show all files";
const ALL_IN_HEADER: i32 = 480;
/// The home folder's Trash.
const TRASH: &str = ".local/share/Trash";

/// The grey box: what no one but root could look into, else what is no file at all.
fn hidden_name(count: &Count) -> &'static str {
    if count.all {
        "What the disk keeps for itself"
    } else {
        "Could not look inside"
    }
}

/// What a box is.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum What {
    /// A folder or a file.
    Item(PathBuf),
    /// The entries of a folder too small to show.
    Smaller(PathBuf),
    /// What could not be looked at.
    Hidden,
    /// What was not counted yet.
    Counting,
}

impl std::fmt::Debug for What {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            What::Item(_) => "Item",
            What::Smaller(_) => "Smaller",
            What::Hidden => "Hidden",
            What::Counting => "Counting",
        })
    }
}

/// What the page's controls do.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Act {
    /// Choose a box (`list`: its row in the list).
    Pick {
        what: What,
        list: bool,
    },
    /// Go into a folder, or up to one.
    Go(What),
    Again,
    /// Count everything, after a password.
    All,
    Stop,
    Only(Kind),
    Open(What),
    Show(What),
    Copy(What),
    Properties(What),
    App(String),
    Trash(What),
    Undo,
    Ask(bool),
    Empty,
}

fn target(act: Act) -> Target {
    Target::Act(PageAction::Storage(Action::Map(act)))
}

/// A box on the map (logical pixels from the map's corner).
#[derive(Clone)]
struct Tile {
    rect: Rect,
    level: u8,
    what: What,
    name: String,
    size: u64,
    kind: Option<Kind>,
    /// It shows what is in it (else it is one box).
    open: bool,
}

/// An entry of the folder shown, in the list and at the map's first level.
struct Entry<'a> {
    what: What,
    name: String,
    size: u64,
    kind: Option<Kind>,
    item: Option<&'a Item>,
}

/// After something went to the Trash.
struct After {
    trashed: Trashed,
    item: Item,
    /// The Trash's size.
    trash: u64,
}

struct Zoom {
    outer: Vec<(Rect, f32, sash_theme::Color)>,
    inner: Vec<(Rect, f32, sash_theme::Color)>,
    /// The inner map's box on the outer one.
    into: Rect,
    down: bool,
    start: Option<Duration>,
    /// 0: the outer map; 1: the inner one.
    at: Rc<Cell<f32>>,
    ground: sash_theme::Color,
}

/// The page's state (`SettingsApp::own.storage.map`).
#[derive(Default)]
pub(super) struct Map {
    backend: Option<Box<dyn Backend>>,
    wake: Option<Wake>,
    disk: Option<Disk>,
    counter: Option<Counter>,
    count: Option<Count>,
    /// `disk` holds the home folder: the Storage page shows this count too.
    home: bool,
    /// The home disk was counted since the Storage page was opened.
    fresh: bool,
    /// The counts finished since Settings opened (memory only).
    kept: HashMap<PathBuf, Count>,
    dir: PathBuf,
    chosen: Option<What>,
    facts: Facts,
    only: Option<Kind>,
    after: Option<After>,
    busy: bool,
    note: Option<&'static str>,
    changes: Option<(Sender<Changed>, Receiver<Changed>)>,
    /// A change to the Trash was made: the Storage page counts again.
    changed: bool,
    asking: bool,
    menu: Option<(What, (i32, i32))>,
    menu_node: Option<NodeId>,
    /// The window's size, for the map's.
    window: Option<(i32, i32)>,
    modifiers: Modifiers,
    now: Duration,
    pressed: Option<(What, Duration)>,
    pointer: Option<(f64, f64)>,
    /// Something came while the pointer was down: built again when it is let go.
    late: bool,
    node: Option<NodeId>,
    tiles: Vec<(NodeId, Tile)>,
    tip: Option<(NodeId, NodeId)>,
    /// Whether the count was waiting for a password when last looked at.
    asked: Option<bool>,
    zoom: Option<Zoom>,
    zoom_node: Option<NodeId>,
    opening: Option<Open>,
}

fn holds_home(disk: &Disk, path: &Path) -> bool {
    disk.home
        .as_deref()
        .is_some_and(|h| h != path && h.starts_with(path))
}

/// The folder above `dir` as the map shows it (what only holds the home folder is
/// left out: the home folder is at the top).
fn above(disk: &Disk, dir: &Path) -> Option<PathBuf> {
    if dir == disk.point {
        return None;
    }
    let mut up = dir.parent()?;
    while up != disk.point && holds_home(disk, up) {
        up = up.parent()?;
    }
    Some(if up.starts_with(&disk.point) {
        up.to_path_buf()
    } else {
        disk.point.clone()
    })
}

fn name_of(disk: &Disk, path: &Path) -> String {
    if path == disk.point {
        return disk.name.clone();
    }
    path.file_name()
        .unwrap_or(OsStr::new(""))
        .to_string_lossy()
        .into_owned()
}

/// The folders from the top down to `dir`, itself included.
fn way(disk: &Disk, dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![dir.to_path_buf()];
    while let Some(up) = above(disk, out.last().map_or(dir, PathBuf::as_path)) {
        out.push(up);
    }
    out.reverse();
    out
}

/// Where something is: "alex / Videos" (the disk's name at the top).
fn place(disk: &Disk, dir: &Path) -> String {
    let way = way(disk, dir);
    let names: Vec<String> = way.iter().skip(1).map(|p| name_of(disk, p)).collect();
    if names.is_empty() {
        disk.name.clone()
    } else {
        names.join(" / ")
    }
}

fn item_at<'a>(count: &'a Count, disk: &Disk, path: &Path) -> Option<&'a Item> {
    count.root.at(path.strip_prefix(&disk.point).ok()?)
}

/// A box's kind: by its place; a folder that belongs nowhere in particular goes by
/// what fills more than half of it.
fn kind_shown(disk: &Disk, path: &Path, item: &Item) -> Option<Kind> {
    let place = disk.kind(path, item.folder);
    if !item.folder
        || !matches!(place, None | Some(Kind::Other))
        || disk.home.as_deref() == Some(path)
    {
        return place;
    }
    let most = Kind::ALL
        .into_iter()
        .zip(item.kinds)
        .find(|(_, s)| *s > item.size / 2);
    most.map(|(k, _)| k).or(place)
}

/// What is in `dir`, biggest first, and what is not kept by name (entries, bytes).
fn entries<'a>(disk: &Disk, dir: &Path, item: &'a Item) -> (Vec<Entry<'a>>, (u64, u64)) {
    let mut out = Vec::new();
    let mut rest = item.rest;
    for kid in item.kids.iter() {
        let path = dir.join(&kid.name);
        if kid.folder && holds_home(disk, &path) {
            let (inner, r) = entries(disk, &path, kid);
            out.extend(inner);
            rest = (rest.0 + r.0, rest.1 + r.1);
            continue;
        }
        // A folder that is all one folder is shown as that one ("sash/target").
        let (mut path, mut kid, mut name) = (path, kid, name_of(disk, &dir.join(&kid.name)));
        while disk.home.as_deref() != Some(&path)
            && let Some(one) = kid.kids.first()
            && one.folder
            && one.size / 20 * 21 >= kid.size
        {
            rest.0 += kid.kids.len() as u64 - 1 + kid.rest.0;
            rest.1 += kid.size - one.size;
            let last = name.rsplit('/').next().unwrap_or("").to_owned();
            name = format!("{last}/{}", one.name.to_string_lossy());
            path.push(&one.name);
            kid = one;
        }
        out.push(Entry {
            name,
            kind: kind_shown(disk, &path, kid),
            what: What::Item(path),
            size: kid.size,
            item: Some(kid),
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.size));
    (out, rest)
}

/// The entries of the folder shown: at the top, also what the count did not find.
fn shown<'a>(disk: &Disk, dir: &Path, count: &'a Count) -> (Vec<Entry<'a>>, (u64, u64)) {
    let Some(item) = item_at(count, disk, dir) else {
        return (Vec::new(), (0, 0));
    };
    let (mut list, rest) = entries(disk, dir, item);
    if dir == disk.point && count.hidden() > 0 {
        let (what, name) = if count.done {
            (What::Hidden, hidden_name(count))
        } else {
            (What::Counting, "Still counting")
        };
        let hidden = count.hidden();
        let at = list.partition_point(|e| e.size > hidden);
        list.insert(
            at,
            Entry {
                what,
                name: name.into(),
                size: hidden,
                kind: None,
                item: None,
            },
        );
    }
    (list, rest)
}

fn smaller(files: bool, n: u64) -> String {
    match (n, files) {
        (0, _) => "Folders themselves".into(),
        (1, _) => "1 smaller item".into(),
        (n, true) => format!("{} smaller files", thousands(n)),
        (n, false) => format!("{} smaller items", thousands(n)),
    }
}

/// Lays `list` out in `area`, and what is in each folder inside its box.
fn lay(
    disk: &Disk,
    dir: &Path,
    (list, rest): (Vec<Entry<'_>>, (u64, u64)),
    area: Area,
    level: u8,
    out: &mut Vec<Tile>,
) {
    let sizes: Vec<u64> = list.iter().map(|e| e.size).collect();
    let (own, rects) = treemap::joined(&sizes, rest.1, area, LEAST);
    let inset = |a: Area| {
        let (x, y, w, h) = a.rounded();
        Rect::new(x + GAP / 2, y + GAP / 2, (w - GAP).max(0), (h - GAP).max(0))
    };
    let files = rest.0 == 0
        && list[own..]
            .iter()
            .all(|e| e.item.is_some_and(|i| !i.folder));
    let joined = (list.len() - own) as u64 + rest.0;
    for (e, r) in list.into_iter().take(own).zip(&rects) {
        let rect = inset(*r);
        let inner = e
            .item
            .filter(|i| i.folder && !i.kids.is_empty())
            .filter(|_| level < LEVELS && rect.w >= OPENS && rect.h >= OPENS);
        let path = match &e.what {
            What::Item(p) => p.clone(),
            _ => PathBuf::new(),
        };
        out.push(Tile {
            rect,
            level,
            what: e.what,
            name: e.name,
            size: e.size,
            kind: e.kind,
            open: inner.is_some(),
        });
        if let Some(item) = inner {
            let area = Area::new(
                f64::from(rect.x + PAD),
                f64::from(rect.y + NAME_ROW),
                f64::from(rect.w - 2 * PAD),
                f64::from(rect.h - NAME_ROW - PAD),
            );
            lay(
                disk,
                &path,
                entries(disk, &path, item),
                area,
                level + 1,
                out,
            );
        }
    }
    if let Some(r) = rects.get(own) {
        let rect = inset(*r);
        if joined > 0 && f64::from(rect.w.min(rect.h)) >= LEAST - f64::from(GAP) {
            out.push(Tile {
                rect,
                level,
                what: What::Smaller(dir.to_path_buf()),
                name: smaller(files, joined),
                size: sizes[own..].iter().sum::<u64>() + rest.1,
                kind: disk.kind(dir, true).or(Some(Kind::Other)),
                open: false,
            });
        }
    }
}

/// "1,214,380".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn counted(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// "14 March", or "2 May 2025" in another year.
fn day(secs: i64, this_year: i32) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let t = sash_ui::clock::local(secs)?;
    let month = MONTHS.get(t.month as usize)?;
    Some(if t.year == this_year {
        format!("{} {month}", t.day)
    } else {
        format!("{} {month} {}", t.day, t.year)
    })
}

fn ago(at: Instant) -> String {
    match at.elapsed().as_secs() / 60 {
        0 => "Counted just now".into(),
        1 => "Counted 1 minute ago".into(),
        m if m < 60 => format!("Counted {m} minutes ago"),
        m if m < 120 => "Counted 1 hour ago".into(),
        m => format!("Counted {} hours ago", m / 60),
    }
}

fn client(text: impl AsRef<str>) -> Text {
    Text::Client(ClientText::from(text.as_ref()))
}

/// Draws the two maps of a zoom (docs/design.md: the box grows to fill the map).
struct ZoomPainter {
    outer: Vec<(Rect, f32, sash_theme::Color)>,
    inner: Vec<(Rect, f32, sash_theme::Color)>,
    into: Rect,
    size: (i32, i32),
    at: Rc<Cell<f32>>,
    ground: sash_theme::Color,
}

impl Painter for ZoomPainter {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let t = self.at.get();
        canvas.fill(rect, sash_ui::theme::color(self.ground));
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let b = self.into;
        // What of the outer map shows.
        let view = (
            mix(0.0, b.x as f32),
            mix(0.0, b.y as f32),
            mix(w, b.w as f32).max(1.0),
            mix(h, b.h as f32).max(1.0),
        );
        let k = (w / view.2, h / view.3);
        let mut draw = |r: Rect, radius: f32, c: sash_theme::Color, inner: bool| {
            let f = if inner {
                (b.w as f32 / w, b.h as f32 / h)
            } else {
                (1.0, 1.0)
            };
            let o = if inner {
                (b.x as f32, b.y as f32)
            } else {
                (0.0, 0.0)
            };
            let left = ((r.x as f32 * f.0 + o.0 - view.0) * k.0 * s).round() as i32;
            let top = ((r.y as f32 * f.1 + o.1 - view.1) * k.1 * s).round() as i32;
            let right = ((r.right() as f32 * f.0 + o.0 - view.0) * k.0 * s).round() as i32;
            let bottom = ((r.bottom() as f32 * f.1 + o.1 - view.1) * k.1 * s).round() as i32;
            // Cut near the map: a box far larger than it is never drawn whole.
            let far = rect.w.max(rect.h);
            let (left, top) = (left.max(-far), top.max(-far));
            let (right, bottom) = (right.min(2 * far), bottom.min(2 * far));
            if right > left && bottom > top {
                canvas.fill_rounded(
                    Rect::new(rect.x + left, rect.y + top, right - left, bottom - top),
                    radius * s,
                    sash_ui::theme::color(c),
                );
            }
        };
        for (r, radius, c) in &self.outer {
            draw(*r, *radius, *c, false);
        }
        draw(
            Rect::sized(self.size.0, self.size.1),
            LEVEL_1_RADIUS,
            self.ground,
            true,
        );
        for (r, radius, c) in &self.inner {
            draw(*r, *radius, *c, true);
        }
    }
}

impl SettingsApp {
    /// Gives the Storage page's maps what they read and move with (main.rs: the real
    /// computer; tests: made-up disks).
    pub fn with_disks(mut self, backend: Box<dyn Backend>) -> Self {
        self.own.storage.map.backend = Some(backend);
        self
    }

    pub(super) fn maps_offered(&self) -> bool {
        self.own.storage.map.backend.is_some()
    }

    /// The loop's waker for the count (the window opened).
    pub(super) fn start_maps(&mut self, wake: Wake) {
        self.own.storage.map.wake = Some(wake);
    }

    fn map_shown(&self) -> bool {
        self.page == Page::Storage && self.sub.is_some() && self.own.storage.map.disk.is_some()
    }

    /// A map opened (`sub`: 1 the home disk's, then the other drives in their order).
    pub(super) fn open_map(&mut self, sub: u16) {
        let drive = sub.checked_sub(2).and_then(|i| {
            let usage = self.jobs.facts.usage.as_ref()?;
            let d = usage.drives.get(usize::from(i))?;
            Some((d.point.clone(), d.name.clone()))
        });
        let map = &mut self.own.storage.map;
        match drive {
            // The Storage page's count goes on here.
            None if map.home => map.reset(),
            None => map.open_home(),
            Some((point, name)) => {
                map.close();
                if let Some(b) = map.backend.as_mut() {
                    map.disk = Some(b.drive(&point, &name));
                }
                // A count kept from earlier shows at once.
                if !map.show_kept() {
                    map.start();
                }
            }
        }
        self.map_news();
    }

    /// The Storage page shows: the home disk is counted, once a visit. A count from
    /// earlier shows meanwhile.
    pub(super) fn home_count(&mut self) {
        let map = &mut self.own.storage.map;
        if map.home {
            map.reset();
        } else {
            map.open_home();
        }
        let stopped = map.count.as_ref().is_none_or(|c| !c.done);
        if map.counter.is_none() && !map.busy && (stopped || !map.fresh) {
            map.start();
        }
        self.map_news();
        self.ask_usage_again();
    }

    /// The Storage page was left: the count stops.
    pub(super) fn close_map(&mut self) {
        self.own.storage.map.close();
        self.own.storage.map.fresh = false;
        self.ask_usage_again();
    }

    /// After a change to the Trash.
    fn ask_usage_again(&mut self) {
        if std::mem::take(&mut self.own.storage.map.changed) && self.jobs.offered() {
            self.ask(jobs::Ask::Usage);
        }
    }

    /// The window's size changed: the map follows.
    pub fn set_map_window(&mut self, size: (u32, u32)) {
        let size = (size.0 as i32, size.1 as i32);
        if self.own.storage.map.window.replace(size) != Some(size) && self.map_shown() {
            self.own.storage.map.zoom = None;
            self.rebuild();
        }
    }

    /// The width of a page that is a map (wider than the others).
    pub(super) fn column_width(&self) -> i32 {
        if self.map_shown() {
            self.widest_content(WIDEST)
        } else {
            self.content_width
        }
    }

    fn map_kind_colour(&self, kind: Kind) -> sash_theme::Color {
        match kind {
            Kind::Other => sash_theme::MAP_OTHER,
            k => PIECES[k as usize].1.color(self.theme.tokens.mode),
        }
    }

    /// A box's fill, opaque.
    fn tile_fill(&self, t: &Tile) -> sash_theme::Color {
        let ground = self.theme.tokens.raised;
        let page = self.theme.tokens.page;
        match (t.open, t.kind) {
            (_, None) => sash_theme::over(self.theme.tokens.text.at(6), page),
            (true, Some(k)) => sash_theme::over(self.map_kind_colour(k).at(17), ground),
            (false, Some(k)) => {
                let full = sash_theme::over(self.map_kind_colour(k).at(46), ground);
                if self.dims(t) {
                    sash_theme::over(full.at(28), page)
                } else {
                    full
                }
            }
        }
    }

    /// Another kind is looked at: this box steps back.
    fn dims(&self, t: &Tile) -> bool {
        self.own
            .storage
            .map
            .only
            .is_some_and(|k| !t.open && t.kind != Some(k))
    }

    fn radius_of(t: &Tile) -> f32 {
        let most = if t.level == 1 {
            LEVEL_1_RADIUS
        } else {
            INNER_RADIUS
        };
        // A small box keeps its corners in proportion (docs/design.md, the radius rule).
        most.min(t.rect.w.min(t.rect.h) as f32 * 0.236)
    }

    /// The boxes of the folder shown, for a map `w` x `h`.
    fn lay_map(&self, w: i32, h: i32) -> Vec<Tile> {
        let map = &self.own.storage.map;
        let (Some(disk), Some(count)) = (&map.disk, &map.count) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        lay(
            disk,
            &map.dir,
            shown(disk, &map.dir, count),
            Area::new(0.0, 0.0, f64::from(w), f64::from(h)),
            1,
            &mut out,
        );
        out
    }

    /// The map's height and whether the list shows, at the window's height: the map
    /// gets shorter first, then the list goes.
    fn map_heights(&self) -> (i32, bool) {
        let window = self
            .own
            .storage
            .map
            .window
            .unwrap_or((0, WINDOW.1 as i32))
            .1;
        let room = window - REST_HIGH;
        let high = (room - LIST_WANTS).clamp(LEAST_HIGH, HIGH);
        (high, room - high >= LIST_LEAST * LIST_ROW)
    }

    // ---- The page ------------------------------------------------------------------

    pub(super) fn map_page(&mut self, column: NodeId) {
        let w = self.column_width();
        self.own.storage.map.node = None;
        self.own.storage.map.tiles.clear();
        self.own.storage.map.tip = None;
        self.own.storage.map.zoom_node = None;
        self.map_header(column, w);
        let Some(disk) = self.own.storage.map.disk.clone() else {
            self.ui.add(column, space(21));
            let group = self.group(column);
            self.note_row(group, "The disk could not be read.");
            return;
        };
        self.map_path_row(column, &disk, w);
        let (high, list) = self.map_heights();
        self.map_boxes(column, w, high);
        self.ui.add(column, space(11));
        self.map_info(column, &disk, w);
        if list {
            self.ui.add(column, space(8));
            self.map_list(column, &disk, w);
        }
    }

    fn map_header(&mut self, column: NodeId, w: i32) {
        self.sub_header(column, Target::Sub(None), "Disk Map");
        let Some(row) = self
            .targets
            .last()
            .and_then(|(back, _)| self.ui.tree().get(*back)?.parent())
        else {
            return;
        };
        let map = &self.own.storage.map;
        if map.disk.is_none() {
            return;
        }
        let running = map.counter.is_some();
        let note = match &map.count {
            _ if map.counter.as_ref().is_some_and(Counter::asking) => {
                Some("Waiting for the password".to_owned())
            }
            _ if running => Some("Counting".to_owned()),
            Some(c) => c.at.map(ago),
            None => None,
        };
        if let Some(note) = note
            && (w >= 480 && (running || !self.offers_all()) || w >= ALL_IN_HEADER + 89)
        {
            self.ui
                .add(row, Node::label(note).level(TextLevel::Secondary));
        }
        if self.offers_all() && w >= ALL_IN_HEADER {
            let all = controls::add_button(&mut self.ui, row, ALL, controls::Tone::Plain, None);
            self.ui.set_disabled(all, self.own.storage.map.busy);
            self.targets.push((all, target(Act::All)));
        }
        let id = if running {
            controls::add_button(&mut self.ui, row, "Stop", controls::Tone::Plain, None)
        } else {
            let id = self.ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(ROW))
                    .height(Size::Fixed(ROW))
                    .align(Align::Center)
                    .fill(Paint::Overlay(Overlay::Pressed))
                    .radius(ROW_RADIUS)
                    .pressable("Count again"),
            );
            self.ui.add(
                id,
                Node::icon(self.symbol(Symbol::Restart)).icon_size(GLYPH_17),
            );
            id
        };
        self.targets
            .push((id, target(if running { Act::Stop } else { Act::Again })));
    }

    /// Whether "Show all files" can still show more.
    fn offers_all(&self) -> bool {
        let map = &self.own.storage.map;
        map.counter.is_none() && map.count.as_ref().is_some_and(|c| !c.all)
    }

    fn wide(&mut self, text: &Text, style: TextStyle) -> i32 {
        self.ui.text_width(&text.shaped(), style).ceil() as i32
    }

    /// The way to the folder shown, and the kinds.
    fn map_path_row(&mut self, column: NodeId, disk: &Disk, w: i32) {
        self.ui.add(column, space(13));
        let dir = self.own.storage.map.dir.clone();
        let way = way(disk, &dir);
        let crumbs: Vec<(PathBuf, Text, i32)> = way
            .into_iter()
            .map(|p| {
                let name = client(name_of(disk, &p));
                let wide = self.wide(&name, TextStyle::HEADER).min(CRUMB_WIDEST) + 1;
                (p, name, wide)
            })
            .collect();
        let kinds: Vec<(Kind, &'static str, i32)> = Kind::ALL
            .iter()
            .zip(PIECES)
            .map(|(k, (name, _))| {
                let text: Text = name.into();
                (*k, name, self.wide(&text, TextStyle::LABEL) + 1 + 35)
            })
            .collect();
        let kinds_wide: i32 = kinds.iter().map(|k| k.2).sum();
        // A crumb: its name, 8 on both sides, a chevron before all but the first.
        let crumb = |c: &(PathBuf, Text, i32)| c.2 + 16 + 13;
        let least = crumbs.iter().map(crumb).sum::<i32>().min(233);
        let together = kinds_wide + least + 13 <= w;
        let room = if together { w - kinds_wide - 13 } else { w };
        // Too long: the folders in the middle are left out.
        let mut skip = 0;
        let long = |skip: usize| {
            crumbs
                .iter()
                .enumerate()
                .filter(|(i, _)| *i == 0 || *i > skip)
                .map(|(_, c)| crumb(c))
                .sum::<i32>()
                + if skip > 0 { 45 } else { 0 }
        };
        while skip + 2 < crumbs.len() && long(skip) > room {
            skip += 1;
        }
        let row = self.ui.add(
            column,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .align(Align::Center),
        );
        let path = self.ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW))
                .align(Align::Center),
        );
        let last = crumbs.len() - 1;
        for (i, (p, name, wide)) in crumbs.iter().enumerate() {
            if i > 0 && i <= skip {
                if i == skip {
                    self.path_chevron(path);
                    let id = self.ui.add(
                        path,
                        Node::row()
                            .height(Size::Fixed(ROW))
                            .padding(insets(0, 8, 0, 8))
                            .align(Align::Center)
                            .radius(ROW_RADIUS)
                            .pressable("The folder left out here"),
                    );
                    self.ui
                        .add(id, Node::label("…").level(TextLevel::Secondary));
                    self.targets
                        .push((id, target(Act::Go(What::Item(p.clone())))));
                }
                continue;
            }
            if i > 0 {
                self.path_chevron(path);
            }
            let label = Node::label(name.clone())
                .text_style(TextStyle::HEADER)
                .width(Size::Fixed(*wide));
            if i == last {
                let id = self.ui.add(
                    path,
                    Node::row()
                        .padding(insets(0, 8, 0, if i == 0 { 0 } else { 8 }))
                        .align(Align::Center),
                );
                self.ui.add(id, label);
            } else {
                let id = self.ui.add(
                    path,
                    Node::row()
                        .height(Size::Fixed(ROW))
                        .padding(insets(0, 8, 0, 8))
                        .align(Align::Center)
                        .radius(ROW_RADIUS)
                        .pressable(name.clone()),
                );
                self.ui.add(id, label.level(TextLevel::Secondary));
                self.targets
                    .push((id, target(Act::Go(What::Item(p.clone())))));
            }
        }
        let mut place = row;
        let mut left = if together { kinds_wide } else { 0 };
        for (kind, name, wide) in kinds {
            if left < wide {
                place = self.ui.add(
                    column,
                    Node::row().width(Size::Flex(1)).height(Size::Fixed(ROW)),
                );
                left = w;
            }
            left -= wide;
            let on = self.own.storage.map.only == Some(kind);
            let mut node = Node::row()
                .width(Size::Fixed(wide))
                .height(Size::Fixed(ROW))
                .padding(insets(0, 9, 0, 9))
                .spacing(8)
                .align(Align::Center)
                .radius(ROW_RADIUS)
                .pressable(name)
                .checked(on);
            if on {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.ui.add(place, node);
            let colour = self.map_kind_colour(kind);
            self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(9))
                    .height(Size::Fixed(9))
                    .radius(3.0)
                    .fill(Paint::Token(colour)),
            );
            self.ui.add(
                id,
                Node::label(name).text_style(TextStyle::LABEL).level(if on {
                    TextLevel::Primary
                } else {
                    TextLevel::Secondary
                }),
            );
            self.targets.push((id, target(Act::Only(kind))));
        }
        self.ui.add(column, space(8));
    }

    fn path_chevron(&mut self, parent: NodeId) {
        self.ui.add(
            parent,
            Node::icon(self.symbol(Symbol::ChevronRight))
                .icon_size(13)
                .level(TextLevel::Secondary),
        );
    }

    fn map_boxes(&mut self, column: NodeId, w: i32, h: i32) {
        let node = self.ui.add(
            column,
            Node::stack()
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .align(Align::Start)
                .group()
                .named("Map"),
        );
        self.own.storage.map.node = Some(node);
        let chosen = self.own.storage.map.chosen.clone();
        let mut tiles = Vec::new();
        for t in self.lay_map(w, h) {
            let is = chosen.as_ref() == Some(&t.what);
            let mut n = Node::column()
                .at(t.rect.x, t.rect.y)
                .width(Size::Fixed(t.rect.w))
                .height(Size::Fixed(t.rect.h))
                .fill(Paint::Token(self.tile_fill(&t)))
                .radius(Self::radius_of(&t))
                .pressable(client(format!("{}, {}", t.name, size(t.size))))
                .selected(is);
            if is {
                n = n.ring(Paint::Text(TextLevel::Primary), 2.0);
            }
            let id = self.ui.add(node, n);
            self.tile_text(id, &t);
            self.targets.push((
                id,
                target(Act::Pick {
                    what: t.what.clone(),
                    list: false,
                }),
            ));
            tiles.push((id, t));
        }
        if tiles.is_empty() {
            let text = if self.own.storage.map.counter.is_some() {
                "Counting what is on the disk…"
            } else {
                "Nothing here takes any space."
            };
            self.ui
                .add(node, Node::label(text).level(TextLevel::Secondary).at(8, 8));
        }
        self.own.storage.map.tiles = tiles;
        self.show_zoom();
    }

    /// A box's name and size, as far as they fit.
    fn tile_text(&mut self, id: NodeId, t: &Tile) {
        let ink = self.theme.tokens.text;
        let dim = self.dims(t);
        let level = |alpha: u8| {
            let alpha = if dim {
                (u16::from(alpha) * 28 / 100) as u8
            } else {
                alpha
            };
            TextLevel::Fixed(sash_theme::over(ink.at(alpha), self.tile_fill(t)))
        };
        let (strong, soft) = (level(100), level(if t.open { 72 } else { 76 }));
        let r = t.rect;
        let name = client(&t.name);
        if t.open {
            let row = self.ui.add(
                id,
                Node::row()
                    .height(Size::Fixed(NAME_ROW))
                    .width(Size::Flex(1))
                    .padding(insets(0, 8, 0, 8))
                    .spacing(8)
                    .align(Align::Center),
            );
            let bytes: Text = size(t.size).into();
            let room = r.w - 16;
            let wide = self.wide(&name, TextStyle::LABEL) + 1;
            let fits = wide + 8 + self.wide(&bytes, TextStyle::SMALL) < room;
            self.ui.add(
                row,
                Node::label(name)
                    .text_style(TextStyle::LABEL)
                    .level(strong)
                    .width(Size::Fixed(wide.min(room))),
            );
            if fits {
                self.ui.add(row, Node::label(bytes).level(soft));
            }
            return;
        }
        if r.w < 34 || r.h < 22 {
            return;
        }
        let room = r.w - 13;
        let lines = |ui: &mut Ui, top: i32| {
            ui.add(
                id,
                Node::column()
                    .width(Size::Fixed(r.w))
                    .padding(insets(top, 5, 0, 8)),
            )
        };
        if t.what == What::Counting && r.w >= 144 && r.h >= 89 {
            let col = lines(&mut self.ui, 8);
            let line = |ui: &mut Ui, text: Text, style, level| {
                ui.add(
                    col,
                    Node::label(text)
                        .text_style(style)
                        .level(level)
                        .width(Size::Fixed(room)),
                );
            };
            let big = TextStyle::new(17.0, 600);
            line(&mut self.ui, name, big, strong);
            let said: Text = format!(
                "{} of the disk is left. You can already open what is on the map.",
                size(t.size)
            )
            .into();
            let most = ((r.h - 34) / 20).clamp(1, 4) as usize;
            for l in self.ui.wrap(&said.shaped(), TextStyle::SMALL, room, most) {
                line(&mut self.ui, l.into(), TextStyle::SMALL, soft);
            }
            return;
        }
        let two = r.h >= 44;
        let col = lines(&mut self.ui, if two { 4 } else { ((r.h - 18) / 2).max(0) });
        self.ui.add(
            col,
            Node::label(name)
                .text_style(TextStyle::LABEL)
                .level(strong)
                .width(Size::Fixed(room)),
        );
        let bytes: Text = size(t.size).into();
        if two && self.wide(&bytes, TextStyle::SMALL) <= room {
            self.ui
                .add(col, Node::label(bytes).level(soft).width(Size::Fixed(room)));
        }
    }

    /// The row under the map: what is chosen, else the folder shown.
    fn map_info(&mut self, column: NodeId, disk: &Disk, w: i32) {
        let (glyph, name, line, bytes, buttons) = self.map_said(disk, w);
        // Narrow: the buttons get a line of their own.
        let mut widths = 0;
        for (label, _, _) in &buttons {
            widths += self.wide(label, TextStyle::HEADER) + 34 + 13;
        }
        let below = !buttons.is_empty() && w - widths < 280;
        let card = self.ui.add(
            column,
            Node::column()
                .width(Size::Flex(1))
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .padding(insets(0, 13, if below { 13 } else { 0 }, 16)),
        );
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(INFO))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::icon(self.symbol(glyph))
                .icon_size(GLYPH_17)
                .level(TextLevel::Secondary),
        );
        let text = self
            .ui
            .add(row, Node::column().width(Size::Flex(1)).spacing(2));
        self.ui.add(
            text,
            Node::label(name)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            text,
            Node::label(line)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        self.ui.add(
            row,
            Node::label(size(bytes)).text_style(TextStyle::new(17.0, 600)),
        );
        let place = if below {
            self.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .spacing(13),
            )
        } else {
            row
        };
        for (label, tone, act) in buttons {
            let id = controls::add_button(&mut self.ui, place, label, tone, None);
            let off = self.own.storage.map.busy
                || matches!(act, Act::Trash(_)) && self.own.storage.map.counter.is_some();
            self.ui.set_disabled(id, off);
            self.targets.push((id, target(act)));
        }
    }

    /// What the info row says: glyph, name, line, bytes, buttons.
    #[allow(clippy::type_complexity)]
    fn map_said(
        &mut self,
        disk: &Disk,
        w: i32,
    ) -> (Symbol, Text, Text, u64, Vec<(Text, controls::Tone, Act)>) {
        use controls::Tone;
        let offers_all = self.offers_all();
        let map = &self.own.storage.map;
        let Some(count) = &map.count else {
            return (
                Symbol::Storage,
                client(&disk.name),
                "Counting what is on the disk…".into(),
                0,
                Vec::new(),
            );
        };
        if let Some(a) = &map.after {
            let name = a.item.name.to_string_lossy();
            let line: Text = map.note.map_or_else(
                || format!("Empty the Trash, {}, to get the space back", size(a.trash)).into(),
                Text::from,
            );
            return (
                Symbol::Trash,
                client(format!("{name} is in the Trash")),
                line,
                a.item.size,
                vec![
                    ("Undo".into(), Tone::Plain, Act::Undo),
                    ("Empty Trash".into(), Tone::Danger, Act::Ask(true)),
                ],
            );
        }
        let show = |w: &What| ("Show in Files".into(), Tone::Plain, Act::Show(w.clone()));
        match map.chosen.clone() {
            Some(What::Item(path)) if item_at(count, disk, &path).is_some() => {
                let item = item_at(count, disk, &path).cloned();
                let (folder, bytes) = item.map_or((false, 0), |i| (i.folder, i.size));
                let up = above(disk, &path).unwrap_or_default();
                let at = place(disk, &up);
                let what = What::Item(path.clone());
                let name = client(name_of(disk, &path));
                let facts = map.facts;
                let note = map.note;
                let video = disk.kind(&path, false) == Some(Kind::Photos);
                let glyph = match (folder, video) {
                    (true, _) => Symbol::Folder,
                    (_, true) => Symbol::Photo,
                    _ => Symbol::File,
                };
                let whose = belongs(disk, &path);
                let mut buttons = Vec::new();
                let (glyph, line) = match whose {
                    Belongs::App { id, by } => {
                        let backend = self.own.storage.map.backend.as_mut();
                        if let Some(app) = backend.and_then(|b| b.app(&id)) {
                            let label = Text::Client(app.prefixed("Open"));
                            buttons.push((label, Tone::Plain, Act::App(id)));
                        }
                        buttons.insert(0, show(&what));
                        (Symbol::App, format!("{at}, installed by {by}"))
                    }
                    Belongs::System => {
                        buttons.push(show(&what));
                        (Symbol::Lock, format!("{at}, needed by the system"))
                    }
                    Belongs::Stays => {
                        buttons.push(show(&what));
                        let line = if disk.home.as_deref() == Some(&path) {
                            format!("{at}, your home folder")
                        } else {
                            format!("{at}, needed by your apps")
                        };
                        (glyph, line)
                    }
                    Belongs::You => {
                        buttons.push(show(&what));
                        if facts.yours {
                            buttons.push((
                                "Move to Trash".into(),
                                Tone::Danger,
                                Act::Trash(what.clone()),
                            ));
                        }
                        let year = sash_ui::clock::now().map_or(0, |t| t.year);
                        // Counting reads folders, so only a file's last opening means
                        // anything.
                        let when = if folder {
                            facts.changed.map(|t| ("last changed", t))
                        } else {
                            facts.opened.map(|t| ("last opened", t))
                        };
                        let when = when.and_then(|(w, t)| Some(format!("{w} {}", day(t, year)?)));
                        (
                            glyph,
                            match when {
                                Some(w) => format!("{at}, {w}"),
                                None => at,
                            },
                        )
                    }
                };
                let line = note.map_or_else(|| client(line), Text::from);
                (glyph, name, line, bytes, buttons)
            }
            Some(what @ (What::Smaller(_) | What::Hidden | What::Counting)) => {
                let tile = map.tiles.iter().find(|(_, t)| t.what == what);
                let (name, bytes) = match (&what, tile) {
                    (What::Hidden, _) => (hidden_name(count).into(), count.hidden()),
                    (What::Counting, _) => ("Still counting".into(), count.hidden()),
                    (_, Some((_, t))) => (t.name.clone(), t.size),
                    _ => ("Smaller items".into(), 0),
                };
                let mut buttons = Vec::new();
                if what == What::Hidden && offers_all {
                    buttons.push((ALL.into(), Tone::Plain, Act::All));
                }
                let (glyph, line) = match &what {
                    What::Hidden => (
                        Symbol::Lock,
                        match count.unread {
                            _ if map.note.is_some() => map.note.unwrap_or_default().to_owned(),
                            _ if count.all => "All files and folders are on the map".to_owned(),
                            0 => "What the disk keeps for itself".to_owned(),
                            n => format!(
                                "{} need permission, and what the disk keeps for itself",
                                counted(n, "folder", "folders")
                            ),
                        },
                    ),
                    What::Smaller(dir) => {
                        let at = place(disk, dir);
                        buttons.push(show(&What::Item(dir.clone())));
                        (Symbol::File, format!("{at}, too small to show one by one"))
                    }
                    _ => (Symbol::Clock, "Counted soon".to_owned()),
                };
                (glyph, name.into(), client(line), bytes, buttons)
            }
            _ if !count.done && map.dir == disk.point && map.counter.is_some() => (
                Symbol::Storage,
                "Counting".into(),
                client(format!(
                    "{} so far, now in {}",
                    counted(count.root.files, "file", "files"),
                    place(disk, &count.now)
                )),
                count.root.size,
                Vec::new(),
            ),
            _ => {
                let top = map.dir == disk.point;
                let item = item_at(count, disk, &map.dir);
                let (files, folders, bytes) =
                    item.map_or((0, 0, 0), |i| (i.files, i.folders, i.size));
                let mut line = format!(
                    "{} in {}",
                    counted(files, "file", "files"),
                    counted(folders, "folder", "folders")
                );
                if top && !count.done {
                    line.push_str(", stopped before the end");
                } else if top && count.root.size > count.used {
                    line.push_str(", some sharing their space");
                }
                (
                    if top { Symbol::Storage } else { Symbol::Folder },
                    client(name_of(disk, &map.dir)),
                    map.note.map_or_else(|| line.into(), Text::from),
                    if top { count.total() } else { bytes },
                    if offers_all && w < ALL_IN_HEADER {
                        vec![(ALL.into(), Tone::Plain, Act::All)]
                    } else {
                        Vec::new()
                    },
                )
            }
        }
    }

    fn map_list(&mut self, column: NodeId, disk: &Disk, w: i32) {
        let map = &self.own.storage.map;
        let Some(count) = map.count.clone() else {
            return;
        };
        let dir = map.dir.clone();
        let (mut list, rest) = shown(disk, &dir, &count);
        let total: u64 = list.iter().map(|e| e.size).sum::<u64>() + rest.1;
        let cut = list.split_off(list.len().min(LIST_ROWS));
        let joined = cut.len() as u64 + rest.0;
        if joined > 0 {
            let files = rest.0 == 0 && cut.iter().all(|e| e.item.is_some_and(|i| !i.folder));
            list.push(Entry {
                what: What::Smaller(dir.clone()),
                name: smaller(files, joined),
                size: cut.iter().map(|e| e.size).sum::<u64>() + rest.1,
                kind: Some(Kind::Other),
                item: None,
            });
        }
        let column = self.ui.add(
            column,
            Node::column().width(Size::Flex(1)).group().named("List"),
        );
        // Narrow: the name takes the bar's room.
        let bar = w - 16 - 2 * GLYPH_17 - LIST_NAME - LIST_SHARE - LIST_SIZE - 6 * 13;
        let chosen = self.own.storage.map.chosen.clone();
        for e in list {
            let is = chosen.as_ref() == Some(&e.what);
            let folder = e.item.is_some_and(|i| i.folder);
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_ROW))
                .padding(insets(0, 8, 0, 8))
                .spacing(13)
                .align(Align::Center)
                .radius(ROW_RADIUS)
                .pressable(client(format!("{}, {}", e.name, size(e.size))))
                .selected(is);
            if is {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let row = self.ui.add(column, node);
            let glyph = match (&e.what, folder) {
                (What::Hidden, _) => Symbol::Lock,
                (What::Counting, _) => Symbol::Clock,
                (_, true) => Symbol::Folder,
                _ => Symbol::File,
            };
            self.ui.add(
                row,
                Node::icon(self.symbol(glyph))
                    .icon_size(GLYPH_17)
                    .level(TextLevel::Secondary),
            );
            self.ui.add(
                row,
                Node::label(client(&e.name))
                    .text_style(TextStyle::LABEL)
                    .width(if bar >= 89 {
                        Size::Fixed(LIST_NAME)
                    } else {
                        Size::Flex(1)
                    }),
            );
            if bar >= 89 {
                let grey = [0, 0, 0, 0, e.size];
                let kinds = e.item.map_or(grey, |i| i.kinds);
                self.map_bar(row, bar, &kinds, total);
            }
            let percent = (e.size as f64 * 100.0 / total.max(1) as f64).round() as u64;
            let share = if percent == 0 {
                "<1%".to_owned()
            } else {
                format!("{percent}%")
            };
            self.ui.add(
                row,
                Node::label(share)
                    .level(TextLevel::Secondary)
                    .width(Size::Fixed(LIST_SHARE))
                    .text_end(),
            );
            self.ui.add(
                row,
                Node::label(size(e.size))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Fixed(LIST_SIZE))
                    .text_end(),
            );
            if folder {
                self.ui.add(
                    row,
                    Node::icon(self.symbol(Symbol::ChevronRight))
                        .icon_size(GLYPH_17)
                        .level(TextLevel::Secondary),
                );
            } else {
                self.ui.add(row, Node::row().width(Size::Fixed(GLYPH_17)));
            }
            self.targets.push((
                row,
                target(Act::Pick {
                    what: e.what,
                    list: true,
                }),
            ));
        }
    }

    /// A row's bar: its share of the folder, in pieces by kind (at least 2 wide).
    fn map_bar(&mut self, row: NodeId, wide: i32, kinds: &[u64; 5], total: u64) {
        let bar = self.ui.add(
            row,
            Node::row()
                .width(Size::Fixed(wide))
                .height(Size::Fixed(5))
                .spacing(1)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(3.0),
        );
        let mut left = wide;
        for (k, bytes) in Kind::ALL.iter().zip(kinds) {
            if *bytes == 0 || left < 2 {
                continue;
            }
            let w = ((*bytes as f64 / total.max(1) as f64 * f64::from(wide)).round() as i32)
                .clamp(2, left);
            left -= w + 1;
            let colour = self.map_kind_colour(*k);
            self.ui.add(
                bar,
                Node::row()
                    .width(Size::Fixed(w))
                    .height(Size::Fixed(5))
                    .radius(2.5)
                    .fill(Paint::Token(colour)),
            );
        }
    }

    // ---- Over the page: the menu and the question -----------------------------------

    pub(super) fn map_dialog(&mut self, layer: NodeId) -> bool {
        self.own.storage.map.menu_node = None;
        if !self.map_shown() {
            return false;
        }
        if self.own.storage.map.asking {
            let d = controls::add_dialog(
                &mut self.ui,
                layer,
                "Empty the Trash?",
                Some("Everything in the Trash is deleted for good. This cannot be undone.".into()),
            );
            let (cancel, empty) = controls::add_dialog_buttons(
                &mut self.ui,
                &d,
                "Cancel",
                "Empty",
                controls::Tone::Danger,
            );
            self.targets.push((cancel, target(Act::Ask(false))));
            self.targets.push((empty, target(Act::Empty)));
            return true;
        }
        let Some((what, (x, y))) = self.own.storage.map.menu.clone() else {
            return false;
        };
        let rows = self.map_menu_rows(&what);
        let area = self
            .ui
            .tree()
            .get(layer)
            .map(|n| n.rect())
            .unwrap_or_default();
        let high = rows.len() as i32 * ROW + 10;
        let menu = self.ui.add(
            layer,
            Node::column()
                .at(
                    x.min(area.w - MENU - 5).max(0),
                    y.min(area.h - high - 5).max(0),
                )
                .width(Size::Fixed(MENU))
                .padding(insets(5, 5, 5, 5))
                .fill(Paint::Popover)
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .group()
                .named("What to do with it")
                .access_role(AccessRole::Menu),
        );
        for (label, key, glyph, act) in rows {
            let danger = matches!(act, Act::Trash(_));
            let level = |plain| if danger { TextLevel::Danger } else { plain };
            let row = self.ui.add(
                menu,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ROW))
                    .padding(insets(0, 10, 0, 10))
                    .spacing(10)
                    .align(Align::Center)
                    .radius(ROW_RADIUS)
                    .pressable(label)
                    .access_role(AccessRole::MenuItem),
            );
            self.ui.add(
                row,
                Node::icon(self.symbol(glyph))
                    .icon_size(GLYPH_17)
                    .level(level(TextLevel::Secondary)),
            );
            self.ui.add(
                row,
                Node::label(label)
                    .text_style(TextStyle::LABEL)
                    .level(level(TextLevel::Primary))
                    .width(Size::Flex(1)),
            );
            self.ui
                .add(row, Node::label(key).level(TextLevel::Secondary));
            self.targets.push((row, target(act)));
        }
        self.own.storage.map.menu_node = Some(menu);
        true
    }

    fn map_menu_rows(&mut self, what: &What) -> Vec<(&'static str, &'static str, Symbol, Act)> {
        let map = &self.own.storage.map;
        let mut out = Vec::new();
        let of = |w: What| {
            [
                ("Show in Files", "", Symbol::Folder, Act::Show(w.clone())),
                ("Copy path", "Ctrl+C", Symbol::Restore, Act::Copy(w)),
            ]
        };
        match what {
            What::Item(_) => {
                out.push((
                    "Open",
                    "Enter",
                    Symbol::ExternalLink,
                    Act::Open(what.clone()),
                ));
                out.extend(of(what.clone()));
                out.push((
                    "Properties",
                    "Alt+Enter",
                    Symbol::About,
                    Act::Properties(what.clone()),
                ));
                if map.facts.yours && map.counter.is_none() && !map.busy {
                    out.push((
                        "Move to Trash",
                        "Delete",
                        Symbol::Trash,
                        Act::Trash(what.clone()),
                    ));
                }
            }
            What::Smaller(dir) => out.extend(of(What::Item(dir.clone()))),
            _ => {}
        }
        out
    }

    // ---- What happens --------------------------------------------------------------

    fn map_pick(&mut self, what: What) {
        let map = &mut self.own.storage.map;
        map.after = None;
        map.note = None;
        map.facts = match (&what, &map.disk, map.backend.as_mut()) {
            (What::Item(path), Some(disk), Some(b)) => b.facts(disk, path),
            _ => Facts::default(),
        };
        map.chosen = Some(what);
    }

    /// Goes to `dir` (a folder kept by name); the map grows into it or out of it.
    fn map_go(&mut self, dir: PathBuf) -> bool {
        let map = &self.own.storage.map;
        let (Some(disk), Some(count)) = (&map.disk, &map.count) else {
            return false;
        };
        let known = item_at(count, disk, &dir).is_some_and(|i| i.folder && !i.kids.is_empty());
        if !(known || dir == disk.point) || dir == map.dir {
            return false;
        }
        let from = map.dir.clone();
        let size = map
            .node
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.frame())
            .unwrap_or_default();
        let drawn = |app: &Self, tiles: &[Tile]| -> Vec<(Rect, f32, sash_theme::Color)> {
            tiles
                .iter()
                .map(|t| (t.rect, Self::radius_of(t), app.tile_fill(t)))
                .collect()
        };
        let old = self.lay_map(size.w, size.h);
        let map = &mut self.own.storage.map;
        map.dir = dir.clone();
        map.chosen = None;
        map.after = None;
        map.note = None;
        map.zoom = None;
        let new = self.lay_map(size.w, size.h);
        let down = dir.starts_with(&from);
        let find = |tiles: &[Tile], p: &Path| {
            let is = |t: &&Tile| matches!(&t.what, What::Item(q) if p.starts_with(q));
            tiles
                .iter()
                .filter(is)
                .max_by_key(|t| t.level)
                .map(|t| t.rect)
        };
        let into = if down {
            find(&old, &dir)
        } else {
            find(&new, &from)
        };
        if let Some(into) = into
            && self.on("effects.animations")
            && !into.is_empty()
        {
            let (outer, inner) = if down { (&old, &new) } else { (&new, &old) };
            let zoom = Zoom {
                outer: drawn(self, outer),
                inner: drawn(self, inner),
                into,
                down,
                start: None,
                at: Rc::new(Cell::new(if down { 0.0 } else { 1.0 })),
                ground: self.theme.tokens.page,
            };
            self.own.storage.map.zoom = Some(zoom);
        }
        // The keyboard: on the folder come out of, else on the first box.
        let first = new
            .iter()
            .find(|t| !down && matches!(&t.what, What::Item(q) if from.starts_with(q)))
            .or(new.first())
            .map(|t| t.what.clone());
        self.focus_after =
            first.map(|what| FocusAfter::Target(target(Act::Pick { what, list: false })));
        true
    }

    /// Covers the map with the zoom's drawing while it runs.
    fn show_zoom(&mut self) {
        let map = &self.own.storage.map;
        let (Some(z), Some(node)) = (&map.zoom, map.node) else {
            return;
        };
        let Some(r) = self.ui.tree().get(node).map(|n| (n.width, n.height)) else {
            return;
        };
        let (Size::Fixed(w), Size::Fixed(h)) = r else {
            return;
        };
        let painter = ZoomPainter {
            outer: z.outer.clone(),
            inner: z.inner.clone(),
            into: z.into,
            size: (w, h),
            at: z.at.clone(),
            ground: z.ground,
        };
        let id = self.ui.add(
            node,
            Node::stack()
                .at(0, 0)
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .radius(0.0)
                .painter(Rc::new(painter)),
        );
        self.own.storage.map.zoom_node = Some(id);
    }

    pub(super) fn map_zooming(&self) -> bool {
        self.own.storage.map.zoom.is_some()
    }

    /// One frame of the zoom.
    pub(super) fn map_frame(&mut self, now: Duration) {
        let map = &mut self.own.storage.map;
        let Some(z) = map.zoom.as_mut() else { return };
        let start = *z.start.get_or_insert(now);
        let t = now.saturating_sub(start).as_secs_f32() / ZOOM.as_secs_f32();
        let k = anim::ease(t);
        z.at.set(if z.down { k } else { 1.0 - k });
        if t >= 1.0 {
            map.zoom = None;
            if let Some(n) = map.zoom_node.take() {
                self.ui.remove(n);
            }
        }
        if let Some(r) = map
            .node
            .and_then(|n| self.ui.tree().get(n))
            .map(|n| n.rect())
        {
            self.ui.repaint(r);
        }
    }

    fn map_open(&mut self, what: &What, out: &mut Reaction) -> bool {
        let What::Item(path) = what else { return false };
        let map = &self.own.storage.map;
        let (Some(disk), Some(count)) = (&map.disk, &map.count) else {
            return false;
        };
        match item_at(count, disk, path) {
            Some(i) if i.folder && !i.kids.is_empty() => self.map_go(path.clone()),
            // Too small to have a map of its own.
            Some(i) if i.folder => {
                out.open = Some(Open::InFiles(path.clone()));
                false
            }
            Some(_) => {
                out.open = Some(Open::File(path.clone()));
                false
            }
            None => false,
        }
    }

    fn map_change(&mut self, change: Change) {
        let wake: Wake = self
            .own
            .storage
            .map
            .wake
            .clone()
            .unwrap_or_else(|| Arc::new(|| {}));
        let map = &mut self.own.storage.map;
        let Some(backend) = map.backend.as_mut() else {
            return;
        };
        let tx = map.changes.get_or_insert_with(channel).0.clone();
        map.busy = true;
        map.note = None;
        backend.change(change, tx, wake);
        self.map_news();
    }

    /// Acts on one of the page's controls; true: built again.
    pub(super) fn map_act(&mut self, act: Act, out: &mut Reaction) -> bool {
        let menu = self.own.storage.map.menu.take();
        if let Some((what, _)) = &menu {
            self.focus_after = Some(FocusAfter::Target(target(Act::Pick {
                what: what.clone(),
                list: false,
            })));
        }
        let built = menu.is_some();
        built
            | match act {
                Act::Pick { what, .. } => {
                    let now = self.own.storage.map.now;
                    let twice = self
                        .own
                        .storage
                        .map
                        .pressed
                        .take()
                        .is_some_and(|(w, at)| w == what && now.saturating_sub(at) <= DOUBLE);
                    if twice {
                        self.map_open(&what, out);
                    } else {
                        self.own.storage.map.pressed = Some((what.clone(), now));
                        self.map_pick(what);
                    }
                    true
                }
                Act::Go(What::Item(dir)) => self.map_go(dir),
                Act::Go(_) => false,
                Act::Again => {
                    self.own.storage.map.start();
                    self.map_news();
                    true
                }
                Act::All => {
                    let map = &mut self.own.storage.map;
                    if map.counter.is_some() || map.busy || map.count.is_none() {
                        return built;
                    }
                    map.start_all();
                    self.focus_after = Some(FocusAfter::Target(target(Act::Stop)));
                    self.map_news();
                    true
                }
                Act::Stop => {
                    self.own.storage.map.counter = None;
                    self.focus_after = Some(FocusAfter::Target(target(Act::Again)));
                    true
                }
                Act::Only(kind) => {
                    let only = &mut self.own.storage.map.only;
                    *only = (*only != Some(kind)).then_some(kind);
                    true
                }
                Act::Open(what) => self.map_open(&what, out),
                Act::Show(What::Item(p)) => {
                    out.open = Some(Open::InFiles(p));
                    false
                }
                Act::Properties(What::Item(p)) => {
                    out.open = Some(Open::Properties(p));
                    false
                }
                Act::Copy(What::Item(p)) => {
                    out.copy = p.to_str().map(str::to_owned);
                    false
                }
                Act::Show(_) | Act::Properties(_) | Act::Copy(_) => false,
                Act::App(id) => {
                    out.open = Some(Open::App(id));
                    false
                }
                Act::Trash(what) => {
                    let map = &self.own.storage.map;
                    let (What::Item(path), Some(disk)) = (&what, map.disk.clone()) else {
                        return built;
                    };
                    // The system's, an app's and what is not yours never go; the
                    // worker asks the same again before it moves anything.
                    if belongs(&disk, path) != Belongs::You || map.busy || map.counter.is_some() {
                        return built;
                    }
                    self.map_change(Change::Trash(disk, path.clone()));
                    true
                }
                Act::Undo => {
                    let Some(a) = &self.own.storage.map.after else {
                        return built;
                    };
                    let t = a.trashed.clone();
                    self.map_change(Change::Restore(t));
                    true
                }
                Act::Ask(on) => {
                    self.own.storage.map.asking = on && self.own.storage.map.after.is_some();
                    if !on {
                        self.focus_after = Some(FocusAfter::Target(target(Act::Ask(true))));
                    }
                    true
                }
                Act::Empty => {
                    let map = &mut self.own.storage.map;
                    // Only the question's own answer empties it.
                    if !std::mem::take(&mut map.asking) {
                        return built;
                    }
                    let (Some(a), Some(disk)) = (&map.after, &map.disk) else {
                        return true;
                    };
                    let change = Change::Empty(a.trashed.trash.clone(), disk.point.clone());
                    self.map_change(change);
                    true
                }
            }
    }

    /// Escape: the menu or the question closes first.
    pub(super) fn map_escape(&mut self) -> bool {
        let map = &mut self.own.storage.map;
        if let Some((what, _)) = map.menu.take() {
            self.focus_after = Some(FocusAfter::Target(target(Act::Pick { what, list: false })));
            return true;
        }
        std::mem::take(&mut map.asking)
    }

    /// A right click or the Menu key on a box or a row.
    pub(super) fn map_menu(&mut self, node: NodeId) -> bool {
        if !self.map_shown() || self.overlay_shown {
            return false;
        }
        let Some(Target::Act(PageAction::Storage(Action::Map(Act::Pick { what, .. })))) =
            self.target(node)
        else {
            return false;
        };
        if self.map_menu_rows(&what).is_empty() {
            return false;
        }
        let r = self
            .ui
            .tree()
            .get(node)
            .map(|n| n.rect())
            .unwrap_or_default();
        // At the pointer, or at the box's corner for the keyboard.
        let at = self
            .own
            .storage
            .map
            .pointer
            .map(|(x, y)| (x as i32, y as i32))
            .filter(|(x, y)| !self.ui.focus_visible() && r.contains(*x, *y))
            .unwrap_or((r.x + 8, r.y + 24.min(r.h)));
        self.map_pick(what.clone());
        self.own.storage.map.menu = Some((what, at));
        true
    }

    /// The map's own keys and presses, before the widgets get them.
    pub(super) fn map_input(&mut self, input: &Input, now: Duration) -> Option<Reaction> {
        self.own.storage.map.now = now;
        if let Input::Modifiers(m) = input {
            self.own.storage.map.modifiers = *m;
        }
        if !self.map_shown() {
            return None;
        }
        match input {
            Input::Pointer(Pointer::Motion { x, y } | Pointer::Menu { x, y }) => {
                self.own.storage.map.pointer = Some((*x, *y));
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                self.own.storage.map.pointer = Some((*x, *y));
                // A press beside the menu closes it and does nothing else.
                if let Some(menu) = self.own.storage.map.menu_node {
                    let r = self.ui.tree().get(menu)?.rect();
                    if !r.contains(*x as i32, *y as i32) {
                        self.map_escape();
                        self.rebuild();
                        return Some(Reaction::default());
                    }
                }
            }
            Input::Pointer(Pointer::Leave) => self.own.storage.map.pointer = None,
            _ => {}
        }
        if self.overlay_shown {
            return None;
        }
        let focused = self.ui.focused();
        let picked = focused.and_then(|f| match self.target(f) {
            Some(Target::Act(PageAction::Storage(Action::Map(Act::Pick { what, list })))) => {
                Some((what, list))
            }
            _ => None,
        });
        let mut out = Reaction::default();
        let alt = self.own.storage.map.modifiers.alt;
        let rebuild = match (input, picked) {
            (Input::Key(Key::Backspace), _) if focused != Some(self.search) => {
                let map = &self.own.storage.map;
                let up = map.disk.as_ref().and_then(|d| above(d, &map.dir))?;
                self.map_go(up)
            }
            (Input::Key(Key::Enter), Some((what, _))) if alt => {
                self.map_act(Act::Properties(what), &mut out)
            }
            (Input::Key(Key::Enter), Some((what, _))) => self.map_open(&what, &mut out),
            (Input::Key(Key::Delete), Some((what, _))) => {
                self.map_pick(what.clone());
                if self.own.storage.map.facts.yours {
                    self.map_act(Act::Trash(what), &mut out);
                }
                true
            }
            (Input::Shortcut('c'), Some((what, _))) => {
                self.map_act(Act::Copy(what), &mut out);
                false
            }
            (
                Input::Key(k @ (Key::Left | Key::Right | Key::Up | Key::Down)),
                Some((what, false)),
            ) => {
                let to = self.next_box(&what, *k)?;
                self.map_pick(to.clone());
                self.focus_after = Some(FocusAfter::Target(target(Act::Pick {
                    what: to,
                    list: false,
                })));
                true
            }
            _ => return None,
        };
        if rebuild {
            self.rebuild();
        }
        Some(out)
    }

    /// The box next to `what` that way: the nearest by the gap, then by how far aside.
    /// An open folder is reached by its name's row.
    fn next_box(&self, what: &What, key: Key) -> Option<What> {
        let strip = |t: &Tile| {
            if t.open {
                Rect::new(t.rect.x, t.rect.y, t.rect.w, NAME_ROW)
            } else {
                t.rect
            }
        };
        let tiles = &self.own.storage.map.tiles;
        let from = strip(&tiles.iter().find(|(_, t)| t.what == *what)?.1);
        let gap = |r: Rect| match key {
            Key::Left => from.x - r.right(),
            Key::Right => r.x - from.right(),
            Key::Up => from.y - r.bottom(),
            _ => r.y - from.bottom(),
        };
        let aside = |r: Rect| {
            let (a, b, c, d) = if matches!(key, Key::Left | Key::Right) {
                (from.y, from.bottom(), r.y, r.bottom())
            } else {
                (from.x, from.right(), r.x, r.right())
            };
            // How far the two are apart across the way; 0 while they share some of it.
            ((c - b).max(a - d).max(0), (a - c).abs())
        };
        tiles
            .iter()
            .filter(|(_, t)| t.what != *what && gap(strip(t)) >= 0)
            .map(|(_, t)| (aside(strip(t)), gap(strip(t)), t))
            .filter(|((apart, _), ..)| *apart == 0)
            .min_by_key(|((_, off), gap, _)| (*gap, *off))
            .map(|(_, _, t)| t.what.clone())
    }

    /// After the pointer moved: the box under it shows its ring and its name.
    pub(super) fn map_hover(&mut self) {
        if std::mem::take(&mut self.own.storage.map.late) {
            if self.ui.pressed().is_some() {
                self.own.storage.map.late = true;
            } else if self.map_news() {
                self.rebuild();
            }
        }
        let hovered = self
            .ui
            .hovered()
            .filter(|h| self.own.storage.map.tiles.iter().any(|(n, _)| n == h))
            .filter(|_| !self.overlay_shown && !self.map_zooming());
        let was = self.own.storage.map.tip;
        if was.map(|(n, _)| n) == hovered {
            return;
        }
        if let Some((n, tip)) = was {
            self.own.storage.map.tip = None;
            self.ui.remove(tip);
            self.map_ring(n, false);
        }
        if let Some(n) = hovered {
            self.map_ring(n, true);
            self.map_tip(n);
        }
    }

    fn map_ring(&mut self, node: NodeId, on: bool) {
        let map = &self.own.storage.map;
        let Some((_, t)) = map.tiles.iter().find(|(n, _)| *n == node) else {
            return;
        };
        let ring = if map.chosen.as_ref() == Some(&t.what) {
            Some((Paint::Text(TextLevel::Primary), 2.0))
        } else {
            on.then(|| (Paint::Token(self.theme.tokens.text.at(70)), 1.0))
        };
        let (fill, radius) = (self.tile_fill(t), Self::radius_of(t));
        self.ui
            .set_paint(node, Some(Paint::Token(fill)), ring, Some(radius));
    }

    fn map_tip(&mut self, node: NodeId) {
        let map = &self.own.storage.map;
        let (Some(area), Some(disk), Some((x, y))) = (map.node, &map.disk, map.pointer) else {
            return;
        };
        let Some((_, t)) = map.tiles.iter().find(|(n, _)| *n == node) else {
            return;
        };
        let name = client(format!("{}, {}", t.name, size(t.size)));
        let at = match &t.what {
            What::Item(p) => above(disk, p).map(|up| place(disk, &up)),
            What::Smaller(dir) => Some(place(disk, dir)),
            _ => None,
        };
        let Some(r) = self.ui.tree().get(area).map(|n| n.frame()) else {
            return;
        };
        let at = client(at.unwrap_or_else(|| disk.name.clone()));
        let most = (r.w - 20).min(377);
        let wide = self
            .wide(&name, TextStyle::HEADER)
            .max(self.wide(&at, TextStyle::SMALL))
            .min(most)
            + 1;
        let (w, h) = (wide + 20, 55);
        let (mut left, mut top) = (x as i32 - r.x + 13, y as i32 - r.y + 21);
        if left + w > r.w {
            left = (x as i32 - r.x - 13 - w).max(0);
        }
        if top + h > r.h {
            top = (y as i32 - r.y - 8 - h).max(0);
        }
        let tip = self.ui.add(
            area,
            Node::column()
                .at(left, top)
                .width(Size::Fixed(w))
                .padding(insets(8, 10, 8, 10))
                .spacing(2)
                .fill(Paint::Popover)
                .radius(ROW_RADIUS)
                .ring(Paint::Hairline, 1.0),
        );
        self.ui.add(
            tip,
            Node::label(name)
                .text_style(TextStyle::HEADER)
                .width(Size::Fixed(wide)),
        );
        self.ui.add(
            tip,
            Node::label(at)
                .level(TextLevel::Secondary)
                .width(Size::Fixed(wide)),
        );
        self.own.storage.map.tip = Some((node, tip));
    }

    /// Something came from the count or the Trash (the loop was woken).
    pub fn map_woken(&mut self) {
        if self.ui.pressed().is_some() {
            // A press is never lost to the page being built again under it.
            self.own.storage.map.late = true;
            return;
        }
        let storage = self.page == Page::Storage && self.sub.is_none();
        if !self.map_news() || !(self.map_shown() || storage) {
            return;
        }
        self.rebuild();
        if storage {
            return;
        }
        // The box under a resting pointer keeps its name.
        if let Some((x, y)) = self.own.storage.map.pointer {
            let now = self.own.storage.map.now;
            self.ui.pointer(Pointer::Motion { x, y }, now);
            self.map_hover();
        }
    }

    /// Takes what came; true when the page changes.
    fn map_news(&mut self) -> bool {
        let shown = self.map_shown();
        let map = &mut self.own.storage.map;
        let mut news = false;
        let asked = map.counter.as_ref().map(Counter::asking);
        if asked != map.asked {
            map.asked = asked;
            news = true;
        }
        if let Some(why) = map.counter.as_ref().and_then(Counter::refused) {
            // What was there stays.
            map.counter = None;
            map.note = Some(why.text());
            news = true;
            self.focus_after = shown.then(|| FocusAfter::Target(target(Act::All)));
        } else if let Some(c) = map.counter.as_ref().and_then(Counter::latest) {
            // A finished count stays until the new one is finished too.
            if c.done || map.count.as_ref().is_none_or(|old| !old.done) {
                if c.done {
                    map.counter = None;
                    map.fresh |= map.home;
                    if let Some(disk) = &map.disk {
                        map.kept.insert(disk.point.clone(), c.clone());
                    }
                }
                map.count = Some(c);
                map.settle();
                news = true;
            }
        }
        while let Some(changed) = map.changes.as_ref().and_then(|(_, rx)| rx.try_recv().ok()) {
            map.busy = false;
            map.apply(changed);
            news = true;
            if map.counter.is_some() {
                // It read some of it before the change: again from the start.
                map.start();
            }
            if !shown {
                map.after = None;
                continue;
            }
            // The keyboard goes to what can be done next.
            let next = match (&map.after, &map.chosen) {
                (Some(_), _) => Act::Undo,
                (None, Some(what)) => Act::Pick {
                    what: what.clone(),
                    list: false,
                },
                _ => Act::Again,
            };
            self.focus_after = Some(FocusAfter::Target(target(next)));
        }
        news
    }

    /// Opens what a control asked for, with the token that came for it.
    pub(super) fn map_token(&mut self, token: &str) {
        let map = &mut self.own.storage.map;
        if let (Some(what), Some(b)) = (map.opening.take(), map.backend.as_mut()) {
            b.open(&what, Some(token).filter(|t| !t.is_empty()));
        }
    }

    pub(super) fn map_opens(&mut self, what: Open) {
        self.own.storage.map.opening = Some(what);
    }
}

impl Map {
    fn close(&mut self) {
        // Dropping the counter stops it.
        self.counter = None;
        if self.busy
            && let Some(disk) = &self.disk
        {
            // What becomes of the change is not heard any more.
            self.kept.remove(&disk.point);
        }
        self.disk = None;
        self.home = false;
        self.count = None;
        self.busy = false;
        self.changes = None;
        self.asked = None;
        self.reset();
    }

    /// The home disk's count, for the Storage page.
    pub(super) fn home(&self) -> Option<&Count> {
        self.count.as_ref().filter(|_| self.home)
    }

    fn open_home(&mut self) {
        self.close();
        self.disk = self.backend.as_mut().and_then(|b| b.home_disk());
        self.home = self.disk.is_some();
        // Everything was counted, after a password: that stands until Count again.
        if self.show_kept() && self.count.as_ref().is_some_and(|c| c.all) {
            self.fresh = true;
        }
        self.reset();
    }

    /// The disk's count from earlier, if there is one.
    fn show_kept(&mut self) -> bool {
        if let Some(disk) = &self.disk {
            self.dir = disk.point.clone();
            self.count = self.kept.get(&disk.point).cloned();
        }
        self.count.is_some()
    }

    /// The Trash was emptied from the Storage page: the disk is counted again.
    pub(super) fn trash_emptied(&mut self) {
        self.fresh = false;
        self.counter = None;
        if let (Some(disk), Some(count)) = (&self.disk, self.count.as_mut())
            && let Some(home) = disk.home.as_ref().filter(|_| self.home)
        {
            if let Ok(files) = home.join(TRASH).join("files").strip_prefix(&disk.point) {
                count.root.take(files);
            }
            count.trash = 0;
        }
    }

    /// Nothing is chosen or open, at the top of the disk.
    fn reset(&mut self) {
        if let Some(disk) = &self.disk {
            self.dir = disk.point.clone();
        }
        self.chosen = None;
        self.after = None;
        self.note = None;
        self.only = None;
        self.menu = None;
        self.menu_node = None;
        self.asking = false;
        self.zoom = None;
        self.zoom_node = None;
        self.node = None;
        self.tiles.clear();
        self.tip = None;
        self.pressed = None;
        self.late = false;
    }

    fn start(&mut self) {
        let wake = self.wake.clone().unwrap_or_else(|| Arc::new(|| {}));
        self.after = None;
        self.note = None;
        if let (Some(b), Some(disk)) = (self.backend.as_mut(), &self.disk) {
            self.counter = Some(b.count(disk, wake));
        }
    }

    fn start_all(&mut self) {
        let wake = self.wake.clone().unwrap_or_else(|| Arc::new(|| {}));
        self.after = None;
        self.note = None;
        if let (Some(b), Some(disk)) = (self.backend.as_mut(), &self.disk) {
            self.counter = Some(b.count_all(disk, wake));
        }
    }

    /// The folder shown and the chosen box, as far as they are still there.
    fn settle(&mut self) {
        let (Some(disk), Some(count)) = (&self.disk, &self.count) else {
            return;
        };
        while item_at(count, disk, &self.dir).is_none() {
            match above(disk, &self.dir) {
                Some(up) => self.dir = up,
                None => break,
            }
        }
        let gone = match &self.chosen {
            Some(What::Item(p)) => item_at(count, disk, p).is_none(),
            Some(What::Counting) => count.done,
            Some(What::Hidden) => !count.done,
            _ => false,
        };
        if gone {
            self.chosen = None;
        }
    }

    /// The count after a change to the Trash (nothing is walked again).
    fn apply(&mut self, changed: Changed) {
        let (Some(disk), Some(count)) = (&self.disk, self.count.as_mut()) else {
            return;
        };
        let rel = |p: &Path| p.strip_prefix(&disk.point).map(Path::to_path_buf).ok();
        // The Storage page's figure for the Trash is the home folder's.
        let own = |t: &Trashed| disk.home.as_ref().is_some_and(|h| h.join(TRASH) == t.trash);
        self.changed = true;
        match changed {
            Changed::Trashed(Ok((trashed, trash))) => {
                let item = rel(&trashed.original).and_then(|r| count.root.take(&r));
                let mut item = item.unwrap_or_else(|| Item::new("", false));
                let name = trashed.original.file_name().unwrap_or_default().to_owned();
                // It takes its space in the Trash until that is emptied.
                item.name = trashed.name.clone();
                if let Some(r) = rel(&trashed.trash.join("files")) {
                    count.root.put(&r, item.clone());
                }
                item.name = name;
                if own(&trashed) {
                    count.trash += item.size;
                }
                self.chosen = None;
                self.after = Some(After {
                    trashed,
                    item,
                    trash,
                });
            }
            Changed::Restored(Ok(to)) => {
                if let Some(a) = self.after.take() {
                    let old = rel(&a.trashed.file()).and_then(|r| count.root.take(&r));
                    if old.is_none()
                        && let Some(r) = rel(&a.trashed.trash.join("files"))
                    {
                        // The Trash is not kept by name: only its size gets smaller.
                        count.root.shrink(&r, &a.item);
                    }
                    if own(&a.trashed) {
                        count.trash = count.trash.saturating_sub(a.item.size);
                    }
                    let mut item = a.item;
                    item.name = to.file_name().unwrap_or_default().to_owned();
                    if let Some(r) = to.parent().and_then(rel) {
                        count.root.put(&r, item);
                    }
                    self.chosen = Some(What::Item(to));
                    self.facts.yours = true;
                }
            }
            Changed::Emptied(all, used) => {
                if let Some(a) = self.after.take() {
                    let files = rel(&a.trashed.trash.join("files"));
                    if all && own(&a.trashed) {
                        count.trash = 0;
                    }
                    if all && let Some(r) = files {
                        if count.root.at(&r).is_some() {
                            count.root.take(&r);
                        } else {
                            count.root.shrink(&r, &a.item);
                        }
                    }
                }
                count.used = used;
                self.note = Some(if all {
                    "The Trash is empty"
                } else {
                    "Some files in the Trash could not be deleted"
                });
            }
            Changed::Trashed(Err(text)) | Changed::Restored(Err(text)) => self.note = Some(text),
        }
        if count.done {
            self.kept.insert(disk.point.clone(), count.clone());
        }
        self.settle();
    }
}
