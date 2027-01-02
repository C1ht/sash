// SPDX-License-Identifier: Apache-2.0

//! The widget tree: plain data with stable ids (owner, after M16: roles, labels, states
//! and the focus model from day one).
//!
//! Every node carries its semantics: the role, the accessible name and the states an
//! assistive technology would read (the AccessKit adapter maps onto this later). An
//! interactive widget without an accessible name is an [`Issue`]; [`crate::Ui`] checks
//! after every change (a panic in debug builds) and tests check every tree they build.
//!
//! Text is [`Text`]: a first-party string or sash-text's untrusted client text. Neither
//! is ever printed with its content by `Debug`, and sash-ui logs nothing.

use std::{borrow::Cow, fmt, rc::Rc};

use sash_text::ClientText;

use crate::{
    geometry::Rect,
    icon::IconSource,
    theme::{Overlay, Surface, TextLevel},
};

/// A widget: its slot in the tree (low 32 bits) and the slot's generation (high 32
/// bits). A removed widget's slot is used again with the next generation, so an id
/// kept after its widget was removed finds nothing, never the widget now in the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) u64);

impl NodeId {
    fn new(slot: u32, generation: u32) -> Self {
        Self(u64::from(generation) << 32 | u64::from(slot))
    }

    pub(crate) fn slot(self) -> usize {
        (self.0 & u64::from(u32::MAX)) as usize
    }

    fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// A place in the tree: the widget in it (none while free) and its generation.
#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// Text shown or announced: a first-party string, or untrusted text from an app.
#[derive(Clone, PartialEq, Eq)]
pub enum Text {
    Own(Cow<'static, str>),
    Client(ClientText),
}

impl Text {
    pub fn is_empty(&self) -> bool {
        match self {
            Text::Own(s) => s.trim().is_empty(),
            Text::Client(c) => c.is_empty(),
        }
    }

    /// The text as sash-text takes it.
    pub fn shaped(&self) -> ClientText {
        match self {
            Text::Own(s) => ClientText::from(s.as_ref()),
            Text::Client(c) => c.clone(),
        }
    }
}

/// Never shows client text: an app's string stays out of every log by construction.
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Text::Own(_) => f.write_str("Text::Own(..)"),
            Text::Client(_) => f.write_str("Text::Client(..)"),
        }
    }
}

impl From<&'static str> for Text {
    fn from(s: &'static str) -> Self {
        Text::Own(Cow::Borrowed(s))
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Text::Own(Cow::Owned(s))
    }
}

impl From<ClientText> for Text {
    fn from(c: ClientText) -> Self {
        Text::Client(c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// A node's size on one axis, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Fixed(i32),
    /// Its content's size.
    Content,
    /// A share of the space left on the parent's main axis (weight); the whole space
    /// on the cross axis.
    Flex(u16),
}

/// Where children sit on a container's cross axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

impl Insets {
    pub const fn all(v: i32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }
}

/// A colour a box is painted with: always a theme token, or a token the app passes
/// (an accent preset's swatch, a theme card's preview).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Surface(Surface),
    Overlay(Overlay),
    Accent,
    /// The accent at a percentage of its alpha (the avatar's 20% and 22%).
    AccentAt(u8),
    Hairline,
    Text(TextLevel),
    /// A text colour at a percentage of its alpha (the line in a split button).
    TextAt(TextLevel, u8),
    Token(sash_theme::Color),
    /// Menus and dialogs inside a window (the popover token).
    Popover,
    /// The danger colour at a percentage of its alpha (a destructive button's 16%).
    DangerAt(u8),
    /// Behind a dialog inside a window (sash-theme's DIALOG_SCRIM).
    Scrim,
}

/// How a container is painted under its children (docs/design.md, "PANELS": fills of
/// white 8%, radii 8, 13 and 21, hairline cards).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decor {
    pub fill: Option<Paint>,
    /// Logical radius; None: the chrome rule (`min(short side x 0.236, 21)`).
    pub radius: Option<f32>,
    /// A ring inside the edge: its paint and logical width.
    pub ring: Option<(Paint, f32)>,
}

/// How a pressable, or the part of it that shows its state, answers the pointer
/// (docs/design.md, "STATES").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Reacts {
    /// 5% over what is there while pointed at, 8% while pressed.
    #[default]
    Fill,
    /// The same, in the shape of the box it is a half of (a split button).
    Half,
    /// Its line takes this paint while pointed at (a checkbox that is not ticked).
    Line(Paint),
    /// Nothing changes (a ticked checkbox).
    Not,
    /// 8% while pressed; pointed at, something in it shows instead (`Node::on_point`).
    Press,
}

/// A picture drawn by an app (a wallpaper thumbnail): premultiplied RGBA at the asked
/// size in device pixels, row by row; None draws nothing.
pub trait PictureSource {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>>;
}

/// What an app paints itself in a container, in the tree's order (the Text Editor's
/// text: under the find bar and the messages above it). `rect` is the container in
/// device pixels; the canvas is clipped to it and carries the scale.
pub trait Painter {
    fn paint(&self, canvas: &mut crate::Canvas, rect: crate::Rect);
}

/// A container's painter (drawn over its fill and picture, under its ring and
/// children).
#[derive(Clone)]
pub struct Painted(pub Rc<dyn Painter>);

impl fmt::Debug for Painted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Painted")
    }
}

/// A container's picture, cover-filling it under its children, cut to its radius.
#[derive(Clone)]
pub struct Picture(pub Rc<dyn PictureSource>);

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Picture")
    }
}

/// How a group of segments shows its choice ([`Node::segments`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segments {
    /// The one fill under them, which slides to the chosen one.
    pub fill: Paint,
    pub radius: f32,
    /// The names: the chosen one's, and the others'.
    pub on: TextLevel,
    pub off: TextLevel,
}

#[derive(Clone, Debug)]
pub struct Container {
    /// None: a stack (children on top of each other).
    pub axis: Option<Axis>,
    /// Drawn as a raised plate (rounded by the chrome rule): the launcher's Recent.
    pub plate: bool,
    pub decor: Decor,
    /// A button made of its children (a quick settings tile, a sidebar row, a
    /// swatch): it takes the pointer and the keyboard, and needs a name.
    pub pressable: bool,
    /// A pressable that stands for an on/off or chosen state (a radio, a selected
    /// swatch, an on tile): announced as pressed.
    pub checked: Option<bool>,
    /// Drawn over the fill, under the ring.
    pub picture: Option<Picture>,
    /// Painted by the app over the picture, under the ring and the children.
    pub painter: Option<Painted>,
    pub spacing: i32,
    pub padding: Insets,
    pub align: Align,
    /// One tab stop; arrows move inside it (roving focus).
    pub group: bool,
    /// A direct child of a pressable that shows the pressable's hover, press and focus
    /// ring in its place (a theme card's preview: the label under it gets no box).
    pub shows_state: bool,
    /// How it shows that it is pointed at and pressed.
    pub reacts: Reacts,
    /// How it is painted while it cannot be used (none: as always, with the secondary
    /// text everything disabled has).
    pub off: Option<Decor>,
    /// An area the app edits itself (the Text Editor's text): it takes focus and a
    /// place in the tab order like a pressable, is announced as a text field, and draws
    /// no hover, press or focus ring (its caret shows focus).
    pub editable: bool,
    /// A row of a page (`rows.rs`): a press anywhere in it works its one control
    /// (`Tree::works`), and it shows that control's hover and press.
    pub whole: bool,
    pub name: Option<Text>,
    /// A vertical scroll container (`Node::scrolls`): its children are laid out at
    /// their own height and moved by the offset kept under this key, which outlives
    /// a page built again.
    pub scroll: Option<&'static str>,
    /// Its children are segments, one of them chosen (`checked`): the group draws the
    /// chosen one's fill and the colours of what is in them, so both can be on their way.
    pub segments: Option<Segments>,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub text: Text,
    pub level: TextLevel,
    pub style: TextStyle,
    /// Drawn at the end (right) of its slot when it fits, else cut at the slot's width
    /// like any label (an info pane's values).
    pub end: bool,
    /// Its slot is as wide as the same text with the widest figures ([`Node::steady`]).
    pub steady: bool,
}

