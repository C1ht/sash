// SPDX-License-Identifier: Apache-2.0

//! The Lock screen page (docs/lock-screen-customization-investigation.md; owner,
//! 2026-12-15): the presets as live previews (drawn by the lock screen's own code,
//! `sash_shell::lockscreen::preview`), Use, Customize, New and Delete (with Undo); and a
//! preset's editor: its picture (the desktop's, a found picture or one from the
//! gallery), "Also the desktop wallpaper", and its widgets in the row of 6 cells.
//! Every change is sent at once (`lock.preset`, `lock.preset.1` to `lock.preset.8`;
//! sash-wm checks them). Paths are the user's: never logged.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use sash_shell::lock_presets::{Kind, PRESETS, Preset, SIZES};
use sash_text::ClientText;
use sash_ui::{
    Align, Insets, Node, NodeId, Paint, PictureSource, Size, Text, TextStyle,
    icon::{IconLoader, Symbol, SymbolIcon},
    theme::{Overlay, TextLevel},
};

use super::{CARD_RADIUS, Decoded, Reaction, SettingsApp, THUMB, THUMBS, Target, hairline, space};

/// The settings, by slot (1 to 8 is index 0 to 7).
pub(super) const KEYS: [&str; PRESETS] = [
    "lock.preset.1",
    "lock.preset.2",
    "lock.preset.3",
    "lock.preset.4",
    "lock.preset.5",
    "lock.preset.6",
    "lock.preset.7",
    "lock.preset.8",
];

/// Presets a row of the list (PROPOSAL), and the editor's large preview's height.
const COLUMNS: usize = 4;
const PREVIEW_HEIGHT: i32 = 233;
/// A size chip's height (the buttons' 34).
const CHIP: i32 = 34;
/// The screen a preview stands for, in logical px: this tall, as wide as the picture's
/// shape makes it (the editor's wide preview stands for a wide screen).
const PREVIEW_LOGICAL_HEIGHT: u32 = 720;

/// A deleted preset, kept for Undo: its slot, its value, whether it was in use.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Deleted {
    slot: usize,
    value: String,
    in_use: bool,
}

/// The page's state (in SettingsApp).
#[derive(Default)]
pub(super) struct LockPage {
    /// The preset picked in the list (None: the one in use).
    pub selected: Option<usize>,
    /// The preset being customized, and the picture gallery's page (in place of the
    /// editor) while it is open.
    pub editing: Option<usize>,
    pub gallery: Option<usize>,
    pub deleted: Option<Deleted>,
    /// Previews by what they show (the preset's value, the desktop's picture, the
    /// appearance), kept while shown.
    previews: Vec<(String, Rc<LockPreview>)>,
    /// The time and date the previews show (tests; None: now).
    pub clock: Option<(String, String)>,
    /// The world clock's city being chosen (its index; the next one adds a city), the
    /// region shown (None: that city's own) and the page of its cities.
    pub city: Option<usize>,
    pub city_region: Option<String>,
    pub city_page: usize,
    /// The zones to choose from (tzdata's tables, read once; tests set them).
    pub zones: Option<Vec<String>>,
}

/// Cities a page of the chooser (4 a line, 6 lines; PROPOSAL).
const CITY_COLUMNS: usize = 4;
const CITY_LINES: usize = 6;
/// tzdata's lists of zones (root-owned), each read at most this big: zone.tab has a
/// zone per country (Copenhagen, Oslo), zone1970.tab the zones that differ since 1970.
const ZONE_TABLES: [&str; 2] = [
    "/usr/share/zoneinfo/zone.tab",
    "/usr/share/zoneinfo/zone1970.tab",
];
const ZONE_TABLE_MAX: u64 = 256 * 1024;

/// The zones in tzdata's tables (the third column), valid names only, sorted, with
/// UTC; at most 1024.
pub fn read_zones() -> Vec<String> {
    use std::io::Read;
    let mut text = String::new();
    for table in ZONE_TABLES {
        let mut one = String::new();
        if let Ok(file) = std::fs::File::open(table) {
            let _ = file.take(ZONE_TABLE_MAX).read_to_string(&mut one);
        }
        text.push_str(&one);
        text.push('\n');
    }
    zones_from_table(&text)
}

pub fn zones_from_table(text: &str) -> Vec<String> {
    let mut zones: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .filter(|z| sash_ui::zone::valid_name(z))
        .take(1024)
        .map(str::to_owned)
        .collect();
    zones.push("UTC".into());
    zones.sort();
    zones.dedup();
    zones
}

