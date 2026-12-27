// SPDX-License-Identifier: Apache-2.0

//! The Lock screen page (the owner's mockups 46 and 47, 2026-12-16; presets from
//! docs/lock-screen-customization-investigation.md): a live preview on top (drawn by
//! the lock screen's own code, `sash_shell::lockscreen`), the presets (pick, use, new,
//! delete with Undo), then the picture (its source, a colour, a folder or a picture of
//! its own, the blur), the clock (its place, the date) and what shows while locked
//! (notifications, the widgets row that opens the widget editor, `editor.rs`). Every
//! change is sent at once (`lock.preset`, `lock.preset.1` to `lock.preset.8`; sash-wm
//! checks them) and shows in the preview. Paths and names are the user's: never logged.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use sash_shell::lock_presets::{
    BLUR_STOPS, ClockPlace, Kind, Notices, PRESETS, Place, Preset, Source, Span, Swatch,
};
use sash_text::ClientText;
use sash_ui::{
    Align, Node, NodeId, Paint, PictureSource, Size, Text,
    controls::{self, MenuItem, Push, Tone},
    icon::{IconLoader, Symbol},
    theme::TextLevel,
};

mod cities;
mod editor;

#[allow(unused_imports)]
use super::*;
use super::{CARD_RADIUS, Decoded, Reaction, SettingsApp, Target, space};

/// The widgets' editor is wider than a page of rows (mockup 47).
pub(super) const EDITOR: i32 = 780;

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

/// The screen the previews stand for, in logical px: the mockups' 5120 x 1440 (the
/// band of the places fits it with the clock in any place). The page's preview is as
/// tall as its width makes this shape (mockups 46 and 47: 780 x 219).
const SCREEN: (u32, u32) = (5120, 1440);
/// The decoded picture's longest side: more than the band view is drawn at (the
/// screen at 0.445, 2280 px at scale 1).
const LOCK_SOURCE: u32 = 2400;

/// The dropdowns' menus (`SettingsApp::open`).
const PICTURE_MENU: &str = "lock.picture";
const FOLDER_MENU: &str = "lock.folder";
const NOTICES_MENU: &str = "lock.notifications";
const PRESETS_MENU: &str = "lock.presets";
/// Folders offered at most (the gallery's pictures' folders).
const FOLDERS: usize = 12;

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
    /// The preset the page shows and edits (None: the one in use).
    pub selected: Option<usize>,
    /// The widget editor of this preset is open (mockup 47).
    pub editing: Option<usize>,
    /// The picture gallery's page, in place of the page while it is open.
    pub gallery: Option<usize>,
    pub deleted: Option<Deleted>,
    /// Previews by what they show (the preset's value, the picture, the appearance,
    /// the shape), kept while shown.
    previews: Vec<(String, Rc<LockPreview>)>,
    /// The page's preview and the blur slider with its value (changed in place while
    /// the slider moves).
    preview_node: Option<(NodeId, Rc<LockPreview>)>,
    blur: Option<(NodeId, NodeId)>,
    /// The time and date the previews show (tests; None: now).
    pub clock: Option<(String, String)>,
    /// The last picture of its own chosen (offered again in Use after another choice).
    last_own: Option<String>,
    /// A folder and its first picture (the preview's), read once.
    folder_first: Option<(String, Option<String>)>,
    /// The world clock's cities page, the city being chosen (its index; the next one
    /// adds a city), the region shown (None: that city's own) and the page of cities.
    pub cities: bool,
    pub city: Option<usize>,
    pub city_region: Option<String>,
    pub city_page: usize,
    /// The zones to choose from (tzdata's tables, read once; tests set them).
    pub zones: Option<Vec<String>>,
    /// The widget editor (editor.rs).
    pub(super) band: editor::BandState,
}

/// The last size drawn and its pixels.
type Drawn = ((u32, u32), Option<Rc<Vec<u8>>>);

/// What a preview draws: the whole screen, or the editor's zoomed band of the places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Screen,
    Band,
}

/// A preset's preview: the lock screen drawn at the node's size (once per size).
pub struct LockPreview {
    loader: Rc<RefCell<IconLoader>>,
    preset: RefCell<Preset>,
    /// The picture under it ("" for none: the stand-in, or a plain colour).
    picture: String,
    mode: sash_theme::Mode,
    clock: Option<(String, String)>,
    shape: Shape,
    /// The picture decoded once, fitted inside LOCK_SOURCE (None inside: it did not
    /// load): a resize never reads the file again.
    decoded: RefCell<Option<Option<Rc<Decoded>>>>,
    drawn: RefCell<Option<Drawn>>,
}

impl LockPreview {
    /// The preset changed in place (the blur slider): drawn again at the next draw.
    fn set_preset(&self, preset: Preset) {
        *self.preset.borrow_mut() = preset;
        *self.drawn.borrow_mut() = None;
    }