/// The interface font size the type ramp is drawn for (docs/design.md: 13).
pub const BASE_FONT_SIZE: u32 = 13;
/// The interface font sizes the setting font.size offers (owner, 2026-12-12; the sizes
/// M14 compared by eye).
pub const FONT_SIZES: [u32; 3] = [13, 14, 15];

static FONT_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(BASE_FONT_SIZE);

/// Sets the interface font size for the whole process (the setting font.size): every
/// text style scales by `px / 13`. A size not offered is ignored; the app lays out
/// and draws again after it ([`crate::ui::Ui::text_changed`]).
pub fn set_font_size(px: u32) {
    if FONT_SIZES.contains(&px) {
        FONT_SIZE.store(px, std::sync::atomic::Ordering::Relaxed);
    }
}

pub fn font_size() -> u32 {
    FONT_SIZE.load(std::sync::atomic::Ordering::Relaxed)
}

/// A step of the type ramp (docs/design.md: 13, 17, 21, 34; weights 400, 500, 600).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    /// Letter spacing in logical pixels (the lock screen's clock).
    pub tracking: f32,
    /// Slanted (sash-text's synthetic italic: a notification body's `<i>`).
    pub italic: bool,
    /// A line under the text (a notification body's `<u>`).
    pub underline: bool,
}

impl TextStyle {
    /// `size` and `weight`, in the interface typeface (DM Sans).
    pub const fn new(size: f32, weight: u16) -> Self {
        Self {
            size,
            weight,
            tracking: 0.0,
            italic: false,
            underline: false,
        }
    }

    /// The same step with letter spacing (logical pixels).
    pub const fn tracking(self, tracking: f32) -> Self {
        Self { tracking, ..self }
    }

    /// The same step slanted (a synthetic italic).
    pub const fn italic(self) -> Self {
        Self {
            italic: true,
            ..self
        }
    }

    /// The same step with a line under the text.
    pub const fn underlined(self) -> Self {
        Self {
            underline: true,
            ..self
        }
    }

    /// Secondary text, labels, window titles, dates.
    pub const SMALL: TextStyle = TextStyle::new(13.0, 400);
    /// Section headers ("Pinned", "Recent").
    pub const HEADER: TextStyle = TextStyle::new(13.0, 600);
    /// Body and list rows, the default UI size.
    pub const BODY: TextStyle = TextStyle::new(17.0, 400);
    /// The clock.
    pub const CLOCK: TextStyle = TextStyle::new(17.0, 500);
    /// Search text, dialog titles.
    pub const LARGE: TextStyle = TextStyle::new(21.0, 500);
    /// Display, empty states.
    pub const DISPLAY: TextStyle = TextStyle::new(34.0, 600);
    /// A pairing code's digits (docs/design.md, "SETTINGS, mockups 40 to 47": 26/500).
    pub const CODE: TextStyle = TextStyle::new(26.0, 500);
    /// The calendar's time (docs/design.md, "PANELS": 34/500).
    pub const TIME: TextStyle = TextStyle::new(34.0, 500);
    /// Settings' page titles (21/600).
    pub const TITLE: TextStyle = TextStyle::new(21.0, 600);
    /// The calendar's month (17/600).
    pub const SUBTITLE: TextStyle = TextStyle::new(17.0, 600);
    /// Settings' labels and sidebar rows (13/500).
    pub const LABEL: TextStyle = TextStyle::new(13.0, 500);
    /// Week numbers only (the ramp's 11).
    pub const TINY: TextStyle = TextStyle::new(11.0, 400);

    /// The style as drawn: the ramp scaled by the interface font size
    /// ([`set_font_size`]; 13 draws the ramp as it is).
    pub fn text(self) -> sash_text::Style {
        let ratio = font_size() as f32 / BASE_FONT_SIZE as f32;
        sash_text::Style {
            size: self.size * ratio,
            weight: self.weight,
            family: sash_text::Family::default(),
            tracking: self.tracking * ratio,
            slant: self.italic,
        }
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle::SMALL
    }
}

/// One of a dock tile's windows, as the short line under its icon says it (owner,
/// 2026-12-23; docs/design.md, "DOCK"): shape as well as colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The window in front: 21 long, the accent.
    Front,
    /// A window: 5 long.
    Window,
    /// Minimized, or on a workspace that is not shown: 5 long and dim.
    Hidden,
}

/// The marks under a tile, in order; none: not running.
pub type Marks = [Option<Mark>; MARKS];
/// At most this many marks.
pub const MARKS: usize = 3;

/// Where a tile's marks sit: below the icon, or on the dock's outer edge for a dock on
/// the left or the right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkSide {
    #[default]
    Below,
    Left,
    Right,
}

/// The marks' metrics (docs/design.md, "DOCK"): thickness, the lengths, the distance
/// between two and from the icon, the corners.
pub const MARK: i32 = 3;
pub const MARK_FRONT: i32 = 21;
pub const MARK_WINDOW: i32 = 5;
pub const MARK_GAP: i32 = 3;
pub const MARK_OUT: i32 = 5;
pub const MARK_RADIUS: f32 = 2.0;
/// The count over a tile's top right corner (docs/design.md, "DOCK"): how far out, how
/// high, its padding and corners.
pub const COUNT_OUT: i32 = 5;
pub const COUNT_HEIGHT: i32 = 19;
pub const COUNT_PADDING: i32 = 5;
pub const COUNT_RADIUS: f32 = 10.0;
/// What a tile draws outside itself, at most: the lit square (6 at most), the marks and
/// the count.
pub const TILE_OUT: i32 = MARK_OUT + MARK + 2;

/// The lit square behind a tile (docs/design.md, "DOCK"): 8% under the pointer, 12%
/// while its menu or panel is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Halo {
    /// How much bigger than the tile it is on each side.
    pub out: i32,
    pub radius: f32,
}

#[derive(Clone)]
pub struct Icon {
    pub source: Rc<dyn IconSource>,
    /// Logical pixels (square).
    pub size: i32,
    /// The tint of a symbolic icon (None: primary text).
    pub level: Option<TextLevel>,
    /// None: decorative, hidden from assistive technologies.
    pub name: Option<Text>,
}

impl fmt::Debug for Icon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Icon")
            .field("size", &self.size)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Only an icon: no fill until pointed at or pressed (docs/design.md, "BUTTONS").
    Icon,
    /// An app tile: the icon on top, its caption (if shown) under it, the
    /// marks below the icon.
    Tile { caption: bool },
    /// A list row (the launcher's Recent): the icon on the left, the label in 17
    /// px, the detail under it in 13 px secondary.
    Row,
}

