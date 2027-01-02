// SPDX-License-Identifier: Apache-2.0

//! The window bar, filled by an app of Sash's own (owner, 2026-12-25; docs/design.md,
//! "WINDOW BAR"): the 34 px bar every window has, with the app's things after the buttons
//! sash-wm draws. An app describes the bar (`Bar`: what is at the left, in the middle and
//! at the right, each with what it does), `add` lays it out for the room there is, and the
//! app does what the control's action says. What does not fit goes into the menu behind the
//! three dots (`Built::moved`), then the middle becomes one button. What an app can do and
//! its bar does not show belongs in that menu too.
//!
//! How an app uses it:
//!
//! 1. `WindowSpec { fills_bar: true, .. }`; keep the `Place` of `Event::WindowLook`
//!    (`Place::of`) and build the page again when it changes.
//! 2. First in the page's column: `add(&mut ui, main, &icons, &bar, place)`, and
//!    `ui.set_clear_top(place.clear_top())`, so sash-wm's bar shows behind it.
//! 3. After every build: `ctl.set_bar_items(surface, built.items(&ui, place, covered))`.
//! 4. A press on `Bar::menu`'s action opens `add_menu` with the app's rows, those in
//!    `Built::moved` first; the middle's one button (`Choice::open`) opens one with
//!    `Choice::rows`. `Built::own` is where the app draws what it asked room for.
//!
//! A window with no bar of sash-wm's to fill (an app somebody else started) shows the same
//! row under the ordinary bar, on the bar's tone.

use std::rc::Rc;

use crate::{
    Canvas, Painter, Rect, Symbol, Text, TextStyle, Ui,
    app::WindowLook,
    controls::{Icons, MENU_DIVIDER, MENU_PADDING, MENU_RADIUS},
    icon::{IconSource, loader::SymbolIcon},
    sidebar::{self, Sidebar},
    theme::{Overlay, TextLevel},
    tree::{AccessRole, Align, Insets, Node, NodeId, Paint, Segments, Size},
};

/// The bar, and what is in it: 28 high, 3 from the top, 3 apart, 5 from the right edge.
pub const HEIGHT: i32 = 34;
pub const CONTROL: i32 = 28;
pub const TOP: i32 = 3;
pub const GAP: i32 = 3;
pub const END: i32 = 5;
/// The first thing after the buttons (113 from the bar's left), and where there are none.
const AFTER_BUTTONS: i32 = 11;
const START: i32 = 5;
pub const GLYPH: i32 = 17;
pub const CHEVRON: i32 = 13;
pub const RADIUS: f32 = 8.0;
const TEXT_PADDING: i32 = 13;
/// One button for the middle, a dropdown, a search field: padding, and before a chevron.
const BUTTON_PADDING: i32 = 10;
const BUTTON_GAP: i32 = 5;
/// The path's parts: padding, and apart (the chevron between them).
const CRUMB_PADDING: i32 = 8;
const CRUMB_GAP: i32 = 2;
/// As wide as there is room for (`Field::fill`, a path that can be typed in).
const FILL: i32 = 1 << 20;
/// A button with a glyph and words: its padding, its glyph, between them.
const BOTH_PADDING: (i32, i32) = (12, 16);
const BOTH_GLYPH: i32 = 15;
const BOTH_GAP: i32 = 8;
/// A field with a cross: its padding (the field has 10 of its own), the cross's place.
const FIELD_PADDING: (i32, i32) = (3, 5);
const CROSS: i32 = 24;
const CROSS_GLYPH: i32 = 15;
/// At least this much of the bar stays free to drag, in one piece.
pub const DRAG: i32 = 55;
/// Tabs: at most and at least this wide, their names' padding, the cross's place.
const TAB: i32 = 233;
const TAB_LEAST: i32 = 89;
const TAB_PADDING: i32 = 24;
/// A tab's mark: the glyph, the ring, and between them and the name. The ring's radius and
/// stroke on a grid of 24, and how much of it is in the accent.
const TAB_GLYPH: i32 = 15;
const TAB_RING: i32 = 13;
const TAB_GAP: i32 = 8;
const RING: (f32, f32, f32) = (9.5, 3.4, 0.62);
/// The dot of a tab that is not saved, in the padding before its name.
const DOT: i32 = 7;
const UNSAVED: &str = "Not saved";
/// A search field gets no narrower: it becomes a button then.
const FIELD_LEAST: i32 = 89;
/// The page's name gets no narrower: it is left out then.
const LABEL_LEAST: i32 = 34;

/// Menus (the app's, a list under the middle's button).
pub const MENU_WIDTH: i32 = 233;
const MENU_BELOW: i32 = 4;
const MENU_ROW: i32 = 34;
const MENU_GAP: i32 = 10;
/// After a stepper's last button.
const STEPPER_END: i32 = 5;

/// Where the bar is drawn: from the window's look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The width at the left that is sash-wm's buttons' (0 in a tile); None: the window's
    /// bar is not the app's to fill, and the row is drawn under it.
    pub buttons: Option<i32>,
    pub focused: bool,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            buttons: None,
            focused: true,
        }
    }
}

impl Place {
    pub fn of(look: &WindowLook) -> Self {
        Self {
            buttons: look.bar_buttons,
            focused: look.focused,
        }
    }

    /// How much of the window's top is left clear for sash-wm's bar (`Ui::set_clear_top`).
    pub fn clear_top(&self) -> i32 {
        if self.buttons.is_some() { HEIGHT } else { 0 }
    }

    fn start(&self) -> i32 {
        match self.buttons {
            Some(w) if w > 0 => w + AFTER_BUTTONS,
            _ => START,
        }
    }
}

/// A button's or a row's glyph: one of Sash's, or one the app draws itself (Calculator's).
#[derive(Clone)]
pub enum Glyph {
    Symbol(Symbol),
    Own(Rc<dyn IconSource>),
}

impl From<Symbol> for Glyph {
    fn from(symbol: Symbol) -> Self {
        Self::Symbol(symbol)
    }
}

impl From<Rc<dyn IconSource>> for Glyph {
    fn from(source: Rc<dyn IconSource>) -> Self {
        Self::Own(source)
    }
}

impl Glyph {
    fn source(&self, icons: &Icons) -> Rc<dyn IconSource> {
        match self {
            Self::Symbol(symbol) => icon(icons, *symbol),
            Self::Own(source) => source.clone(),
        }
    }
}

/// A button: a glyph, or words. In the menu it is a row with both.
#[derive(Clone)]
pub struct Button<T> {
    pub action: T,
    /// What it is called: read out, shown when it is words, and its row in the menu.
    pub name: Text,
    pub glyph: Option<Glyph>,
    /// Words instead of the glyph.
    pub words: bool,
    /// Pressed or not (a toggle, a page that shows); None: it only does something.
    pub on: Option<bool>,
    pub disabled: bool,
    /// In the danger colour, 600 (End task).
    pub danger: bool,
    /// Filled with the accent, 600: the one thing to do (Gallery's Save a copy).
    pub accent: bool,
    /// Its keys, shown in the menu ("Ctrl+F").
    pub keys: &'static str,
}

impl<T> Button<T> {
    pub fn glyph(glyph: impl Into<Glyph>, name: impl Into<Text>, action: T) -> Self {
        Self {
            action,
            name: name.into(),
            glyph: Some(glyph.into()),
            words: false,
            on: None,
            disabled: false,
            danger: false,
            accent: false,
            keys: "",
        }
    }

    pub fn words(name: impl Into<Text>, action: T) -> Self {
        Self {
            glyph: None,
            words: true,
            ..Self::glyph(Symbol::More, name, action)
        }
    }

    /// A glyph and words, 600 (Calendar's New event).
    pub fn both(glyph: impl Into<Glyph>, name: impl Into<Text>, action: T) -> Self {
        Self {
            words: true,
            ..Self::glyph(glyph, name, action)
        }
    }

    pub fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }
}

