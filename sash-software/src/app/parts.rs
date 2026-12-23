// SPDX-License-Identifier: Apache-2.0

//! What Software's pages are made of (docs/design.md, "SOFTWARE"): the toolbar, the
//! sidebar, headings and text, the round buttons and what they show while a job runs,
//! rows and tiles of apps, stars, and pictures put together on an app's own colour.

use std::{cell::RefCell, rc::Rc};

use sash_text::ClientText;
use sash_theme::Brand;
use sash_ui::{
    Canvas, IconRaster, IconSource, Rect, Symbol, Text,
    canvas::{ShadowMask, to_device},
    icon::{IconLoader, IconPath, loader::SymbolIcon},
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Node, NodeId, Paint, Painter, PictureSource, Size, TextStyle},
};

use super::{Fetched, Page, SIDEBAR, SoftwareApp, TOOLBAR, Target, insets};
use crate::{
    catalog::{Category, Listing},
    online,
};

const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const GLYPH: i32 = 17;
const ROW: i32 = 34;
const SEARCH_WIDTH: i32 = 420;
/// Where the toolbar's three buttons end, with the gap after them.
const TOOLS: i32 = 13 + 3 * (BUTTON + 8);
/// The round buttons: in rows and tiles, and the large ones.
const PILL: (i32, i32) = (81, 29);
const BIG: i32 = 44;
const BIG_PADDING: i32 = 34;
/// A row of an app.
const APP_ROW: i32 = 81;
const APP_ICON: i32 = 55;
const COLUMN_GAP: i32 = 34;
/// A tile on an app's colour.
pub(super) const TILE: i32 = 343;
const TILE_GAP: i32 = 21;
const TILE_RADIUS: f32 = 21.0;
const SHOT_RADIUS: f32 = 13.0;
pub(super) const STAR: i32 = 13;
/// The large feature: its text's left edge and width, its picture's width and top.
const FEATURE_TEXT: (i32, i32) = (44, 411);
const FEATURE_SHOT: (i32, i32) = (700, 44);

pub(super) const NAME: TextStyle = TextStyle::SUBTITLE;
pub(super) const SMALL: TextStyle = TextStyle::SMALL;

pub(super) fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
}

pub(super) fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
}

/// An empty box of this height.
pub(super) fn space(height: i32) -> Node {
    Node::row()
        .height(Size::Fixed(height))
        .width(Size::Fixed(1))
}

/// An icon from the catalogue's icon folder (checked as inside it).
struct FileIcon {
    loader: Rc<RefCell<IconLoader>>,
    path: Option<IconPath>,
}

impl IconSource for FileIcon {
    /// `px` is already in device pixels (the output's scale is in it).
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        let mut loader = self.loader.borrow_mut();
        Some(match &self.path {
            Some(path) => loader.app_file(path, px),
            None => loader.fallback(px),
        })
    }
}

/// A screenshot as fetched.
pub(super) struct Raw {
    pixels: Vec<u8>,
    pub size: (u32, u32),
    /// It has see-through corners (a window with its own rounding and shadow): drawn as
    /// it is, with no rounding, ring or shadow of ours.
    bare: bool,
}

impl Raw {
    pub(super) fn new(shot: online::Shot) -> Self {
        let bare = shot.pixels.get(3).is_some_and(|a| *a < 250);
        Self {
            pixels: shot.pixels,
            size: shot.size,
            bare,
        }
    }

    /// Its height when `width` wide.
    pub(super) fn height_at(&self, width: i32) -> i32 {
        let (w, h) = (self.size.0.max(1) as f32, self.size.1 as f32);
        ((width as f32 * h / w).round() as i32).max(1)
    }
}

/// What a composed picture is made of: what it is kept by.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Look {
    /// The colour behind the screenshots (0xRRGGBB); None: see-through.
    pub fill: Option<u32>,
    /// The picture's own size, logical.
    pub size: (i32, i32),
    /// The screenshots by link, and where each goes (it may run out of the picture).
    pub shots: Vec<(String, Rect4)>,
    pub shadow: bool,
}

/// x, y, width, height.
pub(super) type Rect4 = (i32, i32, i32, i32);

/// Pixels drawn at a size.
type Drawn = ((u32, u32), Rc<Vec<u8>>);