    /// The picture covering `size` (None: none, or it did not load).
    fn paper(&self, size: (u32, u32)) -> Option<Vec<u8>> {
        if self.picture.is_empty() {
            return None;
        }
        self.decoded
            .borrow_mut()
            .get_or_insert_with(|| {
                sash_ui::wallpaper::load_fitted(&PathBuf::from(&self.picture), LOCK_SOURCE)
                    .ok()
                    .map(Rc::new)
            })
            .clone()
            .and_then(|d| sash_ui::wallpaper::cover_pixels(&d.0, d.1, size))
    }

    fn time(&self) -> (String, String) {
        let now = sash_ui::clock::now();
        self.clock.clone().unwrap_or_else(|| {
            (
                now.map(|t| t.time()).unwrap_or_default(),
                now.map(|t| t.day_and_month()).unwrap_or_default(),
            )
        })
    }

    /// The whole screen at `size`: a screen SCREEN.1 high, as wide as `size`'s shape.
    fn screen(&self, size: (u32, u32)) -> Vec<u8> {
        let paper = self.paper(size);
        let theme = sash_theme::Theme::of(self.mode);
        let (from, to) = sash_shell::wallpaper::stand_in(theme);
        let wallpaper = match &paper {
            Some(p) => sash_shell::lockscreen::Wallpaper::Pixels(p, size),
            None => sash_shell::lockscreen::Wallpaper::StandIn(from, to),
        };
        let logical = (
            (u64::from(SCREEN.1) * u64::from(size.0) / u64::from(size.1)) as u32,
            SCREEN.1,
        );
        sash_shell::lockscreen::preview_with(
            self.loader.clone(),
            &self.preset.borrow(),
            sash_shell::lockscreen::Editor::None,
            wallpaper,
            size,
            logical,
            self.time(),
        )
    }

    /// The band of the places, zoomed (mockup 47): the screen drawn with the editor's
    /// plates at the scale that makes the crop `size`, then cut out around the band.
    fn band(&self, size: (u32, u32)) -> Vec<u8> {
        let s = f64::from(size.0) / f64::from(editor::CROP.0);
        let screen = (
            (f64::from(SCREEN.0) * s).round().max(1.0) as u32,
            (f64::from(SCREEN.1) * s).round().max(1.0) as u32,
        );
        let paper = self.paper(screen);
        let theme = sash_theme::Theme::of(self.mode);
        let (from, to) = sash_shell::wallpaper::stand_in(theme);
        let wallpaper = match &paper {
            Some(p) => sash_shell::lockscreen::Wallpaper::Pixels(p, screen),
            None => sash_shell::lockscreen::Wallpaper::StandIn(from, to),
        };
        let (pixels, band) = sash_shell::lockscreen::preview_places(
            self.loader.clone(),
            &self.preset.borrow(),
            sash_shell::lockscreen::Editor::Places,
            wallpaper,
            screen,
            SCREEN,
            self.time(),
        );
        let (bx, by) = band.unwrap_or((
            (SCREEN.0 as i32 - sash_shell::lock_presets::geometry::BAND.0) / 2,
            SCREEN.1 as i32 / 2,
        ));
        let x0 = (f64::from(bx - editor::CROP_LEFT) * s).round() as i64;
        let y0 = (f64::from(by - editor::CROP_TOP) * s).round() as i64;
        crop(&pixels, screen, (x0, y0), size)
    }
}

/// `size` px of `pixels` (`from` its size) from `at`; outside it stays clear.
fn crop(pixels: &[u8], from: (u32, u32), at: (i64, i64), size: (u32, u32)) -> Vec<u8> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = at.1 + y as i64;
        if sy < 0 || sy >= i64::from(from.1) {
            continue;
        }
        let x_start = at.0.max(0);
        let x_end = (at.0 + w as i64).min(i64::from(from.0));
        if x_end <= x_start {
            continue;
        }
        let src = ((sy as usize) * from.0 as usize + x_start as usize) * 4;
        let dst = (y * w + (x_start - at.0) as usize) * 4;
        let n = (x_end - x_start) as usize * 4;
        if src + n <= pixels.len() && dst + n <= out.len() {
            out[dst..dst + n].copy_from_slice(&pixels[src..src + n]);
        }
    }
    out
}

impl PictureSource for LockPreview {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return pixels.clone();
        }
        let size = (width.max(1), height.max(1));
        let pixels = Rc::new(match self.shape {
            Shape::Screen => self.screen(size),
            Shape::Band => self.band(size),
        });
        *self.drawn.borrow_mut() = Some(((width, height), Some(pixels.clone())));
        Some(pixels)
    }
}

