// SPDX-License-Identifier: Apache-2.0

//! Tabs (docs/design.md, "FILES' TABS"): several folders in one window. The row is there
//! from the second tab on. Each tab keeps its place, its view and sorting, its history,
//! where it was scrolled and what was selected; the window's fields hold the active tab,
//! and a switch keeps them in the tab it leaves and reads the other tab's folder again (a
//! listing is quick; the thumbnails stay in the cache). Tabs are not remembered.
//!
//! Dragged along the row a tab changes place; let go anywhere else it leaves: sash-wm
//! gives it a window of its own, or the Files window it was let go over.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Color, Rect, Symbol, Text,
    app::Ctl,
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Node, NodeId, Paint, Painter, Size, TextStyle},
};

use super::{
    FilesApp, GLYPH, Place, RADIUS, Target, actions::DRAG_START, insets, view, view::Shadow,
};
use crate::views::FolderView;

/// The row's height, a tab's, what is around them and between two.
pub(super) const TAB_ROW: i32 = 38;
const TAB: i32 = 28;
const AROUND: i32 = 5;
const GAP: i32 = 3;
const TAB_MOST: i32 = 233;
const TAB_LEAST: i32 = 121;
const SIDE: i32 = 13;
/// The cross: its box, corner and glyph, and how far it is from the tab's end.
const CROSS: (i32, f32, i32, i32) = (22, 6.0, 13, 3);
/// Between a name and "in 2025".
const WHERE_GAP: i32 = 5;
/// Where the row goes on at its right end.
const FADE: i32 = 55;
/// PROPOSAL (docs/design.md): so many tabs at most.
pub const MAX_TABS: usize = 13;
/// A tab that something is dragged over opens after this.
pub(super) const TAB_TIMER: u64 = u64::MAX - 2;
const OPENS_AFTER: Duration = Duration::from_millis(500);
/// The files going down (or up) as the row comes (or goes).
const ROW_COMES: Duration = Duration::from_millis(144);
/// The tab that is moved.
const HELD_SHADOW: &[(i32, f32)] = &[(8, 34.0)];
const HELD_REACH: i32 = 42;

/// A tab the window is not showing (the active one's slot is stale until it is left).
#[derive(Clone)]
pub(super) struct Tab {
    pub place: Place,
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub top: usize,
    pub selected: Vec<PathBuf>,
    /// Its view and sorting; None: the folder's own.
    pub view: Option<FolderView>,
}

impl Tab {
    pub fn at(place: Place) -> Self {
        Self {
            place,
            back: Vec::new(),
            forward: Vec::new(),
            top: 0,
            selected: Vec::new(),
            view: None,
        }
    }
}

/// A tab held by the pointer.
struct Held {
    /// Where it was, and where it is now.
    from: usize,
    at: usize,
    /// Where in it the pointer holds it, and the pointer.
    grab: (f64, f64),
    pointer: (f64, f64),
    /// Out of the row: let go now it leaves the window.
    out: bool,
    node: Option<NodeId>,
}

/// What the row knows besides the tabs themselves.
#[derive(Default)]
pub(super) struct TabState {
    /// How far a row that does not fit is scrolled.
    scroll: i32,
    room: i32,
    /// The active tab is brought into sight when the row is built.
    reveal: bool,
    /// The row came (1) or went (-1) with this build.
    came: i32,
    /// Its slide: from the row's coming (1) or going, on the window's clock.
    slide: Option<(i32, Duration, Instant)>,
    /// The tab under the pointer shows its cross.
    hot: Option<usize>,
    press: Option<(f64, f64, usize)>,
    held: Option<Held>,
    /// Something is dragged over this one since then.
    over: Option<(usize, Instant)>,
    /// Closed ones, the newest last, for Ctrl+Shift+T.
    closed: Vec<(usize, Tab)>,
    /// Tests: the folders whose tab left, and whether at the pointer.
    left: Vec<(PathBuf, bool)>,
}

/// The page's colour coming in from nothing, over the row's end.
struct Fade(Color);

impl Painter for Fade {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        for i in 0..rect.w {
            let part = (i + 1) as f32 / rect.w as f32;
            let color = Color {
                a: (f32::from(self.0.a) * part).round() as u8,
                ..self.0
            };
            canvas.fill(Rect::new(rect.x + i, rect.y, 1, rect.h), color);
        }
    }
}