#[derive(Clone, Debug)]
pub struct Button {
    pub label: Option<Text>,
    pub icon: Option<Icon>,
    /// The accessible name when it is not the label (an icon-only button).
    pub name: Option<Text>,
    pub style: ButtonStyle,
    /// Tiles only.
    pub marks: Marks,
    pub mark_side: MarkSide,
    /// Tiles only: the lit square of the dock (none: the launcher's cell fill).
    pub halo: Option<Halo>,
    /// Tiles only: its menu or panel is open (the lit square at 12%).
    pub lit: bool,
    /// Tiles only: how much is waiting, over the corner (0: nothing).
    pub count: u32,
    /// Rows only: the second line.
    pub detail: Option<Text>,
    /// Tiles only: a glyph drawn without the stand-in plate (the dock's launcher).
    pub bare: bool,
    /// Icon buttons only: whether it is the chosen one (12%); none: it chooses nothing.
    pub chosen: Option<bool>,
}

/// A slider over `stops` evenly spaced values (docs/design.md, "PANELS": 233 wide,
/// track 5, knob 17).
#[derive(Clone, Debug)]
pub struct Slider {
    pub value: u16,
    pub stops: u16,
    pub name: Option<Text>,
    /// Drawn as a level bar (quick settings' volume and brightness) with this glyph.
    pub bar: Option<BarGlyph>,
    /// The volume and brightness indicator's look of a level bar (none: quick
    /// settings').
    pub look: Option<BarLook>,
    /// A small level bar with no glyph (quick settings' apps: 21 high, radius 8).
    pub compact: bool,
    /// A slider whose middle is zero (Gallery's edit sliders, docs/design.md
    /// "SLIDER"): a mark at the middle, the fill from there to the knob.
    pub centred: bool,
    /// A media seek bar (Gallery's video controls, docs/design.md "GALLERY"): the
    /// track in this colour, the accent up to the value, the smaller knob (13).
    pub seek: Option<sash_theme::Color>,
    /// The dock's panels (docs/design.md, "QUICK SETTINGS (80)"): the wheel moves it;
    /// `Muted` draws the level in the tertiary colour.
    pub line: Option<LineLook>,
    /// How many stops a key, a wheel notch and the pointer move it by (1 with Shift).
    pub step: u16,
}

impl Slider {
    /// Drawn as a level bar: all of it is the track.
    pub(crate) fn is_bar(&self) -> bool {
        self.bar.is_some() || self.compact
    }

    /// The value's share of `width`.
    pub(crate) fn part(&self, width: i32) -> i32 {
        let last = i64::from(self.stops.max(2) - 1);
        (i64::from(width) * i64::from(self.value) / last) as i32
    }

    /// Where the knob is on a slider at `rect`: a seek bar's smaller one runs as far.
    pub(crate) fn knob(&self, rect: Rect) -> Rect {
        let k = self.knob_size();
        let left = rect.x + self.part((rect.w - SLIDER_KNOB).max(0)) + (SLIDER_KNOB - k) / 2;
        Rect::new(left, rect.y + rect.h / 2 - k / 2, k, k)
    }

    fn knob_size(&self) -> i32 {
        if self.seek.is_some() {
            SEEK_KNOB
        } else {
            SLIDER_KNOB
        }
    }

    /// The corners of what the keyboard's ring stands around.
    pub(crate) fn radius(&self) -> f32 {
        match (self.compact, self.is_bar()) {
            (true, _) => COMPACT_BAR_RADIUS,
            (_, true) => LEVEL_BAR_RADIUS,
            _ => self.knob_size() as f32 / 2.0,
        }
    }
}

/// How a panel's slider is drawn (`Slider::line`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineLook {
    Normal,
    Muted,
}

/// A slider with a middle: its mark, 1 x 9 (docs/design.md, "SLIDER").
pub const SLIDER_MIDDLE: (i32, i32) = (1, 9);
/// A seek bar's knob over a picture (docs/design.md, "GALLERY").
pub const SEEK_KNOB: i32 = 13;

/// A level bar as the volume and brightness indicator draws it (docs/design.md,
/// "VOLUME AND BRIGHTNESS INDICATOR"): its own track, a fill never narrower than
/// `floor` (fill = floor + level x (bar - floor)), and a muted state (the muted fill,
/// the glyph in the text colour).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarLook {
    pub floor: i32,
    pub track: sash_theme::Color,
    pub muted_fill: sash_theme::Color,
    pub muted: bool,
}

/// A level bar's glyph.
#[derive(Clone)]
pub struct BarGlyph(pub Rc<dyn IconSource>);

impl std::fmt::Debug for BarGlyph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BarGlyph")
    }
}

/// A level bar (docs/design.md, "PANELS": 34 high, radius 13, fill 8%, the accent to
/// the level, the glyph 20 at 10).
pub const LEVEL_BAR_HEIGHT: i32 = 34;
pub const LEVEL_BAR_RADIUS: f32 = 13.0;
pub const LEVEL_BAR_GLYPH: i32 = 20;
pub const LEVEL_BAR_INSET: i32 = 10;
/// A compact level bar (docs/design.md, quick settings' app rows): 21 high, radius 8.
pub const COMPACT_BAR_HEIGHT: i32 = 21;
pub const COMPACT_BAR_RADIUS: f32 = 8.0;

/// An on/off switch (44 x 25).
#[derive(Clone, Debug)]
pub struct Toggle {
    pub on: bool,
    pub name: Option<Text>,
}

/// A slider's and a toggle's metrics.
pub const SLIDER_TRACK: i32 = 5;
pub const SLIDER_KNOB: i32 = 17;
pub const TOGGLE: (i32, i32) = (44, 25);
pub const TOGGLE_KNOB: i32 = 21;
/// The line of a switch, a checkbox and a radio button with no fill.
pub const OFF_LINE: f32 = 1.5;

/// A one-line text field (the launcher's search). The text is what the user typed:
/// it is kept here, never logged, and given to the app on request.
#[derive(Clone)]
pub struct TextField {
    pub text: String,
    /// Shown while empty, and the accessible name.
    pub placeholder: Text,
    pub icon: Option<Icon>,
    /// The compact field (a sidebar's search): 34 high, 13 px text.
    pub small: bool,
    /// No fill of its own: its container draws it (a notification's reply field).
    pub bare: bool,
    /// A password: drawn as one dot per character, never shown.
    pub masked: bool,
    /// What it holds is overwritten when it goes, drawn as dots or not (`Node::secret`;
    /// a masked field always is).
    pub secret: bool,
    /// The most characters it holds (`MAX_FIELD_CHARS` unless the app says: Files' path
    /// bar holds a whole path).
    pub limit: usize,
    /// The whole text is selected (`Ui::select_all_field`; owner, 2026-12-16: Files'
    /// path bar opens with the path selected): typing replaces it, Backspace empties
    /// the field, an arrow or Home or End only ends the selection. The only other
    /// selection is `selected_prefix`.
    pub all_selected: bool,
    /// Only the first this many bytes are selected (a file name's stem in the file
    /// dialog's name field, its extension left out): typing replaces them and goes on
    /// at that point; Backspace removes them; an arrow, Home or End only ends the
    /// selection (the caret goes to the end).
    pub selected_prefix: Option<usize>,
    /// Where typing goes, in bytes, after a selected prefix was replaced (None: the
    /// end, as everywhere else). Any other change of the text puts it at the end.
    pub caret: Option<usize>,
}