impl<T: Clone> Button<T> {
    /// It as a row of the menu.
    fn row(&self) -> Row<T> {
        Row {
            action: self.action.clone(),
            name: self.name.clone(),
            glyph: self.glyph.clone(),
            keys: self.keys,
            checked: self.on,
            disabled: self.disabled,
            danger: self.danger,
        }
    }
}

/// One choice of a few, side by side; one button with a list where they do not fit.
#[derive(Clone)]
pub struct Choice<T> {
    /// What is chosen between ("View").
    pub name: Text,
    pub options: Vec<(Text, T)>,
    pub chosen: Option<usize>,
    /// What the one button does: the app opens a menu of `rows` under it.
    pub open: T,
    /// Its list is open.
    pub is_open: bool,
    /// Always the one button (Calculator's kinds).
    pub always_one: bool,
}

impl<T: Clone> Choice<T> {
    /// The options as rows of a menu.
    pub fn rows(&self) -> Vec<Entry<T>> {
        let row = |(i, (name, action)): (usize, &(Text, T))| {
            Entry::Row(Row::new(name.clone(), action.clone()).checked(self.chosen == Some(i)))
        };
        self.options.iter().enumerate().map(row).collect()
    }
}

/// A text field: as wide as given, narrower down to 89, then a button. At the left or in
/// the middle.
#[derive(Clone)]
pub struct Field<T> {
    /// The placeholder, also its name ("Search by date or name").
    pub name: Text,
    pub text: String,
    pub width: i32,
    /// Typing in it is this.
    pub action: T,
    /// Where it does not fit, a button with the magnifier that does this.
    pub open: T,
    pub disabled: bool,
    /// The magnifier at its start; not in a path that is typed.
    pub search: bool,
    /// A cross at its end: what it is called and does ("Stop searching").
    pub close: Option<(Text, T)>,
    /// How many characters it takes, if not a text field's usual number.
    pub limit: Option<usize>,
}

impl<T> Field<T> {
    pub fn search(name: impl Into<Text>, text: &str, width: i32, action: T, open: T) -> Self {
        Self {
            name: name.into(),
            text: text.to_owned(),
            width,
            action,
            open,
            disabled: false,
            search: true,
            close: None,
            limit: None,
        }
    }

    /// A path that is typed: no magnifier, as wide as there is room for.
    pub fn path(name: impl Into<Text>, text: &str, limit: usize, action: T, open: T) -> Self {
        Self {
            search: false,
            limit: Some(limit),
            ..Self::search(name, text, FILL, action, open)
        }
    }

    /// As wide as there is room for (all but the 55 to drag).
    pub fn fill(mut self) -> Self {
        self.width = FILL;
        self
    }

    pub fn close(mut self, name: impl Into<Text>, action: T) -> Self {
        self.close = Some((name.into(), action));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// A part of a path; the last one is where you are.
#[derive(Clone)]
pub struct Crumb<T> {
    pub name: Text,
    pub action: T,
}

#[derive(Clone)]
pub struct Tab<T> {
    pub name: Text,
    pub action: T,
    pub close: T,
    /// It has something that is not saved: a dot before its name.
    pub unsaved: bool,
    /// The pointer is over it: its cross shows, as the active one's always does.
    pub pointed: bool,
    pub mark: Option<Mark>,
}

/// What a tab says before its name (the Terminal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A glyph, and what it means.
    Glyph(Symbol, &'static str),
    /// Something runs in it: a part of a ring that stands still.
    Runs,
}

impl Mark {
    fn says(self) -> &'static str {
        match self {
            Self::Glyph(_, says) => says,
            Self::Runs => "Running",
        }
    }
}

/// `Mark::Runs`: a ring with a part of it in the accent, from the top on.
struct Ring {
    track: sash_theme::Color,
    part: sash_theme::Color,
}

impl Painter for Ring {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let size = rect.w.min(rect.h).max(0) as u32;
        let s = size as f32 / 24.0;
        let (middle, radius, half) = (size as f32 / 2.0, RING.0 * s, RING.1 * s / 2.0);
        let mut both = [
            vec![0u8; (size * size) as usize],
            vec![0; (size * size) as usize],
        ];
        for (i, _) in vec![(); (size * size) as usize].iter().enumerate() {
            let (x, y) = (i as u32 % size, i as u32 / size);
            let (dx, dy) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
            let cover = (half + 0.5 - (dx.hypot(dy) - radius).abs()).clamp(0.0, 1.0);
            // Turned so that the top is 0, clockwise.
            let turn = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            let on = usize::from(turn < RING.2);
            both[on][i] = (cover * 255.0).round() as u8;
        }
        for (alpha, ink) in both.iter().zip([self.track, self.part]) {
            canvas.mask(alpha, size, rect.x, rect.y, crate::theme::color(ink));
        }
    }
}

impl<T: Clone> Tab<T> {
    fn row(&self) -> Row<T> {
        let mut row = Row::new(self.name.clone(), self.action.clone());
        if let Some(Mark::Glyph(symbol, _)) = self.mark {
            row = row.glyph(symbol);
        }
        row.keys(match self.mark {
            _ if self.unsaved => UNSAVED,
            Some(Mark::Runs) => Mark::Runs.says(),
            _ => "",
        })
    }
}

/// Something in the bar.
#[derive(Clone)]
pub enum Thing<T> {
    Button(Button<T>),
    Choice(Choice<T>),
    Field(Field<T>),
    /// The page's name (Settings): it drags the window like the bar.
    Label(Text),
    /// The same with a glyph before it (the Terminal: "Administrator").
    Sign(Symbol, Text),
    /// A path, at the left only. What does not fit is cut from the start. With the second,
    /// the room after it is a button too (up to the 55 to drag): what it is called and does
    /// ("Type a path").
    Crumbs(Vec<Crumb<T>>, Option<(Text, T)>),
    /// At the left only: the tabs, which one shows, and the first one in the bar (the wheel
    /// moves it; None: the one that shows is there). Those that do not fit are in the menu.
    Tabs(Vec<Tab<T>>, usize, Option<usize>),
    /// Something the app draws itself, this wide: an empty stack 28 high in `Built::own`
    /// (Gallery's size slider). Left out where it does not fit.
    Own(i32, T),
    /// Nothing, this wide: more than the 3 between two things.
    Space(i32),
}

/// What an app has in its bar.
pub struct Bar<T> {
    /// The left's things start no further left than this (Files' over its files, not its
    /// sidebar), unless one of them would not fit; 0: right after the buttons.
    pub from: i32,
    pub left: Vec<Thing<T>>,
    pub middle: Option<Thing<T>>,
    /// Without the menu's three dots, which are always the last.
    pub right: Vec<Thing<T>>,
    /// What the three dots do: the app opens its menu.
    pub menu: T,
    /// The app has rows of its own for it (else the dots show only while something does
    /// not fit).
    pub has_menu: bool,
    pub menu_open: bool,
}

/// What `add` made.
pub struct Built<T> {
    pub row: NodeId,
    /// Every control and what it does.
    pub controls: Vec<(NodeId, T)>,
    /// The text fields and their action (`Ui::set_field_edit` after a build).
    pub fields: Vec<(NodeId, T)>,
    /// The places of `Thing::Own`.
    pub own: Vec<(NodeId, T)>,
    /// What did not fit, for the top of the menu.
    pub moved: Vec<Row<T>>,
}