/// Screenshots put on an app's colour: rounded, with a ring and two shadows, cut at the
/// picture's edge. The last size drawn is kept.
pub(super) struct Composed {
    look: Look,
    raws: Vec<Rc<Raw>>,
    drawn: RefCell<Option<Drawn>>,
}

impl Composed {
    fn draw(&self, width: u32, height: u32) -> Option<Vec<u8>> {
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        if let Some(rgb) = self.look.fill {
            let fill = sash_theme::Color::hex(rgb).rgba8();
            for p in pixels.as_chunks_mut::<4>().0 {
                *p = fill;
            }
        }
        let all = Rect::sized(width as i32, height as i32);
        let scale = width as f32 / self.look.size.0.max(1) as f32;
        let mut canvas = Canvas::new(&mut pixels, width, height, all)?;
        let brand = sash_theme::on_brand(sash_theme::Color::hex(self.look.fill.unwrap_or(0)));
        let color = sash_ui::theme::color;
        for (raw, (_, (x, y, w, h))) in self.raws.iter().zip(&self.look.shots) {
            let at = to_device(Rect::new(*x, *y, *w, *h), scale);
            if at.w <= 0 || at.h <= 0 {
                continue;
            }
            let size = (at.w as u32, at.h as u32);
            let shot = sash_ui::wallpaper::cover_pixels(&raw.pixels, raw.size, size)?;
            if raw.bare {
                canvas.pixels(&shot, size.0, size.1, at.x, at.y);
                continue;
            }
            let radius = SHOT_RADIUS * scale;
            if self.look.shadow {
                let px = |v: f32| (v * scale).round() as i32;
                for (dy, blur, shade) in [
                    (21.0, 34.0, brand.shadow_far),
                    (2.0, 5.0, brand.shadow_near),
                ] {
                    let mask = ShadowMask::new(at, radius, px(dy), blur * scale);
                    canvas.shadow(&mask, at, radius, color(shade));
                }
            }
            canvas.pixels_rounded(&shot, size.0, size.1, at.x, at.y, radius);
            let line = (scale.round() as i32).max(1);
            canvas.ring(at, radius, line, color(brand.ring));
        }
        Some(pixels)
    }
}

impl PictureSource for Composed {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return Some(pixels.clone());
        }
        let pixels = Rc::new(self.draw(width, height)?);
        *self.drawn.borrow_mut() = Some(((width, height), pixels.clone()));
        Some(pixels)
    }
}

/// The part of a round button a job has filled.
struct Filled {
    part: f32,
    color: sash_ui::Color,
}

impl Painter for Filled {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let w = (rect.w as f32 * self.part.clamp(0.0, 1.0)).round() as i32;
        let before = canvas.narrow_clip(Rect::new(rect.x, rect.y, w, rect.h));
        canvas.fill_rounded(rect, rect.h as f32 / 2.0, self.color);
        canvas.restore_clip(before);
    }
}

/// How a round button looks.
#[derive(Clone, Copy)]
pub(super) enum Pill {
    /// In a row, on the page.
    Row,
    /// In a tile, and large on a feature or an app's page, on the app's colour.
    Tile(Brand),
    Big(Brand),
}

/// A screenshot's link, its pixels, and its left, top and width.
type Placed = (String, Rc<Raw>, (i32, i32, i32));

impl SoftwareApp {
    // ---- Text ----------------------------------------------------------------------

    pub(super) fn say(
        &mut self,
        parent: NodeId,
        text: impl Into<Text>,
        style: TextStyle,
        level: TextLevel,
    ) -> NodeId {
        self.ui
            .add(parent, Node::label(text).text_style(style).level(level))
    }

