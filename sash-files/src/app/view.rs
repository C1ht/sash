// SPDX-License-Identifier: Apache-2.0

//! Files' window as widgets (docs/design.md, "FILES"): the bar's row, the places, the
//! page with its icons or list, the empty states and Details. Built from the state on
//! every change; names and paths are client text, never logged.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use sash_text::ClientText;
use sash_ui::{
    Canvas, Color, Rect, Symbol, Text, Ui,
    scroll::Go,
    theme::{Overlay, Surface, TextLevel},
    tree::{Align, Node, NodeId, Paint, Painter, PictureSource, Size, TextStyle},
    window_bar::{self, Bar, Button, Field, Thing},
};

use super::{
    CRUMBS_SHOWN, DETAILS, FilesApp, GAP, Line, MenuKind, Place, RADIUS, ROW, SIDEBAR, Target,
    insets, name_of, named_icon,
    path_bar::{PATH_CHARS, PATH_NAME},
    type_icon,
};
use crate::{
    format,
    io::{self, Item, ThumbKey, ThumbPicture},
    listing::{Kind, SortBy},
    places,
};

/// The row Files fills in the window's bar (docs/design.md, "FILES").
pub(super) const BAR: i32 = window_bar::HEIGHT;
/// The folder's scroll container.
pub(super) const ITEMS: &str = "files.items";
/// Over the files, not the places; 8 before the path (3 on each side of this).
const BAR_FROM: i32 = 241;
const BEFORE_PATH: i32 = 2;
pub(super) const SEARCH_NAME: &str = "Search in this folder";
const CHEVRON: i32 = 13;
/// Under this width only the folder's name shows of the path.
const PATH_WIDE: i32 = 720;
/// The places: their sides, the gap between rows, a glyph.
pub(super) const PLACES_SIDE: i32 = 13;
pub(super) const PLACES_GAP: i32 = 1;
const PLACES_GLYPH: i32 = 19;
const PAGE_RADIUS: f32 = 13.0;
/// The room under the files, so the pill never covers the last row.
pub(super) const ROOM: i32 = 60;
/// Icons: the least a cell takes, the gap under a row, the page's sides and top.
pub(super) const CELL: (i32, i32) = (153, 136);
pub(super) const CELL_GAP: i32 = 5;
pub(super) const GRID_SIDE: i32 = 21;
pub(super) const GRID_TOP: i32 = 13;
/// The top with groups.
pub(super) const GROUPS_TOP: i32 = 8;
/// The page's line, which nothing that scrolls covers.
pub(super) const EDGE: i32 = 1;
const CELL_ICON: i32 = 64;
const CELL_SIDE: i32 = 8;
const NAME_LINE: i32 = 17;
const THUMB: (i32, i32) = (64, 46);
const THUMB_RADIUS: f32 = 4.0;
/// The list: its sides and top, the header, the columns.
const LIST_SIDE: i32 = 13;
pub(super) const LIST_TOP: i32 = 5;
pub(super) const LIST_HEADER: i32 = 34;
const LIST_ICON: i32 = 21;
const LIST_THUMB: (i32, i32) = (21, 15);
const LIST_NAME_MIN: i32 = 199;
const MODIFIED_WIDTH: i32 = 144;
const SIZE_WIDTH: i32 = 72;
/// Renaming: the field in the name's place.
const RENAME: (i32, f32, f32) = (28, 6.0, 2.0);
/// The picture that follows the pointer, its badge's place and look.
const DRAG_ICON: i32 = 55;
const DRAG_BADGE_OUT: i32 = 8;
const BADGE_HEIGHT: i32 = 21;
const BADGE_RADIUS: f32 = 10.5;
const BADGE_PADDING: i32 = 8;
const BADGE: sash_theme::Color = sash_theme::Theme::DARK.text;
const BADGE_TEXT: sash_theme::Color = sash_theme::Theme::DARK.chrome;
/// An empty place's glyph.
const EMPTY_GLYPH: i32 = 44;
/// Details: the preview's room, the most a picture takes of it.
const PREVIEW_ROOM: i32 = 190;
const PREVIEW: (i32, i32) = (144, 190);
const PREVIEW_ICON: i32 = 89;
/// What is dragged, where it was.
const HELD_BACK: f32 = 0.45;

/// A part of the path: what it says and the folder it opens (None: where you are).
pub type Crumb = (Text, Option<PathBuf>);

/// The page: solid, its top left corner rounded beside the places, a line around it.
struct Page {
    fill: Color,
    line: Color,
    radius: f32,
}

impl Painter for Page {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        // The other corners and edges lie outside the clip.
        let far = (2.0 * PAGE_RADIUS * canvas.scale()).ceil() as i32;
        let left = if self.radius > 0.0 { 0 } else { far };
        let r = Rect::new(rect.x - left, rect.y, rect.w + left + far, rect.h + far);
        let radius = self.radius * canvas.scale();
        canvas.fill_rounded(r, radius, self.fill);
        canvas.ring(
            r,
            radius,
            sash_ui::canvas::hairline(canvas.scale()),
            self.line,
        );
    }
}