impl<T> Built<T> {
    /// What to tell the compositor is the app's (`Ctl::set_bar_items`): its controls, or
    /// the whole row while something over the page closes on a press beside it.
    pub fn items(&self, ui: &Ui, place: Place, covered: bool) -> Vec<Rect> {
        if place.buttons.is_none() {
            return Vec::new();
        }
        let rect = |n: NodeId| ui.tree().get(n).map(|n| n.rect());
        if covered {
            return rect(self.row).into_iter().collect();
        }
        self.controls
            .iter()
            .chain(&self.own)
            .filter_map(|(n, _)| rect(*n))
            .filter(|r| r.w > 0 && r.h > 0)
            .collect()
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

fn icon(icons: &Icons, symbol: Symbol) -> Rc<dyn IconSource> {
    SymbolIcon::new(icons.clone(), symbol)
}

/// How a thing is made: as it is, or as the narrow one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Full,
    One,
}

struct Maker<'a, T> {
    ui: &'a mut Ui,
    icons: &'a Icons,
    row: NodeId,
    /// The window is in front: else everything goes to the quieter ink, together.
    focused: bool,
    /// The bar has a tone of the app's own: its inks, strong and quiet.
    inks: Option<[sash_theme::Color; 2]>,
    controls: Vec<(NodeId, T)>,
    fields: Vec<(NodeId, T)>,
    own: Vec<(NodeId, T)>,
}