/// What the Use dropdown offers (mockup 46).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pick {
    Desktop,
    Colour,
    Folder,
    Own(String),
}

/// What this page's own controls do (`Target::Act(PageAction::Lock(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// The picture: its source, a colour, a folder; the blur slider moved.
    Source(Pick),
    Colour(Swatch),
    Folder(String),
    Blur,
    /// The clock's place; the date on or off; what notifications show.
    Clock(ClockPlace),
    Date,
    Notices(Notices),
    /// The world clock's cities page (open or back).
    Cities(bool),
    /// The widget editor (editor.rs): a widget picked; a plus pressed; the add menu's
    /// kind (None: back to the kinds) and size; the bin; Start over.
    Widget(Kind),
    AddAt(Place, u8, u8),
    AddKind(Option<Kind>),
    AddSize(Span),
    Remove(Kind),
    StartOver,
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    app.lock_act(action, out)
}

/// The page's own state (`SettingsApp::own.lock`; the page keeps its in `lock`).
#[derive(Default)]
pub(super) struct State {}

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

    /// The preset the page shows and edits: the picked one, else the one in use, else
    /// the first (None: there is none yet; the first change makes preset 1).
    pub(super) fn edited_slot(&self) -> Option<usize> {
        let presets = self.presets();
        self.lock
            .selected
            .filter(|&s| (1..=PRESETS).contains(&s) && presets[s - 1].is_some())
            .or_else(|| self.preset_in_use())
            .or_else(|| presets.iter().position(Option::is_some).map(|i| i + 1))
    }

    /// The edited preset (an empty one while there is none).
    fn edited(&self) -> (usize, Preset) {
        let slot = self.edited_slot().unwrap_or(1);
        let preset = self.presets()[slot - 1]
            .clone()
            .unwrap_or_else(Preset::empty);
        (slot, preset)
    }

    /// The picture a preview draws under the preset ("": none).
    fn picture_of(&mut self, preset: &Preset) -> String {
        match preset.picture() {
            Source::Desktop => match (self.value("wallpaper"), &self.default_wallpaper) {
                // The dark one in either appearance, as the lock screen has it.
                ("", Some(defaults)) => defaults.dark.to_string_lossy().into_owned(),
                (chosen, _) => chosen.to_owned(),
            },
            Source::Own => preset.wallpaper.clone(),
            Source::Colour(_) => String::new(),
            Source::Folder => {
                if self
                    .lock
                    .folder_first
                    .as_ref()
                    .is_none_or(|(f, _)| *f != preset.folder)
                {
                    let first =
                        sash_shell::shell::folder_pick(std::path::Path::new(&preset.folder), 0)
                            .map(|p| p.to_string_lossy().into_owned());
                    self.lock.folder_first = Some((preset.folder.clone(), first));
                }
                self.lock
                    .folder_first
                    .as_ref()
                    .and_then(|(_, p)| p.clone())
                    .unwrap_or_default()
            }
        }
    }

    fn preview(&mut self, preset: &Preset, shape: Shape) -> Rc<LockPreview> {
        let picture = self.picture_of(preset);
        let default = preset.picture() == Source::Desktop
            && self.value("wallpaper").is_empty()
            && self.default_wallpaper.is_some();
        // The gradient in the dark default's place is the dark one.
        let mode = if default {
            sash_theme::Mode::Dark
        } else {
            self.theme.tokens.mode
        };
        let key = format!("{}\0{picture}\0{mode:?}\0{shape:?}", preset.value());
        if let Some((_, p)) = self.lock.previews.iter().find(|(k, _)| *k == key) {
            return p.clone();
        }
        let p = Rc::new(LockPreview {
            loader: self.loader.clone(),
            preset: RefCell::new(preset.clone()),
            picture,
            mode,
            clock: self.lock.clock.clone(),
            shape,
            decoded: RefCell::new(None),
            drawn: RefCell::new(None),
        });
        self.lock.previews.push((key, p.clone()));
        // Kept: what the page shows and a few more.
        let excess = self.lock.previews.len().saturating_sub(6);
        self.lock.previews.drain(..excess);
        p
    }

    /// A preview's height: the screen's shape at the content's width.
    fn screen_height(&self) -> i32 {
        (i64::from(self.content_width) * i64::from(SCREEN.1) / i64::from(SCREEN.0)) as i32
    }

    /// The whole-screen preview (the page's and the editor's).
    fn screen_preview(&mut self, column: NodeId, preset: &Preset) -> NodeId {
        let preview = self.preview(preset, Shape::Screen);
        let id = self.ui.add(
            column,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(self.screen_height()))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .picture(preview.clone())
                .named("Preview of the lock screen"),
        );
        self.lock.preview_node = Some((id, preview));
        id
    }

    /// Whether the widgets' editor shows (its picture needs more width than a page).
    pub(super) fn edits_widgets(&self) -> bool {
        let lock = &self.lock;
        self.page == super::Page::LockScreen
            && lock.gallery.is_none()
            && lock.editing.is_some()
            && lock.city.is_none()
            && !lock.cities
    }

    pub(super) fn lock_page(&mut self, column: NodeId) {
        self.lock.preview_node = None;
        self.lock.blur = None;
        self.lock.band.reset_nodes();
        if let Some(page) = self.lock.gallery {
            let slot = self.edited().0;
            self.build_gallery(column, page, slot);
            return;
        }
        if let Some(slot) = self.lock.editing {
            if let Some(which) = self.lock.city {
                self.city_chooser(column, slot, which);
            } else if self.lock.cities {
                self.cities_page(column, slot);
            } else {
                self.widget_editor(column, slot);
            }
            return;
        }
        let (slot, preset) = self.edited();
        self.ui.add(column, space(21));
        self.screen_preview(column, &preset);
        self.ui.add(column, space(13));
        self.presets_row(column);
        // The picture.
        self.section(column, "Picture", None);
        let group = rows::add_rows(&mut self.ui, column);
        self.source_row(group, &preset);
        match preset.picture() {
            Source::Colour(chosen) => {
                self.swatch_row(group, chosen);
            }
            Source::Folder => {
                self.folder_row(group, &preset);
            }
            Source::Own => {
                let row = rows::add_row(&mut self.ui, group);
                self.text_pair(
                    row,
                    "Also the desktop wallpaper",
                    Some("Using this preset sets the desktop's picture too"),
                );
                let toggle = self.ui.add(
                    row,
                    Node::toggle(preset.desktop).named("Also the desktop wallpaper"),
                );
                self.targets.push((toggle, Target::LockDesktop(slot)));
            }
            Source::Desktop => {}
        }
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(
            row,
            "Blur the picture",
            Some("Keeps the clock easy to read on a busy picture"),
        );
        let stop = BLUR_STOPS
            .iter()
            .position(|&b| b == preset.blur)
            .unwrap_or(0);
        let (slider, label) = controls::add_slider_value(
            &mut self.ui,
            row,
            "Blur the picture",
            stop as u16,
            BLUR_STOPS.len() as u16,
            blur_text(preset.blur),
        );
        self.targets
            .push((slider, Target::Act(PageAction::Lock(Action::Blur))));
        self.lock.blur = Some((slider, label));
        // The clock.
        self.section(column, "Clock", None);
        let group = rows::add_rows(&mut self.ui, column);
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(row, "Position", None);
        let labels: Vec<Text> = ClockPlace::ALL
            .iter()
            .map(|c| Text::from(c.label()))
            .collect();
        let chosen = ClockPlace::ALL.iter().position(|&c| c == preset.clock);
        let segments = controls::add_segmented(&mut self.ui, row, "Position", &labels, chosen);
        for (id, c) in segments.into_iter().zip(ClockPlace::ALL) {
            self.targets
                .push((id, Target::Act(PageAction::Lock(Action::Clock(c)))));
        }
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(row, "Show the date", None);
        let toggle = self
            .ui
            .add(row, Node::toggle(preset.date).named("Show the date"));
        self.targets
            .push((toggle, Target::Act(PageAction::Lock(Action::Date))));
        // What shows while locked.
        self.section(column, "Shown when locked", None);
        let group = rows::add_rows(&mut self.ui, column);
        let (items, targets): (Vec<MenuItem>, Vec<Target>) = Notices::ALL
            .into_iter()
            .map(|n| {
                let (label, detail) = n.label();
                (
                    MenuItem::new(label)
                        .detail(detail)
                        .chosen(n == preset.notices),
                    Target::Act(PageAction::Lock(Action::Notices(n))),
                )
            })
            .unzip();
        self.dropdown_menu(
            group,
            NOTICES_MENU,
            "Notifications",
            None,
            preset.notices.label().0.into(),
            items,
            targets,
        );
        let layout = preset.layout();
        let placed: Text = match layout.as_slice() {
            [] => "None".into(),
            [one] => one.kind.label().into(),
            more => format!("{} placed", more.len()).into(),
        };
        self.sub_row(
            group,
            "Widgets",
            Some("Music, calendar and the world clock, kept to three places"),
            Some(placed),
            Target::LockCustomize(Some(slot)),
        );
    }

    /// The presets (one row): the one shown, Use, Delete (Undo after a delete) and the
    /// presets' dropdown (each preset, and New preset).
    fn presets_row(&mut self, column: NodeId) {
        let presets = self.presets();
        let count = presets.iter().flatten().count();
        let in_use = self.preset_in_use();
        let shown = self.edited_slot();
        let group = rows::add_rows(&mut self.ui, column);
        let row = rows::add_row(&mut self.ui, group);
        let detail = match (shown, in_use) {
            (Some(s), Some(u)) if s == u => "The lock screen shows this one",
            (Some(_), _) => "Not in use: Use shows it when locked",
            (None, _) => "Changes here make the first preset",
        };
        let title: Text = match shown {
            Some(s) => format!("Preset {s} of {count}").into(),
            None => "Presets".into(),
        };
        self.text_pair(row, title, Some(detail));
        if let Some(d) = &self.lock.deleted {
            let slot = d.slot;
            rows::add_value(&mut self.ui, row, format!("Preset {slot} deleted"));
            let undo = controls::add_button(&mut self.ui, row, "Undo", Tone::Plain, None);
            self.targets.push((undo, Target::LockUndo));
        }
        if let Some(slot) = shown {
            let using = controls::add_push(
                &mut self.ui,
                row,
                Push::new("Use", Tone::Plain)
                    .named("Use this preset")
                    .disabled(in_use == Some(slot)),
            );
            self.targets.push((using, Target::LockUse(slot)));
            let delete = controls::add_push(
                &mut self.ui,
                row,
                Push::new("Delete", Tone::Plain)
                    .named("Delete this preset")
                    .disabled(count < 2),
            );
            self.targets.push((delete, Target::LockDelete(slot)));
        }
        let mut items = Vec::new();
        let mut targets = Vec::new();
        for (i, p) in presets.iter().enumerate() {
            if p.is_some() {
                let slot = i + 1;
                let mut item = MenuItem::new(format!("Preset {slot}")).chosen(Some(slot) == shown);
                if Some(slot) == in_use {
                    item = item.detail("In use");
                }
                items.push(item);
                targets.push(Target::LockPick(slot));
            }
        }
        if count < PRESETS {
            items.push(
                MenuItem::new("New preset")
                    .icon(self.symbol(Symbol::Plus))
                    .leaves(),
            );
            targets.push(Target::LockNew);
        }
        let value: Text = match shown {
            Some(s) => format!("Preset {s}").into(),
            None => "None yet".into(),
        };
        self.own_dropdown(row, PRESETS_MENU, "Presets", value, items, targets);
    }

    /// A dropdown in a row the page made (`dropdown_menu` makes its own row).
    fn own_dropdown(
        &mut self,
        row: NodeId,
        key: &'static str,
        name: &'static str,
        value: Text,
        items: Vec<MenuItem>,
        targets: Vec<Target>,
    ) {
        let open = self.open == Some(key);
        let width = super::overlay::DROPDOWN;
        let id = controls::add_dropdown(
            &mut self.ui,
            row,
            controls::Dropdown {
                name: name.into(),
                value,
                icon: None,
                width,
                open,
                bare: true,
            },
            &self.loader,
        );
        self.targets.push((id, Target::Open(key)));
        self.pend_menu(key, id, name, items, targets, width);
    }

    /// The menu of `key` under `anchor`, when it is open.
    pub(super) fn pend_menu(
        &mut self,
        key: &'static str,
        anchor: NodeId,
        name: &'static str,
        items: Vec<MenuItem>,
        targets: Vec<Target>,
        width: i32,
    ) {
        if self.open != Some(key) {
            if self.menu.key == Some(key) {
                self.menu.key = None;
            }
            return;
        }
        if self.menu.key != Some(key) {
            self.menu.key = Some(key);
            self.menu.query.clear();
            self.menu.first = 0;
        }
        self.menu.pending = Some(super::overlay::PendingMenu {
            anchor,
            name,
            items,
            targets,
            search: false,
            width,
        });
    }

    /// "Use" (mockup 46): the wallpaper's, a colour, a folder, its own picture (the
    /// last one chosen), and Choose a picture (the gallery).
    fn source_row(&mut self, group: NodeId, preset: &Preset) {
        let picture = preset.picture();
        let own = match picture {
            Source::Own => Some(preset.wallpaper.clone()),
            _ => self.lock.last_own.clone(),
        };
        let folder = self.folders(preset).into_iter().next();
        let mut items = vec![
            MenuItem::new("Same as wallpaper")
                .detail("Changes when the desktop does")
                .chosen(picture == Source::Desktop),
            MenuItem::new("A plain colour")
                .detail("Dark, or any colour you pick")
                .chosen(matches!(picture, Source::Colour(_))),
        ];
        let mut targets = vec![
            Target::Act(PageAction::Lock(Action::Source(Pick::Desktop))),
            Target::Act(PageAction::Lock(Action::Source(Pick::Colour))),
        ];
        if folder.is_some() || picture == Source::Folder {
            items.push(
                MenuItem::new("Pictures from a folder")
                    .detail("A new one each time it locks")
                    .chosen(picture == Source::Folder),
            );
            targets.push(Target::Act(PageAction::Lock(Action::Source(Pick::Folder))));
        }
        if let Some(path) = own.clone().filter(|p| !p.is_empty()) {
            items.push(
                MenuItem::new(file_name(&path))
                    .icon(self.symbol(Symbol::Photo))
                    .chosen(picture == Source::Own),
            );
            targets.push(Target::Act(PageAction::Lock(Action::Source(Pick::Own(
                path,
            )))));
        }
        items.push(
            MenuItem::new("Choose a picture")
                .icon(self.symbol(Symbol::Plus))
                .leaves(),
        );
        targets.push(Target::LockGallery(Some(0)));
        let current: Text = match picture {
            Source::Desktop => "Same as wallpaper".into(),
            Source::Colour(_) => "A plain colour".into(),
            Source::Folder => "Pictures from a folder".into(),
            Source::Own => file_name(&preset.wallpaper),
        };
        self.dropdown_menu(group, PICTURE_MENU, "Use", None, current, items, targets);
    }

    /// The plain colours (sash-theme's LOCK_COLOUR_*), as the accent swatches.
    fn swatch_row(&mut self, group: NodeId, chosen: Swatch) {
        let row = rows::add_row(&mut self.ui, group);
        self.text_pair(row, "Colour", Some(chosen.label()));
        let swatches = self
            .ui
            .add(row, Node::row().spacing(13 - 8).group().named("Colour"));
        let size = super::SWATCH;
        for swatch in Swatch::ALL {
            let selected = swatch == chosen;
            let mut outer = Node::stack()
                .width(Size::Fixed(size + 8))
                .height(Size::Fixed(size + 8))
                .align(Align::Center)
                .radius((size + 8) as f32 / 2.0)
                .pressable(swatch.label())
                .checked(selected);
            outer = if selected {
                outer.ring(Paint::Accent, 2.0)
            } else {
                outer
            };
            let id = self.ui.add(swatches, outer);
            let dot = self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(size))
                    .height(Size::Fixed(size))
                    .align(Align::Center)
                    .fill(Paint::Token(swatch.color()))
                    .ring(Paint::Hairline, 1.0)
                    .radius(size as f32 / 2.0),
            );
            if selected {
                self.ui.add(
                    dot,
                    Node::icon(self.symbol(Symbol::Check))
                        .icon_size(super::GLYPH)
                        .level(TextLevel::Fixed(sash_theme::LOCK_TIME)),
                );
            }
            self.targets
                .push((id, Target::Act(PageAction::Lock(Action::Colour(swatch)))));
        }
    }

    /// The folders offered: the preset's, then the gallery's pictures' folders.
    fn folders(&self, preset: &Preset) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        if !preset.folder.is_empty() {
            folders.push(preset.folder.clone());
        }
        for w in &self.wallpapers {
            if let Some(dir) = std::path::Path::new(&w.path).parent() {
                let dir = dir.to_string_lossy().into_owned();
                if !dir.is_empty() && !folders.contains(&dir) {
                    folders.push(dir);
                }
            }
            if folders.len() >= FOLDERS {
                break;
            }
        }
        folders
    }

    /// The folder of "Pictures from a folder": the folders the gallery found pictures
    /// in (no file picker: known limit).
    fn folder_row(&mut self, group: NodeId, preset: &Preset) {
        let folders = self.folders(preset);
        let (items, targets): (Vec<MenuItem>, Vec<Target>) = folders
            .iter()
            .map(|f| {
                (
                    MenuItem::new(file_name(f))
                        .detail(controls::client(f))
                        .icon(self.symbol(Symbol::Folder))
                        .chosen(*f == preset.folder),
                    Target::Act(PageAction::Lock(Action::Folder(f.clone()))),
                )
            })
            .unzip();
        self.dropdown_menu(
            group,
            FOLDER_MENU,
            "Folder",
            Some("Its pictures in name order, one each time it locks"),
            file_name(&preset.folder),
            items,
            targets,
        );
    }

    /// Sends a preset when it reads back (sash-wm would refuse it otherwise); the first
    /// preset made is also put in use. With the preset in use, the desktop's picture
    /// follows when it asks for it. False: nothing was sent.
    fn save_preset(&mut self, slot: usize, preset: &Preset, out: &mut Reaction) -> bool {
        let value = preset.value();
        if Preset::parse(&value).is_none() {
            return false;
        }
        let none_in_use = self.preset_in_use().is_none();
        self.set(KEYS[slot - 1], value, out);
        if none_in_use {
            self.set("lock.preset", slot.to_string(), out);
        }
        if self.preset_in_use() == Some(slot) {
            self.follow_desktop(preset, out);
        }
        true
    }

    /// Changes the edited preset (`f` false: no change) and sends it.
    pub(super) fn edit_preset(
        &mut self,
        out: &mut Reaction,
        f: impl FnOnce(&mut Preset) -> bool,
    ) -> bool {
        let (slot, mut preset) = self.edited();
        if !f(&mut preset) {
            return false;
        }
        let sent = self.save_preset(slot, &preset, out);
        if sent {
            self.lock.selected = Some(slot);
        }
        sent
    }

    /// "Also the desktop wallpaper": the desktop takes the preset's own picture.
    fn follow_desktop(&mut self, preset: &Preset, out: &mut Reaction) {
        if preset.desktop
            && preset.picture() == Source::Own
            && self.value("wallpaper") != preset.wallpaper
        {
            self.set("wallpaper", preset.wallpaper.clone(), out);
        }
    }

    /// The page's own controls.
    fn lock_act(&mut self, action: Action, out: &mut Reaction) -> bool {
        use super::FocusAfter;
        match action {
            Action::Source(pick) => {
                self.open = None;
                let folder = self.edited().1;
                let folder = self.folders(&folder).into_iter().next();
                self.remember_own();
                self.edit_preset(out, |p| {
                    match pick {
                        Pick::Desktop => {
                            p.source = Source::Desktop;
                            p.wallpaper.clear();
                        }
                        Pick::Colour => {
                            if !matches!(p.source, Source::Colour(_)) {
                                p.source = Source::Colour(Swatch::default());
                            }
                        }
                        Pick::Folder => {
                            if p.folder.is_empty() {
                                match folder {
                                    Some(f) => p.folder = f,
                                    None => return false,
                                }
                            }
                            p.source = Source::Folder;
                        }
                        Pick::Own(path) => {
                            p.source = Source::Own;
                            p.wallpaper = path;
                        }
                    }
                    true
                });
                self.remember_own();
                true
            }
            Action::Colour(swatch) => {
                self.edit_preset(out, |p| {
                    p.source = Source::Colour(swatch);
                    true
                });
                true
            }
            Action::Folder(folder) => {
                self.open = None;
                self.edit_preset(out, |p| {
                    p.folder = folder;
                    p.source = Source::Folder;
                    true
                });
                true
            }
            Action::Blur => {
                // In place: the slider keeps its grab while it moves.
                let Some((slider, label)) = self.lock.blur else {
                    return false;
                };
                let Some(stop) = self.ui.slider_value(slider) else {
                    return false;
                };
                let blur = BLUR_STOPS[usize::from(stop).min(BLUR_STOPS.len() - 1)];
                let mut changed = None;
                self.edit_preset(out, |p| {
                    p.blur = blur;
                    changed = Some(p.clone());
                    true
                });
                self.ui.set_text(label, blur_text(blur));
                if let (Some(p), Some((node, preview))) = (changed, self.lock.preview_node.clone())
                {
                    // The cache keys by value: this preview no longer shows its key.
                    self.lock.previews.retain(|(_, x)| !Rc::ptr_eq(x, &preview));
                    preview.set_preset(p);
                    if let Some(r) = self.ui.tree().get(node).map(|n| n.rect()) {
                        self.ui.repaint(r);
                    }
                }
                false
            }
            Action::Clock(place) => {
                self.edit_preset(out, |p| {
                    p.clock = place;
                    true
                });
                true
            }
            Action::Date => {
                self.edit_preset(out, |p| {
                    p.date = !p.date;
                    true
                });
                true
            }
            Action::Notices(n) => {
                self.open = None;
                self.edit_preset(out, |p| {
                    p.notices = n;
                    true
                });
                true
            }
            Action::Cities(open) => {
                self.lock.cities = open;
                self.lock.city = None;
                self.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Lock(
                    Action::Cities(!open),
                ))));
                true
            }
            other => self.editor_act(other, out),
        }
    }

    /// The picture of its own in use is offered again after another choice.
    fn remember_own(&mut self) {
        let (_, p) = self.edited();
        if p.picture() == Source::Own {
            self.lock.last_own = Some(p.wallpaper.clone());
        }
    }

    /// Acts on one of the page's targets; whether the page is made again.
    pub(super) fn lock_target(&mut self, target: Target, out: &mut Reaction) -> bool {
        use super::FocusAfter;
        let presets = self.presets();
        match target {
            Target::LockPick(slot) => {
                self.open = None;
                self.lock.selected = Some(slot);
            }
            Target::LockUse(slot) => {
                self.set("lock.preset", slot.to_string(), out);
                if let Some(p) = &presets[slot - 1] {
                    let p = p.clone();
                    self.follow_desktop(&p, out);
                }
            }
            Target::LockCustomize(slot) => {
                let back = self.lock.editing;
                self.lock.editing = slot;
                self.lock.gallery = None;
                self.lock.city = None;
                self.lock.cities = false;
                self.lock.band.clear();
                match slot {
                    Some(s) => {
                        self.lock.selected = presets[s - 1].is_some().then_some(s);
                        self.focus_after = Some(FocusAfter::Target(Target::LockCustomize(None)));
                    }
                    None => {
                        self.focus_after = Some(FocusAfter::Target(Target::LockCustomize(back)));
                    }
                }
            }
            Target::LockNew => {
                self.open = None;
                if let Some(i) = presets.iter().position(Option::is_none) {
                    let slot = i + 1;
                    let none_in_use = self.preset_in_use().is_none();
                    self.set(KEYS[i], Preset::empty().value(), out);
                    if none_in_use {
                        self.set("lock.preset", slot.to_string(), out);
                    }
                    self.lock.selected = Some(slot);
                    self.lock.deleted = None;
                    self.focus_after = Some(FocusAfter::Opener(PRESETS_MENU));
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
                self.focus_after = Some(FocusAfter::Target(Target::LockUndo));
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
                self.focus_after = Some(FocusAfter::Opener(PRESETS_MENU));
            }
            Target::LockGallery(page) => {
                self.open = None;
                self.focus_after = Some(match (self.lock.gallery, page) {
                    (None, _) => FocusAfter::FirstPicture,
                    (Some(_), None) => FocusAfter::Opener(PICTURE_MENU),
                    (Some(old), Some(new)) if new < old => FocusAfter::Previous,
                    (Some(_), Some(_)) => FocusAfter::Next,
                });
                self.lock.gallery = page;
            }
            Target::LockWallpaper(slot, path) => {
                let mut p = presets[slot - 1].clone().unwrap_or_else(Preset::empty);
                p.source = if path.is_empty() {
                    Source::Desktop
                } else {
                    Source::Own
                };
                p.wallpaper = path;
                if self.save_preset(slot, &p, out) {
                    self.lock.selected = Some(slot);
                }
                self.remember_own();
                self.lock.gallery = None;
                self.focus_after = Some(FocusAfter::Opener(PICTURE_MENU));
            }
            Target::LockDesktop(slot) => {
                let mut p = presets[slot - 1].clone().unwrap_or_else(Preset::empty);
                p.desktop = !p.desktop;
                self.save_preset(slot, &p, out);
            }
            t @ (Target::LockCity(_)
            | Target::LockRemoveCity(..)
            | Target::LockCityRegion(_)
            | Target::LockCityPage(_)
            | Target::LockSetCity(..)) => return self.city_target(t, out),
            _ => return false,
        }
        true
    }

    /// The page was left: Undo is no longer offered, the sub-pages close.
    pub(super) fn leave_lock_page(&mut self) {
        self.lock.deleted = None;
        self.lock.editing = None;
        self.lock.gallery = None;
        self.lock.city = None;
        self.lock.cities = false;
        self.lock.band.clear();
    }
}