/// A text field's selection and caret (`Ui::field_edit`), kept by an app across a
/// rebuild that makes the field again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldEdit {
    pub all_selected: bool,
    pub selected_prefix: Option<usize>,
    pub caret: Option<usize>,
}

/// Overwrites a password's whole buffer before it is freed.
pub(crate) fn wipe(text: String) {
    let mut bytes = text.into_bytes();
    // The full capacity: a shortened String keeps old bytes past its length, and
    // resizing within the capacity never reallocates.
    let capacity = bytes.capacity();
    bytes.resize(capacity, 0);
    bytes.fill(0);
    std::hint::black_box(&mut bytes);
}

/// A password field's text is overwritten when the field goes.
impl Drop for TextField {
    fn drop(&mut self) {
        if self.secret {
            wipe(std::mem::take(&mut self.text));
        }
    }
}

impl fmt::Debug for TextField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextField")
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// A text field holds at most this many characters (unless `Node::limit` says).
pub const MAX_FIELD_CHARS: usize = 256;
/// The search field's height and radius (docs/design.md: 55, radius 13).
pub const FIELD_HEIGHT: i32 = 55;
pub const SMALL_FIELD_HEIGHT: i32 = 34;

#[derive(Clone, Debug)]
pub enum Kind {
    Container(Container),
    Label(Label),
    Icon(Icon),
    Button(Button),
    /// A hairline between groups (the dock's separator); decorative.
    Separator,
    TextField(TextField),
    Toggle(Toggle),
    Slider(Slider),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Group,
    Label,
    Image,
    Button,
    TextField,
    Switch,
    Slider,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Activate,
}

/// What a screen reader is told a widget is, where its kind alone does not say
/// (owner, 2026-12-20, "Accessibility"): a heading, a list and its items, a dropdown, a
/// checkbox, a choice of a few, a menu and its rows, a dialog, a search field. The
/// widget's kind still decides how it draws and takes input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessRole {
    /// A heading of `level` (1: a page title, 2: a section).
    Heading(u8),
    List,
    ListItem,
    /// A dropdown: its value and whether its menu is open (`Access::value`,
    /// `Access::expanded`).
    ComboBox,
    CheckBox,
    RadioGroup,
    RadioButton,
    Menu,
    MenuItem,
    /// A menu row that shows the current choice (a tick).
    MenuItemRadio,
    Dialog,
    SearchField,
    /// One of a window's tabs (`Access::selected`: the open one).
    Tab,
}

/// A widget's accessibility details beyond its kind, name and states (`Node::access`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Access {
    pub role: Option<AccessRole>,
    /// Read after the name (a Settings row's detail line).
    pub description: Option<Text>,
    /// A dropdown's shown value, or a slider's value as shown ("55 px").
    pub value: Option<Text>,
    /// A dropdown or a row that opens: whether it is open.
    pub expanded: Option<bool>,
    /// A list item that is the current one (a sidebar's page).
    pub selected: Option<bool>,
    /// A checkbox over several things of which only some are on.
    pub mixed: bool,
    /// It opens a menu.
    pub opens_menu: bool,
    /// It is at work (an app being installed).
    pub busy: bool,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub width: Size,
    pub height: Size,
    pub disabled: bool,
    /// Drawn, but nothing else: not focusable, not hit, not announced (a widget fading
    /// out; `Ui::set_inert`).
    pub(crate) inert: bool,
    /// What it sits in shows its focus: no focus ring (`Node::own_focus`).
    pub(crate) own_focus: bool,
    pub(crate) parent: Option<NodeId>,
    pub(crate) children: Vec<NodeId>,
    /// What shows of it, logical pixels: its frame cut by its clip.
    pub(crate) rect: Rect,
    /// Where layout put it (logical pixels): cut to its parent's width as before, but
    /// never cut in height, so a widget that does not fit is drawn at its own height
    /// and cut by `clip` instead of being squashed.
    pub(crate) frame: Rect,
    /// The area its drawing is confined to (logical pixels): set only below a scroll
    /// container or where an ancestor did not fit in its parent; None draws as before.
    pub(crate) clip: Option<Rect>,
    /// The scroll container it scrolls in, and the part of `clip` that moves with the
    /// content (a parent in there it did not fit in): what a glide is drawn with.
    pub(crate) port: Option<NodeId>,
    pub(crate) port_clip: Option<Rect>,
    /// Placed at this offset from its stack parent's inner corner, at its own size,
    /// above the parent's other children and taking no room in it (a menu under its
    /// control: `Node::at`).
    pub(crate) at: Option<(i32, i32)>,
    /// Stays at the top of the scroll container it is in until it has gone this far past
    /// its place, from its own top (`Node::sticks`).
    pub(crate) sticks: Option<i32>,
    /// Layout: where it stays, as offsets of its scroll container: from the one its place
    /// reaches the top at, to the one it is pushed away from.
    pub(crate) pin: Option<(i32, i32)>,
    /// Layout: what sticks that it is in (itself too).
    pub(crate) stuck_in: Option<NodeId>,
    /// Shows only while something in the nearest `points` above it is pointed at or has
    /// the keyboard (`Node::on_point`).
    pub(crate) on_point: bool,
    pub(crate) points: bool,
    /// Reaches this far past the place its parent gives it, left and right (negative:
    /// stays this far inside it), without moving what is beside it (`Node::bleed`).
    pub(crate) bleed: (i32, i32),
    /// What a screen reader is told beyond the kind (`Node::access`).
    pub(crate) access: Option<Box<Access>>,
}

/// Logical metrics of the widgets (docs/design.md; owner, M18c).
pub const BUTTON_HEIGHT: i32 = 34;
pub const BUTTON_PADDING: i32 = 13;
/// The padding where the spec sets 21 (the dock around its icons, the Recent plate).
pub const PLATE_PADDING: i32 = 21;
/// Icon sizes: in a title bar 15, in the search field and the footer 21, in the
/// tray 24.
pub const ICON_TITLE_BAR: i32 = 15;
pub const ICON_SEARCH: i32 = 21;
pub const ICON_FOOTER: i32 = 21;
pub const ICON_TRAY: i32 = 24;
/// In a button (docs/design.md, "BUTTONS").
pub const ICON_BUTTON: i32 = 17;
/// An icon's size unless set ([`Node::icon_size`]): the footer's.
pub const ICON_SIZE: i32 = ICON_FOOTER;
pub const ICON_GAP: i32 = 8;
/// A tile's caption under its icon: 13 px text in this much height (the launcher's
/// 97-high cells: padding 8, a 55 icon, the caption below).
pub const CAPTION_HEIGHT: i32 = 34;
/// The space above a captioned tile's icon when its cell is taller (docs/design.md,
/// "PANELS": cell padding-top 8 since the launcher was made smaller).
pub const TILE_TOP: i32 = 8;
/// A list row (docs/design.md, "Launcher": rows 55, icon 34).
pub const ROW_HEIGHT: i32 = 55;
pub const ROW_ICON: i32 = 34;

impl Node {
    fn new(kind: Kind, width: Size, height: Size) -> Self {
        Self {
            kind,
            width,
            height,
            disabled: false,
            inert: false,
            own_focus: false,
            parent: None,
            children: Vec::new(),
            rect: Rect::default(),
            frame: Rect::default(),
            clip: None,
            port: None,
            port_clip: None,
            at: None,
            sticks: None,
            pin: None,
            stuck_in: None,
            on_point: false,
            points: false,
            bleed: (0, 0),
            access: None,
        }
    }