impl<T: Clone> Maker<'_, T> {
    fn ink(&self, strong: bool) -> TextLevel {
        if let Some([bright, quiet]) = self.inks {
            TextLevel::Fixed(if strong && self.focused {
                bright
            } else {
                quiet
            })
        } else if strong && self.focused {
            TextLevel::Primary
        } else {
            TextLevel::Secondary
        }
    }

    fn control(&mut self, parent: NodeId, node: Node, action: &T) -> NodeId {
        let id = self.ui.add(parent, node);
        self.controls.push((id, action.clone()));
        id
    }

    fn words(&mut self, parent: NodeId, text: Text, style: TextStyle, level: TextLevel) -> NodeId {
        let node = Node::label(text).text_style(style).level(level);
        self.ui.add(parent, node)
    }

    fn button(&mut self, b: &Button<T>) -> NodeId {
        let mut node = Node::row()
            .height(Size::Fixed(CONTROL))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(b.name.clone())
            .disabled(b.disabled);
        if b.words {
            let side = if b.danger {
                BUTTON_PADDING
            } else {
                TEXT_PADDING
            };
            node = match b.glyph {
                Some(_) => node
                    .padding(insets(0, BOTH_PADDING.1, 0, BOTH_PADDING.0))
                    .spacing(BOTH_GAP),
                None => node.padding(insets(0, side, 0, side)),
            };
        } else {
            let side = (CONTROL - GLYPH) / 2;
            node = node
                .width(Size::Fixed(CONTROL))
                .padding(insets(0, side, 0, side));
        }
        if let Some(on) = b.on {
            node = node.checked(on);
            if on {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
        }
        if b.accent && !b.disabled {
            node = node.fill(Paint::Accent);
        }
        let id = self.control(self.row, node.at(0, TOP), &b.action);
        let strong = !b.disabled && (!b.words || b.on != Some(false));
        let level = match () {
            () if b.accent && !b.disabled => TextLevel::OnAccent,
            () if b.danger && !b.disabled && self.focused => TextLevel::Danger,
            () => self.ink(strong),
        };
        if let Some(glyph) = &b.glyph {
            let size = if b.words { BOTH_GLYPH } else { GLYPH };
            let node = Node::icon(glyph.source(self.icons));
            self.ui.add(id, node.icon_size(size).level(level));
        }
        if b.words {
            let strong = b.glyph.is_some() || b.accent || (b.danger && !b.disabled);
            let style = if strong {
                TextStyle::HEADER
            } else {
                TextStyle::LABEL
            };
            self.words(id, b.name.clone(), style, level);
        }
        id
    }

    /// One button with the chosen name and a chevron.
    fn one(&mut self, c: &Choice<T>) -> NodeId {
        let value = c
            .chosen
            .and_then(|i| c.options.get(i))
            .map_or_else(|| c.name.clone(), |(name, _)| name.clone());
        let mut node = Node::row()
            .height(Size::Fixed(CONTROL))
            .padding(insets(0, BUTTON_PADDING, 0, BUTTON_PADDING))
            .spacing(BUTTON_GAP)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(c.name.clone())
            .checked(c.is_open)
            .access_role(AccessRole::ComboBox)
            .value_text(value.clone())
            .expanded(c.is_open);
        if c.is_open {
            node = node.fill(Paint::Overlay(Overlay::Strong));
        }
        let id = self.control(self.row, node.at(0, TOP), &c.open);
        let level = self.ink(true);
        self.words(id, value, TextStyle::LABEL, level);
        let chevron = Node::icon(icon(self.icons, Symbol::ChevronDown));
        self.ui
            .add(id, chevron.icon_size(CHEVRON).level(TextLevel::Secondary));
        id
    }

    fn segments(&mut self, c: &Choice<T>) -> NodeId {
        let look = Segments {
            fill: Paint::Overlay(Overlay::Strong),
            radius: RADIUS,
            on: self.ink(true),
            off: self.ink(false),
        };
        let group = self.ui.add(
            self.row,
            Node::row()
                .at(0, TOP)
                .height(Size::Fixed(CONTROL))
                .spacing(GAP)
                .align(Align::Center)
                .segments(look)
                .group()
                .named(c.name.clone())
                .access_role(AccessRole::RadioGroup),
        );
        for (i, (name, action)) in c.options.iter().enumerate() {
            let on = c.chosen == Some(i);
            let node = Node::row()
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, TEXT_PADDING, 0, TEXT_PADDING))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name.clone())
                .checked(on)
                .access_role(AccessRole::RadioButton);
            let id = self.control(group, node, action);
            let level = self.ink(on);
            self.words(id, name.clone(), TextStyle::LABEL, level);
        }
        group
    }

    fn field(&mut self, f: &Field<T>, width: i32) -> NodeId {
        let glyph = f.search.then(|| icon(self.icons, Symbol::Search));
        let mut node = Node::text_field(f.name.clone(), glyph)
            .small()
            .height(Size::Fixed(CONTROL))
            .disabled(f.disabled);
        if f.search {
            node = node.access_role(AccessRole::SearchField);
        }
        if let Some(limit) = f.limit {
            node = node.limit(limit);
        }
        let Some((name, close)) = &f.close else {
            let node = node.width(Size::Fixed(width)).at(0, TOP);
            let id = self.control(self.row, node, &f.action);
            return self.typed(id, f, id);
        };
        // The plate is a row's, with the field and the cross on it.
        let plate = Node::row()
            .at(0, TOP)
            .width(Size::Fixed(width))
            .height(Size::Fixed(CONTROL))
            .padding(insets(0, FIELD_PADDING.1, 0, FIELD_PADDING.0))
            .align(Align::Center)
            .radius(RADIUS)
            .fill(Paint::Overlay(Overlay::Pressed));
        let plate = self.ui.add(self.row, plate);
        let id = self.control(plate, node.bare().width(Size::Flex(1)), &f.action);
        let side = (CROSS - CROSS_GLYPH) / 2;
        let cross = Node::row()
            .width(Size::Fixed(CROSS))
            .height(Size::Fixed(CROSS))
            .padding(insets(0, side, 0, side))
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(name.clone());
        let cross = self.control(plate, cross, close);
        let level = self.ink(true);
        let glyph = Node::icon(icon(self.icons, Symbol::Close));
        self.ui
            .add(cross, glyph.icon_size(CROSS_GLYPH).level(level));
        self.typed(id, f, plate)
    }

    /// The field holds its text; what is placed in the bar is `whole`.
    fn typed(&mut self, id: NodeId, f: &Field<T>, whole: NodeId) -> NodeId {
        self.ui.set_field_text(id, &f.text);
        self.fields.push((id, f.action.clone()));
        whole
    }

    fn crumbs(&mut self, crumbs: &[Crumb<T>]) -> NodeId {
        let holder = self.ui.add(
            self.row,
            Node::row()
                .at(0, TOP)
                .height(Size::Fixed(CONTROL))
                .spacing(CRUMB_GAP)
                .align(Align::Center),
        );
        for (i, c) in crumbs.iter().enumerate() {
            if i > 0 {
                let chevron = Node::icon(icon(self.icons, Symbol::ChevronRight));
                let level = TextLevel::Secondary;
                self.ui.add(holder, chevron.icon_size(CHEVRON).level(level));
            }
            let last = i + 1 == crumbs.len();
            let node = Node::row()
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, CRUMB_PADDING, 0, CRUMB_PADDING))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(c.name.clone());
            let id = self.control(holder, node, &c.action);
            let style = if last {
                TextStyle::HEADER
            } else {
                TextStyle::LABEL
            };
            let level = self.ink(last);
            self.words(id, c.name.clone(), style, level);
        }
        holder
    }

    fn tabs(
        &mut self,
        tabs: &[Tab<T>],
        shown: std::ops::Range<usize>,
        at: usize,
        w: i32,
    ) -> NodeId {
        let holder = self.ui.add(
            self.row,
            Node::row()
                .at(0, TOP)
                .height(Size::Fixed(CONTROL))
                .spacing(GAP),
        );
        for (i, tab) in tabs.iter().enumerate() {
            if !shown.contains(&i) {
                continue;
            }
            let active = i == at;
            let cell = self.ui.add(
                holder,
                Node::stack()
                    .width(Size::Fixed(w))
                    .height(Size::Fixed(CONTROL))
                    .align(Align::Start),
            );
            let mut node = Node::row()
                .width(Size::Fixed(w))
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, TAB_PADDING, 0, TAB_PADDING))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(tab.name.clone())
                .selected(active);
            if tab.unsaved {
                node = node.description(UNSAVED);
            } else if let Some(mark) = tab.mark {
                node = node.description(mark.says());
            }
            if active {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.control(cell, node, &tab.action);
            let level = self.ink(active);
            // Centred; a long name is cut at its end.
            self.ui.add(id, Node::spacer());
            if let Some(mark) = tab.mark {
                let node = match mark {
                    Mark::Glyph(symbol, _) => Node::icon(icon(self.icons, symbol))
                        .icon_size(TAB_GLYPH)
                        .level(level),
                    Mark::Runs => {
                        let tokens = self.ui.theme().tokens;
                        let ring = Ring {
                            track: tokens.overlay(Overlay::Strong),
                            part: tokens.accent,
                        };
                        Node::row()
                            .width(Size::Fixed(TAB_RING))
                            .height(Size::Fixed(TAB_RING))
                            .painter(Rc::new(ring))
                    }
                };
                self.ui.add(id, node);
                let gap = Node::row().width(Size::Fixed(TAB_GAP));
                self.ui.add(id, gap.height(Size::Fixed(1)));
            }
            self.words(id, tab.name.clone(), TextStyle::LABEL, level);
            self.ui.add(id, Node::spacer());
            if tab.unsaved {
                let dot = Node::row()
                    .at((TAB_PADDING - DOT) / 2, (CONTROL - DOT) / 2)
                    .width(Size::Fixed(DOT))
                    .height(Size::Fixed(DOT))
                    .radius(DOT as f32 / 2.0)
                    .fill(Paint::Text(level));
                self.ui.add(cell, dot);
            }
            if active || tab.pointed {
                let box_ = TAB_PADDING - 2;
                let side = (box_ - CHEVRON) / 2;
                let cross = Node::row()
                    .at(w - box_ - 1, (CONTROL - box_) / 2)
                    .width(Size::Fixed(box_))
                    .height(Size::Fixed(box_))
                    .padding(insets(0, side, 0, side))
                    .align(Align::Center)
                    .radius(RADIUS - 2.0)
                    .pressable(match &tab.name {
                        Text::Own(name) => format!("Close {name}").into(),
                        Text::Client(name) => Text::Client(name.prefixed("Close")),
                    });
                let id = self.control(cell, cross, &tab.close);
                let glyph = Node::icon(icon(self.icons, Symbol::Close));
                self.ui
                    .add(id, glyph.icon_size(CHEVRON).level(TextLevel::Secondary));
            }
        }
        holder
    }

    fn make(&mut self, thing: &Thing<T>, form: Form, room: i32) -> NodeId {
        match thing {
            Thing::Button(b) => self.button(b),
            Thing::Choice(c) if form == Form::One || c.always_one => self.one(c),
            Thing::Choice(c) => self.segments(c),
            Thing::Field(f) if form == Form::One => {
                let b = Button::glyph(Symbol::Search, f.name.clone(), f.open.clone());
                self.button(&b.disabled(f.disabled))
            }
            Thing::Field(f) => self.field(f, f.width.min(room.max(FIELD_LEAST))),
            Thing::Label(text) => {
                let level = self.ink(true);
                let node = Node::label(text.clone())
                    .text_style(TextStyle::LABEL)
                    .level(level);
                let node = Node::row()
                    .height(Size::Fixed(CONTROL))
                    .align(Align::Center)
                    .with_child_width(room, node);
                let (holder, node) = node;
                let id = self.ui.add(self.row, holder.at(0, TOP));
                self.ui.add(id, node);
                id
            }
            Thing::Sign(symbol, text) => {
                let level = self.ink(true);
                let node = Node::row()
                    .at(0, TOP)
                    .height(Size::Fixed(CONTROL))
                    .spacing(BOTH_GAP)
                    .align(Align::Center);
                let id = self.ui.add(self.row, node);
                let glyph = Node::icon(icon(self.icons, *symbol)).icon_size(BOTH_GLYPH);
                let glyph = glyph.level(level);
                if form == Form::One {
                    // The words do not fit: the glyph still says it.
                    self.ui.add(id, glyph.named(text.clone()));
                    return id;
                }
                self.ui.add(id, glyph);
                let words = Node::label(text.clone()).text_style(TextStyle::LABEL);
                self.ui.add(id, words.level(level));
                id
            }
            Thing::Crumbs(all, typed) => {
                // From the end: as many as there is room for, where you are always.
                let mut first = all.len().saturating_sub(1);
                while first > 0 && self.crumbs_width(&all[first - 1..]) <= room {
                    first -= 1;
                }
                let id = self.crumbs(&all[first..]);
                let left = room - self.ui.natural_size_of(id).0 - CRUMB_GAP;
                if let Some((name, action)) = typed.as_ref().filter(|_| left > 0) {
                    let space = Node::row()
                        .width(Size::Fixed(left))
                        .height(Size::Fixed(CONTROL))
                        .radius(RADIUS)
                        .pressable(name.clone());
                    self.control(id, space, action);
                } else if left + CRUMB_GAP < 0 {
                    self.ui.set_width(id, Size::Fixed(room.max(1)));
                }
                id
            }
            Thing::Own(width, action) => {
                let node = Node::stack()
                    .at(0, TOP)
                    .width(Size::Fixed(*width))
                    .height(Size::Fixed(CONTROL));
                let id = self.ui.add(self.row, node);
                self.own.push((id, action.clone()));
                id
            }
            Thing::Space(width) => {
                let node = Node::row().at(0, TOP).width(Size::Fixed(*width));
                self.ui.add(self.row, node.height(Size::Fixed(CONTROL)))
            }
            Thing::Tabs(tabs, at, first) => {
                let (shown, w) = tabs_shown(tabs.len(), *at, *first, room);
                self.tabs(tabs, shown, *at, w)
            }
        }
    }

    /// How wide it is when there is room for all of it.
    fn width(&mut self, thing: &Thing<T>) -> i32 {
        self.measured(|m| m.make(thing, Form::Full, i32::MAX / 4))
    }

    fn crumbs_width(&mut self, crumbs: &[Crumb<T>]) -> i32 {
        self.measured(|m| m.crumbs(crumbs))
    }

    /// Made, measured and taken away again.
    fn measured(&mut self, make: impl FnOnce(&mut Self) -> NodeId) -> i32 {
        let kept = (self.controls.len(), self.fields.len(), self.own.len());
        let id = make(self);
        let width = self.ui.natural_size_of(id).0;
        self.ui.remove(id);
        self.controls.truncate(kept.0);
        self.fields.truncate(kept.1);
        self.own.truncate(kept.2);
        width
    }

    fn one_width(&mut self, thing: &Thing<T>) -> i32 {
        self.measured(|m| m.make(thing, Form::One, 0))
    }

    /// (as wide as it likes, the least it can be).
    fn measure(&mut self, thing: &Thing<T>) -> (i32, i32) {
        match thing {
            Thing::Tabs(tabs, ..) => {
                let n = tabs.len() as i32;
                ((n * (TAB + GAP) - GAP).max(0), TAB_LEAST.min(n * TAB))
            }
            Thing::Crumbs(all, typed) => {
                let least = self.crumbs_width(&all[all.len().saturating_sub(1)..]);
                let all = if typed.is_some() {
                    FILL
                } else {
                    self.crumbs_width(all)
                };
                (all, least.min(TAB_LEAST))
            }
            Thing::Field(f) => (f.width, FIELD_LEAST.min(f.width)),
            Thing::Label(_) => {
                let w = self.width(thing);
                (w, LABEL_LEAST.min(w))
            }
            _ => {
                let w = self.width(thing);
                (w, w)
            }
        }
    }
}