    /// `text` broken into at most `lines` lines of `width`, `gap` more between them than
    /// the font's own line.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paragraph(
        &mut self,
        parent: NodeId,
        text: &ClientText,
        style: TextStyle,
        level: TextLevel,
        width: i32,
        lines: usize,
        gap: i32,
    ) {
        let lines = self.ui.wrap(text, style, width.max(1), lines);
        let block = self.ui.add(parent, Node::column().spacing(gap));
        for line in lines {
            self.say(block, line, style, level);
        }
    }

    /// A page's title (34/600), announced as its heading.
    pub(super) fn title(&mut self, parent: NodeId, text: impl Into<Text>) {
        self.ui.add(
            parent,
            Node::label(text)
                .text_style(TextStyle::DISPLAY)
                .access_role(AccessRole::Heading(1)),
        );
    }

    /// A section's heading, and "See all" at its right when there is more.
    pub(super) fn heading(
        &mut self,
        parent: NodeId,
        text: impl Into<Text>,
        above: i32,
        more: Option<(String, String, Target)>,
    ) {
        let row = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(above, 0, 8, 0))
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(text)
                .text_style(TextStyle::TITLE)
                .width(Size::Flex(1))
                .access_role(AccessRole::Heading(2)),
        );
        if let Some((label, name, target)) = more {
            self.link(row, label, name, target);
        }
    }

    /// Text that is pressed, in the accent.
    pub(super) fn link(
        &mut self,
        parent: NodeId,
        label: impl Into<Text>,
        name: impl Into<Text>,
        target: Target,
    ) -> NodeId {
        let id = self.ui.add(parent, Node::row().radius(5.0).pressable(name));
        self.say(id, label, TextStyle::LABEL, TextLevel::Accent);
        self.targets.push((id, target));
        id
    }

    /// A 34-high button of the page (white 8%, radius 8), a glyph after its label.
    pub(super) fn button(
        &mut self,
        parent: NodeId,
        label: impl Into<Text>,
        glyph: Option<Symbol>,
        target: Target,
    ) -> NodeId {
        let label = label.into();
        let id = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, if glyph.is_some() { 10 } else { 16 }, 0, 16))
                .spacing(8)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable(label.clone()),
        );
        self.say(id, label, TextStyle::LABEL, TextLevel::Primary);
        if let Some(glyph) = glyph {
            self.glyph(id, glyph, 15, TextLevel::Secondary);
        }
        self.targets.push((id, target));
        id
    }

    /// The segmented choice of a page (its place in `seen.filter`).
    pub(super) fn segments(&mut self, parent: NodeId, name: &'static str, titles: &[&'static str]) {
        let options: Vec<Text> = titles.iter().map(|t| Text::from(*t)).collect();
        let chosen = self.seen.filter;
        let nodes =
            sash_ui::controls::add_segmented(&mut self.ui, parent, name, &options, Some(chosen));
        for (i, n) in nodes.into_iter().enumerate() {
            self.targets.push((n, Target::Filter(i)));
        }
    }

    pub(super) fn symbol(&self, symbol: Symbol) -> Rc<dyn IconSource> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    pub(super) fn glyph(&mut self, parent: NodeId, symbol: Symbol, size: i32, level: TextLevel) {
        let icon = self.symbol(symbol);
        self.ui
            .add(parent, Node::icon(icon).icon_size(size).level(level));
    }

    /// An app's icon from the catalogue's icon folder (`icons/128x128/<name>`): the file
    /// must lie inside it once links are resolved.
    pub(super) fn app_icon(&mut self, parent: NodeId, id: &str, size: i32) {
        let path = self
            .listing(id)
            .and_then(|l| l.icon.as_ref())
            .and_then(|p| {
                let root = p.parent()?.parent()?.to_path_buf();
                IconPath::check(p.as_os_str().as_encoded_bytes(), &[root], false).ok()
            });
        let icon = Rc::new(FileIcon {
            loader: self.loader.clone(),
            path,
        });
        self.ui.add(parent, Node::icon(icon).icon_size(size));
    }

    /// An app's name (its id for one the catalogue does not have).
    pub(super) fn name_of(&self, id: &str) -> ClientText {
        self.listing(id)
            .map_or_else(|| ClientText::from(id), |l| l.name.clone())
    }

    /// "Install Krita".
    pub(super) fn named(&self, what: &str, id: &str) -> Text {
        Text::Client(self.name_of(id).prefixed(what))
    }

    /// Five stars, `n` of them filled.
    pub(super) fn stars(&mut self, parent: NodeId, n: u8) {
        let tokens = self.theme.tokens;
        let (on, off) = (
            TextLevel::Fixed(tokens.star),
            TextLevel::Fixed(tokens.overlay(sash_theme::Overlay::Strong)),
        );
        let row = self.ui.add(parent, Node::row().spacing(2));
        for i in 0..5 {
            self.glyph(row, Symbol::Star, STAR, if i < n { on } else { off });
        }
    }

    // ---- Colours -------------------------------------------------------------------

    /// What is drawn on an app's own colour; one that has none gets the raised surface.
    pub(super) fn brand(&self, id: &str) -> Brand {
        let own = self
            .listing(id)
            .and_then(|l| l.brand[usize::from(!self.light())]);
        sash_theme::on_brand(own.unwrap_or(self.theme.tokens.raised))
    }

    /// The app's screenshot at `i` if it is here; the page asks for it.
    pub(super) fn shot(&mut self, url: &str) -> Option<Rc<Raw>> {
        if !self.online_shown() {
            return None;
        }
        self.wanted.push(url.to_owned());
        match self.shots.get(url) {
            Some(Fetched::Got(raw)) => Some(raw.clone()),
            _ => None,
        }
    }

    /// A picture of screenshots (each given its width) kept from build to build.
    pub(super) fn compose(
        &mut self,
        fill: Option<u32>,
        size: (i32, i32),
        shots: Vec<Placed>,
        shadow: bool,
    ) -> Rc<Composed> {
        let look = Look {
            fill,
            size,
            shots: shots
                .iter()
                .map(|(url, raw, (x, y, w))| (url.clone(), (*x, *y, *w, raw.height_at(*w))))
                .collect(),
            shadow,
        };
        let raws = shots.into_iter().map(|(_, raw, _)| raw).collect();
        self.composed
            .entry(look.clone())
            .or_insert_with(|| {
                Rc::new(Composed {
                    look,
                    raws,
                    drawn: RefCell::new(None),
                })
            })
            .clone()
    }

    /// A block of an app's colour with its screenshots, pressed to see the app; what is
    /// added to the returned stack lies on it.
    pub(super) fn brand_block(
        &mut self,
        parent: NodeId,
        id: &str,
        size: (i32, i32),
        places: &[(i32, i32, i32)],
    ) -> NodeId {
        let brand = self.brand(id);
        let urls: Vec<String> = self
            .listing(id)
            .map(|l| l.screenshots.iter().take(places.len()).cloned().collect())
            .unwrap_or_default();
        let shots: Vec<_> = urls
            .into_iter()
            .zip(places)
            .filter_map(|(url, place)| Some((url.clone(), self.shot(&url)?, *place)))
            .collect();
        let stack = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(size.0))
                .height(Size::Fixed(size.1))
                .align(Align::Start),
        );
        let mut back = Node::row()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .radius(TILE_RADIUS)
            .fill(Paint::Token(brand.fill))
            .pressable(self.named("See", id));
        if !shots.is_empty() {
            back = back.picture(self.compose(Some(brand.fill.rgb), size, shots, true));
        }
        let back = self.ui.add(stack, back);
        self.targets
            .push((back, Target::Go(Page::App(id.to_owned()))));
        stack
    }

    // ---- The round button ----------------------------------------------------------

    /// Install, Open, Update or Retry, or how far a job is (a press cancels it).
    pub(super) fn pill(&mut self, parent: NodeId, id: &str, look: Pill) {
        let own = Some(id);
        let first = self.jobs.first().map(|(j, _)| j.as_deref()) == Some(own);
        let id_ = || id.to_owned();
        let mut part = None;
        let (label, name, target) = if first {
            let percent = self.running.as_ref().and_then(|r| r.percent);
            part = Some(f32::from(percent.unwrap_or(0)) / 100.0);
            let label = percent.map_or_else(|| "0%".to_owned(), |p| format!("{p}%"));
            (label, "Stop", Target::Cancel)
        } else if self.checking.as_deref() == own
            || self.jobs.iter().any(|(j, _)| j.as_deref() == own)
        {
            part = Some(0.0);
            ("Waiting".to_owned(), "Do not wait for", Target::Drop(id_()))
        } else if self.failed.contains_key(id) {
            ("Retry".to_owned(), "Retry", Target::Retry(id_()))
        } else if self.updates.iter().any(|u| u.id == id) {
            ("Update".to_owned(), "Update", Target::Update(id_()))
        } else if self.installed.contains_key(id) {
            ("Open".to_owned(), "Open", Target::Open(id_()))
        } else {
            ("Install".to_owned(), "Install", Target::Install(id_()))
        };
        let waiting = matches!(target, Target::Drop(_));
        let (fill, level) = match look {
            Pill::Row => match &target {
                _ if waiting => (Paint::Overlay(Overlay::Pressed), TextLevel::Secondary),
                Target::Cancel => (Paint::Overlay(Overlay::Pressed), TextLevel::Primary),
                Target::Install(_) => (Paint::Accent, TextLevel::OnAccent),
                Target::Update(_) => (Paint::AccentAt(22), TextLevel::Accent),
                _ => (Paint::Overlay(Overlay::Strong), TextLevel::Primary),
            },
            Pill::Tile(b) | Pill::Big(b) => {
                let quiet = part.is_some()
                    || (matches!(look, Pill::Tile(_)) && matches!(target, Target::Open(_)));
                if quiet {
                    (Paint::Token(b.quiet), TextLevel::Fixed(b.ink))
                } else {
                    (Paint::Token(b.button), TextLevel::Fixed(b.button_ink))
                }
            }
        };
        let (h, style) = match look {
            Pill::Big(_) => (BIG, NAME),
            _ => (PILL.1, TextStyle::HEADER),
        };
        let mut node = match look {
            Pill::Big(_) => Node::stack().padding(insets(0, BIG_PADDING, 0, BIG_PADDING)),
            _ => Node::stack().width(Size::Fixed(PILL.0)),
        }
        .height(Size::Fixed(h))
        .align(Align::Center)
        .radius(h as f32 / 2.0)
        .fill(fill)
        .pressable(self.named(name, id));
        if let Some(part) = part.filter(|p| *p > 0.0) {
            let color = match look {
                Pill::Row => self.ui.paint(Paint::AccentAt(44)),
                Pill::Tile(b) | Pill::Big(b) => self.ui.paint(Paint::Token(b.ink.at(34))),
            };
            node = node
                .painter(Rc::new(Filled { part, color }))
                .value_text(label.clone());
        }
        let pill = self.ui.add(parent, node);
        self.say(pill, label, style, level);
        self.targets.push((pill, target));
    }

    // ---- Rows, tiles, the feature --------------------------------------------------

    /// Rows of apps in as many columns as the window has, left to right.
    pub(super) fn grid(&mut self, parent: NodeId, ids: &[String], width: i32, name: &'static str) {
        let columns = self.columns() as i32;
        let cell = (width - (columns - 1) * COLUMN_GAP) / columns;
        let grid = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .named(name)
                .access_role(AccessRole::List),
        );
        for (n, line) in ids.chunks(columns as usize).enumerate() {
            let row = self.ui.add(grid, Node::row().spacing(COLUMN_GAP));
            for id in line {
                self.app_row(row, id, cell, n > 0);
            }
        }
    }

    pub(super) fn app_row(&mut self, parent: NodeId, id: &str, width: i32, line: bool) {
        let cell = self.ui.add(
            parent,
            Node::column()
                .width(Size::Fixed(width.max(1)))
                .access_role(AccessRole::ListItem),
        );
        self.ui.add(cell, if line { hairline() } else { space(1) });
        let row = self.ui.add(
            cell,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(APP_ROW - 1))
                .spacing(13)
                .align(Align::Center),
        );
        let head = self.ui.add(
            row,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(APP_ICON + 10))
                .spacing(13)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(Text::Client(self.name_of(id))),
        );
        self.targets
            .push((head, Target::Go(Page::App(id.to_owned()))));
        self.app_icon(head, id, APP_ICON);
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.say(names, self.name_of(id), NAME, TextLevel::Primary);
        // Why it failed, in the summary's place.
        let failed = self.failed.contains_key(id).then(|| self.happening(id));
        let line = match failed.flatten() {
            Some(why) => Some(ClientText::from(why.as_str())),
            None => self.listing(id).map(|l| l.summary.clone()),
        };
        if let Some(summary) = line {
            let room = width - APP_ICON - 13 - 13 - PILL.0;
            self.paragraph(names, &summary, SMALL, TextLevel::Secondary, room, 2, 1);
        }
        self.pill(row, id, Pill::Row);
    }

    /// Two apps on their own colours; `wide` is the wider one's place.
    pub(super) fn tiles(
        &mut self,
        parent: NodeId,
        ids: &[String],
        width: i32,
        height: i32,
        wide: usize,
    ) {
        let side = width >= 640 && ids.len() > 1;
        let pair = self.ui.add(
            parent,
            if side { Node::row() } else { Node::column() }.spacing(TILE_GAP),
        );
        for (i, id) in ids.iter().take(2).enumerate() {
            let w = if !side {
                width
            } else {
                let large = (width - TILE_GAP) * 694 / 1177;
                if i == wide {
                    large
                } else {
                    width - TILE_GAP - large
                }
            };
            self.tile(pair, id, w, height);
        }
    }

    fn tile(&mut self, parent: NodeId, id: &str, width: i32, height: i32) {
        const HEAD: i32 = 86;
        let pictured =
            self.online_shown() && self.listing(id).is_some_and(|l| !l.screenshots.is_empty());
        let shot = if width >= 600 {
            width * 600 / 694
        } else {
            width * 420 / 484
        };
        let height = if pictured { height } else { HEAD };
        let places = [((width - shot) / 2, 89, shot)];
        let block = self.brand_block(parent, id, (width, height), &places);
        let brand = self.brand(id);
        let head = self.ui.add(
            block,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 21, 0, 21))
                .spacing(13)
                .align(Align::Center),
        );
        self.app_icon(head, id, BIG);
        let names = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.say(names, self.name_of(id), NAME, TextLevel::Fixed(brand.ink));
        if let Some(summary) = self.listing(id).map(|l| l.summary.clone()) {
            self.say(names, summary, SMALL, TextLevel::Fixed(brand.soft));
        }
        self.pill(head, id, Pill::Tile(brand));
    }

    /// One app, large.
    pub(super) fn feature(&mut self, parent: NodeId, id: &str, width: i32) {
        let narrow = self.narrow();
        let height = if narrow { 300 } else { TILE };
        let left = if narrow { 34 } else { FEATURE_TEXT.0 };
        let text_width = FEATURE_TEXT.1.min(width - 2 * left);
        // The picture runs 34 past the right edge, and never under the text.
        let x = (width + 34 - FEATURE_SHOT.0).max(left + text_width + 34);
        let places = [(x, FEATURE_SHOT.1, FEATURE_SHOT.0)];
        let pictured = !narrow && x + 144 < width;
        let block = self.brand_block(
            parent,
            id,
            (width, height),
            if pictured { &places } else { &[] },
        );
        let brand = self.brand(id);
        let side = self.ui.add(
            block,
            Node::row()
                .height(Size::Flex(1))
                .padding(insets(0, 0, 0, left))
                .align(Align::Center),
        );
        let text = self
            .ui
            .add(side, Node::column().width(Size::Fixed(text_width)));
        self.app_icon(text, id, 72);
        self.ui.add(text, space(13));
        self.say(
            text,
            self.name_of(id),
            TextStyle::DISPLAY,
            TextLevel::Fixed(brand.ink),
        );
        if let Some(summary) = self.listing(id).map(|l| l.summary.clone()) {
            self.ui.add(text, space(3));
            let soft = TextLevel::Fixed(brand.soft);
            self.paragraph(text, &summary, TextStyle::BODY, soft, text_width, 2, 2);
        }
        self.ui.add(text, space(21));
        self.pill(text, id, Pill::Big(brand));
    }

    // ---- The toolbar and the sidebar -----------------------------------------------

    fn tool_button(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        name: &'static str,
        target: Target,
        enabled: bool,
        on: Option<bool>,
    ) {
        let mut node = Node::stack()
            .width(Size::Fixed(BUTTON))
            .height(Size::Fixed(BUTTON))
            .align(Align::Center)
            .radius(RADIUS)
            .fill(Paint::Overlay(if on == Some(true) {
                Overlay::Strong
            } else {
                Overlay::Pressed
            }))
            .pressable(name)
            .disabled(!enabled);
        if let Some(on) = on {
            node = node.checked(on);
        }
        let id = self.ui.add(parent, node);
        let level = if enabled {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        };
        self.glyph(id, symbol, GLYPH, level);
        self.targets.push((id, target));
    }

    /// The search field's left edge and width: in the window's middle while the buttons
    /// leave it there.
    pub(super) fn search_box(&self) -> (i32, i32) {
        let width = SEARCH_WIDTH.min(self.size.0 - TOOLS - 8 - 13).max(1);
        (((self.size.0 - width) / 2).max(TOOLS + 8), width)
    }

    pub(super) fn build_toolbar(&mut self, root: NodeId) {
        let bar = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(TOOLBAR))
                .padding(insets(0, 13, 0, 13))
                .spacing(8)
                .align(Align::Center),
        );
        let (shown, name) = (self.sidebar.shown(), self.sidebar.button_name());
        let (back, forward) = (!self.back.is_empty(), !self.forward.is_empty());
        self.tool_button(
            bar,
            Symbol::Sidebar,
            name,
            Target::Sidebar,
            true,
            Some(shown),
        );
        self.tool_button(bar, Symbol::Back, "Back", Target::Back, back, None);
        self.tool_button(
            bar,
            Symbol::Forward,
            "Forward",
            Target::Forward,
            forward,
            None,
        );
        let (x, width) = self.search_box();
        self.ui.add(
            bar,
            Node::row()
                .width(Size::Fixed(x - TOOLS - 8))
                .height(Size::Fixed(1)),
        );
        let icon = self.symbol(Symbol::Search);
        let field = self.ui.add(
            bar,
            Node::text_field("Search apps and games", Some(icon))
                .small()
                .width(Size::Fixed(width)),
        );
        self.search_field = Some(field);
        self.targets.push((field, Target::Search));
        if !self.search.is_empty() {
            let text = self.search.clone();
            self.ui.set_field_text(field, &text);
        }
    }

    /// The sidebar row of the page shown: the page it was reached from, for an app.
    pub(super) fn side_page(&self) -> Page {
        let row = |p: &Page| {
            matches!(
                p,
                Page::Discover | Page::Installed | Page::Updates | Page::Category(_)
            )
        };
        if row(&self.page) {
            return self.page.clone();
        }
        self.back
            .iter()
            .rev()
            .map(|v| &v.page)
            .find(|p| row(p))
            .cloned()
            .unwrap_or(Page::Discover)
    }

    fn side_row(
        &mut self,
        parent: NodeId,
        symbol: Symbol,
        label: &'static str,
        value: usize,
        page: Page,
    ) {
        let selected = self.side_page() == page;
        let mut row = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 10, 0, 10))
            .spacing(10)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(if value > 0 {
                format!("{label}, {value}").into()
            } else {
                Text::from(label)
            })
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
        self.glyph(id, symbol, GLYPH, level);
        self.ui.add(
            id,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(level)
                .width(Size::Flex(1)),
        );
        if value > 0 {
            self.say(id, value.to_string(), SMALL, TextLevel::Tertiary);
        }
        self.targets.push((id, Target::Go(page)));
    }

    pub(super) fn build_sidebar(&mut self, body: NodeId) {
        let side = self.ui.add(
            body,
            Node::column()
                .width(Size::Fixed(SIDEBAR))
                .height(Size::Flex(1))
                .padding(insets(13, 10, 13, 13))
                // Scrolls when the window is too short.
                .scrolls("software.sidebar")
                .named("Sections")
                .group(),
        );
        let (installed, updates) = (self.installed.len(), self.updates.len());
        self.side_row(side, Symbol::StarOutline, "Discover", 0, Page::Discover);
        self.side_row(side, Symbol::Apps, "Installed", installed, Page::Installed);
        self.side_row(side, Symbol::Download, "Updates", updates, Page::Updates);
        let head = self
            .ui
            .add(side, Node::row().padding(insets(16, 10, 6, 10)));
        self.say(head, "Categories", TextStyle::HEADER, TextLevel::Tertiary);
        for c in Category::ALL {
            self.side_row(side, category_symbol(c), c.title(), 0, Page::Category(c));
        }
        self.ui.add(side, Node::spacer());
        let foot = self
            .ui
            .add(side, Node::row().padding(insets(13, 10, 5, 10)));
        self.say(foot, "Apps come from Flathub", SMALL, TextLevel::Secondary);
    }

    /// The column a page's parts go in, inside paddings of 29 and 34 (17 when narrow).
    /// Its width comes back with it.
    pub(super) fn page_column(&mut self, content: NodeId) -> (NodeId, i32) {
        let width = self.column_width(if self.narrow() { 17 } else { 34 });
        let page = self.ui.add(
            content,
            Node::column()
                .width(Size::Fixed(width))
                .height(Size::Flex(1))
                .padding(insets(29, 0, 29, 0)),
        );
        (page, width)
    }

    /// The ids of the apps at these places of the catalogue.
    pub(super) fn ids(&self, places: impl IntoIterator<Item = usize>) -> Vec<String> {
        let apps = self.catalog.as_ref().map_or(&[][..], |c| c.apps());
        places
            .into_iter()
            .filter_map(|i| apps.get(i).map(|a| a.id.clone()))
            .collect()
    }

    /// Whether an app can stand on its own colour with a picture.
    pub(super) fn presentable(l: &Listing) -> bool {
        l.brand.iter().any(Option::is_some) && !l.screenshots.is_empty()
    }
}