/// Shadows under a box in the middle of (or `pad` inside) the container.
pub(super) struct Shadow {
    /// The box: its size, else what is left inside the padding (left, top, right,
    /// bottom).
    pub size: Option<(i32, i32)>,
    pub pad: [i32; 4],
    pub radius: f32,
    /// Each layer's fall and blur.
    pub layers: &'static [(i32, f32)],
    pub color: Color,
}

impl Painter for Shadow {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let px = |v: i32| (v as f32 * s).round() as i32;
        let shape = match self.size {
            Some((w, h)) => Rect::new(
                rect.x + (rect.w - px(w)) / 2,
                rect.y + (rect.h - px(h)) / 2,
                px(w),
                px(h),
            ),
            None => {
                let [l, t, r, b] = self.pad.map(px);
                Rect::new(rect.x + l, rect.y + t, rect.w - l - r, rect.h - t - b)
            }
        };
        let radius = self.radius * s;
        for &(dy, blur) in self.layers {
            canvas.box_shadow(shape, radius, px(dy), blur * s, self.color);
        }
    }
}

/// The folder's lines as built.
pub(super) struct Built {
    pub items: NodeId,
    /// The room above the first.
    lead: NodeId,
    /// Each line's place in the folder and its widget, in order.
    pub built: Vec<(usize, NodeId)>,
    /// The headings of the groups that show, in order.
    pub heads: Vec<Head>,
}

/// A group's heading: its line's place, its group's, and its widget.
pub(super) struct Head {
    pub line: usize,
    pub group: usize,
    pub node: NodeId,
}