    fn container(axis: Option<Axis>) -> Self {
        Self::new(
            Kind::Container(Container {
                axis,
                plate: false,
                decor: Decor::default(),
                pressable: false,
                checked: None,
                picture: None,
                painter: None,
                spacing: 0,
                padding: Insets::default(),
                align: Align::Start,
                group: false,
                shows_state: false,
                reacts: Reacts::Fill,
                off: None,
                editable: false,
                whole: false,
                name: None,
                scroll: None,
                segments: None,
            }),
            Size::Content,
            Size::Content,
        )
    }

    pub fn row() -> Self {
        Self::container(Some(Axis::Horizontal))
    }

    pub fn column() -> Self {
        Self::container(Some(Axis::Vertical))
    }

    pub fn stack() -> Self {
        Self::container(None)
    }

    pub fn label(text: impl Into<Text>) -> Self {
        Self::new(
            Kind::Label(Label {
                text: text.into(),
                level: TextLevel::Primary,
                style: TextStyle::SMALL,
                end: false,
                steady: false,
            }),
            Size::Content,
            Size::Content,
        )
    }

    /// A decorative icon (no accessible name; give one with [`Node::named`]).
    pub fn icon(source: Rc<dyn IconSource>) -> Self {
        Self::new(
            Kind::Icon(Icon {
                source,
                size: ICON_SIZE,
                level: None,
                name: None,
            }),
            Size::Content,
            Size::Content,
        )
    }

    /// An app tile: `icon` at `icon_size`, announced as `name`; with `caption` the
    /// name is also shown under the icon (the launcher's grid; the dock shows none).
    pub fn tile(
        source: Rc<dyn IconSource>,
        name: impl Into<Text>,
        icon_size: i32,
        caption: bool,
    ) -> Self {
        let name = name.into();
        let caption_height = if caption { CAPTION_HEIGHT } else { 0 };
        Self::new(
            Kind::Button(Button {
                label: caption.then(|| name.clone()),
                icon: Some(Icon {
                    source,
                    size: icon_size,
                    level: None,
                    name: None,
                }),
                name: Some(name),
                style: ButtonStyle::Tile { caption },
                marks: [None; MARKS],
                mark_side: MarkSide::Below,
                halo: None,
                lit: false,
                count: 0,
                detail: None,
                bare: false,
                chosen: None,
            }),
            Size::Fixed(icon_size),
            Size::Fixed(icon_size + caption_height),
        )
    }

    /// A list row: `icon` (34), `label` and a `detail` line under it.
    pub fn list_row(
        source: Rc<dyn IconSource>,
        label: impl Into<Text>,
        detail: impl Into<Text>,
    ) -> Self {
        Self::new(
            Kind::Button(Button {
                label: Some(label.into()),
                icon: Some(Icon {
                    source,
                    size: ROW_ICON,
                    level: None,
                    name: None,
                }),
                name: None,
                style: ButtonStyle::Row,
                marks: [None; MARKS],
                mark_side: MarkSide::Below,
                halo: None,
                lit: false,
                count: 0,
                detail: Some(detail.into()),
                bare: false,
                chosen: None,
            }),
            Size::Flex(1),
            Size::Fixed(ROW_HEIGHT),
        )
    }

    /// A text field with `placeholder` (also its accessible name).
    pub fn text_field(placeholder: impl Into<Text>, icon: Option<Rc<dyn IconSource>>) -> Self {
        Self::new(
            Kind::TextField(TextField {
                text: String::new(),
                placeholder: placeholder.into(),
                icon: icon.map(|source| Icon {
                    source,
                    size: ICON_SEARCH,
                    level: None,
                    name: None,
                }),
                small: false,
                bare: false,
                masked: false,
                secret: false,
                limit: MAX_FIELD_CHARS,
                all_selected: false,
                selected_prefix: None,
                caret: None,
            }),
            Size::Flex(1),
            Size::Fixed(FIELD_HEIGHT),
        )
    }

    /// The compact text field (docs/design.md, "PANELS": the Settings sidebar's
    /// search, 34 high, radius 8, padding 0 10, gap 10, 13/400; its glyph 15).
    pub fn small(mut self) -> Self {
        if let Kind::TextField(f) = &mut self.kind {
            f.small = true;
            if let Some(i) = &mut f.icon {
                i.size = 15;
            }
            self.height = Size::Fixed(SMALL_FIELD_HEIGHT);
        }
        self
    }

    /// A field holding at most `chars` characters instead of `MAX_FIELD_CHARS` (Files'
    /// path bar: a path of up to 4096 bytes).
    pub fn limit(mut self, chars: usize) -> Self {
        if let Kind::TextField(f) = &mut self.kind {
            f.limit = chars;
        }
        self
    }

    /// A password field: one dot per character is drawn, never the text.
    pub fn masked(mut self) -> Self {
        if let Kind::TextField(f) = &mut self.kind {
            (f.masked, f.secret) = (true, true);
        }
        self
    }

    /// A password shown as it is typed: overwritten like a masked one.
    pub fn secret(mut self) -> Self {
        if let Kind::TextField(f) = &mut self.kind {
            f.secret = true;
        }
        self
    }