/// How the tabs lie: each one's width, the room they have, how far they can scroll.
#[derive(Clone, Copy)]
struct Lie {
    tab: i32,
    room: i32,
    most: i32,
}

impl FilesApp {
    /// How many tabs are open, and which is shown (tests).
    pub fn tabs(&self) -> (usize, usize) {
        (self.tabs.len(), self.active_tab)
    }

    /// Each tab's folder (tests).
    pub fn tab_places(&self) -> Vec<Place> {
        (0..self.tabs.len())
            .map(|i| self.tab_place(i).clone())
            .collect()
    }

    /// The folders whose tab left the window without a compositor (tests).
    pub fn tabs_left(&self) -> &[(PathBuf, bool)] {
        &self.tab.left
    }

    pub(super) fn tab_place(&self, i: usize) -> &Place {
        if i == self.active_tab {
            &self.place
        } else {
            &self.tabs[i].place
        }
    }

    /// Keeps the shown tab's state in its slot.
    fn save_tab(&mut self) {
        let mut selected: Vec<PathBuf> = self
            .cursor
            .iter()
            .chain(self.selected.iter().filter(|&&i| Some(i) != self.cursor))
            .filter_map(|&i| self.item(i).map(|it| it.path.clone()))
            .collect();
        selected.dedup();
        self.tabs[self.active_tab] = Tab {
            place: self.place.clone(),
            back: self.back.clone(),
            forward: self.forward.clone(),
            top: self.top,
            selected,
            view: Some(self.view_now()),
        };
    }

    fn view_now(&self) -> FolderView {
        FolderView {
            grid: self.remembered.grid,
            sort: self.remembered.sort,
            ascending: self.remembered.ascending,
            groups: self.remembered.groups,
        }
    }

    /// Shows the tab in the active slot.
    fn show_tab(&mut self) {
        let tab = self.tabs[self.active_tab].clone();
        self.renaming = None;
        self.place = tab.place;
        self.back = tab.back;
        self.forward = tab.forward;
        // Both wait for the listing (which may come at once, inline).
        self.pending_select = tab.selected;
        self.pending_top = Some(tab.top);
        self.pending_view = tab.view;
        self.tab.reveal = true;
        self.entered();
        self.rebuild();
    }

    /// How many tabs there are changed from `before`: the row comes or goes.
    fn row_changed(&mut self, before: usize) {
        self.tab.came = i32::from(self.tabs.len() > 1) - i32::from(before > 1);
        self.tab.reveal = true;
        self.tab.hot = None;
        self.tab.over = None;
    }

    /// Puts `tab` right after the shown one, and goes there.
    fn insert_tab(&mut self, tab: Tab) -> bool {
        if self.tabs.len() >= MAX_TABS {
            return false;
        }
        let before = self.tabs.len();
        self.save_tab();
        self.active_tab += 1;
        self.tabs.insert(self.active_tab, tab);
        self.row_changed(before);
        self.show_tab();
        true
    }

    /// Ctrl+T: a new tab right after the shown one, at `place` (else Home).
    pub fn new_tab(&mut self, place: Option<Place>) {
        let place = place
            .or_else(|| self.home.clone().map(Place::Folder))
            .unwrap_or_else(|| self.place.clone());
        self.insert_tab(Tab::at(place));
    }

    /// A tab for `place` right after the shown one, which stays shown.
    pub fn open_behind(&mut self, place: Place) {
        let recent_off = place == Place::Recent && !self.recent_on();
        if self.tabs.len() >= MAX_TABS || recent_off {
            return;
        }
        let before = self.tabs.len();
        self.tabs.insert(self.active_tab + 1, Tab::at(place));
        self.row_changed(before);
        self.rebuild();
    }

    /// The same folder, history and view again.
    pub(super) fn duplicate_tab(&mut self, i: usize) {
        self.save_tab();
        let Some(tab) = self.tabs.get(i).cloned() else {
            return;
        };
        self.insert_tab(tab);
    }