fn category_symbol(c: Category) -> Symbol {
    match c {
        Category::Create => Symbol::Palette,
        Category::Work => Symbol::FileText,
        Category::Games => Symbol::Gamepad,
        Category::Develop => Symbol::Code,
        Category::Internet => Symbol::World,
        Category::AudioVideo => Symbol::Music,
        Category::Utilities => Symbol::Sliders,
    }
}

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

/// "3 November", with the year when it is not this one; local time.
pub(super) fn date(secs: u64, now: u64) -> Option<String> {
    let local = |s: u64| sash_ui::clock::local(i64::try_from(s).ok()?);
    let (then, now) = (local(secs)?, local(now)?);
    let month = MONTHS.get(then.month as usize)?;
    Some(if then.year == now.year {
        format!("{} {month}", then.day)
    } else {
        format!("{} {month} {}", then.day, then.year)
    })
}

/// Whole days from `secs` to `now` as the calendar counts them (0: today).
pub(super) fn days_ago(secs: u64, now: u64) -> Option<i64> {
    let day = |s: u64| {
        let l = sash_ui::clock::local(i64::try_from(s).ok()?)?;
        Some(crate::flatpak::day_number(l.year, l.month, l.day))
    };
    Some((day(now)? - day(secs)?).max(0))
}