/// "Europe/Copenhagen" -> ("Europe", "Copenhagen"); "UTC" -> ("Other", "UTC").
fn split_zone(zone: &str) -> (&str, &str) {
    zone.split_once('/').unwrap_or(("Other", zone))
}

/// A city as shown: "Buenos Aires" from America/Argentina/Buenos_Aires, "UTC".
pub fn city_name(zone: &str) -> String {
    sash_ui::clock::city_of(zone).unwrap_or_else(|| zone.replace('_', " "))
}

/// The last size drawn and its pixels.
type Drawn = ((u32, u32), Option<Rc<Vec<u8>>>);

/// A preset's preview: the lock screen drawn at the picture's size (once per size).
pub struct LockPreview {
    loader: Rc<RefCell<IconLoader>>,
    preset: Preset,
    /// The picture under it: the preset's own, else the desktop's ("" for none).
    picture: String,
    mode: sash_theme::Mode,
    clock: Option<(String, String)>,
    /// The editor's: the 6 cells show (empty ones as plates).
    grid: bool,
    /// The picture decoded once, fitted inside LOCK_SOURCE (None inside: it did not
    /// load): a resize changes the preview's size on every step and never reads the
    /// file again.
    decoded: RefCell<Option<Option<Rc<Decoded>>>>,
    drawn: RefCell<Option<Drawn>>,
}

/// The longest side a preview's decoded picture is kept at: more than the editor's
/// preview is drawn at (780 wide, 1560 at scale 2).
const LOCK_SOURCE: u32 = 1600;

impl PictureSource for LockPreview {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return pixels.clone();
        }
        let size = (width.max(1), height.max(1));
        let paper = (!self.picture.is_empty())
            .then(|| {
                self.decoded
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        sash_ui::wallpaper::load_fitted(&PathBuf::from(&self.picture), LOCK_SOURCE)
                            .ok()
                            .map(Rc::new)
                    })
                    .clone()
            })
            .flatten()
            .and_then(|d| sash_ui::wallpaper::cover_pixels(&d.0, d.1, size));
        let theme = sash_theme::Theme::of(self.mode);
        let (from, to) = sash_shell::wallpaper::stand_in(theme);
        let wallpaper = match &paper {
            Some(p) => sash_shell::lockscreen::Wallpaper::Pixels(p, size),
            None => sash_shell::lockscreen::Wallpaper::StandIn(from, to),
        };
        let now = sash_ui::clock::now();
        let (time, date) = self.clock.clone().unwrap_or_else(|| {
            (
                now.map(|t| t.time()).unwrap_or_default(),
                now.map(|t| t.day_and_month()).unwrap_or_default(),
            )
        });
        let logical = (
            (u64::from(PREVIEW_LOGICAL_HEIGHT) * u64::from(size.0) / u64::from(size.1)) as u32,
            PREVIEW_LOGICAL_HEIGHT,
        );
        let pixels = Rc::new(sash_shell::lockscreen::preview(
            self.loader.clone(),
            &self.preset,
            self.grid,
            wallpaper,
            size,
            logical,
            (time, date),
        ));
        *self.drawn.borrow_mut() = Some(((width, height), Some(pixels.clone())));
        Some(pixels)
    }
}

/// "2 × 1"
fn size_name(size: u8) -> String {
    format!("{size} \u{d7} 1")
}

impl SettingsApp {
    /// The presets, by slot.
    pub(super) fn presets(&self) -> [Option<Preset>; PRESETS] {
        std::array::from_fn(|i| Preset::parse(self.value(KEYS[i])))
    }

    /// The preset in use (1 to 8), if it exists.
    pub(super) fn preset_in_use(&self) -> Option<usize> {
        let n: usize = self.value("lock.preset").parse().ok()?;
        (1..=PRESETS)
            .contains(&n)
            .then_some(n)
            .filter(|&n| Preset::parse(self.value(KEYS[n - 1])).is_some())
    }

    fn preview(&mut self, preset: &Preset, grid: bool) -> Rc<LockPreview> {
        let picture = if preset.wallpaper.is_empty() {
            self.value("wallpaper").to_owned()
        } else {
            preset.wallpaper.clone()
        };
        let mode = self.theme.tokens.mode;
        let key = format!("{}\0{picture}\0{mode:?}\0{grid}", preset.value());
        if let Some((_, p)) = self.lock.previews.iter().find(|(k, _)| *k == key) {
            return p.clone();
        }
        let p = Rc::new(LockPreview {
            loader: self.loader.clone(),
            preset: preset.clone(),
            picture,
            mode,
            clock: self.lock.clock.clone(),
            grid,
            decoded: RefCell::new(None),
            drawn: RefCell::new(None),
        });
        self.lock.previews.push((key, p.clone()));
        // Kept: what the page shows (8 presets and the editor's) and a few more.
        let excess = self.lock.previews.len().saturating_sub(2 * PRESETS + 2);
        self.lock.previews.drain(..excess);
        p
    }