    /// Another program opened this folder (or file): a tab of its own, or the one that
    /// shows it already; a window nobody has used yet goes there itself.
    pub fn open_from_outside(&mut self, path: &Path) {
        let (folder, select) = super::where_to_show(path);
        let place = Place::Folder(folder);
        let there = (0..self.tabs.len()).find(|&i| *self.tab_place(i) == place);
        if let Some(i) = there {
            self.switch_tab(i);
        } else if !self.unused() {
            let tab = Tab {
                selected: select,
                ..Tab::at(place)
            };
            if self.insert_tab(tab) {
                return;
            }
        }
        self.show(path);
    }

    /// A window as it opened: Home, and nothing done in it.
    fn unused(&self) -> bool {
        !self.used
            && self.tabs.len() == 1
            && self.back.is_empty()
            && self.forward.is_empty()
            && matches!(&self.place, Place::Folder(d) if Some(d) == self.home.as_ref())
    }

    pub fn switch_tab(&mut self, index: usize) {
        if index == self.active_tab || index >= self.tabs.len() {
            return;
        }
        self.save_tab();
        self.active_tab = index;
        self.show_tab();
    }

    /// The next (or previous) tab, round.
    pub fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        let to = if forward {
            (self.active_tab + 1) % n
        } else {
            (self.active_tab + n - 1) % n
        };
        self.switch_tab(to);
    }

    /// Ctrl+Shift+Page Up and Page Down: the shown tab one place on.
    pub(super) fn shift_tab(&mut self, forward: bool) {
        let to = if forward {
            self.active_tab + 1
        } else {
            self.active_tab.wrapping_sub(1)
        };
        if to < self.tabs.len() {
            self.move_tab(self.active_tab, to);
            self.tab.reveal = true;
            self.rebuild();
        }
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active_tab = if self.active_tab == from {
            to
        } else {
            let mut a = self.active_tab;
            if from < a {
                a -= 1;
            }
            if to <= a {
                a += 1;
            }
            a
        };
    }

    /// Closes a tab; with the last one the window closes.
    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.close_asked = true;
            return;
        }
        self.save_tab();
        let tab = self.tabs[index].clone();
        self.tab.closed.push((index, tab));
        if self.tab.closed.len() > MAX_TABS {
            self.tab.closed.remove(0);
        }
        self.drop_tab(index);
    }

    /// Takes a tab out (the shown one's neighbour shows then).
    fn drop_tab(&mut self, index: usize) {
        let before = self.tabs.len();
        self.tabs.remove(index);
        self.row_changed(before);
        if index == self.active_tab {
            self.active_tab = index.min(self.tabs.len() - 1);
            self.show_tab();
        } else {
            if index < self.active_tab {
                self.active_tab -= 1;
            }
            self.rebuild();
        }
    }

    pub(super) fn close_other_tabs(&mut self, keep: usize) {
        self.switch_tab(keep);
        for i in (0..self.tabs.len()).rev().filter(|&i| i != keep) {
            self.close_tab(i);
        }
    }

    /// Ctrl+Shift+T: the tab closed last, where it was.
    pub fn reopen_tab(&mut self) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        let Some((at, tab)) = self.tab.closed.pop() else {
            return;
        };
        let before = self.tabs.len();
        self.save_tab();
        self.active_tab = at.min(self.tabs.len());
        self.tabs.insert(self.active_tab, tab);
        self.row_changed(before);
        self.show_tab();
    }

    /// Whether Files asked for its window to close (tests).
    pub fn wants_to_close(&self) -> bool {
        self.close_asked
    }

    /// A tab gets a window of its own (`at_pointer`: it was let go there). It stays where
    /// sash-wm cannot do that, and Recent has no folder to name.
    pub(super) fn leave_tab(&mut self, i: usize, at_pointer: bool, ctl: Option<&mut Ctl>) {
        if self.tabs.len() < 2 || i >= self.tabs.len() {
            return;
        }
        let Place::Folder(path) = self.tab_place(i).clone() else {
            return;
        };
        match (ctl, path.to_str()) {
            (Some(ctl), Some(path)) if ctl.has_files_windows() => {
                ctl.open_files_window(path, at_pointer);
            }
            (None, Some(_)) => self.tab.left.push((path, at_pointer)),
            _ => return,
        }
        self.save_tab();
        self.drop_tab(i);
    }

    /// Whether a tab can get a window of its own.
    pub(super) fn can_leave(&self, i: usize) -> bool {
        self.tabs.len() > 1 && matches!(self.tab_place(i), Place::Folder(_))
    }

    /// These places are gone (a drive): their tabs go too; the only tab goes Home.
    pub(super) fn leave_places(&mut self, gone: impl Fn(&Path) -> bool) {
        let is_gone = |p: &Place| matches!(p, Place::Folder(d) if gone(d));
        for i in (0..self.tabs.len()).rev() {
            if self.tabs.len() > 1 && is_gone(self.tab_place(i)) {
                self.close_tab(i);
            }
        }
        if is_gone(&self.place)
            && let Some(home) = self.home.clone()
        {
            self.go(Place::Folder(home));
        }
    }

    /// A tab's label: Recent, Home, Trash, System, else the folder's name.
    pub(super) fn tab_label(&self, place: &Place) -> Text {
        match place {
            Place::Recent => "Recent".into(),
            Place::Folder(dir) if self.home.as_ref() == Some(dir) => "Home".into(),
            Place::Folder(dir) if self.trash.as_ref() == Some(dir) => "Trash".into(),
            Place::Folder(dir) => match dir.file_name() {
                Some(name) => ClientText::new(std::os::unix::ffi::OsStrExt::as_bytes(name)).into(),
                None => "System".into(),
            },
        }
    }

    /// "in 2025", for a tab whose name another tab with another folder has too.
    fn tab_where(&self, i: usize) -> Option<Text> {
        let Place::Folder(dir) = self.tab_place(i) else {
            return None;
        };
        let name = dir.file_name()?;
        let twin = (0..self.tabs.len()).any(|j| {
            matches!(self.tab_place(j), Place::Folder(d) if d != dir && d.file_name() == Some(name))
        });
        let parent = dir.parent().filter(|_| twin)?;
        Some(match self.tab_label(&Place::Folder(parent.to_path_buf())) {
            Text::Client(c) => c.prefixed("in").into(),
            Text::Own(s) => format!("in {s}").into(),
        })
    }

    // ---- The row -------------------------------------------------------------------

    /// The row's height: none for a single tab.
    pub(super) fn tab_row(&self) -> i32 {
        if self.tabs.len() > 1 { TAB_ROW } else { 0 }
    }

    fn lie(&self) -> Lie {
        let n = self.tabs.len() as i32;
        let room = (self.size.0 - self.side_width() - 2 * AROUND - TAB - GAP).max(1);
        let tab = ((room - GAP * (n - 1)) / n).clamp(TAB_LEAST, TAB_MOST);
        let all = n * (tab + GAP) - GAP;
        Lie {
            tab,
            room: room.min(all),
            most: (all - room).max(0),
        }
    }

    /// Scrolls the row so that tab `i` is all in sight.
    fn reveal_tab(&mut self, i: usize) {
        let lie = self.lie();
        let x = i as i32 * (lie.tab + GAP);
        // Clear of the fade while there is more after it.
        let fade = if i + 1 < self.tabs.len() { FADE } else { 0 };
        let least = (x + lie.tab + fade - lie.room).min(x);
        self.tab.scroll = self.tab.scroll.clamp(least, x).clamp(0, lie.most);
    }

    /// Whether (x, y) is in the row.
    fn in_row(&self, x: f64, y: f64) -> bool {
        let top = f64::from(view::BAR);
        self.tab_row() > 0
            && x >= f64::from(self.side_width())
            && x < f64::from(self.size.0)
            && y >= top
            && y < top + f64::from(TAB_ROW)
    }

    pub(super) fn build_tabs(&mut self, page: NodeId) {
        let lie = self.lie();
        self.tab.scroll = self.tab.scroll.clamp(0, lie.most);
        // Another room for the row (the window's size, the places): the open one stays.
        let other = std::mem::replace(&mut self.tab.room, lie.room) != lie.room;
        if std::mem::take(&mut self.tab.reveal) || other {
            self.reveal_tab(self.active_tab);
        }
        let row = self.ui.add(
            page,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(TAB_ROW))
                .align(Align::Start)
                .group()
                .named("Tabs"),
        );
        let strip = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(lie.room))
                .height(Size::Fixed(TAB))
                .align(Align::Start)
                .at(AROUND, AROUND),
        );
        for i in 0..self.tabs.len() {
            let x = i as i32 * (lie.tab + GAP) - self.tab.scroll;
            if x + lie.tab <= 0 || x >= lie.room {
                continue;
            }
            self.build_tab(strip, i, x, lie.tab);
        }
        if self.tab.scroll < lie.most {
            let page = sash_ui::theme::color(self.tokens().page);
            self.ui.add(
                row,
                Node::stack()
                    .width(Size::Fixed(FADE))
                    .height(Size::Fixed(TAB))
                    .painter(Rc::new(Fade(page)))
                    .at(AROUND + lie.room - FADE, AROUND),
            );
        }
        let new = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(TAB))
                .height(Size::Fixed(TAB))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable("New tab")
                .disabled(self.tabs.len() >= MAX_TABS)
                .at(AROUND + lie.room + GAP, AROUND),
        );
        self.ui.add(
            new,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(GLYPH)
                .level(TextLevel::Primary),
        );
        self.targets.push((new, Target::NewTabInRow));
    }

    fn build_tab(&mut self, strip: NodeId, i: usize, x: i32, width: i32) {
        let active = i == self.active_tab;
        let label = self.tab_label(self.tab_place(i));
        let place = self.tab_where(i);
        if self.tab.held.as_ref().is_some_and(|h| h.at == i) {
            // Its place waits for it; it is drawn at the pointer.
            self.ui.add(
                strip,
                Node::row()
                    .width(Size::Fixed(width))
                    .height(Size::Fixed(TAB))
                    .radius(RADIUS)
                    .ring(Paint::Overlay(Overlay::Strong), 1.0)
                    .at(x, 0),
            );
            return;
        }
        let name = match &label {
            Text::Client(c) => Text::Client(c.prefixed("Tab")),
            Text::Own(s) => format!("Tab {s}").into(),
        };
        let cross = active || self.tab.hot == Some(i);
        let end = if cross { CROSS.0 + CROSS.3 } else { SIDE };
        // The part in sight is what a press reaches; the tab itself lies in it.
        let from = x.max(0);
        let seen = (x + width).min(self.lie().room) - from;
        let id = self.ui.add(
            strip,
            Node::stack()
                .width(Size::Fixed(seen))
                .height(Size::Fixed(TAB))
                .align(Align::Start)
                .radius(RADIUS)
                .pressable(name)
                .selected(active)
                .access_role(AccessRole::Tab)
                .at(from, 0),
        );
        self.targets.push((id, Target::Tab(i)));
        let cross = cross && x + width <= self.lie().room;
        let mut tab = Node::row()
            .width(Size::Fixed(width))
            .height(Size::Fixed(TAB))
            .padding(insets(0, end, 0, SIDE))
            .spacing(WHERE_GAP)
            .align(Align::Center)
            .radius(RADIUS);
        if self.tab.over.is_some_and(|(o, _)| o == i) {
            tab = tab
                .fill(Paint::Overlay(Overlay::Hover))
                .ring(Paint::Accent, 2.0);
        } else if active {
            tab = tab.fill(Paint::Overlay(Overlay::Strong));
        }
        let inner = self.ui.add(id, tab.at(x - from, 0));
        self.tab_words(inner, &label, place, active);
        if cross {
            let name = match &label {
                Text::Client(c) => Text::Client(c.prefixed("Close tab")),
                Text::Own(s) => format!("Close tab {s}").into(),
            };
            let (box_, radius, glyph, end) = CROSS;
            let close = self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(box_))
                    .height(Size::Fixed(box_))
                    .align(Align::Center)
                    .radius(radius)
                    .pressable(name)
                    .at(x - from + width - box_ - end, (TAB - box_) / 2),
            );
            self.ui.add(
                close,
                Node::icon(self.symbol(Symbol::Close))
                    .icon_size(glyph)
                    .level(TextLevel::Secondary),
            );
            self.targets.push((close, Target::CloseTab(i)));
        }
    }

    /// The name, cut before "in 2025" is.
    fn tab_words(&mut self, tab: NodeId, label: &Text, place: Option<Text>, active: bool) {
        let level = if active {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        let name = Node::label(label.clone())
            .text_style(TextStyle::LABEL)
            .level(level);
        let Some(place) = place else {
            self.ui.add(tab, name.width(Size::Flex(1)));
            return;
        };
        self.ui.add(tab, name);
        self.ui.add(
            tab,
            Node::label(place)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }

    /// The tab at the pointer, over everything in the window.
    pub(super) fn build_held_tab(&mut self, area: NodeId) {
        let Some(at) = self.tab.held.as_ref().map(|h| h.at) else {
            return;
        };
        let width = self.lie().tab;
        let look = self.tokens().files();
        let label = self.tab_label(self.tab_place(at));
        let place = self.tab_where(at);
        let (x, y) = self.held_at();
        let around = self.ui.add(
            area,
            Node::row()
                .width(Size::Fixed(width + 2 * HELD_REACH))
                .height(Size::Fixed(TAB + 2 * HELD_REACH))
                .padding(sash_ui::tree::Insets::all(HELD_REACH))
                .painter(Rc::new(Shadow {
                    size: None,
                    pad: [HELD_REACH; 4],
                    radius: RADIUS,
                    layers: HELD_SHADOW,
                    color: sash_ui::theme::color(look.held_shadow),
                }))
                .at(x, y),
        );
        let tab = self.ui.add(
            around,
            Node::row()
                .width(Size::Fixed(width))
                .height(Size::Fixed(TAB))
                .padding(insets(0, SIDE, 0, SIDE))
                .spacing(WHERE_GAP)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Token(look.held))
                .ring(Paint::Overlay(Overlay::Strong), 1.0),
        );
        self.tab_words(tab, &label, place, true);
        if let Some(held) = &mut self.tab.held {
            held.node = Some(around);
        }
    }

    /// Where the held tab's room is drawn: in the row it keeps the row's height.
    fn held_at(&self) -> (i32, i32) {
        let Some(h) = &self.tab.held else {
            return (0, 0);
        };
        let x = (h.pointer.0 - h.grab.0).round() as i32;
        let y = if h.out {
            (h.pointer.1 - h.grab.1).round() as i32
        } else {
            view::BAR + AROUND
        };
        // In sight at the window's edges, where the pointer may be further out.
        let (w, height) = (self.lie().tab, self.size.1);
        let x = x.clamp(TAB - w, self.size.0 - TAB);
        let y = y.clamp(0, (height - TAB).max(0));
        // From the bar's lower edge, where what it is built in begins.
        (x - HELD_REACH, y - view::BAR - HELD_REACH)
    }

    // ---- The pointer ---------------------------------------------------------------

    /// After the pointer moved: the tab under it shows its cross.
    pub(super) fn follow_tab(&mut self) {
        if self.tab.held.is_some() {
            return;
        }
        let under = self.pointer.and_then(|(x, y)| self.target_at(x, y));
        let hot = match under {
            Some(Target::Tab(i) | Target::CloseTab(i)) => Some(i),
            _ => None,
        };
        if hot != self.tab.hot {
            self.tab.hot = hot;
            self.rebuild();
        }
    }

    /// The arrows on a tab: the keyboard to the one beside it, brought into sight.
    pub(super) fn tab_beside(&mut self, i: usize, right: bool) {
        let to = if right { i + 1 } else { i.wrapping_sub(1) };
        if to < self.tabs.len() {
            self.reveal_tab(to);
            self.focus_after = Some(Target::Tab(to));
            self.rebuild();
        }
    }

    /// The wheel over the row.
    pub(super) fn scroll_tabs(&mut self, by: f64) -> bool {
        let Some((x, y)) = self.pointer else {
            return false;
        };
        let lie = self.lie();
        if !self.in_row(x, y) || lie.most == 0 {
            return false;
        }
        let to = (self.tab.scroll + by.round() as i32).clamp(0, lie.most);
        if to != self.tab.scroll {
            self.tab.scroll = to;
            self.rebuild();
        }
        true
    }

    pub(super) fn tab_press(&mut self, x: f64, y: f64, tab: Option<usize>) {
        self.tab.press = tab.map(|i| (x, y, i));
        self.tab.held = None;
    }

    /// Motion with a tab held: along the row it changes place; true while one is held.
    pub(super) fn tab_motion(&mut self, x: f64, y: f64) -> bool {
        let lie = self.lie();
        let mut changed = false;
        let left = f64::from(self.side_width() + AROUND - self.tab.scroll);
        let step = f64::from(lie.tab + GAP);
        if self.tab.held.is_none() {
            let Some((px, py, i)) = self.tab.press else {
                return false;
            };
            if (x - px).hypot(y - py) < DRAG_START {
                return false;
            }
            self.tab.press = None;
            self.tab.hot = None;
            self.tab.held = Some(Held {
                from: i,
                at: i,
                grab: (
                    px - left - i as f64 * step,
                    py - f64::from(view::BAR + AROUND),
                ),
                pointer: (x, y),
                out: false,
                node: None,
            });
            changed = true;
        }
        let bottom = f64::from(view::BAR + TAB_ROW);
        let out = y >= bottom || y < 0.0 || x < 0.0 || x >= f64::from(self.size.0);
        let n = self.tabs.len();
        let Some(held) = &mut self.tab.held else {
            return false;
        };
        held.pointer = (x, y);
        changed |= std::mem::replace(&mut held.out, out) != out;
        let (from, node) = (held.at, held.node);
        if !out {
            let middle = x - held.grab.0 + f64::from(lie.tab) / 2.0 - left;
            let to = ((middle / step).floor().max(0.0) as usize).min(n - 1);
            if to != from {
                held.at = to;
                self.move_tab(from, to);
                changed = true;
            }
        }
        if changed {
            self.rebuild();
        } else if let Some(node) = node {
            let (x, y) = self.held_at();
            self.ui.set_at(node, x, y);
        }
        true
    }

    /// The tab let go: in the row it stays, elsewhere it leaves. True when one was held.
    pub(super) fn tab_release(&mut self, ctl: Option<&mut Ctl>) -> bool {
        self.tab.press = None;
        let Some(held) = self.tab.held.take() else {
            return false;
        };
        if held.out {
            self.leave_tab(held.at, true, ctl);
        }
        self.rebuild();
        true
    }

    /// Escape: the tab goes back where it was.
    pub(super) fn tab_cancel(&mut self) -> bool {
        self.tab.press = None;
        let Some(held) = self.tab.held.take() else {
            return false;
        };
        self.move_tab(held.at, held.from);
        self.rebuild();
        true
    }

    /// Something dragged is over a tab, or no longer: true when that changed. It opens
    /// when it stays there (`tab_due`).
    pub(super) fn drag_over_tab(&mut self, tab: Option<usize>, ctl: Option<&mut Ctl>) -> bool {
        if tab == self.tab.over.map(|(i, _)| i) {
            return false;
        }
        self.tab.over = tab.map(|i| (i, Instant::now()));
        if tab.is_some()
            && let Some(ctl) = ctl
        {
            ctl.timer(TAB_TIMER, OPENS_AFTER);
        }
        true
    }

    pub(super) fn over_tab(&self) -> bool {
        self.tab.over.is_some()
    }

    pub fn tab_due(&mut self) {
        if let Some((i, since)) = self.tab.over
            && since.elapsed() + Duration::from_millis(20) >= OPENS_AFTER
        {
            self.switch_tab(i);
        }
    }

    /// The files make way for the row; built again while they do, they go on from there.
    pub(super) fn slide_row(&mut self) {
        let came = std::mem::take(&mut self.tab.came);
        if came != 0 {
            self.tab.slide = Some((came, self.now, Instant::now()));
        }
        let Some((came, since, at)) = self.tab.slide else {
            return;
        };
        let gone = at.elapsed();
        let on = self.value("effects.animations") != "off";
        let Some(left) = ROW_COMES.checked_sub(gone).filter(|l| on && !l.is_zero()) else {
            self.tab.slide = None;
            return;
        };
        let part = left.as_secs_f32() / ROW_COMES.as_secs_f32();
        let from = (0, -came * (TAB_ROW as f32 * part.powi(3)).round() as i32);
        if let Some(files) = self.content_node {
            self.ui.slide_by(files, from, since + gone, left);
        }
    }
}