/// The heading of a list by day: Today, Yesterday, Earlier this week, Earlier this
/// month, then the months.
pub(super) fn day_group(secs: u64, now: u64) -> String {
    let local = |s: u64| sash_ui::clock::local(i64::try_from(s).ok()?);
    let (Some(ago), Some(then), Some(today)) = (days_ago(secs, now), local(secs), local(now))
    else {
        return "Earlier".into();
    };
    let since_monday = i64::from((today.weekday + 6) % 7);
    let month = MONTHS
        .get(then.month as usize)
        .copied()
        .unwrap_or("Earlier");
    match ago {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        d if d <= since_monday => "Earlier this week".into(),
        _ if (then.year, then.month) == (today.year, today.month) => "Earlier this month".into(),
        _ if then.year == today.year => month.into(),
        _ => format!("{month} {}", then.year),
    }
}

/// "34 MB", "1.2 GB" (decimal units, as Flathub counts).
pub(super) fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000_000 => format!("{} kB", (b / 1e3).ceil() as u64),
        1_000_000..10_000_000 => format!("{:.1} MB", b / 1e6),
        10_000_000..999_500_000 => format!("{:.0} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

/// "about 20 seconds left".
pub(super) fn time_left(secs: f64) -> String {
    match secs {
        ..8.0 => "a few seconds left".into(),
        8.0..55.0 => format!(
            "about {} seconds left",
            ((secs / 10.0).ceil() * 10.0) as u32
        ),
        55.0..90.0 => "about a minute left".into(),
        _ => format!("about {} minutes left", (secs / 60.0).round() as u32),
    }
}

/// "412 ratings".
pub(super) fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}