    pub(super) fn lock_page(&mut self, column: NodeId) {
        if let Some(slot) = self.lock.editing {
            if let Some(which) = self.lock.city {
                self.city_chooser(column, slot, which);
            } else if let Some(page) = self.lock.gallery {
                self.build_gallery(column, page, Some(slot));
            } else {
                self.lock_editor(column, slot);
            }
            return;
        }
        let presets = self.presets();
        let in_use = self.preset_in_use();
        let selected = self
            .lock
            .selected
            .filter(|&s| presets[s - 1].is_some())
            .or(in_use)
            .or_else(|| presets.iter().position(Option::is_some).map(|i| i + 1));
        let count = presets.iter().flatten().count();
        self.section(
            column,
            "Presets",
            Some(format!("{count} of {PRESETS}").into()),
        );
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(13)
                .width(Size::Flex(1))
                .group()
                .named("Presets"),
        );
        let mut tiles: Vec<Option<(usize, Preset)>> = presets
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.clone().map(|p| Some((i + 1, p))))
            .collect();
        tiles.push(None);
        for chunk in tiles.chunks(COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(13 - 8).width(Size::Flex(1)));
            for tile in chunk {
                let cell = self
                    .ui
                    .add(row, Node::column().spacing(4).width(Size::Flex(1)));
                match tile {
                    Some((slot, preset)) => {
                        let picked = Some(*slot) == selected;
                        let name = format!("Preset {slot}");
                        let mut outer = Node::stack()
                            .width(Size::Flex(1))
                            .height(Size::Fixed(THUMB + 8))
                            .padding(Insets::all(4))
                            .radius(CARD_RADIUS + 4.0)
                            .pressable(name.clone())
                            .checked(picked);
                        if picked {
                            outer = outer.ring(Paint::Accent, 2.0);
                        }
                        let id = self.ui.add(cell, outer);
                        let preview = self.preview(preset, false);
                        let mut picture = Node::stack()
                            .width(Size::Flex(1))
                            .height(Size::Fixed(THUMB))
                            .radius(CARD_RADIUS)
                            .picture(preview);
                        if !picked {
                            picture = picture.ring(Paint::Hairline, 1.0);
                        }
                        self.ui.add(id, picture);
                        self.targets.push((id, Target::LockPick(*slot)));
                        let label = if Some(*slot) == in_use {
                            format!("{name}, in use")
                        } else {
                            name
                        };
                        self.ui.add(
                            cell,
                            Node::label(label)
                                .level(TextLevel::Secondary)
                                .text_style(TextStyle::SMALL)
                                .width(Size::Flex(1)),
                        );
                    }
                    None => self.new_tile(cell, count < PRESETS),
                }
            }
            for _ in chunk.len()..COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        // What can be done with the picked one.
        self.ui.add(column, space(13));
        let actions = self.ui.add(
            column,
            Node::row()
                .spacing(8)
                .align(Align::Center)
                .width(Size::Flex(1)),
        );
        if let Some(slot) = selected {
            let using = self
                .ui
                .add(actions, Node::button("Use").disabled(in_use == Some(slot)));
            self.targets.push((using, Target::LockUse(slot)));
            let customize = self.ui.add(actions, Node::button("Customize"));
            self.targets
                .push((customize, Target::LockCustomize(Some(slot))));
            let delete = self.ui.add(
                actions,
                Node::button("Delete")
                    .with_icon(SymbolIcon::new(self.loader.clone(), Symbol::Trash))
                    .disabled(count < 2),
            );
            self.targets.push((delete, Target::LockDelete(slot)));
        }
        if let Some(d) = &self.lock.deleted {
            let slot = d.slot;
            self.ui.add(actions, Node::row().width(Size::Flex(1)));
            self.ui.add(
                actions,
                Node::label(format!("Preset {slot} deleted")).level(TextLevel::Secondary),
            );
            let undo = self.ui.add(actions, Node::button("Undo"));
            self.targets.push((undo, Target::LockUndo));
        }
        self.ui.add(column, space(13));
        self.ui.add(
            column,
            Node::label(
                "The lock screen shows the preset in use. Only the music widget takes clicks while locked.",
            )
            .level(TextLevel::Secondary)
            .width(Size::Flex(1)),
        );
    }

    /// The New tile (like the wallpaper row's Add tile).
    fn new_tile(&mut self, cell: NodeId, room: bool) {
        let add = self.ui.add(
            cell,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable("New preset")
                .disabled(!room),
        );
        let face = self.ui.add(
            add,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .align(Align::Center)
                .radius(CARD_RADIUS)
                .fill(Paint::Overlay(Overlay::Hover))
                .ring(Paint::Hairline, 1.0),
        );
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.ui.add(
            face,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(super::SEARCH_GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui.add(face, space(4));
        self.ui
            .add(face, Node::label("New").level(TextLevel::Secondary));
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.targets.push((add, Target::LockNew));
    }

    /// The editor: the preview, the picture, the widgets.
    fn lock_editor(&mut self, column: NodeId, slot: usize) {
        let preset = self.presets()[slot - 1]
            .clone()
            .unwrap_or_else(Preset::empty);
        let top = self.ui.add(
            column,
            Node::row()
                .spacing(13)
                .align(Align::Center)
                .width(Size::Flex(1)),
        );
        let back = self.ui.add(
            top,
            Node::button("Back")
                .with_icon(SymbolIcon::new(self.loader.clone(), Symbol::ChevronLeft)),
        );
        self.targets.push((back, Target::LockCustomize(None)));
        self.ui.add(
            top,
            Node::label(format!("Customize preset {slot}")).text_style(TextStyle::TITLE),
        );
        self.ui.add(column, space(21));
        let preview = self.preview(&preset, true);
        self.ui.add(
            column,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(PREVIEW_HEIGHT))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .picture(preview)
                .named(format!("Preview of preset {slot}")),
        );
        // The picture: the desktop's, the found ones, Add (the gallery).
        let chosen = preset.wallpaper.clone();
        let note: Text = if chosen.is_empty() {
            "The desktop's".into()
        } else {
            match self.wallpapers.iter().find(|w| w.path == chosen) {
                Some(w) => w.name.clone().into(),
                None => std::path::Path::new(&chosen)
                    .file_name()
                    .map(|n| ClientText::new(n.to_string_lossy().as_bytes()).into())
                    .unwrap_or_else(|| "A picture".into()),
            }
        };
        self.section(column, "Wallpaper", Some(note));
        let row = self.ui.add(
            column,
            Node::row()
                .spacing(13 - 8)
                .width(Size::Flex(1))
                .group()
                .named("Lock screen wallpaper"),
        );
        let desktop = self.value("wallpaper").to_owned();
        let mut pictures: Vec<(String, Text)> = vec![(String::new(), "The desktop's".into())];
        let mut found: Vec<(String, ClientText)> = self
            .wallpapers
            .iter()
            .filter(|w| w.path == chosen)
            .chain(self.wallpapers.iter().filter(|w| w.path != chosen))
            .take(THUMBS)
            .map(|w| (w.path.clone(), w.name.clone()))
            .collect();
        if !chosen.is_empty() && !self.wallpapers.iter().any(|w| w.path == chosen) {
            let name = std::path::Path::new(&chosen)
                .file_name()
                .map(|n| ClientText::new(n.to_string_lossy().as_bytes()))
                .unwrap_or_else(|| ClientText::new(b""));
            found.insert(0, (chosen.clone(), name));
            found.truncate(THUMBS);
        }
        pictures.extend(found.into_iter().map(|(p, n)| (p, n.into())));
        let shown = pictures.len() - 1;
        for (path, name) in pictures {
            let selected = path == chosen;
            let thumb = self.thumb(if path.is_empty() {
                desktop.clone()
            } else {
                path.clone()
            });
            let mut outer = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable(name)
                .checked(selected);
            if selected {
                outer = outer.ring(Paint::Accent, 2.0);
            }
            let id = self.ui.add(row, outer);
            let mut picture = Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .radius(CARD_RADIUS)
                .picture(thumb);
            if !selected {
                picture = picture.ring(Paint::Hairline, 1.0);
            }
            self.ui.add(id, picture);
            self.targets.push((id, Target::LockWallpaper(slot, path)));
        }
        let add = self.ui.add(
            row,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB + 8))
                .padding(Insets::all(4))
                .radius(CARD_RADIUS + 4.0)
                .pressable("Add wallpaper"),
        );
        let face = self.ui.add(
            add,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(THUMB))
                .align(Align::Center)
                .radius(CARD_RADIUS)
                .fill(Paint::Overlay(Overlay::Hover))
                .ring(Paint::Hairline, 1.0),
        );
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.ui.add(
            face,
            Node::icon(self.symbol(Symbol::Plus))
                .icon_size(super::SEARCH_GLYPH)
                .level(TextLevel::Secondary),
        );
        self.ui.add(face, space(4));
        self.ui
            .add(face, Node::label("Add").level(TextLevel::Secondary));
        self.ui.add(face, Node::row().height(Size::Flex(1)));
        self.targets.push((add, Target::LockGallery(Some(0))));
        for _ in shown..THUMBS {
            self.ui
                .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
        }
        self.ui.add(column, space(13));
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Also the desktop wallpaper",
            Some("Using this preset sets the desktop's picture too"),
        );
        let toggle = self.ui.add(
            row,
            Node::toggle(preset.desktop && !chosen.is_empty())
                .named("Also the desktop wallpaper")
                .disabled(chosen.is_empty()),
        );
        self.targets.push((toggle, Target::LockDesktop(slot)));
        // The widgets, left to right, then what can be added.
        let used: u8 = preset.widgets.iter().map(|w| w.size).sum();
        self.section(
            column,
            "Widgets",
            Some(format!("{used} of 6 cells used").into()),
        );
        let group = self.group(column);
        if preset.widgets.is_empty() {
            let row = self.ui.add(group, self.row_node());
            self.ui.add(
                row,
                Node::label("No widgets. Add one below.")
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        for (i, w) in preset.widgets.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let place = if w.size == 1 {
                format!("Cell {}", w.cell + 1)
            } else {
                format!("Cells {} to {}", w.cell + 1, w.cell + w.size)
            };
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            self.ui.add(
                text,
                Node::label(w.kind.label()).text_style(TextStyle::LABEL),
            );
            self.ui
                .add(text, Node::label(place).level(TextLevel::Secondary));
            let sizes = self.ui.add(
                row,
                Node::row()
                    .spacing(4)
                    .align(Align::Center)
                    .group()
                    .named(format!("{} size", w.kind.label())),
            );
            for size in SIZES {
                let mut p = preset.clone();
                let fits = p.resize(i, size);
                let chosen = size == w.size;
                let id = self.chip(
                    sizes,
                    size_name(size),
                    format!("{} {}", w.kind.label(), size_name(size)),
                    chosen,
                    !fits && !chosen,
                    None,
                );
                self.targets.push((id, Target::LockSize(slot, i, size)));
            }
            let moves = self.ui.add(
                row,
                Node::row()
                    .spacing(4)
                    .align(Align::Center)
                    .group()
                    .named(format!("Move {}", w.kind.label())),
            );
            for (by, name, symbol) in [
                (-1i8, "Move left", Symbol::ChevronLeft),
                (1, "Move right", Symbol::ChevronRight),
            ] {
                let mut p = preset.clone();
                let can = p.shift(i, by);
                let id = self.ui.add(
                    moves,
                    Node::icon_button(SymbolIcon::new(self.loader.clone(), symbol), name)
                        .small()
                        .disabled(!can),
                );
                self.targets.push((id, Target::LockMove(slot, i, by)));
            }
            let remove = self.ui.add(
                row,
                Node::button("Remove")
                    .small()
                    .named(format!("Remove {}", w.kind.label())),
            );
            self.targets.push((remove, Target::LockRemove(slot, i)));
        }
        if preset.widgets.iter().any(|w| w.kind == Kind::WorldClock) {
            self.clock_cities(column, slot, &preset);
        }
        self.section(column, "Add a widget", None);
        let group = self.group(column);
        for (k, kind) in Kind::ALL.into_iter().enumerate() {
            if k > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let detail = match kind {
                Kind::Music => "What plays now, with previous, play and next",
                Kind::Calendar => "Today; wider, this month and the next",
                Kind::WorldClock => "The time in other cities, one a cell",
            };
            self.text_pair(row, kind.label(), Some(detail));
            let can = preset.can_add(kind);
            let add = self.ui.add(
                row,
                Node::button("Add")
                    .small()
                    .named(format!("Add {}", kind.label()))
                    .disabled(!can),
            );
            self.targets.push((add, Target::LockAdd(slot, k)));
        }
    }

    /// A chip: chosen shows the accent ring and a check, not colour alone.
    fn chip(
        &mut self,
        parent: NodeId,
        text: String,
        name: String,
        chosen: bool,
        disabled: bool,
        width: Option<Size>,
    ) -> NodeId {
        let mut chip = Node::row()
            .height(Size::Fixed(CHIP))
            .padding(Insets {
                top: 0,
                right: 10,
                bottom: 0,
                left: 10,
            })
            .spacing(4)
            .align(Align::Center)
            .radius(CHIP as f32 * 0.236)
            .pressable(name)
            .checked(chosen)
            .disabled(disabled);
        if let Some(width) = width {
            chip = chip.width(width);
        }
        chip = if chosen {
            chip.ring(Paint::Accent, 2.0)
        } else {
            chip.ring(Paint::Hairline, 1.0)
        };
        let id = self.ui.add(parent, chip);
        if chosen {
            self.ui.add(
                id,
                Node::icon(self.symbol(Symbol::Check)).icon_size(super::GLYPH),
            );
        }
        self.ui.add(id, Node::label(text).width(Size::Flex(1)));
        id
    }

    /// The world clock's cities: a row each (Change, Remove), then Add a city.
    fn clock_cities(&mut self, column: NodeId, slot: usize, preset: &Preset) {
        let shown = preset
            .widgets
            .iter()
            .find(|w| w.kind == Kind::WorldClock)
            .map_or(1, |w| w.size);
        self.section(
            column,
            "World clock cities",
            Some(
                format!(
                    "{} x 1 shows the first {}",
                    shown,
                    if shown == 1 {
                        "city".to_owned()
                    } else {
                        format!("{shown}")
                    }
                )
                .into(),
            ),
        );
        let group = self.group(column);
        let cities: Vec<String> = if preset.cities.is_empty() {
            sash_shell::lock_presets::DEFAULT_CITIES
                .iter()
                .map(|&c| c.to_owned())
                .collect()
        } else {
            preset.cities.clone()
        };
        for (i, zone) in cities.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            let name = city_name(zone);
            self.ui
                .add(text, Node::label(name.clone()).text_style(TextStyle::LABEL));
            self.ui.add(
                text,
                Node::label(zone.replace('_', " ").replace('/', " / ")).level(TextLevel::Secondary),
            );
            let change = self.ui.add(
                row,
                Node::button("Change")
                    .small()
                    .named(format!("Change {name}")),
            );
            self.targets.push((change, Target::LockCity(Some(i))));
            let remove = self.ui.add(
                row,
                Node::button("Remove")
                    .small()
                    .named(format!("Remove {name}"))
                    .disabled(cities.len() < 2),
            );
            self.targets.push((remove, Target::LockRemoveCity(slot, i)));
        }
        if cities.len() < sash_shell::lock_presets::CITIES {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Add a city", None);
            let add = self
                .ui
                .add(row, Node::button("Add").small().named("Add a city"));
            self.targets
                .push((add, Target::LockCity(Some(cities.len()))));
        }
    }

    /// Choosing a city: Back, the regions, the region's cities a page at a time.
    fn city_chooser(&mut self, column: NodeId, slot: usize, which: usize) {
        if self.lock.zones.is_none() {
            self.lock.zones = Some(read_zones());
        }
        let zones = self.lock.zones.clone().unwrap_or_default();
        let preset = self.presets()[slot - 1]
            .clone()
            .unwrap_or_else(Preset::empty);
        let shown_cities: Vec<String> = if preset.cities.is_empty() {
            sash_shell::lock_presets::DEFAULT_CITIES
                .iter()
                .map(|&c| c.to_owned())
                .collect()
        } else {
            preset.cities.clone()
        };
        let current = shown_cities.get(which).cloned();
        let top = self.ui.add(
            column,
            Node::row()
                .spacing(13)
                .align(Align::Center)
                .width(Size::Flex(1)),
        );
        let back = self.ui.add(
            top,
            Node::button("Back")
                .with_icon(SymbolIcon::new(self.loader.clone(), Symbol::ChevronLeft)),
        );
        self.targets.push((back, Target::LockCity(None)));
        self.ui.add(
            top,
            Node::label("Choose a city").text_style(TextStyle::TITLE),
        );
        let mut regions: Vec<&str> = Vec::new();
        for z in &zones {
            let (region, _) = split_zone(z);
            if !regions.contains(&region) {
                regions.push(region);
            }
        }
        let region = self
            .lock
            .city_region
            .clone()
            .or_else(|| current.as_deref().map(|c| split_zone(c).0.to_owned()))
            .filter(|r| regions.contains(&r.as_str()))
            .or_else(|| regions.first().map(|r| (*r).to_owned()))
            .unwrap_or_default();
        self.section(column, "Region", None);
        let chips = self.ui.add(
            column,
            Node::column()
                .spacing(4)
                .width(Size::Flex(1))
                .group()
                .named("Region"),
        );
        for line in regions.chunks(6) {
            let row = self
                .ui
                .add(chips, Node::row().spacing(4).width(Size::Flex(1)));
            for r in line {
                let chosen = *r == region;
                let id = self.chip(
                    row,
                    r.replace('_', " "),
                    format!("Region {}", r.replace('_', " ")),
                    chosen,
                    false,
                    None,
                );
                self.targets
                    .push((id, Target::LockCityRegion((*r).to_owned())));
            }
        }
        let cities: Vec<&String> = zones.iter().filter(|z| split_zone(z).0 == region).collect();
        let per_page = CITY_COLUMNS * CITY_LINES;
        let pages = cities.len().div_ceil(per_page).max(1);
        let page = self.lock.city_page.min(pages - 1);
        self.section(column, "City", Some(Text::from(region.replace('_', " "))));
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(4)
                .width(Size::Flex(1))
                .group()
                .named("Cities"),
        );
        let shown: Vec<&String> = cities
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .collect();
        for line in shown.chunks(CITY_COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(4).width(Size::Flex(1)));
            for zone in line {
                let place = split_zone(zone).1.replace('_', " ").replace('/', " / ");
                let chosen = current.as_deref() == Some(zone.as_str());
                // A city the clock already shows cannot be chosen twice.
                let taken = !chosen && shown_cities.contains(*zone);
                let id = self.chip(
                    row,
                    place.clone(),
                    place,
                    chosen,
                    taken,
                    Some(Size::Flex(1)),
                );
                self.targets
                    .push((id, Target::LockSetCity(slot, which, (*zone).clone())));
            }
            for _ in line.len()..CITY_COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        if pages > 1 {
            self.ui.add(column, space(13));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self.ui.add(
                nav,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous cities"),
            );
            self.targets
                .push((previous, Target::LockCityPage(page.saturating_sub(1))));
            let next = self.ui.add(
                nav,
                Node::button("More")
                    .disabled(page + 1 == pages)
                    .named("More cities"),
            );
            self.targets
                .push((next, Target::LockCityPage((page + 1).min(pages - 1))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }

    /// Sends a preset (and the desktop's picture when the preset in use asks for it).
    fn save_preset(&mut self, slot: usize, preset: &Preset, out: &mut Reaction) {
        self.set(KEYS[slot - 1], preset.value(), out);
        if self.preset_in_use() == Some(slot) {
            self.follow_desktop(preset, out);
        }
    }

    /// "Also the desktop wallpaper": the desktop takes the preset's picture.
    fn follow_desktop(&mut self, preset: &Preset, out: &mut Reaction) {
        if preset.desktop
            && !preset.wallpaper.is_empty()
            && self.value("wallpaper") != preset.wallpaper
        {
            self.set("wallpaper", preset.wallpaper.clone(), out);
        }
    }

    /// Acts on one of the page's targets; whether the page is made again.
    pub(super) fn lock_target(&mut self, target: Target, out: &mut Reaction) -> bool {
        let presets = self.presets();
        let edit =
            |s: &mut Self, slot: usize, out: &mut Reaction, f: &dyn Fn(&mut Preset) -> bool| {
                let mut p = s.presets()[slot - 1].clone().unwrap_or_else(Preset::empty);
                if f(&mut p) {
                    s.save_preset(slot, &p, out);
                }
            };
        match target {
            Target::LockPick(slot) => self.lock.selected = Some(slot),
            Target::LockUse(slot) => {
                self.set("lock.preset", slot.to_string(), out);
                if let Some(p) = &presets[slot - 1] {
                    let p = p.clone();
                    self.follow_desktop(&p, out);
                }
            }
            Target::LockCustomize(slot) => {
                self.lock.editing = slot;
                self.lock.gallery = None;
                self.lock.city = None;
                if slot.is_some() {
                    self.lock.selected = slot;
                }
            }
            Target::LockNew => {
                if let Some(i) = presets.iter().position(Option::is_none) {
                    let slot = i + 1;
                    self.set(KEYS[i], Preset::empty().value(), out);
                    self.lock.selected = Some(slot);
                    self.lock.editing = Some(slot);
                    self.lock.deleted = None;
                }
            }
            Target::LockDelete(slot) => {
                if presets.iter().flatten().count() < 2 {
                    return false;
                }
                let in_use = self.preset_in_use() == Some(slot);
                self.lock.deleted = Some(Deleted {
                    slot,
                    value: self.value(KEYS[slot - 1]).to_owned(),
                    in_use,
                });
                self.set(KEYS[slot - 1], String::new(), out);
                if in_use
                    && let Some(other) =
                        (1..=PRESETS).find(|&s| s != slot && presets[s - 1].is_some())
                {
                    self.set("lock.preset", other.to_string(), out);
                }
                self.lock.selected = None;
            }
            Target::LockUndo => {
                if let Some(d) = self.lock.deleted.take()
                    && self.value(KEYS[d.slot - 1]).is_empty()
                {
                    self.set(KEYS[d.slot - 1], d.value, out);
                    if d.in_use {
                        self.set("lock.preset", d.slot.to_string(), out);
                    }
                    self.lock.selected = Some(d.slot);
                }
            }
            Target::LockGallery(page) => {
                use super::FocusAfter;
                self.focus_after = Some(match (self.lock.gallery, page) {
                    (None, _) => FocusAfter::FirstPicture,
                    (Some(_), None) => FocusAfter::Add,
                    (Some(old), Some(new)) if new < old => FocusAfter::Previous,
                    (Some(_), Some(_)) => FocusAfter::Next,
                });
                self.lock.gallery = page;
            }
            Target::LockWallpaper(slot, path) => {
                edit(self, slot, out, &|p| {
                    p.wallpaper = path.clone();
                    true
                });
                self.lock.gallery = None;
            }
            Target::LockDesktop(slot) => edit(self, slot, out, &|p| {
                p.desktop = !p.desktop;
                true
            }),
            Target::LockAdd(slot, k) => {
                let kind = Kind::ALL[k];
                edit(self, slot, out, &|p| {
                    [2, 1, 3].into_iter().any(|size| p.add(kind, size))
                })
            }
            Target::LockSize(slot, i, size) => edit(self, slot, out, &|p| p.resize(i, size)),
            Target::LockMove(slot, i, by) => edit(self, slot, out, &|p| p.shift(i, by)),
            Target::LockRemove(slot, i) => edit(self, slot, out, &|p| p.remove(i)),
            Target::LockCity(which) => {
                self.lock.city = which;
                self.lock.city_region = None;
                self.lock.city_page = 0;
            }
            Target::LockCityRegion(region) => {
                self.lock.city_region = Some(region);
                self.lock.city_page = 0;
            }
            Target::LockCityPage(page) => {
                use super::FocusAfter;
                self.focus_after = Some(if page < self.lock.city_page {
                    FocusAfter::Previous
                } else {
                    FocusAfter::Next
                });
                self.lock.city_page = page;
            }
            Target::LockSetCity(slot, which, zone) => {
                edit(self, slot, out, &|p| {
                    if p.cities.is_empty() {
                        p.cities = sash_shell::lock_presets::DEFAULT_CITIES
                            .iter()
                            .map(|&c| c.to_owned())
                            .collect();
                    }
                    if p.cities.contains(&zone) {
                        return false;
                    }
                    if which < p.cities.len() {
                        p.cities[which] = zone.clone();
                    } else if p.cities.len() < sash_shell::lock_presets::CITIES {
                        p.cities.push(zone.clone());
                    } else {
                        return false;
                    }
                    true
                });
                self.lock.city = None;
            }
            Target::LockRemoveCity(slot, i) => edit(self, slot, out, &|p| {
                if p.cities.is_empty() {
                    p.cities = sash_shell::lock_presets::DEFAULT_CITIES
                        .iter()
                        .map(|&c| c.to_owned())
                        .collect();
                }
                p.cities.len() > 1 && i < p.cities.len() && {
                    p.cities.remove(i);
                    true
                }
            }),
            _ => return false,
        }
        true
    }

    /// The page was left: Undo is no longer offered, the editor closes.
    pub(super) fn leave_lock_page(&mut self) {
        self.lock.deleted = None;
        self.lock.editing = None;
        self.lock.gallery = None;
        self.lock.city = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tzdata's table: comments skipped, the third column, bad names dropped, UTC added,
    /// sorted; the system's own when it is there.
    #[test]
    fn the_zone_table() {
        let table = "# comment\nAD\t+4230+00131\tEurope/Andorra\nAR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\nXX\t+0\t../etc/passwd\nshort line\n";
        assert_eq!(
            zones_from_table(table),
            ["America/Argentina/Buenos_Aires", "Europe/Andorra", "UTC"]
        );
        assert_eq!(city_name("America/Argentina/Buenos_Aires"), "Buenos Aires");
        assert_eq!(split_zone("UTC"), ("Other", "UTC"));
        if std::path::Path::new(ZONE_TABLES[0]).exists() {
            let zones = read_zones();
            assert!(zones.len() > 200, "{}", zones.len());
            for z in [
                "Europe/Copenhagen",
                "Europe/Berlin",
                "America/Argentina/Salta",
            ] {
                assert!(zones.iter().any(|x| x == z), "{z}");
            }
        }
    }
}