    /// A container drawn as a raised plate.
    pub fn plate(mut self) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.plate = true;
        }
        self
    }

    /// A hairline `length` long, across a row (vertical) or a column (horizontal).
    pub fn separator(length: i32) -> Self {
        Self::new(Kind::Separator, Size::Fixed(1), Size::Fixed(length))
    }

    /// Where a tile's marks sit.
    pub fn mark_side(mut self, side: MarkSide) -> Self {
        if let Kind::Button(b) = &mut self.kind {
            b.mark_side = side;
        }
        self
    }

    /// A step of the type ramp for a label.
    pub fn text_style(mut self, style: TextStyle) -> Self {
        if let Kind::Label(l) = &mut self.kind {
            l.style = style;
        }
        self
    }

    /// A square button showing only an icon (34, the glyph 17); `name` is what it is
    /// announced as. Of several that choose, the chosen one is `checked(true)`.
    pub fn icon_button(source: Rc<dyn IconSource>, name: impl Into<Text>) -> Self {
        Self::new(
            Kind::Button(Button {
                label: None,
                icon: Some(Icon {
                    source,
                    size: ICON_BUTTON,
                    level: None,
                    name: None,
                }),
                name: Some(name.into()),
                style: ButtonStyle::Icon,
                marks: [None; MARKS],
                mark_side: MarkSide::Below,
                halo: None,
                lit: false,
                count: 0,
                detail: None,
                bare: false,
                chosen: None,
            }),
            Size::Fixed(BUTTON_HEIGHT),
            Size::Fixed(BUTTON_HEIGHT),
        )
    }

    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }

    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The accessible name (a container's group name, an icon's or a button's name).
    pub fn named(mut self, name: impl Into<Text>) -> Self {
        let name = Some(name.into());
        match &mut self.kind {
            Kind::Container(c) => c.name = name,
            Kind::Icon(i) => i.name = name,
            Kind::Button(b) => b.name = name,
            Kind::Toggle(t) => t.name = name,
            Kind::Slider(s) => s.name = name,
            Kind::Label(_) | Kind::Separator | Kind::TextField(_) => {}
        }
        self
    }

    /// A label's text level, or an icon's tint.
    pub fn level(mut self, level: TextLevel) -> Self {
        match &mut self.kind {
            Kind::Label(l) => l.level = level,
            Kind::Icon(i) => i.level = Some(level),
            _ => {}
        }
        self
    }

    /// An on/off switch; it needs a name ([`Node::named`]).
    pub fn toggle(on: bool) -> Self {
        Self::new(
            Kind::Toggle(Toggle { on, name: None }),
            Size::Fixed(TOGGLE.0),
            Size::Fixed(TOGGLE.1),
        )
    }

    /// A slider at `value` of `stops` values; it needs a name ([`Node::named`]).
    pub fn slider(value: u16, stops: u16) -> Self {
        let stops = stops.max(2);
        Self::new(
            Kind::Slider(Slider {
                value: value.min(stops - 1),
                stops,
                name: None,
                bar: None,
                look: None,
                compact: false,
                centred: false,
                seek: None,
                line: None,
                step: 1,
            }),
            Size::Content,
            Size::Fixed(SLIDER_KNOB),
        )
    }

    /// A label drawn at the end of its slot (give it a flexible width): short text sits
    /// at the right, long text is cut with an ellipsis.
    pub fn text_end(mut self) -> Self {
        if let Kind::Label(l) = &mut self.kind {
            l.end = true;
        }
        self
    }

    /// A label whose figures change while it shows (a time played, a load): it takes the
    /// width its text has with the widest figures, so what is beside it stays where it
    /// is until the text gets longer. DM Sans has no tabular figures.
    pub fn steady(mut self) -> Self {
        if let Kind::Label(l) = &mut self.kind {
            l.steady = true;
        }
        self
    }

    /// Draws a slider with its zero in the middle (see `Slider::centred`).
    pub fn centred(mut self) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.centred = true;
        }
        self
    }

    /// Draws a slider as a media seek bar over a picture: its track in `track`, the
    /// knob 13 (see `Slider::seek`).
    pub fn seek_track(mut self, track: sash_theme::Color) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.seek = Some(track);
        }
        self
    }

    /// Draws a slider as a level bar with `glyph` (34 high; the whole bar is the
    /// track).
    pub fn level_bar(mut self, glyph: Rc<dyn IconSource>) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.bar = Some(BarGlyph(glyph));
            self.height = Size::Fixed(LEVEL_BAR_HEIGHT);
        }
        self
    }

    /// Draws a slider as a compact level bar: all track, the accent to the level, no
    /// glyph (21 high, radius 8).
    pub fn compact_bar(mut self) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.compact = true;
            self.height = Size::Fixed(COMPACT_BAR_HEIGHT);
        }
        self
    }

    /// Draws a slider as the dock's panels do (see `Slider::line`).
    pub fn line(mut self, look: LineLook) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.line = Some(look);
        }
        self
    }

    /// A slider that moves by `step` stops, and by one while Shift is held.
    pub fn step(mut self, step: u16) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.step = step.max(1);
        }
        self
    }

    /// A level bar drawn with the indicator's `look`.
    pub fn bar_look(mut self, look: BarLook) -> Self {
        if let Kind::Slider(s) = &mut self.kind {
            s.look = Some(look);
        }
        self
    }

    /// Paints the container under its children.
    pub fn fill(mut self, paint: Paint) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.decor.fill = Some(paint);
        }
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.decor.radius = Some(radius);
        }
        self
    }

    /// What the app paints in the container (over its picture, under its ring and
    /// children).
    pub fn painter(mut self, painter: Rc<dyn Painter>) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.painter = Some(Painted(painter));
        }
        self
    }

    /// A ring of `width` logical pixels inside the container's edge.
    /// A picture filling the container (under its ring and children).
    pub fn picture(mut self, source: Rc<dyn PictureSource>) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.picture = Some(Picture(source));
        }
        self
    }

    pub fn ring(mut self, paint: Paint, width: f32) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.decor.ring = Some((paint, width));
        }
        self
    }

    /// Makes the container a button made of its children, named `name`.
    pub fn pressable(mut self, name: impl Into<Text>) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.pressable = true;
            c.name = Some(name.into());
        }
        self
    }

    /// An area the app edits itself, named `name` (see `Container::editable`).
    pub fn editable(mut self, name: impl Into<Text>) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.pressable = true;
            c.editable = true;
            c.name = Some(name.into());
        }
        self
    }

    /// Shows its pressable parent's hover, press and focus ring in its place, so
    /// they do not box the parent's other children (a theme card's label).
    pub fn shows_state(mut self) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.shows_state = true;
        }
        self
    }

    /// How it answers the pointer (see `Reacts`).
    pub fn reacts(mut self, how: Reacts) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.reacts = how;
        }
        self
    }

    /// How it is painted while it cannot be used: `fill` and `ring` in place of its own,
    /// with its own corners.
    pub fn when_off(mut self, fill: Option<Paint>, ring: Option<(Paint, f32)>) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            let radius = c.decor.radius;
            c.off = Some(Decor { fill, radius, ring });
        }
        self
    }

    /// A pressable's or an icon button's on/chosen state, announced as pressed.
    pub fn checked(mut self, on: bool) -> Self {
        match &mut self.kind {
            Kind::Container(c) => c.checked = Some(on),
            Kind::Button(b) => b.chosen = Some(on),
            _ => {}
        }
        self
    }

    /// Changes what a screen reader is told of it beyond its kind (`Access`).
    pub fn access(mut self, change: impl FnOnce(&mut Access)) -> Self {
        change(self.access.get_or_insert_with(Box::default));
        self
    }

    /// Announced as this role (see `AccessRole`).
    pub fn access_role(self, role: AccessRole) -> Self {
        self.access(|a| a.role = Some(role))
    }

    /// Read after its name (a row's detail line).
    pub fn description(self, text: impl Into<Text>) -> Self {
        let text = text.into();
        self.access(|a| a.description = Some(text))
    }

    /// A dropdown's value, or a slider's value as shown.
    pub fn value_text(self, text: impl Into<Text>) -> Self {
        let text = text.into();
        self.access(|a| a.value = Some(text))
    }

    /// Whether what it opens is open.
    pub fn expanded(self, open: bool) -> Self {
        self.access(|a| a.expanded = Some(open))
    }

    /// Whether it is the current item of its list.
    pub fn selected(self, on: bool) -> Self {
        self.access(|a| a.selected = Some(on))
    }

    /// What a screen reader is told beyond the kind, if anything.
    pub fn access_details(&self) -> Option<&Access> {
        self.access.as_deref()
    }

    /// The box around it already shows that it has the keyboard (an accent line drawn
    /// only then): no focus ring besides.
    pub fn own_focus(mut self) -> Self {
        self.own_focus = true;
        self
    }

    /// Tiles: a glyph without the stand-in plate. A text field: no fill of its own
    /// (its container draws one).
    pub fn bare(mut self) -> Self {
        match &mut self.kind {
            Kind::Button(b) => b.bare = true,
            Kind::TextField(f) => f.bare = true,
            _ => {}
        }
        self
    }

    /// Tiles: the lit square behind the icon, `out` bigger on each side.
    pub fn halo(mut self, out: i32, radius: f32) -> Self {
        if let Kind::Button(b) = &mut self.kind {
            b.halo = Some(Halo { out, radius });
        }
        self
    }

    /// Placed at (x, y) from its parent's inner corner (the parent is a stack), at its
    /// own size; it takes no room in the parent. Menus under their control.
    pub fn at(mut self, x: i32, y: i32) -> Self {
        self.at = Some((x, y));
        self
    }

    /// At (0, `y`) in its parent, as wide as that, and staying at the top of the scroll
    /// container they are in while its place is scrolled past, until its end is `until`
    /// below that place's top: then it is pushed away (a group's heading). It is drawn and
    /// hit over the rest of the container, with a line under it while it stays; it is a
    /// tab stop of its own, also in a group.
    pub fn sticks(mut self, y: i32, until: i32) -> Self {
        self.at = Some((0, y));
        self.sticks = Some(until);
        self.width = Size::Flex(1);
        self
    }

    /// Drawn only while something in the nearest widget above it that `points` is pointed
    /// at, pressed or has the keyboard; it keeps its place and can be pressed always.
    pub fn on_point(mut self) -> Self {
        self.on_point = true;
        self
    }

    pub fn points(mut self) -> Self {
        self.points = true;
        self
    }

    /// Reaches `left` and `right` past the place its parent gives it, over the parent's
    /// padding or the room beside it, so its fill and ring stand around content that
    /// lines up with the page (a row, a bare dropdown at a row's end). Negative: that
    /// much inside its place.
    pub fn bleed(mut self, left: i32, right: i32) -> Self {
        self.bleed = (left, right);
        self
    }

    /// A row a press anywhere works (see `Container::whole`).
    pub fn whole(mut self) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.whole = true;
        }
        self
    }

    /// An empty flexible space (pushes what follows to the end of a row or column).
    pub fn spacer() -> Self {
        Self::row().width(Size::Flex(1)).height(Size::Flex(1))
    }

    pub fn icon_size(mut self, size: i32) -> Self {
        match &mut self.kind {
            Kind::Icon(i) => i.size = size,
            Kind::Button(Button { icon: Some(i), .. }) => i.size = size,
            _ => {}
        }
        self
    }

    pub fn spacing(mut self, spacing: i32) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.spacing = spacing.max(0);
        }
        self
    }

    pub fn padding(mut self, padding: Insets) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.padding = padding;
        }
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.align = align;
        }
        self
    }

    /// Makes a container scroll vertically when its content is taller than it: the
    /// content keeps its own height, the wheel over it and focus moves inside it
    /// scroll it, and a bar shows the part shown. `key` names the offset, kept while
    /// the page is built again (one key per scroll container of a window). Give it a
    /// flexible or fixed height: a content height never needs to scroll.
    pub fn scrolls(mut self, key: &'static str) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.scroll = Some(key);
        }
        self
    }

    /// Makes a row or column a segmented control's: its children are the segments, and the
    /// fill of the checked one slides when another is (`ui/segments.rs`). Apps use
    /// [`crate::controls::add_segmented`].
    pub fn segments(mut self, look: Segments) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.segments = Some(look);
        }
        self
    }

    /// Makes a row or column one tab stop with arrow keys inside.
    pub fn group(mut self) -> Self {
        if let Kind::Container(c) = &mut self.kind {
            c.group = true;
        }
        self
    }

    /// A label's text and style (the lock screen draws their shadows).
    pub fn label_text(&self) -> Option<(&Text, TextStyle)> {
        match &self.kind {
            Kind::Label(l) => Some((&l.text, l.style)),
            _ => None,
        }
    }

    /// What shows of it (logical pixels): where layout put it, cut by any scroll
    /// container or parent it does not fit in.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Where layout put it (logical pixels), all of it, also the part a scroll
    /// container or a parent too small for it cuts off.
    pub fn frame(&self) -> Rect {
        self.frame
    }

    /// The area its drawing is confined to, if any (logical pixels).
    pub fn clip(&self) -> Option<Rect> {
        self.clip
    }

    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Whether the widget takes input (exhaustive, so a new kind must decide).
    pub fn is_interactive(&self) -> bool {
        match &self.kind {
            Kind::Button(_) | Kind::TextField(_) | Kind::Toggle(_) | Kind::Slider(_) => true,
            Kind::Container(c) => c.pressable,
            Kind::Label(_) | Kind::Icon(_) | Kind::Separator => false,
        }
    }

    /// At work: it cannot be pressed now, and does not look disabled.
    pub fn is_busy(&self) -> bool {
        self.access.as_ref().is_some_and(|a| a.busy)
    }

    pub fn role(&self) -> Option<Role> {
        match &self.kind {
            Kind::Container(c) if c.editable => Some(Role::TextField),
            Kind::Container(c) if c.pressable => Some(Role::Button),
            Kind::Container(c) => (c.group || c.name.is_some()).then_some(Role::Group),
            Kind::Toggle(_) => Some(Role::Switch),
            Kind::Slider(_) => Some(Role::Slider),
            Kind::Label(_) => Some(Role::Label),
            Kind::Icon(i) => i.name.is_some().then_some(Role::Image),
            Kind::Button(_) => Some(Role::Button),
            Kind::Separator => None,
            Kind::TextField(_) => Some(Role::TextField),
        }
    }

    /// The accessible name: the explicit one, else a label's or button's text.
    pub fn name(&self) -> Option<&Text> {
        let name = match &self.kind {
            Kind::Container(c) => c.name.as_ref(),
            Kind::Label(l) => Some(&l.text),
            Kind::Icon(i) => i.name.as_ref(),
            Kind::Button(b) => b.name.as_ref().or(b.label.as_ref()),
            Kind::Separator => None,
            Kind::Toggle(t) => t.name.as_ref(),
            Kind::Slider(s) => s.name.as_ref(),
            Kind::TextField(t) => Some(&t.placeholder),
        };
        name.filter(|n| !n.is_empty())
    }

    pub fn actions(&self) -> &'static [Action] {
        if self.is_interactive() {
            &[Action::Activate]
        } else {
            &[]
        }
    }
}