impl FilesApp {
    pub(super) fn tokens(&self) -> &'static sash_theme::Theme {
        self.theme.tokens.placed(sash_theme::Glass::App)
    }

    // ---- The bar -------------------------------------------------------------------

    /// Files' things in the window's bar (docs/design.md, "WINDOW BAR" and "FILES").
    pub(super) fn build_bar(&mut self, root: NodeId) {
        let mut left = Vec::new();
        if !self.sidebar.docked() {
            // The places are behind this button (Ctrl+B too).
            let shown = self.sidebar.shown();
            let name = if shown { "Hide places" } else { "Show places" };
            let b = Button::glyph(Symbol::Menu, name, Target::Sidebar);
            left.push(Thing::Button(b.on(shown).keys("Ctrl+B")));
        }
        let back = Button::glyph(Symbol::Back, "Back", Target::Back);
        let forward = Button::glyph(Symbol::Forward, "Forward", Target::Forward);
        left.push(Thing::Button(back.disabled(self.back.is_empty())));
        left.push(Thing::Button(forward.disabled(self.forward.is_empty())));
        left.push(Thing::Space(BEFORE_PATH));
        left.push(if self.search_open {
            let field = Field::search(
                SEARCH_NAME,
                &self.search,
                0,
                Target::SearchField,
                Target::Search,
            );
            Thing::Field(Field {
                limit: Some(super::SEARCH_CHARS),
                ..field.fill().close("Stop searching", Target::StopSearch)
            })
        } else if self.path_open {
            Thing::Field(Field::path(
                PATH_NAME,
                &self.path_typed,
                PATH_CHARS,
                Target::PathField,
                Target::PathBar,
            ))
        } else {
            let mut crumbs = self.crumbs();
            if self.size.0 < PATH_WIDE {
                crumbs.drain(..crumbs.len() - 1);
            }
            let crumb = |(name, to): Crumb| window_bar::Crumb {
                name,
                action: to.map_or(Target::Here, Target::Crumb),
            };
            let room = Some(("Path".into(), Target::PathBar));
            Thing::Crumbs(crumbs.into_iter().map(crumb).collect(), room)
        });
        // One button, showing the other view.
        let (symbol, name) = if self.grid() {
            (Symbol::List, "Show as a list")
        } else {
            (Symbol::Apps, "Show as icons")
        };
        let mut plus = Button::glyph(Symbol::Plus, "New tab", Target::NewTab).keys("Ctrl+T");
        plus.disabled = !self.tab_room();
        let search = Button::glyph(Symbol::Search, SEARCH_NAME, Target::Search);
        let view = Button::glyph(symbol, name, Target::View);
        // Too narrow for Details beside the files: it waits (shown unavailable).
        let details = Button::glyph(Symbol::About, "Details", Target::Details);
        let bar = Bar {
            from: if self.sidebar.docked() { BAR_FROM } else { 0 },
            left,
            middle: None,
            right: vec![
                Thing::Button(plus),
                Thing::Button(search.on(self.search_open).keys("Ctrl+F")),
                Thing::Button(view.disabled(self.searching())),
                Thing::Button(
                    details
                        .on(self.details_shown())
                        .disabled(!self.details_fit()),
                ),
            ],
            menu: Target::Menu,
            has_menu: true,
            menu_open: self
                .menu
                .as_ref()
                .is_some_and(|m| m.kind == MenuKind::Toolbar),
        };
        let loader = self.loader.clone();
        let mut built = window_bar::add(&mut self.ui, root, &loader, &bar, self.bar);
        for (node, target) in &built.fields {
            match target {
                Target::SearchField => self.search_field = Some(*node),
                Target::PathField => {
                    if self.path_all {
                        self.ui.select_all_field(*node);
                    }
                    self.path_field = Some(*node);
                }
                _ => {}
            }
        }
        self.targets.append(&mut built.controls.clone());
        self.moved = std::mem::take(&mut built.moved);
        self.built_bar = Some(built);
    }

    /// The crumbs of the current place: (label, the folder it opens; None for the
    /// current one or a label only).
    pub fn crumbs(&self) -> Vec<Crumb> {
        self.crumbs_from(CRUMBS_SHOWN)
    }

    /// The crumbs with at most `parents` before the current one, the others as one "…".
    fn crumbs_from(&self, parents: usize) -> Vec<Crumb> {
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
        let mut crumbs: Vec<Crumb> = out.into_iter().map(|(t, p)| (t, Some(p))).collect();
        if let Some(last) = crumbs.last_mut() {
            last.1 = None;
        }
        if crumbs.len() > parents + 1 {
            let cut = crumbs.len() - (parents + 1);
            let to = crumbs[cut]
                .1
                .clone()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            crumbs.drain(..cut);
            crumbs.insert(0, ("…".into(), to));
        }
        crumbs
    }

    pub(super) fn words_width(&mut self, text: &Text, style: TextStyle) -> i32 {
        let text = match text {
            Text::Client(c) => c.clone(),
            Text::Own(s) => ClientText::from(s.as_ref()),
        };
        self.ui.text_width(&text, style).ceil() as i32
    }

    // ---- The places ----------------------------------------------------------------

    /// A place's row; `missing` (a favourite whose folder is gone): the label at the
    /// tertiary level and "Missing" after it.
    pub(super) fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: impl Into<Text>,
        target: Target,
        selected: bool,
        missing: bool,
    ) -> NodeId {
        let label: Text = label.into();
        // Its name says it is missing too (the row shows "Missing").
        let name = match (&label, missing) {
            (Text::Own(s), true) => format!("{s}, missing").into(),
            (Text::Client(c), true) => c.suffixed(", missing").into(),
            _ => label.clone(),
        };
        let dropping = self.drop_target.is_some()
            && !self.over_tab()
            && self.target_folder(&target) == self.drop_target;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name)
            .checked(selected);
        if selected || dropping {
            row = row.fill(Paint::Overlay(Overlay::Strong));
        }
        if dropping {
            row = row.ring(Paint::Accent, 2.0);
        }
        let id = self.ui.add(parent, row);
        let level = if selected || dropping {
            TextLevel::Primary
        } else if missing {
            TextLevel::Tertiary
        } else {
            TextLevel::Secondary
        };
        self.ui.add(
            id,
            Node::icon(self.symbol(symbol))
                .icon_size(PLACES_GLYPH)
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
    pub(super) fn target_folder(&self, target: &Target) -> Option<PathBuf> {
        match target {
            Target::Go(Place::Folder(p)) | Target::Crumb(p) => Some(p.clone()),
            Target::Favourite(i) => self
                .favs
                .shown
                .get(*i)
                .filter(|f| !f.missing)
                .map(|f| f.path.clone()),
            Target::Tab(i) => match self.tab_place(*i) {
                Place::Folder(p) => Some(p.clone()),
                Place::Recent => None,
            },
            _ => None,
        }
    }

    pub(super) fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(0, PLACES_SIDE, PLACES_SIDE, PLACES_SIDE))
                .spacing(PLACES_GAP)
                // Scrolls when the window is too short.
                .scrolls("files.sidebar")
                .named("Places")
                .group(),
        );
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
        let line = self.ui.add(
            side,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(12, 10, 12, 10)),
        );
        self.ui.add(line, super::hairline());
        let system = Place::Folder(PathBuf::from("/"));
        let selected = self.place == system;
        let row = self.side_row(
            side,
            Symbol::Drive,
            "System",
            Target::Go(system),
            selected,
            false,
        );
        if let Some(usage) = self.usage {
            self.free_space(row, usage);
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

    // ---- The page ------------------------------------------------------------------

    /// The page: the tabs over all of it, then the files and Details.
    pub(super) fn build_page(&mut self, body: NodeId) {
        let tokens = self.tokens();
        let page = self.ui.add(
            body,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .painter(Rc::new(Page {
                    fill: sash_ui::theme::color(tokens.page),
                    line: sash_ui::theme::color(tokens.hairline),
                    radius: if self.sidebar.docked() {
                        PAGE_RADIUS
                    } else {
                        0.0
                    },
                })),
        );
        if self.tab_row() > 0 {
            self.build_tabs(page);
        }
        let row = self
            .ui
            .add(page, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        let files = self.ui.add(
            row,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Start),
        );
        self.content_node = Some(files);
        self.build_content(files);
        self.build_band(files);
        self.build_pill(files);
        if self.details_shown() {
            self.build_details(row);
        }
    }

    fn build_content(&mut self, files: NodeId) {
        if !self.loading && self.shown.is_empty() && !self.search_running {
            self.build_empty(files);
            return;
        }
        let grid = self.grid();
        let content = self.ui.add(
            files,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                // The icons' room at the top scrolls with them: they go under the bar.
                .padding(if grid {
                    insets(0, GRID_SIDE, 0, GRID_SIDE)
                } else {
                    insets(LIST_TOP, LIST_SIDE, 0, LIST_SIDE)
                }),
        );
        if grid {
            self.ui.add(content, super::space(EDGE));
        } else {
            self.list_header(content);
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
        let (shown, before) = self.place_lines(&lines);
        self.ask_ahead(&lines, &shown);
        let lead = self.ui.add(items, super::space(before));
        let built = shown
            .map(|i| (i, self.line(items, lines[i])))
            .collect::<Vec<_>>();
        self.built = Some(Built {
            items,
            lead,
            built,
            heads: Vec::new(),
        });
        self.place_headings(&lines);
    }

    /// Every line that shows at all, the first and the last one cut by the edges, and the
    /// room above them.
    fn place_lines(&mut self, lines: &[Line]) -> (std::ops::Range<usize>, i32) {
        let heights: Vec<i32> = (0..lines.len()).map(|i| self.height_of(lines, i)).collect();
        let last = self.last_top(lines);
        let view = self.drawn_height();
        let aim = self.aim.take();
        let go = match (aim, std::mem::take(&mut self.go)) {
            (Some(to), Go::Glide) => Go::GlideTo(to),
            (Some(to), _) => Go::JumpTo(to),
            (None, go) => go,
        };
        let (shown, before) =
            self.ui
                .place_rows(ITEMS, heights.into_iter(), last, view, self.top, go);
        if aim.is_some() {
            self.top = self.ui.row_at_top(ITEMS).unwrap_or(self.top);
        }
        (shown, before.max(self.room_above()))
    }

    /// One line's widget, the last in `items`.
    fn line(&mut self, items: NodeId, line: Line) -> NodeId {
        match line {
            // A heading stands over its line, and stays when that is scrolled away.
            Line::Gap | Line::Head(_) => {
                let height = self.line_height(line);
                self.ui.add(items, super::space(height))
            }
            Line::Cells { start, end } => self.cells(items, start, end),
            Line::Row(i) => self.row(items, i),
        }
    }

    /// The list scrolled: the lines that came to show are built and the ones gone are
    /// taken away; everything else in the window stays as it is. False: it must be built
    /// again whole.
    pub(super) fn follow_lines(&mut self) -> bool {
        if self.asking() || self.renaming.is_some() || self.loading {
            return false;
        }
        let Some(mut built) = self.built.take() else {
            return false;
        };
        self.ui.begin_batch();
        let lines = self.lines();
        let (shown, before) = self.place_lines(&lines);
        self.ask_ahead(&lines, &shown);
        built.built.retain(|&(i, node)| {
            let stays = shown.contains(&i);
            if !stays {
                self.take_away(node);
            }
            stays
        });
        self.ui.set_height(built.lead, Size::Fixed(before));
        for (at, i) in shown.enumerate() {
            if built.built.get(at).is_none_or(|b| b.0 != i) {
                let node = self.line(built.items, lines[i]);
                let heads = built.heads.iter().filter(|h| h.line < i).count();
                self.ui.place(node, at + 1 + heads);
                built.built.insert(at, (i, node));
            }
        }
        self.built = Some(built);
        self.place_headings(&lines);
        self.ui.end_batch();
        true
    }

    /// A line scrolled away goes, with the keyboard if that was on it.
    pub(super) fn take_away(&mut self, line: NodeId) {
        let ui = &self.ui;
        self.targets.retain(|(n, _)| !ui.is_within(*n, line));
        self.frames.retain(|_, n| !ui.is_within(*n, line));
        if self
            .ui
            .focused()
            .is_some_and(|f| self.ui.is_within(f, line))
        {
            self.ui.focus_quietly(None);
        }
        self.ui.remove(line);
    }

    /// Asks for the pictures a screen further either way, so they are there when the
    /// user scrolls to them.
    fn ask_ahead(&mut self, lines: &[Line], shown: &std::ops::Range<usize>) {
        if let Some(io) = &self.io {
            io.turn();
        }
        let n = shown.len();
        let after = shown.end..(shown.end + n).min(lines.len());
        let before = shown.start.saturating_sub(n)..shown.start;
        for i in after.chain(before.rev()) {
            let (items, room) = match lines[i] {
                Line::Gap | Line::Head(_) => continue,
                Line::Cells { start, end } => (start..end, THUMB),
                Line::Row(i) => (i..i + 1, LIST_THUMB),
            };
            for item in items {
                let path = self
                    .item(item)
                    .filter(|it| io::has_thumbnail(&it.mime))
                    .map(|it| it.path.clone());
                if let Some(path) = path {
                    self.picture_for(&path, room, true);
                }
            }
        }
    }

    /// These pictures came: only their places are drawn again. False: one is shown
    /// elsewhere too (Details), and the window must be built again.
    pub fn show_pictures(&mut self, came: &[ThumbKey]) -> bool {
        if self.details_shown() || self.asking() || self.built.is_none() {
            return false;
        }
        self.ui.begin_batch();
        for key in came {
            let Some(&frame) = self.frames.get(&key.path) else {
                continue;
            };
            let cell = self.ui.tree().get(frame).and_then(|n| n.parent());
            let item = cell.and_then(|c| match self.target(c) {
                Some(Target::Item(i)) => self.item(i).cloned(),
                _ => None,
            });
            if let (Some(cell), Some(item)) = (cell, item) {
                self.ui.remove(frame);
                let frame = if self.grid() {
                    self.grid_picture(cell, &item)
                } else {
                    self.list_picture(cell, &item)
                };
                self.ui.place(frame, 0);
            }
        }
        self.ui.end_batch();
        true
    }

    fn grid_picture(&mut self, cell: NodeId, item: &Item) -> NodeId {
        let (_, width) = self.columns();
        let space = (width - 2 * CELL_SIDE, CELL_ICON);
        self.item_picture(cell, item, space, THUMB, CELL_ICON, &[(1, 3.0)])
    }

    fn list_picture(&mut self, row: NodeId, item: &Item) -> NodeId {
        let space = (LIST_ICON, LIST_ICON);
        self.item_picture(row, item, space, LIST_THUMB, LIST_ICON, &[])
    }

    /// What an empty place says, and what can be done there.
    fn build_empty(&mut self, files: NodeId) {
        let mut button = None;
        let (glyph, title, line): (Symbol, Text, Text) = if self.searching() {
            let (place, home) = self.search_words();
            if home {
                button = Some(("Look in all of Home", Target::SearchHome));
            }
            (Symbol::Search, self.nothing_called(), place)
        } else if self.failed && self.gone {
            (
                Symbol::FolderOpen,
                "This folder is not there".into(),
                "It may have been moved or renamed.".into(),
            )
        } else if self.failed {
            (
                Symbol::Lock,
                "You cannot open this folder".into(),
                "It belongs to someone else.".into(),
            )
        } else if self.place == Place::Recent {
            (
                Symbol::Clock,
                "Nothing recent".into(),
                "Files you open show up here.".into(),
            )
        } else if self.in_trash() {
            (
                Symbol::Trash,
                "The Trash is empty".into(),
                "What you delete comes here first.".into(),
            )
        } else {
            button = Some(("New folder", Target::NewFolder));
            (
                Symbol::FolderOpen,
                "Nothing here yet".into(),
                "Drop files here, or make a folder.".into(),
            )
        };
        let middle = self.ui.add(
            files,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(GRID_SIDE, GRID_SIDE, 2 * GAP, GRID_SIDE))
                .align(Align::Center),
        );
        self.ui.add(middle, Node::spacer());
        self.ui.add(
            middle,
            Node::icon(self.symbol(glyph))
                .icon_size(EMPTY_GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui.add(middle, super::space(GAP));
        self.ui
            .add(middle, Node::label(title).text_style(TextStyle::SUBTITLE));
        self.ui.add(middle, super::space(5));
        self.ui.add(
            middle,
            Node::label(line)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        if let Some((label, target)) = button {
            self.ui.add(middle, super::space(16));
            self.pill_button(middle, label, target, false);
        }
        self.ui.add(middle, Node::spacer());
    }

    /// What a cell or row says of the size: a folder's count, a file's size.
    pub(super) fn detail(&self, item: &Item) -> String {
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

    /// A picture's thumbnail within `room` and the size it is drawn at (None: not a
    /// picture, or not made yet: asked for).
    pub(super) fn picture(
        &mut self,
        path: &Path,
        room: (i32, i32),
    ) -> Option<(Rc<dyn PictureSource>, (i32, i32))> {
        self.picture_for(path, room, false)
    }

    /// `picture`, or `ahead` of its showing.
    fn picture_for(
        &mut self,
        path: &Path,
        room: (i32, i32),
        ahead: bool,
    ) -> Option<(Rc<dyn PictureSource>, (i32, i32))> {
        let px = |v: i32| (v as f32 * self.pixel_scale).round() as u32;
        let key = ThumbKey {
            path: path.to_path_buf(),
            width: px(room.0),
            height: px(room.1),
        };
        if let Some(found) = self.thumbs.get(&key) {
            let (pixels, size) = found.clone()?;
            let logical =
                |v: u32, most: i32| ((v as f32 / self.pixel_scale).round() as i32).clamp(1, most);
            return Some((
                Rc::new(ThumbPicture::new(pixels, size)),
                (logical(size.0, room.0), logical(size.1, room.1)),
            ));
        }
        let new = self.thumbs_asked.insert(key.clone());
        if let Some(io) = &self.io {
            if new {
                io.fitted(key, ahead);
            } else if !ahead {
                io.shows(&key);
            }
        }
        None
    }

    /// A thumbnail came back (tests call it with `io::make_fitted`'s).
    pub fn thumbnail(&mut self, thumb: io::Thumb) {
        if let Some(d) = thumb.dimensions {
            self.dimensions.insert(thumb.key.path.clone(), d);
        }
        self.thumbs_asked.remove(&thumb.key);
        self.thumbs.insert(
            thumb.key.clone(),
            thumb.pixels.map(|p| (Rc::new(p), thumb.size)),
        );
        self.thumb_order.push_back(thumb.key);
        while self.thumb_order.len() > super::THUMBS_KEPT {
            if let Some(old) = self.thumb_order.pop_front() {
                self.thumbs.remove(&old);
            }
        }
    }

    /// An item's picture (its thumbnail with a shadow, else its type's icon of `icon`)
    /// in the middle of a place `space` large.
    fn item_picture(
        &mut self,
        parent: NodeId,
        item: &Item,
        space: (i32, i32),
        room: (i32, i32),
        icon: i32,
        shadow: &'static [(i32, f32)],
    ) -> NodeId {
        let picture = io::has_thumbnail(&item.mime)
            .then(|| self.picture(&item.path, room))
            .flatten();
        let mut frame = Node::stack()
            .width(Size::Fixed(space.0))
            .height(Size::Fixed(space.1))
            .align(Align::Center);
        if let Some((_, size)) = &picture {
            frame = frame.painter(Rc::new(Shadow {
                size: Some(*size),
                pad: [0; 4],
                radius: THUMB_RADIUS,
                layers: shadow,
                color: sash_ui::theme::color(self.tokens().files().picture_shadow),
            }));
        }
        let frame = self.ui.add(parent, frame);
        if io::has_thumbnail(&item.mime) {
            self.frames.insert(item.path.clone(), frame);
        }
        match picture {
            Some((p, (w, h))) => {
                self.ui.add(
                    frame,
                    Node::stack()
                        .width(Size::Fixed(w))
                        .height(Size::Fixed(h))
                        .radius(THUMB_RADIUS.min(h as f32 / 4.0))
                        .picture(p),
                );
            }
            None => {
                let source = self.type_icon(item);
                self.ui.add(frame, Node::icon(source).icon_size(icon));
            }
        }
        frame
    }

    /// The picture that follows the pointer in a drag of `count` items pressed on
    /// `item` at `at` (window coordinates): the item's grid picture (the thumbnail, else
    /// its type's icon, DRAG_ICON) and, for two or more, the count on a white badge
    /// at its top right. The pointer keeps the place it held on the item's picture
    /// (its middle when the press was off the picture).
    pub fn drag_picture(
        &mut self,
        item: usize,
        at: (f64, f64),
        count: usize,
    ) -> Option<sash_ui::app::DragIcon> {
        let entry = self.item(item)?.clone();
        let size = DRAG_ICON + DRAG_BADGE_OUT;
        let mut ui = Ui::new(
            Node::stack().named("Drag picture"),
            *self.ui.theme(),
            Surface::Chrome,
        );
        let root = ui.root();
        let holder = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(DRAG_ICON + DRAG_BADGE_OUT))
                .height(Size::Fixed(size))
                .padding(insets(DRAG_BADGE_OUT, DRAG_BADGE_OUT, 0, 0))
                .align(Align::Center),
        );
        let picture = io::has_thumbnail(&entry.mime)
            .then(|| self.picture(&entry.path, THUMB))
            .flatten();
        match picture {
            Some((p, (w, h))) => {
                let frame = ui.add(
                    holder,
                    Node::stack()
                        .width(Size::Fixed(DRAG_ICON))
                        .height(Size::Fixed(DRAG_ICON))
                        .align(Align::Center),
                );
                ui.add(
                    frame,
                    Node::stack()
                        .width(Size::Fixed(w))
                        .height(Size::Fixed(h))
                        .radius(THUMB_RADIUS)
                        .picture(p),
                );
            }
            None => {
                ui.add(
                    holder,
                    Node::icon(self.type_icon(&entry)).icon_size(DRAG_ICON),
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
                    .fill(Paint::Token(BADGE)),
            );
            ui.add(
                badge,
                Node::label(count.to_string())
                    .text_style(TextStyle::HEADER)
                    .level(TextLevel::Fixed(BADGE_TEXT)),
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
            (f * f64::from(DRAG_ICON)).round() as i32
        };
        let hotspot = (
            along(at.0, shown.x, shown.w),
            DRAG_BADGE_OUT + along(at.1, shown.y, shown.h),
        );
        let scale = f64::from(self.pixel_scale);
        sash_ui::app::DragIcon::from_ui(&mut ui, (size, size), scale, hotspot)
    }

    /// An item's cell or row: chosen, under a drop, or being dragged.
    fn item_node_of(&mut self, parent: NodeId, node: Node, index: usize, item: &Item) -> NodeId {
        let chosen = self.selected.contains(&index);
        let dropping = self.drop_target.as_ref() == Some(&item.path);
        let mut node = node.pressable(name_of(item)).checked(chosen);
        if chosen || dropping {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        if dropping {
            node = node.ring(Paint::Accent, 2.0);
        }
        let id = self.ui.add(parent, node);
        self.targets.push((id, Target::Item(index)));
        id
    }

    /// What is dragged shows faintly where it was.
    fn hold_back(&mut self, id: NodeId, item: &Item) {
        if self
            .dragging
            .as_ref()
            .is_some_and(|d| d.contains(&item.path))
        {
            self.ui
                .fade(id, HELD_BACK, self.now, std::time::Duration::ZERO);
        }
    }

    fn cells(&mut self, parent: NodeId, start: usize, end: usize) -> NodeId {
        let (_, width) = self.columns();
        let row = self
            .ui
            .add(parent, Node::row().height(Size::Fixed(CELL.1 + CELL_GAP)));
        for index in start..end {
            let Some(item) = self.item(index).cloned() else {
                continue;
            };
            let cell = Node::column()
                .width(Size::Fixed(width))
                .height(Size::Fixed(CELL.1))
                .padding(insets(GAP, CELL_SIDE, CELL_SIDE, CELL_SIDE))
                .spacing(CELL_SIDE)
                .align(Align::Center)
                .radius(13.0);
            let id = self.item_node_of(row, cell, index, &item);
            self.grid_picture(id, &item);
            if self.renaming == Some(index) {
                self.rename_box(id);
            } else {
                let name = name_of(&item);
                let lines = self
                    .ui
                    .wrap(&name, TextStyle::LABEL, width - 2 * CELL_SIDE, 2);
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
            }
            self.hold_back(id, &item);
        }
        row
    }

    /// The rename field in the name's place, holding what was typed so far; first only
    /// the part before the last dot is selected.
    fn rename_box(&mut self, parent: NodeId) {
        let (height, radius, ring) = RENAME;
        let holder = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .align(Align::Center)
                .radius(radius)
                .ring(Paint::Accent, ring),
        );
        let field = self.ui.add(
            holder,
            Node::text_field("New name", None)
                .small()
                .bare()
                .width(Size::Flex(1))
                .height(Size::Fixed(height)),
        );
        let text = self.rename_text.clone();
        self.ui.set_field_text(field, &text);
        if self.rename_fresh {
            let folder = self
                .renaming
                .and_then(|i| self.item(i))
                .is_some_and(|i| i.entry.kind == Kind::Folder);
            let stem = match text.rfind('.') {
                Some(dot) if dot > 0 && !folder => dot,
                _ => text.len(),
            };
            self.ui.select_field_prefix(field, stem);
        }
        self.rename_field = Some(field);
        self.targets.push((field, Target::RenameField));
    }

    /// Whether the list has room for its middle column (the date, or the folder of what
    /// a search found): it goes first when names would get under LIST_NAME_MIN.
    fn list_middle(&self) -> bool {
        let fixed = 47 + 13 + 2 * GAP + MODIFIED_WIDTH + SIZE_WIDTH;
        self.content_size().0 - 2 * LIST_SIDE >= fixed + LIST_NAME_MIN
    }

    fn list_header(&mut self, parent: NodeId) {
        let header = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LIST_HEADER))
                .padding(insets(0, 13, 0, 47))
                .spacing(GAP)
                .align(Align::Center),
        );
        let found = self.searching();
        let date = if self.in_trash() {
            "Deleted"
        } else {
            "Modified"
        };
        let middle = self.list_middle();
        for (by, label, name, width) in [
            (SortBy::Name, "Name", "Sort by name", Size::Flex(1)),
            (
                SortBy::Modified,
                date,
                "Sort by date",
                Size::Fixed(MODIFIED_WIDTH),
            ),
            (
                SortBy::Size,
                "Size",
                "Sort by size",
                Size::Fixed(SIZE_WIDTH),
            ),
        ] {
            if by == SortBy::Modified && !middle {
                continue;
            }
            if by == SortBy::Modified && found {
                // Where each one is; nothing sorts by it.
                self.ui.add(
                    header,
                    Node::label("Folder")
                        .text_style(TextStyle::LABEL)
                        .level(TextLevel::Secondary)
                        .width(width),
                );
                continue;
            }
            let on = self.remembered.sort == by;
            let cell = self.ui.add(
                header,
                Node::row()
                    .width(width)
                    .height(Size::Fixed(LIST_HEADER))
                    .spacing(5)
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(name)
                    .checked(on),
            );
            if by == SortBy::Size {
                self.ui.add(cell, Node::spacer());
            }
            self.ui.add(
                cell,
                Node::label(label)
                    .text_style(TextStyle::LABEL)
                    .level(if on {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    }),
            );
            if on {
                let arrow = if self.remembered.ascending {
                    Symbol::ArrowUp
                } else {
                    Symbol::ArrowDown
                };
                self.ui.add(
                    cell,
                    Node::icon(self.symbol(arrow))
                        .icon_size(CHEVRON)
                        .level(TextLevel::Primary),
                );
            }
            self.targets.push((cell, Target::Sort(by)));
        }
    }

    fn row(&mut self, parent: NodeId, index: usize) -> NodeId {
        let Some(item) = self.item(index).cloned() else {
            return self.ui.add(parent, super::space(ROW));
        };
        let row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 13, 0, 13))
            .spacing(GAP)
            .align(Align::Center)
            .radius(RADIUS);
        let id = self.item_node_of(parent, row, index, &item);
        self.list_picture(id, &item);
        if self.renaming == Some(index) {
            self.rename_box(id);
        } else {
            self.ui.add(
                id,
                Node::label(name_of(&item))
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
        }
        if self.list_middle() {
            let middle: Text = if self.searching() {
                self.folder_words(item.path.parent().unwrap_or(Path::new("/")))
            } else {
                self.date(&item).into()
            };
            self.ui.add(
                id,
                Node::label(middle)
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Secondary)
                    .width(Size::Fixed(MODIFIED_WIDTH)),
            );
        }
        let detail = self.detail(&item);
        self.ui.add(
            id,
            Node::label(detail)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
                .width(Size::Fixed(SIZE_WIDTH))
                .text_end(),
        );
        self.hold_back(id, &item);
        id
    }

    fn date(&self, item: &Item) -> String {
        format::when(item.date(), self.time())
    }

    /// A folder as one word where there is no room for a path: "Home", "System", else
    /// its own name.
    pub(super) fn folder_words(&self, dir: &Path) -> Text {
        self.tab_label(&Place::Folder(dir.to_path_buf()))
    }

    // ---- Details -------------------------------------------------------------------

    fn fact(&mut self, parent: NodeId, label: &'static str, value: impl Into<Text>) {
        self.ui.add(parent, super::hairline());
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW - 1))
                .spacing(GAP)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(label)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        self.ui.add(
            row,
            Node::label(value)
                .text_style(TextStyle::SMALL)
                .width(Size::Flex(1))
                .text_end(),
        );
    }

    /// The preview's room with the type's or a folder's icon in it.
    fn preview_icon(&mut self, pane: NodeId, source: Rc<dyn sash_ui::IconSource>) {
        let room = self.ui.add(
            pane,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(PREVIEW_ROOM))
                .align(Align::Center),
        );
        self.ui
            .add(room, Node::icon(source).icon_size(PREVIEW_ICON));
    }

    fn details_title(&mut self, pane: NodeId, name: Text, line: String) {
        self.ui.add(pane, super::space(21));
        // Two lines at most, 22 each.
        let text = match &name {
            Text::Client(c) => c.clone(),
            Text::Own(s) => ClientText::from(s.as_ref()),
        };
        let lines = self
            .ui
            .wrap(&text, TextStyle::SUBTITLE, DETAILS - 1 - 2 * 21, 2);
        for l in lines {
            self.ui.add(
                pane,
                Node::label(l)
                    .text_style(TextStyle::SUBTITLE)
                    .height(Size::Fixed(22)),
            );
        }
        self.ui.add(pane, super::space(2));
        self.ui.add(
            pane,
            Node::label(ClientText::from(line.as_str()))
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary),
        );
        self.ui.add(pane, super::space(16));
    }

    /// The sizes of the selected files together.
    pub(super) fn selected_size(&self) -> u64 {
        self.selected
            .iter()
            .filter_map(|&i| self.item(i))
            .filter(|it| it.entry.kind == Kind::File)
            .map(|it| it.entry.size)
            .sum()
    }

    fn build_details(&mut self, row: NodeId) {
        let side = self.ui.add(
            row,
            Node::row()
                .width(Size::Fixed(DETAILS))
                .height(Size::Flex(1)),
        );
        self.ui.add(side, super::vline());
        let pane = self.ui.add(
            side,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(34, 21, 21, 21))
                .scrolls("files.details")
                .named("Details"),
        );
        let folder = named_icon(&self.loader, &["folder"]);
        if self.selected.len() > 1 {
            self.preview_icon(pane, folder);
            let size = self.selected_size();
            let line = if size > 0 {
                format::size(size)
            } else {
                String::new()
            };
            let title = format!("{} selected", self.selected.len());
            self.details_title(pane, title.into(), line);
            return;
        }
        let Some(item) = self.selected.first().and_then(|&i| self.item(i).cloned()) else {
            // Nothing chosen: the folder itself.
            self.preview_icon(pane, folder);
            let title = self
                .crumbs()
                .pop()
                .map_or("System".into(), |(label, _)| label);
            let line = format::items(self.shown.len());
            self.details_title(pane, title, line);
            if let Place::Folder(dir) = self.place.clone()
                && let Ok(meta) = std::fs::metadata(&dir)
            {
                use std::os::unix::fs::MetadataExt;
                if let Some(parent) = dir.parent() {
                    self.location(pane, parent);
                }
                self.fact(
                    pane,
                    "Modified",
                    format::when(meta.mtime(), sash_ui::clock::epoch_now()),
                );
                self.rights(pane, meta.mode(), meta.uid());
            }
            return;
        };
        let picture = io::has_thumbnail(&item.mime) && self.picture(&item.path, PREVIEW).is_some();
        if picture {
            self.item_picture(
                pane,
                &item,
                (DETAILS - 1 - 2 * 21, PREVIEW_ROOM),
                PREVIEW,
                PREVIEW_ICON,
                &[(1, 2.0), (8, 21.0)],
            );
        } else {
            let icon = type_icon(
                &self.loader,
                self.mime.as_ref(),
                item.entry.kind == Kind::Folder,
                &item.mime,
            );
            self.preview_icon(pane, icon);
        }
        let kind = self.kind_words(&item);
        let detail = self.detail(&item);
        let line = if detail.is_empty() {
            kind
        } else {
            format!("{kind}, {detail}")
        };
        self.details_title(pane, name_of(&item).into(), line);
        if let Some(parent) = item.path.parent() {
            self.location(pane, parent);
        }
        let date = self.date(&item);
        self.fact(pane, "Modified", date);
        if let Some((w, h)) = self.dimensions.get(&item.path) {
            let size = format!("{w} x {h}");
            self.fact(pane, "Dimensions", size);
        }
        self.rights(pane, item.entry.mode, item.entry.uid);
    }

    fn location(&mut self, pane: NodeId, dir: &Path) {
        let text = places::display(dir, self.home.as_deref());
        self.fact(pane, "Location", ClientText::from(text.as_str()));
    }

    fn rights(&mut self, pane: NodeId, mode: u32, uid: u32) {
        self.fact(pane, "Permissions", format::access(mode, uid == self.me));
        self.fact(pane, "Owner", format::owner(uid, self.me));
    }

    /// An item's type in words ("PDF document").
    pub(super) fn kind_words(&self, item: &Item) -> String {
        match item.entry.kind {
            Kind::Folder => "Folder".to_owned(),
            _ => self
                .mime
                .as_ref()
                .and_then(|m| m.describe(&item.mime))
                .unwrap_or_else(|| "File".to_owned()),
        }
    }
}