impl Node {
    /// (A row, and its label no wider than `room`.)
    fn with_child_width(self, room: i32, label: Node) -> (Node, Node) {
        if room < i32::MAX / 4 {
            (self.width(Size::Fixed(room)), label.width(Size::Flex(1)))
        } else {
            (self, label)
        }
    }
}

/// Which tabs show in `room`, from `first` or around the one that is active, and how wide each is.
fn tabs_shown(
    n: usize,
    active: usize,
    first: Option<usize>,
    room: i32,
) -> (std::ops::Range<usize>, i32) {
    if n == 0 {
        return (0..0, 0);
    }
    let fit = (((room + GAP) / (TAB_LEAST + GAP)).max(1) as usize).min(n);
    let first = first.unwrap_or(active.saturating_sub(fit - 1)).min(n - fit);
    let width = ((room + GAP) / fit as i32 - GAP).clamp(1, TAB);
    (first..first + fit, width)
}

/// How the bar is laid out: what is left out at each side, the middle's form, and where
/// it is.
struct Plan {
    left: usize,
    right: usize,
    middle: Option<(Form, i32, i32)>,
    dots: bool,
    /// The room of the left's last thing that can shrink.
    room: i32,
}

/// Adds the bar as a row 34 high and the window's width to `parent` (first in the page's
/// column).
pub fn add<T: Clone>(
    ui: &mut Ui,
    parent: NodeId,
    icons: &Icons,
    bar: &Bar<T>,
    place: Place,
) -> Built<T> {
    let width = ui.logical_size().0;
    add_in(ui, parent, icons, bar, place, width)
}

/// The bar in the window's first `width` px only: what stands beside it goes up to the
/// window's top (Calculator's history).
pub fn add_in<T: Clone>(
    ui: &mut Ui,
    parent: NodeId,
    icons: &Icons,
    bar: &Bar<T>,
    place: Place,
    width: i32,
) -> Built<T> {
    add_with(ui, parent, icons, bar, place, width, None)
}

/// The bar on a tone of the app's own (`Ctl::set_bar_tone`), in the inks that are read on
/// it, strong and quiet; a window whose bar is not the app's gets the tone here.
pub fn add_toned<T: Clone>(
    ui: &mut Ui,
    parent: NodeId,
    icons: &Icons,
    bar: &Bar<T>,
    place: Place,
    tone: sash_theme::Color,
    inks: [sash_theme::Color; 2],
) -> Built<T> {
    let width = ui.logical_size().0;
    add_with(ui, parent, icons, bar, place, width, Some((tone, inks)))
}

fn add_with<T: Clone>(
    ui: &mut Ui,
    parent: NodeId,
    icons: &Icons,
    bar: &Bar<T>,
    place: Place,
    width: i32,
    own: Option<(sash_theme::Color, [sash_theme::Color; 2])>,
) -> Built<T> {
    ui.begin_batch();
    let mut node = Node::stack()
        .width(Size::Flex(1))
        .height(Size::Fixed(HEIGHT))
        .align(Align::Start);
    if place.buttons.is_none() {
        let tone = own.map_or_else(|| ui.theme().tokens.bar(place.focused), |(tone, _)| tone);
        node = node.fill(Paint::Token(tone)).radius(0.0);
    }
    let row = ui.add(parent, node);
    ui.set_flush_in(row);
    let mut m = Maker {
        ui,
        icons,
        row,
        focused: place.focused,
        inks: own.map(|(_, inks)| inks),
        controls: Vec::new(),
        fields: Vec::new(),
        own: Vec::new(),
    };
    let mut left: Vec<_> = bar.left.iter().map(|t| m.measure(t)).collect();
    let right: Vec<_> = bar.right.iter().map(|t| m.measure(t).0).collect();
    let middle = bar.middle.as_ref().map(|t| {
        let one = match t {
            Thing::Choice(_) | Thing::Field(_) | Thing::Sign(..) => m.one_width(t),
            // A name that does not fit is left out.
            _ => 0,
        };
        (m.measure(t), one)
    });
    let plan_of =
        |start: i32, left: &[(i32, i32)]| plan(width, start, left, middle, &right, bar.has_menu);
    let mut start = place.start().max(bar.from);
    let mut plan = plan_of(start, &left);
    if plan.left < left.len() || width - start < DRAG + 2 * CONTROL {
        // Too narrow for its own place: right after the buttons.
        start = place.start();
        plan = plan_of(start, &left);
    }
    // Before one of the left's goes, a glyph with words is the glyph alone.
    let mut short = false;
    if plan.left < left.len() {
        let both = |t: &Thing<T>| matches!(t, Thing::Button(b) if b.words && b.glyph.is_some());
        for (thing, w) in bar.left.iter().zip(&mut left) {
            if both(thing) {
                *w = (CONTROL, CONTROL);
                short = true;
            }
        }
        plan = plan_of(start, &left);
    }

    let mut moved = Vec::new();
    // What is made: left, middle, right, as the Tab key goes.
    let mut x = start;
    for (i, thing) in bar.left.iter().enumerate() {
        if i >= plan.left {
            moved.extend(rows_of(thing));
            continue;
        }
        let shrinks = left[i].1 < left[i].0;
        let room = if shrinks { plan.room } else { left[i].0 };
        let id = match thing {
            Thing::Button(b) if short && b.glyph.is_some() => m.button(&Button {
                words: false,
                ..b.clone()
            }),
            _ => m.make(thing, Form::Full, room),
        };
        if let Thing::Tabs(tabs, at, first) = thing {
            let (shown, _) = tabs_shown(tabs.len(), *at, *first, room);
            let hidden = tabs.iter().enumerate().filter(|(i, _)| !shown.contains(i));
            moved.extend(hidden.map(|(_, t)| t.row()));
        }
        m.ui.set_at(id, x, TOP);
        x += m.ui.natural_size_of(id).0 + GAP;
    }
    if let (Some(thing), Some((form, at, w))) = (&bar.middle, plan.middle) {
        let id = m.make(thing, form, w);
        m.ui.set_at(id, at, TOP);
    } else if let Some(thing) = &bar.middle {
        moved.extend(rows_of(thing));
    }
    let shown = bar.right.len() - plan.right;
    let dots = plan.dots.then_some(CONTROL);
    let total: i32 = right[plan.right..]
        .iter()
        .chain(&dots)
        .map(|w| w + GAP)
        .sum();
    let mut x = width - END - (total - GAP).max(0);
    for (i, thing) in bar.right.iter().enumerate() {
        if i < bar.right.len() - shown {
            moved.extend(rows_of(thing));
            continue;
        }
        let id = m.make(thing, Form::Full, right[i]);
        m.ui.set_at(id, x, TOP);
        x += right[i] + GAP;
    }
    if plan.dots {
        let b = Button::glyph(Symbol::More, "Menu", bar.menu.clone()).on(bar.menu_open);
        let id = m.button(&b);
        m.ui.set_at(id, x, TOP);
    }
    let (controls, fields, own) = (m.controls, m.fields, m.own);
    ui.end_batch();
    Built {
        row,
        controls,
        fields,
        own,
        moved,
    }
}