/// "Off", "34 px".
fn blur_text(blur: u8) -> String {
    if blur == 0 {
        "Off".into()
    } else {
        format!("{blur} px")
    }
}

/// A path's last part as client text (it is the user's).
fn file_name(path: &str) -> Text {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    ClientText::new(name.as_bytes()).into()
}

/// Escape closes the page's innermost view first.
fn escape(app: &mut SettingsApp) -> bool {
    use super::FocusAfter;
    if app.editor_escape() {
        return true;
    }
    if app.lock.city.take().is_some() {
        return true;
    }
    if app.lock.cities {
        app.lock.cities = false;
        app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Lock(
            Action::Cities(true),
        ))));
        return true;
    }
    if app.lock.gallery.take().is_some() {
        app.focus_after = Some(FocusAfter::Opener(PICTURE_MENU));
        return true;
    }
    if let Some(slot) = app.lock.editing.take() {
        app.lock.band.clear();
        app.focus_after = Some(FocusAfter::Target(Target::LockCustomize(Some(slot))));
        return true;
    }
    false
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::LockScreen,
    "Lock screen",
    Symbol::Lock,
    "What you see before you unlock. The login screen follows it.",
    SettingsApp::lock_page,
)
.full(full)
.escape(escape)
.terms("lock screen widgets music preset wallpaper")
.rows(&[
    find("Use", "lock picture wallpaper colour folder"),
    find("Position", "lock clock place"),
    find("Show the date", "lock date"),
    find("Notifications", "lock count hide"),
    find("Widgets", "lock music calendar world clock"),
]);

/// A sub-page of its own (the widget editor, the gallery) draws its own header.
fn full(app: &SettingsApp) -> bool {
    app.lock.editing.is_some() || app.lock.gallery.is_some()
}