/// A problem in the tree's semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    /// An interactive widget without an accessible name.
    NoName(NodeId),
}

/// One node as an assistive technology sees it.
#[derive(Clone, Debug)]
pub struct Semantics<'a> {
    pub id: NodeId,
    pub role: Role,
    pub name: Option<&'a Text>,
    pub rect: Rect,
    pub focusable: bool,
    pub focused: bool,
    pub disabled: bool,
    pub pressed: bool,
    /// A switch's state, or a pressable's on/chosen state.
    pub checked: Option<bool>,
    /// A slider's value and stops.
    pub value: Option<(u16, u16)>,
    pub actions: &'static [Action],
}

#[derive(Clone, Debug)]
pub struct Tree {
    slots: Vec<Slot>,
    /// Free slots, used again before the tree grows: a page built again and again
    /// keeps the tree's size.
    free: Vec<u32>,
    /// Scroll containers' offsets by key (logical pixels down), kept across pages
    /// built again; layout keeps each within its container's range.
    pub(crate) scrolls: std::collections::HashMap<&'static str, i32>,
    /// How far each scroll container laid out can scroll (logical pixels).
    pub(crate) scroll_max: std::collections::HashMap<&'static str, i32>,
    /// The scroll containers that are lists building only the rows that show.
    pub(crate) rows: std::collections::HashMap<&'static str, crate::scroll::Rows>,
}

impl Tree {
    pub(crate) fn new(root: Node) -> Self {
        Self {
            slots: vec![Slot {
                generation: 0,
                node: Some(root),
            }],
            free: Vec::new(),
            scrolls: std::collections::HashMap::new(),
            scroll_max: std::collections::HashMap::new(),
            rows: std::collections::HashMap::new(),
        }
    }