/// A thing's rows in the menu.
fn rows_of<T: Clone>(thing: &Thing<T>) -> Vec<Row<T>> {
    match thing {
        Thing::Button(b) => vec![b.row()],
        Thing::Choice(c) => {
            let rows = c.rows().into_iter();
            rows.filter_map(|e| match e {
                Entry::Row(r) => Some(r),
                _ => None,
            })
            .collect()
        }
        Thing::Field(f) => vec![Row {
            glyph: Some(Symbol::Search.into()),
            disabled: f.disabled,
            ..Row::new(f.name.clone(), f.open.clone())
        }],
        Thing::Label(_) | Thing::Sign(..) | Thing::Own(..) | Thing::Space(_) => Vec::new(),
        Thing::Crumbs(all, _) => {
            let row = |c: &Crumb<T>| Row::new(c.name.clone(), c.action.clone());
            all.iter().map(row).collect()
        }
        Thing::Tabs(all, at, _) => {
            let row = |(i, t): (usize, &Tab<T>)| t.row().checked(i == *at);
            all.iter().enumerate().map(row).collect()
        }
    }
}

/// What fits: first the right's things go into the menu one by one, the first one first,
/// then choices in the middle move off the window's middle as little as they need, then
/// the middle becomes one button, then the left's go, the last one first; at last the
/// middle is left out.
fn plan(
    width: i32,
    start: i32,
    left: &[(i32, i32)],
    middle: Option<((i32, i32), i32)>,
    right: &[i32],
    has_menu: bool,
) -> Plan {
    let (l, r) = (left.len(), right.len());
    let mut steps: Vec<(usize, usize, Option<Form>, bool)> = Vec::new();
    let full = middle.map(|_| Form::Full);
    let one = middle.filter(|(_, one)| *one > 0).map(|_| Form::One);
    // One glyph alone at the right stays: the three dots would take its place.
    let gone = if !has_menu && r == 1 && right[0] <= CONTROL {
        0
    } else {
        r
    };
    steps.extend((0..=gone).map(|gone| (l, gone, full, false)));
    if middle.is_some_and(|((want, min), _)| want == min) {
        steps.push((l, gone, full, true));
    }
    if one.is_some() {
        steps.push((l, gone, one, false));
    }
    steps.extend((0..l).rev().map(|kept| (kept, r, one, false)));
    steps.push((0, r, None, false));
    let last = steps.len() - 1;
    for (i, (kept, gone, form, aside)) in steps.into_iter().enumerate() {
        let dots = has_menu || gone > 0 || kept < l;
        let things: i32 = right[gone..].iter().map(|w| w + GAP).sum();
        let end = width - END - things - if dots { CONTROL + GAP } else { 0 };
        // Where the left's things end at their least, each followed by a gap.
        let least: i32 = left[..kept].iter().map(|(_, w)| w + GAP).sum();
        let from = start + least;
        let place = match (middle, form) {
            (Some(((w, _), _)), Some(form)) if aside => {
                let at = ((width - w) / 2).min(end - w).max(from);
                let free = (at - from).max(end - (at + w));
                (at + w <= end && free >= DRAG).then_some((form, at, w))
            }
            (Some(((want, min), one)), Some(form)) => {
                let (want, min) = if form == Form::One {
                    (one, one)
                } else {
                    (want, min)
                };
                // Centred on the window: as wide as both sides allow, one of them with
                // room to drag.
                let half = (width / 2 - from).min(end - width / 2);
                let mut w = want.min(2 * half);
                let free = |w: i32| {
                    let at = (width - w) / 2;
                    (at - from).max(end - (at + w))
                };
                if min < want {
                    while w > min && free(w) < DRAG {
                        w -= 1;
                    }
                }
                if w < min || free(w) < DRAG {
                    None
                } else {
                    Some((form, (width - w) / 2, w))
                }
            }
            _ => None,
        };
        let fits = if form.is_some() {
            place.is_some()
        } else {
            end - from >= DRAG
        };
        if !fits && i < last {
            continue;
        }
        // What the left's thing that shrinks may take: up to the middle, or the right,
        // less the room to drag.
        let (stop, drag_after) = match place {
            Some((_, at, w)) if end - (at + w) >= DRAG => (at, 0),
            Some((_, at, _)) => (at, DRAG),
            None => (end, DRAG),
        };
        let fixed: i32 = left[..kept]
            .iter()
            .filter(|(w, min)| min == w)
            .map(|(w, _)| w + GAP)
            .sum();
        let most = left[..kept].iter().find(|(w, min)| min < w);
        let room = most.map_or(0, |(w, min)| {
            (stop - drag_after - GAP - start - fixed).clamp(*min, *w)
        });
        return Plan {
            left: kept,
            right: gone,
            middle: place,
            dots,
            room,
        };
    }
    unreachable!("the last step is always taken")
}

// The menus.

/// A row of a menu under the bar.
#[derive(Clone)]
pub struct Row<T> {
    pub action: T,
    pub name: Text,
    pub glyph: Option<Glyph>,
    /// Its keys (or "Not saved" for a tab), at the row's end.
    pub keys: &'static str,
    /// A choice or a switch: a tick while it is on.
    pub checked: Option<bool>,
    pub disabled: bool,
    pub danger: bool,
}

impl<T> Row<T> {
    pub fn new(name: impl Into<Text>, action: T) -> Self {
        Self {
            action,
            name: name.into(),
            glyph: None,
            keys: "",
            checked: None,
            disabled: false,
            danger: false,
        }
    }

    pub fn glyph(mut self, glyph: impl Into<Glyph>) -> Self {
        self.glyph = Some(glyph.into());
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

#[derive(Clone)]
pub enum Entry<T> {
    Row(Row<T>),
    /// A number with less and more beside it (the Terminal's text size): its name, the
    /// number, and the two buttons' names and what they do.
    Stepper {
        name: Text,
        value: Text,
        less: (Text, T),
        more: (Text, T),
    },
    Divider,
}

/// The sidebar's toggle: every app with one has it in the bar while the sidebar is not
/// beside the page, first at the left.
pub fn sidebar_button<T>(sidebar: &Sidebar, action: T) -> Button<T> {
    Button::glyph(Symbol::Sidebar, sidebar.button_name(), action)
        .on(sidebar.shown())
        .keys(sidebar::SHORTCUT)
}

/// "Hide sidebar", last in the app's menu after a line; nothing while its button is in the
/// bar.
pub fn sidebar_entries<T>(sidebar: &Sidebar, action: T) -> Vec<Entry<T>> {
    if !sidebar.docked() {
        return Vec::new();
    }
    let row = Row::new(sidebar.button_name(), action);
    let row = row.glyph(Symbol::Sidebar).keys(sidebar::SHORTCUT);
    vec![Entry::Divider, Entry::Row(row)]
}

/// The app's menu: what did not fit in the bar, then its own rows but those already there.
pub fn entries<T: Clone + PartialEq>(moved: &[Row<T>], own: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut own = own;
    own.retain(|e| match e {
        Entry::Row(r) => moved.iter().all(|m| m.action != r.action),
        Entry::Stepper { .. } | Entry::Divider => true,
    });
    // No line first, last or after another.
    while matches!(own.first(), Some(Entry::Divider)) {
        own.remove(0);
    }
    while matches!(own.last(), Some(Entry::Divider)) {
        own.pop();
    }
    own.dedup_by(|a, b| matches!((a, b), (Entry::Divider, Entry::Divider)));
    let mut out: Vec<Entry<T>> = moved.iter().cloned().map(Entry::Row).collect();
    if !out.is_empty() && !own.is_empty() {
        out.push(Entry::Divider);
    }
    out.extend(own);
    out
}

/// A menu 233 wide on `layer` (a stack over the whole window), 4 under the bar: its right
/// edge on `anchor`'s (the three dots), or centred on it (the middle's button), kept 5
/// inside the window. A long one scrolls. Returns the menu, and the rows and what they do.
pub fn add_menu<T: Clone>(
    ui: &mut Ui,
    layer: NodeId,
    anchor: Rect,
    centred: bool,
    name: impl Into<Text>,
    entries: &[Entry<T>],
    icons: &Icons,
) -> (NodeId, Vec<(NodeId, T)>) {
    let (w, h) = ui.logical_size();
    let width = MENU_WIDTH.min(w - 2 * END).max(1);
    let x = if centred {
        anchor.x + (anchor.w - width) / 2
    } else {
        anchor.right() - width
    };
    let x = x.min(w - END - width).max(END);
    let top = HEIGHT + MENU_BELOW;
    let mut height = 2 * MENU_PADDING;
    for e in entries {
        height += match e {
            Entry::Row(_) | Entry::Stepper { .. } => MENU_ROW,
            Entry::Divider => 1 + 2 * MENU_DIVIDER.0,
        };
    }
    let height = height.min(h - top - END).max(1);
    let menu = ui.add(
        layer,
        Node::column()
            .at(x, top)
            .width(Size::Fixed(width))
            .height(Size::Fixed(height))
            .padding(Insets::all(MENU_PADDING))
            .fill(Paint::Popover)
            .radius(MENU_RADIUS)
            .ring(Paint::Hairline, 1.0),
    );
    let list = ui.add(
        menu,
        Node::column()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .scrolls("window-bar.menu")
            .group()
            .named(name)
            .access_role(AccessRole::Menu),
    );
    ui.set_flush_in(list);
    // Glyphs have their place when a row of the menu has one.
    let glyphs = entries
        .iter()
        .any(|e| matches!(e, Entry::Row(r) if r.glyph.is_some() || r.checked.is_some()));
    let mut out = Vec::new();
    for e in entries {
        let row = match e {
            Entry::Divider => {
                let (y, x) = MENU_DIVIDER;
                let line = Node::row().width(Size::Flex(1)).padding(insets(y, x, y, x));
                let line = ui.add(list, line);
                let hair = Node::row().width(Size::Flex(1)).height(Size::Fixed(1));
                ui.add(line, hair.fill(Paint::Hairline).radius(0.0));
                continue;
            }
            Entry::Stepper {
                name,
                value,
                less,
                more,
            } => {
                let row = Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(MENU_ROW))
                    .padding(insets(0, STEPPER_END, 0, MENU_GAP))
                    .align(Align::Center);
                let row = ui.add(list, row);
                let label = Node::label(name.clone()).text_style(TextStyle::LABEL);
                ui.add(row, label.width(Size::Flex(1)));
                let mut step = |ui: &mut Ui, (name, action): &(Text, T), symbol: Symbol| {
                    let side = (CONTROL - CROSS_GLYPH) / 2;
                    let button = Node::row()
                        .width(Size::Fixed(CONTROL))
                        .height(Size::Fixed(CONTROL))
                        .padding(insets(0, side, 0, side))
                        .align(Align::Center)
                        .radius(RADIUS)
                        .pressable(name.clone())
                        .access_role(AccessRole::MenuItem);
                    let id = ui.add(row, button);
                    ui.add(id, Node::icon(icon(icons, symbol)).icon_size(CROSS_GLYPH));
                    out.push((id, action.clone()));
                };
                step(ui, less, Symbol::Minimize);
                let number = Node::row().width(Size::Fixed(CONTROL)).align(Align::Center);
                let number = ui.add(row, number);
                ui.add(number, Node::spacer().height(Size::Fixed(1)));
                ui.add(
                    number,
                    Node::label(value.clone()).text_style(TextStyle::LABEL),
                );
                ui.add(number, Node::spacer().height(Size::Fixed(1)));
                step(ui, more, Symbol::Plus);
                continue;
            }
            Entry::Row(row) => row,
        };
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(MENU_ROW))
            .padding(insets(0, MENU_GAP, 0, MENU_GAP))
            .spacing(MENU_GAP)
            .align(Align::Center)
            .radius(RADIUS)
            .pressable(row.name.clone())
            .disabled(row.disabled)
            .access_role(AccessRole::MenuItem);
        if let Some(on) = row.checked {
            node = node.checked(on).access_role(AccessRole::MenuItemRadio);
        }
        if !row.keys.is_empty() {
            node = node.description(row.keys);
        }
        let id = ui.add(list, node);
        out.push((id, row.action.clone()));
        let glyph = match (row.checked, &row.glyph) {
            (Some(true), _) => Some(Symbol::Check.into()),
            (_, glyph) => glyph.clone(),
        };
        match glyph {
            Some(g) => {
                let node = Node::icon(g.source(icons)).icon_size(GLYPH);
                ui.add(id, node.level(TextLevel::Secondary));
            }
            None if glyphs => {
                let empty = Node::row().width(Size::Fixed(GLYPH));
                ui.add(id, empty.height(Size::Fixed(GLYPH)));
            }
            None => {}
        }
        let level = match (row.disabled, row.danger) {
            (true, _) => TextLevel::Secondary,
            (_, true) => TextLevel::Danger,
            _ => TextLevel::Primary,
        };
        let label = Node::label(row.name.clone()).text_style(TextStyle::LABEL);
        ui.add(id, label.level(level).width(Size::Flex(1)));
        if !row.keys.is_empty() {
            let keys = Node::label(row.keys).text_style(TextStyle::SMALL);
            ui.add(id, keys.level(TextLevel::Secondary));
        }
    }
    (menu, out)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::{IconLoader, Surface, Theme, tree::Tree};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum T {
        Back,
        Forward,
        Path,
        Size,
        Crumb(usize),
        Tab(usize),
        CloseTab,
        View(usize),
        Views,
        Search,
        OpenSearch,
        New,
        End,
        Menu,
    }

    fn choice() -> Thing<T> {
        let names = ["Day", "Week", "Month", "Schedule"];
        Thing::Choice(Choice {
            name: "View".into(),
            options: names
                .iter()
                .enumerate()
                .map(|(i, n)| (Text::from(*n), T::View(i)))
                .collect(),
            chosen: Some(1),
            open: T::Views,
            is_open: false,
            always_one: false,
        })
    }

    fn field(name: &'static str, width: i32) -> Thing<T> {
        Thing::Field(Field::search(name, "", width, T::Search, T::OpenSearch))
    }

    fn glyph(symbol: Symbol, name: &'static str, action: T) -> Thing<T> {
        Thing::Button(Button::glyph(symbol, name, action))
    }