    pub fn root(&self) -> NodeId {
        NodeId::new(0, 0)
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slots.get(id.slot())?;
        (slot.generation == id.generation())
            .then_some(slot.node.as_ref())
            .flatten()
    }

    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let slot = self.slots.get_mut(id.slot())?;
        (slot.generation == id.generation())
            .then_some(slot.node.as_mut())
            .flatten()
    }

    /// Slots in the tree, used and free (tests: the tree does not grow when a page is
    /// built again).
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Adds `node` as the last child of `parent` (the root if `parent` is gone).
    pub(crate) fn add(&mut self, parent: NodeId, mut node: Node) -> NodeId {
        let parent = if self.get(parent).is_some() {
            parent
        } else {
            self.root()
        };
        node.parent = Some(parent);
        node.children.clear();
        let id = if let Some(free) = self.free.pop() {
            let slot = &mut self.slots[free as usize];
            slot.node = Some(node);
            NodeId::new(free, slot.generation)
        } else {
            let index = u32::try_from(self.slots.len()).expect("fewer than 2^32 widgets");
            self.slots.push(Slot {
                generation: 0,
                node: Some(node),
            });
            NodeId::new(index, 0)
        };
        if let Some(p) = self.get_mut(parent) {
            p.children.push(id);
        }
        id
    }

    /// Puts `id` at place `at` among its parent's children (the last at most).
    pub(crate) fn place(&mut self, id: NodeId, at: usize) {
        let parent = self.get(id).and_then(|n| n.parent);
        if let Some(p) = parent.and_then(|p| self.get_mut(p)) {
            p.children.retain(|&c| c != id);
            p.children.insert(at.min(p.children.len()), id);
        }
    }

    /// Removes `id` and its subtree (the root stays).
    pub(crate) fn remove(&mut self, id: NodeId) {
        if id == self.root() {
            return;
        }
        let Some(parent) = self.get(id).and_then(|n| n.parent) else {
            return;
        };
        if let Some(p) = self.get_mut(parent) {
            p.children.retain(|&c| c != id);
        }
        let mut stack = vec![id];
        while let Some(next) = stack.pop() {
            if self.get(next).is_none() {
                continue;
            }
            let slot = &mut self.slots[next.slot()];
            if let Some(node) = slot.node.take() {
                stack.extend(node.children);
            }
            // The next widget in this slot gets a new id (a generation that wrapped
            // around after 2^32 uses of one slot could meet a very old id: accepted).
            slot.generation = slot.generation.wrapping_add(1);
            self.free.push(next.slot() as u32);
        }
    }

    /// Every node, parents before children, children in order: the reading order.
    pub fn order(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root()];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.get(id) {
                out.push(id);
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    /// The offset the scroll container `id` is laid out at.
    pub(crate) fn offset_of(&self, id: NodeId) -> i32 {
        let key = match self.get(id).map(|n| &n.kind) {
            Some(Kind::Container(c)) => c.scroll,
            _ => None,
        };
        key.and_then(|k| self.scrolls.get(k)).copied().unwrap_or(0)
    }

    /// The order things are drawn in: the reading order, with what sticks to the top of a
    /// scroll container (`Node::sticks`) after everything else in that.
    pub(crate) fn paint_order(&self) -> Vec<NodeId> {
        let order = self.order();
        let sticks = |&id: &NodeId| self.get(id).is_some_and(|n| n.pin.is_some());
        if !order.iter().any(sticks) {
            return order;
        }
        let mut out = Vec::with_capacity(order.len());
        self.paint_into(self.root(), &mut out, &mut Vec::new());
        out
    }

    fn paint_into(&self, id: NodeId, out: &mut Vec<NodeId>, late: &mut Vec<NodeId>) {
        let Some(node) = self.get(id) else { return };
        out.push(id);
        let scrolls = matches!(&node.kind, Kind::Container(c) if c.scroll.is_some());
        let mut own = Vec::new();
        for &child in &node.children {
            let late = if scrolls { &mut own } else { &mut *late };
            if self.get(child).is_some_and(|n| n.pin.is_some()) {
                late.push(child);
            } else {
                self.paint_into(child, out, late);
            }
        }
        for child in own {
            self.paint_into(child, out, &mut Vec::new());
        }
    }

    /// Whether `id` or an ancestor is disabled.
    pub fn is_disabled(&self, id: NodeId) -> bool {
        let mut next = Some(id);
        while let Some(n) = next.and_then(|i| self.get(i)) {
            if n.disabled {
                return true;
            }
            next = n.parent;
        }
        false
    }

    /// Whether `id` or an ancestor is inert.
    pub fn is_inert(&self, id: NodeId) -> bool {
        let mut next = Some(id);
        while let Some(n) = next.and_then(|i| self.get(i)) {
            if n.inert {
                return true;
            }
            next = n.parent;
        }
        false
    }

    /// Interactive, enabled and not inert.
    pub fn is_focusable(&self, id: NodeId) -> bool {
        self.get(id)
            .is_some_and(|n| n.is_interactive() && !n.is_busy())
            && !self.is_disabled(id)
            && !self.is_inert(id)
    }

    /// The control a press anywhere in the row `id` works (`Node::whole`): its only one,
    /// when that is a switch, a checkbox, a radio button or a dropdown that can be used
    /// now. A row with a slider, a field, several choices or a button has none: only the
    /// control itself works there.
    pub fn works(&self, id: NodeId) -> Option<NodeId> {
        self.only_control(id).filter(|&c| self.is_focusable(c))
    }

    fn only_control(&self, id: NodeId) -> Option<NodeId> {
        if !matches!(&self.get(id)?.kind, Kind::Container(c) if c.whole && !c.pressable) {
            return None;
        }
        let mut only = None;
        let mut stack = self.get(id)?.children.clone();
        while let Some(n) = stack.pop() {
            let Some(node) = self.get(n) else { continue };
            if node.is_interactive() {
                if only.replace(n).is_some() {
                    return None;
                }
            } else {
                stack.extend(&node.children);
            }
        }
        let only = only?;
        let node = self.get(only)?;
        let role = node.access.as_ref().and_then(|a| a.role);
        let one = matches!(node.kind, Kind::Toggle(_))
            || matches!(
                role,
                Some(AccessRole::ComboBox | AccessRole::CheckBox | AccessRole::RadioButton)
            );
        one.then_some(only)
    }

    /// The row that shows the state of the control `id` in its place (`works`).
    pub fn row_working(&self, id: NodeId) -> Option<NodeId> {
        let mut next = self.get(id)?.parent;
        while let Some(p) = next {
            let node = self.get(p)?;
            if matches!(&node.kind, Kind::Container(c) if c.whole) {
                return (self.only_control(p) == Some(id)).then_some(p);
            }
            next = node.parent;
        }
        None
    }

    /// The nearest group container holding `id` (none past what sticks).
    pub(crate) fn group_of(&self, id: NodeId) -> Option<NodeId> {
        let own = self.get(id)?;
        let mut next = own.parent.filter(|_| own.sticks.is_none());
        while let Some(p) = next {
            let node = self.get(p)?;
            if node.sticks.is_some() {
                return None;
            }
            if matches!(&node.kind, Kind::Container(c) if c.group) {
                return Some(p);
            }
            next = node.parent;
        }
        None
    }

    pub fn issues(&self) -> Vec<Issue> {
        self.order()
            .into_iter()
            .filter(|&id| {
                self.get(id)
                    .is_some_and(|n| n.is_interactive() && n.name().is_none())
            })
            .map(Issue::NoName)
            .collect()
    }
}