    /// The bars of the design's apps.
    fn bars() -> Vec<(&'static str, Bar<T>)> {
        let bar = |left, middle, right| Bar {
            from: 0,
            left,
            middle,
            right,
            menu: T::Menu,
            has_menu: true,
            menu_open: false,
        };
        let crumb = |i: usize, n: &str| Crumb {
            name: Text::from(n.to_owned()),
            action: T::Crumb(i),
        };
        let tab = |i: usize| Tab {
            name: Text::from(format!("A document with a long name {i}.md")),
            action: T::Tab(i),
            close: T::CloseTab,
            unsaved: i.is_multiple_of(2),
            pointed: i == 3,
            mark: None,
        };
        let search = || glyph(Symbol::Search, "Search", T::Search);
        vec![
            (
                "files",
                bar(
                    vec![
                        glyph(Symbol::Back, "Back", T::Back),
                        glyph(Symbol::Forward, "Forward", T::Forward),
                        Thing::Space(2),
                        Thing::Crumbs(
                            vec![
                                crumb(0, "Home"),
                                crumb(1, "Documents"),
                                crumb(2, "A folder"),
                            ],
                            Some(("Type a path".into(), T::Path)),
                        ),
                    ],
                    None,
                    vec![search(), glyph(Symbol::List, "Show as a list", T::New)],
                ),
            ),
            (
                "files, a search",
                Bar {
                    from: 241,
                    ..bar(
                        vec![
                            glyph(Symbol::Back, "Back", T::Back),
                            Thing::Field(
                                Field::search("Search", "lease", 0, T::Search, T::OpenSearch)
                                    .fill()
                                    .close("Stop searching", T::CloseTab),
                            ),
                        ],
                        None,
                        vec![search()],
                    )
                },
            ),
            (
                "files, a path typed",
                bar(
                    vec![Thing::Field(Field::path(
                        "Path",
                        "~/Documents",
                        4096,
                        T::Path,
                        T::Path,
                    ))],
                    None,
                    vec![search()],
                ),
            ),
            (
                "editor",
                bar(
                    vec![Thing::Tabs((0..6).map(tab).collect(), 4, None)],
                    None,
                    vec![glyph(Symbol::Plus, "New file", T::New), search()],
                ),
            ),
            (
                "settings",
                bar(
                    vec![glyph(Symbol::Back, "Back", T::Back)],
                    Some(Thing::Label("Accessibility".into())),
                    vec![],
                ),
            ),
            (
                "calendar",
                bar(
                    vec![glyph(Symbol::Plus, "New event", T::New)],
                    Some(choice()),
                    vec![search()],
                ),
            ),
            (
                "gallery",
                bar(
                    vec![],
                    Some(field("Search by date or name", 233)),
                    vec![
                        Thing::Own(76, T::Size),
                        Thing::Button(Button::words("Select", T::End).on(false)),
                        Thing::Button(Button::words("Save a copy", T::New).accent()),
                    ],
                ),
            ),
            (
                "monitor",
                bar(
                    vec![field("Search processes", 178)],
                    None,
                    vec![
                        choice(),
                        Thing::Button(Button::words("End task", T::End).danger()),
                    ],
                ),
            ),
        ]
    }

    fn ui(width: i32) -> (Ui, Icons) {
        let mut ui = Ui::new(Node::column(), Theme::dark(), Surface::Page);
        ui.resize(width, 300);
        (ui, Rc::new(RefCell::new(IconLoader::system())))
    }

    #[test]
    fn every_width_keeps_room_to_drag_and_nothing_overlaps() {
        for buttons in [Some(102), Some(0), None] {
            let place = Place {
                buttons,
                focused: true,
            };
            for (name, bar) in bars() {
                for width in (300..1100).step_by(13) {
                    let (mut ui, icons) = ui(width);
                    let root = ui.root();
                    let built = add(&mut ui, root, &icons, &bar, place);
                    let what = format!("{name} {width} {buttons:?}");
                    assert_eq!(ui.layout_issues(), Vec::<String>::new(), "{what}");
                    assert!(ui.issues().is_empty(), "{what}");
                    // The things, left to right (a tab's cross lies in its tab).
                    let mut rects: Vec<Rect> = built
                        .controls
                        .iter()
                        .chain(&built.own)
                        .filter(|(_, t)| *t != T::CloseTab)
                        .map(|(n, _)| ui.tree().get(*n).unwrap().rect())
                        .collect();
                    rects.sort_by_key(|r| r.x);
                    let start = place.start();
                    let mut end = start;
                    let mut free = 0;
                    for r in &rects {
                        assert!(r.x >= end && r.w > 0, "{what}: {rects:?}");
                        assert_eq!((r.y, r.h), (TOP, CONTROL), "{what}");
                        free = free.max(r.x - end);
                        end = r.right();
                    }
                    assert!(end <= width - END, "{what}: {rects:?}");
                    free = free.max(width - END - end);
                    assert!(free >= DRAG, "{what}: {free} free");
                    // Everything is there: in the bar or in the menu.
                    let dots = built.controls.iter().any(|(_, t)| *t == T::Menu);
                    assert!(dots, "{what}");
                    let items = built.items(&ui, place, false);
                    assert_eq!(items.is_empty(), buttons.is_none(), "{what}");
                    if buttons.is_some() {
                        let whole = built.items(&ui, place, true);
                        assert_eq!(whole, [Rect::new(0, 0, width, HEIGHT)], "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_middle_is_on_the_windows_middle_and_becomes_one_button() {
        let place = Place {
            buttons: Some(102),
            focused: true,
        };
        let bar = || bars().into_iter().find(|b| b.0 == "calendar").unwrap().1;
        let at = |width: i32| {
            let (mut ui, icons) = ui(width);
            let root = ui.root();
            let built = add(&mut ui, root, &icons, &bar(), place);
            let rect = |t: T| {
                let (n, _) = built.controls.iter().find(|(_, x)| *x == t)?;
                Some(ui.tree().get(*n).unwrap().rect())
            };
            let views = (rect(T::View(0)), rect(T::View(3)));
            let order: Vec<T> = built.controls.iter().map(|c| c.1).collect();
            (
                views,
                rect(T::Views),
                rect(T::New),
                order,
                built.moved.len(),
            )
        };
        let ((Some(first), Some(last)), None, Some(new), order, 0) = at(900) else {
            panic!("all of it at 900");
        };
        assert!((first.x - (900 - last.right())).abs() <= 1);
        assert_eq!(new.x, 113, "the first thing after the buttons");
        // The Tab key: left, middle, right, the menu.
        assert_eq!(order.first(), Some(&T::New));
        assert_eq!(order[order.len() - 2..], [T::Search, T::Menu]);
        let ((None, None), Some(one), _, _, moved) = at(312) else {
            panic!("one button at 312");
        };
        assert!((one.x - (312 - one.right())).abs() <= 1);
        assert!(moved >= 1, "the search is in the menu");
    }

    #[test]
    fn a_menu_fits_a_small_window_and_says_its_keys() {
        for (w, h) in [(900, 600), (300, 200)] {
            let (mut ui, icons) = ui(w);
            ui.resize(w, h);
            let root = ui.root();
            let layer = ui.add(
                root,
                Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .align(Align::Start),
            );
            let own = vec![
                Entry::Row(
                    Row::new("New event", T::New)
                        .glyph(Symbol::Plus)
                        .keys("Ctrl+N"),
                ),
                Entry::Divider,
                Entry::Row(Row::new("A choice", T::Views).checked(true)),
                Entry::Row(Row::new("Off now", T::End).disabled(true)),
            ];
            let moved = [Row::new("Search", T::Search)];
            let entries = entries(&moved, own);
            let anchor = Rect::new(w - 33, 3, 28, 28);
            let (menu, rows) = add_menu(&mut ui, layer, anchor, false, "Menu", &entries, &icons);
            assert_eq!(rows.len(), 4);
            let r = ui.tree().get(menu).unwrap().rect();
            assert_eq!((r.w, r.right(), r.y), (MENU_WIDTH, w - END, HEIGHT + 4));
            assert!(r.bottom() <= h - END);
            let tree: &Tree = ui.tree();
            let first = tree.get(rows[1].0).unwrap();
            assert!(first.access_details().unwrap().description.is_some());
        }
    }

    #[test]
    fn tabs_shrink_then_the_rest_go_to_the_menu() {
        assert_eq!(tabs_shown(2, 0, None, 1000), (0..2, 233));
        let (shown, w) = tabs_shown(6, 5, None, 300);
        assert_eq!(shown, 3..6);
        assert!(w >= TAB_LEAST);
        assert_eq!(tabs_shown(6, 5, Some(1), 300).0, 1..4);
        assert_eq!(tabs_shown(6, 5, Some(9), 300).0, 3..6);
        assert_eq!(tabs_shown(6, 0, None, 10).0, 0..1);
        assert_eq!(tabs_shown(0, 0, None, 300), (0..0, 0));
    }
}
