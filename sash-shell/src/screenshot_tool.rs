// SPDX-License-Identifier: Apache-2.0

//! The screenshot tool (owner, 2026-12-19; the owner's mockup 56, docs/design.md
//! "SCREENSHOT TOOL (mockup 56)"). Print gives the shell a frozen picture of the screen
//! and the windows drawn on it (sash_shell_v1 versions 17 and 21); this is what is
//! drawn over it on one full-screen overlay surface with the keyboard:
//!
//! - the bar (close, Area / Window / Screen, Options, Capture), on the shell's glass,
//!   8 above the dock (13 above the screen edge with a side dock), moved to the top when
//!   the area reaches under it;
//! - the Options menu (the power menu's style) above the bar, on its button: the delay
//!   (none, 3 or 10 seconds), Show the pointer (not available: pictures never have the
//!   cursor), Copy to the clipboard, Save to (shown, not changeable yet);
//! - what will be in the picture has a 2 px ring of the accent just outside it and the
//!   rest goes dark (black 45%): the area with its eight handles and its size under it,
//!   the window under the pointer (its rounded corners), or the whole screen.
//!
//! Since the picture is frozen before anything is drawn, nothing of the tool is ever in
//! it. The shell's side (shell/screenshot.rs) saves, copies and shows the card; the
//! countdown and the card are in this module too. Pictures are the user's data: never
//! logged; no type here prints them.

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_ui::{
    Align, Canvas, Color, Edges, Input, Insets, Key, Keyboard, Layer, Node, NodeId, Paint,
    PanelSpec, PictureSource, Pointer, Rect, Size, TextStyle, Ui, UiEvent, View,
    app::{Screenshot, ShotWindow},
    icon::IconSource,
    theme::{Surface, TextLevel, Theme, color},
    tree::Painter,
};

use crate::popover::glyphs::Glyph;

// The bar (mockup 56, "Sizes and style"; logical px).
pub const BAR_HEIGHT: i32 = 50;
const BAR_PADDING: i32 = 8;
const BAR_GAP: i32 = 8;
const BAR_RADIUS: f32 = 21.0;
const CLOSE: i32 = 34;
const CLOSE_RADIUS: f32 = 13.0;
const CLOSE_GLYPH: i32 = 17;
const TRACK_PADDING: i32 = 3;
const TRACK_RADIUS: f32 = 10.0;
const TRACK_GAP: i32 = 2;
const PART_HEIGHT: i32 = 28;
const PART_RADIUS: f32 = 7.0;
const PART_PADDING: i32 = 10;
const PART_GAP: i32 = 6;
const PART_GLYPH: i32 = 15;
const CONTROL: i32 = 34;
const CONTROL_RADIUS: f32 = 13.0;
const OPTIONS_PADDING: i32 = 10;
const OPTIONS_GAP: i32 = 6;
const CHEVRON: i32 = 13;
const CAPTURE_PADDING: i32 = 13;
/// The bar above a bottom dock; above the screen edge with the dock on a side.
pub const ABOVE_DOCK: i32 = 8;
pub const ABOVE_EDGE: i32 = 13;
/// From the top when the area reaches under its place (PROPOSAL: the toasts' 21).
pub const TOP: i32 = 21;
// The Options menu.
pub const MENU_WIDTH: i32 = 233;
const MENU_PADDING: i32 = 5;
const MENU_RADIUS: f32 = 13.0;
const MENU_HEADER: i32 = 21;
const MENU_ROW: i32 = 34;
const MENU_ROW_RADIUS: f32 = 8.0;
const MENU_ROW_PADDING: i32 = 10;
const MENU_ROW_GAP: i32 = 10;
const TICK: i32 = 17;
const MENU_LINE: (i32, i32) = (5, 8);
/// The Save to row's value to its chevron (PROPOSAL: the mockup's 3).
const SAVE_TO_GAP: i32 = 3;
/// The menu above the bar.
pub const MENU_ABOVE: i32 = 8;
// The area.
const RING: i32 = 2;
/// A window's ring follows its corners (the window radius).
const WINDOW_RADIUS: f32 = 13.0;
const HANDLE: i32 = 13;
/// A handle is grabbed this far around its centre.
pub const HANDLE_GRAB: i32 = 34;
const SIZE_HEIGHT: i32 = 21;
const SIZE_RADIUS: f32 = 6.0;
const SIZE_PADDING: i32 = 8;
const SIZE_BELOW: i32 = 10;
/// A drag shorter than this on both axes is a click (PROPOSAL, as the old selector).
const MIN_DRAG: i32 = 3;
/// The arrows move the area 1 px, with Shift 10 (mockup 56, "Keys").
const STEP: i32 = 1;
const STEP_SHIFT: i32 = 10;
// The countdown.
const COUNT: i32 = 34;
const COUNT_GAP: i32 = 10;
const COUNT_LABEL_RIGHT: i32 = 3;
// The card.
pub const CARD_WIDTH: i32 = 377;
const CARD_PADDING: i32 = 13;
const CARD_RADIUS: f32 = 21.0;
const CARD_GAP: i32 = 13;
pub const CARD_PICTURE_HEIGHT: i32 = 89;
pub const CARD_PICTURE_MIN: i32 = 55;
pub const CARD_PICTURE_MAX: i32 = 144;
const CARD_PICTURE_RADIUS: f32 = 8.0;
/// 13 px text at a line height of 1.35 (rounded to whole pixels).
const CARD_LINE: i32 = 18;
const CARD_BUTTON: i32 = 34;
const CARD_BUTTON_RADIUS: f32 = 8.0;
const CARD_BUTTON_GAP: i32 = 8;
const CARD_GLYPH: i32 = 17;
/// The card from the top and right of the screen (the toasts' place).
pub const CARD_MARGIN: i32 = 21;

const PART: TextStyle = TextStyle::new(13.0, 500).dm_sans();
const PART_CHOSEN: TextStyle = TextStyle::new(13.0, 600).dm_sans();
const COUNT_TEXT: TextStyle = TextStyle::new(17.0, 600).dm_sans();

/// What the tool takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Area,
    Window,
    Screen,
}

/// The wait before the picture is taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Delay {
    #[default]
    None,
    Three,
    Ten,
}

impl Delay {
    pub fn seconds(self) -> u32 {
        match self {
            Delay::None => 0,
            Delay::Three => 3,
            Delay::Ten => 10,
        }
    }
}

/// What the tool keeps from one opening to the next (the session only: no setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub mode: Mode,
    /// The last area drawn, in picture pixels.
    pub area: Option<Rect>,
    pub delay: Delay,
    pub copy: bool,
}

impl Default for Remembered {
    fn default() -> Self {
        Self {
            mode: Mode::Area,
            area: None,
            delay: Delay::None,
            copy: true,
        }
    }
}

/// What to take, once the tool closes (picture pixels).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capture {
    /// This rectangle of the screen.
    Area(Rect),
    Screen,
    /// The window with this identifier, alone (its rectangle on the frozen picture).
    Window(String, Rect),
}

/// What the tool's input led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Choosing,
    /// Closed without a picture.
    Close,
    /// Take it, after the delay (0: at once).
    Capture(Capture, Delay),
}

/// Where the dock is, for the bar's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockPlace {
    pub side: crate::dock::Side,
    /// Its zone from its edge (logical).
    pub zone: i32,
}

/// The glyphs on the mockup's 24 grid, as masks.
pub mod glyph {
    use super::Glyph;
    use std::rc::Rc;

    pub fn close() -> Rc<Glyph> {
        Glyph::new(1.7, "<path d=\"M6.5 6.5l11 11M17.5 6.5l-11 11\"/>")
    }
    /// Four rounded corners.
    pub fn area() -> Rc<Glyph> {
        Glyph::new(
            1.8,
            "<path d=\"M4 8.5v-2A2.5 2.5 0 0 1 6.5 4h2M15.5 4h2A2.5 2.5 0 0 1 20 6.5v2\
             M20 15.5v2a2.5 2.5 0 0 1-2.5 2.5h-2M8.5 20h-2A2.5 2.5 0 0 1 4 17.5v-2\"/>",
        )
    }
    /// A window with its bar.
    pub fn window() -> Rc<Glyph> {
        Glyph::new(
            1.8,
            "<rect x=\"3.5\" y=\"5\" width=\"17\" height=\"14\" rx=\"2.8\"/>\
             <path d=\"M3.5 9.4h17\"/>",
        )
    }
    /// A screen on its stand.
    pub fn screen() -> Rc<Glyph> {
        Glyph::new(
            1.8,
            "<rect x=\"3\" y=\"4.5\" width=\"18\" height=\"12\" rx=\"2.6\"/>\
             <path d=\"M12 16.5V20M8.5 20h7\"/>",
        )
    }
    pub fn chevron_down() -> Rc<Glyph> {
        Glyph::new(2.0, "<path d=\"M7 10l5 5 5-5\"/>")
    }
    pub fn chevron_right() -> Rc<Glyph> {
        Glyph::new(2.0, "<path d=\"M10 7l5 5-5 5\"/>")
    }
    pub fn tick() -> Rc<Glyph> {
        Glyph::new(1.7, "<path d=\"M5.5 12.5l4 4 9-9\"/>")
    }
    pub fn trash() -> Rc<Glyph> {
        Glyph::new(
            1.7,
            "<path d=\"M4.5 7h15M9.5 7V5.2h5V7M6.5 7l.9 12.3h9.2L17.5 7M10.2 10.8v5M13.8 10.8v5\"/>",
        )
    }
}

/// The colours the mockup gives, from sash-theme's tokens.
#[derive(Clone, Copy)]
struct Ink {
    /// The bar's and the card's tokens on glass.
    glass: &'static sash_theme::Theme,
    tokens: &'static sash_theme::Theme,
}

impl Ink {
    fn of(theme: &Theme) -> Self {
        Self {
            glass: theme.tokens.glassed(),
            tokens: theme.tokens,
        }
    }
    fn dark(&self) -> bool {
        self.tokens.mode == sash_theme::Mode::Dark
    }
    /// A glyph on glass: white 85% (dark), the text token (light: PROPOSAL).
    fn glyph(&self) -> TextLevel {
        TextLevel::Fixed(if self.dark() {
            sash_theme::BADGE_GLYPH
        } else {
            self.glass.text
        })
    }
    fn text(&self) -> TextLevel {
        TextLevel::Fixed(self.glass.text)
    }
    /// The parts not chosen, the card's second line: white 72% on glass.
    fn secondary(&self) -> TextLevel {
        TextLevel::Fixed(self.glass.secondary)
    }
    /// The card's third line: white 62% (the plain secondary token).
    fn third(&self) -> TextLevel {
        TextLevel::Fixed(self.tokens.secondary)
    }
    /// A fill on glass: white 8% (the overlay's 8%) or 12% (an open control).
    fn fill(&self, strong: bool) -> Paint {
        Paint::Token(self.glass.overlays[if strong { 2 } else { 1 }])
    }
    fn on_accent(&self) -> TextLevel {
        TextLevel::Fixed(self.tokens.on_accent)
    }
}

/// The shell's glass under a container: the tint and the lines inside its edge.
struct Glass {
    tint: sash_theme::Color,
    radius: f32,
    edge: sash_theme::GlassEdge,
}

impl Painter for Glass {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let r = self.radius * s;
        canvas.fill_rounded(rect, r, sash_ui::theme::glass_tint(self.tint));
        canvas.glass_edge(rect, r, &self.edge);
    }
}

/// A container drawn as the shell's glass.
fn glass(node: Node, theme: &Theme, radius: f32) -> Node {
    node.radius(radius).painter(Rc::new(Glass {
        tint: theme.tokens.glass,
        radius,
        edge: theme.tokens.glass_edge(),
    }))
}

/// What the painter shares with the tool.
struct Scene {
    picture: Screenshot,
    mode: Mode,
    /// The area, picture pixels.
    area: Option<Rect>,
    /// The window under the pointer (an index into the picture's windows).
    window: Option<usize>,
    /// Where the bar is (logical): left out of the picture when the compositor blurs
    /// behind it, so its glass shows the blurred screen.
    hole: Option<Rect>,
    accent: Color,
    /// The bar's glass edge; what is outside it is drawn here too (`outer`): the picture is
    /// this surface's own, so sash-wm cannot draw it under it as for the other panels.
    edge: sash_theme::GlassEdge,
    outer: sash_ui::canvas::OuterEdge,
    /// With several monitors (multi-monitor M1.8b): whether this monitor's tool is the
    /// one in use (the pointer's). Another monitor's shows its frozen picture dark,
    /// with no bar, until the pointer comes to it.
    lead: bool,
}

impl Scene {
    fn bounds(&self) -> Rect {
        Rect::sized(self.picture.width as i32, self.picture.height as i32)
    }

    /// What is ringed (picture pixels) and its corner radius (device pixels).
    fn ringed(&self, scale: f32) -> Option<(Rect, f32)> {
        if !self.lead {
            // An area stays where it was drawn (one at a time: the shell clears the
            // others'); nothing else is ringed off the pointer's monitor.
            return match self.mode {
                Mode::Area => self.area.map(|a| (a, 0.0)),
                _ => None,
            };
        }
        match self.mode {
            Mode::Area => self.area.map(|a| (a, 0.0)),
            Mode::Window => self
                .window
                .and_then(|i| self.picture.windows.get(i))
                .map(|w| (w.rect, WINDOW_RADIUS * scale)),
            Mode::Screen => Some((self.bounds(), 0.0)),
        }
    }
}

/// Draws the frozen picture, the dark outside what is taken, its ring and the handles.
struct Frozen(Rc<RefCell<Scene>>);

impl Painter for Frozen {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let scene = self.0.borrow();
        let p = &scene.picture;
        let s = canvas.scale();
        let whole = Rect::new(rect.x, rect.y, p.width as i32, p.height as i32);
        match scene.hole {
            Some(hole) => {
                let h = Rect::new(
                    rect.x + (hole.x as f32 * s).floor() as i32,
                    rect.y + (hole.y as f32 * s).floor() as i32,
                    (hole.w as f32 * s).ceil() as i32,
                    (hole.h as f32 * s).ceil() as i32,
                );
                for part in around(whole, h) {
                    let before = canvas.narrow_clip(part);
                    canvas.pixels(&p.pixels, p.width, p.height, rect.x, rect.y);
                    canvas.restore_clip(before);
                }
            }
            None => canvas.pixels(&p.pixels, p.width, p.height, rect.x, rect.y),
        }
        let dark = color(sash_theme::SHOT_DARK);
        let ring = (RING as f32 * s).round().max(1.0) as i32;
        let at = |r: Rect| Rect::new(r.x + rect.x, r.y + rect.y, r.w, r.h);
        match scene.ringed(s) {
            None => canvas.fill(whole, dark),
            Some((r, _)) if scene.mode == Mode::Screen => {
                // The whole screen: no dark; the ring along its edges.
                let r = at(r);
                canvas.ring(r, 0.0, ring, scene.accent);
            }
            Some((r, radius)) => {
                let r = at(r);
                for part in around(whole, r) {
                    canvas.fill(part, dark);
                }
                if radius > 0.0 {
                    dark_corners(canvas, r, radius, dark);
                }
                let outer = Rect::new(r.x - ring, r.y - ring, r.w + 2 * ring, r.h + 2 * ring);
                let outer_radius = if radius > 0.0 {
                    radius + ring as f32
                } else {
                    0.0
                };
                canvas.ring(outer, outer_radius, ring, scene.accent);
                if scene.mode == Mode::Area {
                    let d = (HANDLE as f32 * s).round() as i32;
                    let edge = (s.round() as i32).max(1);
                    for (cx, cy) in handle_centres(r) {
                        let h = Rect::new(cx - d / 2, cy - d / 2, d, d);
                        let e = Rect::new(h.x - edge, h.y - edge, h.w + 2 * edge, h.h + 2 * edge);
                        canvas.fill_rounded(
                            e,
                            e.w as f32 / 2.0,
                            color(sash_theme::SHOT_HANDLE_EDGE),
                        );
                        canvas.fill_rounded(h, d as f32 / 2.0, color(sash_theme::KNOB));
                    }
                }
            }
        }
        if let Some(hole) = scene.hole {
            let bar = sash_ui::canvas::to_device(hole, s);
            let bar = Rect::new(rect.x + bar.x, rect.y + bar.y, bar.w, bar.h);
            scene.outer.draw(canvas, bar, BAR_RADIUS * s, &scene.edge);
        }
    }
}

/// The parts of `whole` above, below, left and right of `hole` (non-empty ones).
fn around(whole: Rect, hole: Rect) -> Vec<Rect> {
    let hole = hole.intersect(&whole);
    if hole.is_empty() {
        return vec![whole];
    }
    [
        Rect::new(whole.x, whole.y, whole.w, hole.y - whole.y),
        Rect::new(
            whole.x,
            hole.bottom(),
            whole.w,
            whole.bottom() - hole.bottom(),
        ),
        Rect::new(whole.x, hole.y, hole.x - whole.x, hole.h),
        Rect::new(hole.right(), hole.y, whole.right() - hole.right(), hole.h),
    ]
    .into_iter()
    .filter(|r| !r.is_empty())
    .collect()
}

/// The dark over a rounded rectangle's corners, outside the rounding (anti-aliased).
fn dark_corners(canvas: &mut Canvas, r: Rect, radius: f32, dark: Color) {
    let size = radius.ceil() as u32;
    if size == 0 || r.w < 2 * size as i32 || r.h < 2 * size as i32 {
        return;
    }
    // Coverage of the outside of a quarter circle centred at the square's far corner.
    const N: u32 = 4;
    let mut top_left = vec![0u8; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut outside = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let px = x as f32 + (sx as f32 + 0.5) / N as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / N as f32;
                    let dx = radius - px;
                    let dy = radius - py;
                    if dx > 0.0 && dy > 0.0 && dx * dx + dy * dy > radius * radius {
                        outside += 1;
                    }
                }
            }
            top_left[(y * size + x) as usize] = (outside * 255 / (N * N)) as u8;
        }
    }
    let flip = |fx: bool, fy: bool| -> Vec<u8> {
        let mut out = vec![0u8; top_left.len()];
        for y in 0..size {
            for x in 0..size {
                let sx = if fx { size - 1 - x } else { x };
                let sy = if fy { size - 1 - y } else { y };
                out[(y * size + x) as usize] = top_left[(sy * size + sx) as usize];
            }
        }
        out
    };
    let n = size as i32;
    canvas.mask(&top_left, size, r.x, r.y, dark);
    canvas.mask(&flip(true, false), size, r.right() - n, r.y, dark);
    canvas.mask(&flip(false, true), size, r.x, r.bottom() - n, dark);
    canvas.mask(&flip(true, true), size, r.right() - n, r.bottom() - n, dark);
}

/// The handles' centres: the corners and the middles of the sides, clockwise from the
/// top left.
fn handle_centres(r: Rect) -> [(i32, i32); 8] {
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let (mx, my) = ((x0 + x1) / 2, (y0 + y1) / 2);
    [
        (x0, y0),
        (mx, y0),
        (x1, y0),
        (x1, my),
        (x1, y1),
        (mx, y1),
        (x0, y1),
        (x0, my),
    ]
}

/// A handle: which edges it moves (left, top, right, bottom).
fn handle_edges(i: usize) -> (bool, bool, bool, bool) {
    match i {
        0 => (true, true, false, false),
        1 => (false, true, false, false),
        2 => (false, true, true, false),
        3 => (false, false, true, false),
        4 => (false, false, true, true),
        5 => (false, false, false, true),
        6 => (true, false, false, true),
        _ => (true, false, false, false),
    }
}

/// A pointer drag on the area.
#[derive(Clone, Copy, Debug)]
enum Drag {
    /// Drawing a new one from this corner (picture pixels).
    Drawing((i32, i32)),
    /// Moving it: the press and the area then.
    Moving((i32, i32), Rect),
    /// Resizing it by handle `i`: the press and the area then.
    Resizing(usize, (i32, i32), Rect),
}

/// A control of the bar or the menu (the focus is put back on it when the tree is
/// built again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Close,
    Part(Mode),
    Options,
    Capture,
    Delay(Delay),
    Pointer,
    Copy,
    SaveTo,
}

/// The tool on its full-screen surface.
pub struct Tool {
    pub ui: Ui,
    theme: Theme,
    scene: Rc<RefCell<Scene>>,
    remembered: Remembered,
    dock: DockPlace,
    menu_open: bool,
    /// The controls in the tree now.
    controls: Vec<(NodeId, Control)>,
    bar: Option<NodeId>,
    menu: Option<NodeId>,
    /// The surface's size (buffer pixels) and the logical size.
    size: (u32, u32),
    logical: (i32, i32),
    /// Picture pixels per logical pixel.
    per_logical: f64,
    drag: Option<Drag>,
    shift: bool,
    ctrl: bool,
    /// The last pointer position (logical), replayed into a new tree for its hover.
    pointer: Option<(f64, f64)>,
    /// Whether the compositor blurs behind the bar.
    blur: bool,
    /// Damage gathered for the caller (logical).
    damage: Vec<Rect>,
}

impl Tool {
    pub fn new(theme: Theme, picture: Screenshot, remembered: Remembered, dock: DockPlace) -> Self {
        let bounds = Rect::sized(picture.width as i32, picture.height as i32);
        let area = remembered
            .area
            .map(|a| a.intersect(&bounds))
            .filter(|a| !a.is_empty());
        let window = (!picture.windows.is_empty()).then_some(0);
        let scene = Rc::new(RefCell::new(Scene {
            picture,
            mode: remembered.mode,
            area,
            window,
            hole: None,
            accent: color(theme.tokens.accent),
            edge: theme.tokens.glass_edge(),
            outer: Default::default(),
            lead: true,
        }));
        let mut tool = Self {
            ui: Ui::new(Node::stack(), theme, Surface::Page),
            theme,
            scene,
            remembered: Remembered { area, ..remembered },
            dock,
            menu_open: false,
            controls: Vec::new(),
            bar: None,
            menu: None,
            size: (0, 0),
            logical: (0, 0),
            per_logical: 1.0,
            drag: None,
            shift: false,
            ctrl: false,
            pointer: None,
            blur: false,
            damage: Vec::new(),
        };
        tool.build(Some(Control::Capture), false);
        tool
    }

    /// Whether the compositor blurs behind the bar (`Ctl::has_blur`): the frozen
    /// picture is left out under it and the glass shows the blurred screen.
    pub fn set_blur(&mut self, blur: bool) {
        if self.blur != blur {
            self.blur = blur;
            self.rebuild();
        }
    }

    /// The surface's size (buffer pixels).
    pub fn configure(&mut self, size: (u32, u32)) {
        self.size = size;
        let scale = f64::from(self.ui.scale()).max(f64::EPSILON);
        self.logical = (
            (f64::from(size.0) / scale).floor() as i32,
            (f64::from(size.1) / scale).floor() as i32,
        );
        self.per_logical =
            f64::from(self.scene.borrow().picture.width) / f64::from(self.logical.0.max(1));
        self.rebuild();
    }

    pub fn remembered(&self) -> Remembered {
        self.remembered
    }

    /// Whether this monitor's tool is the one in use (multi-monitor M1.8b): only it
    /// has the bar and rings the window or the screen; the others are dark.
    pub fn set_lead(&mut self, lead: bool) {
        if self.scene.borrow().lead == lead {
            return;
        }
        self.scene.borrow_mut().lead = lead;
        self.drag = None;
        self.menu_open = false;
        self.rebuild();
    }

    pub fn lead(&self) -> bool {
        self.scene.borrow().lead
    }

    /// Takes the options another monitor's tool had (the mode, the delay, the copy),
    /// keeping its own area.
    pub fn take_options(&mut self, from: Remembered) {
        let area = self.remembered.area;
        self.remembered = Remembered { area, ..from };
        if self.scene.borrow().mode != from.mode {
            self.scene.borrow_mut().mode = from.mode;
            self.drag = None;
        }
        self.rebuild();
    }

    /// Forgets the area (another monitor's tool drew one).
    pub fn clear_area(&mut self) {
        self.drag = None;
        self.set_area(None);
    }

    pub fn mode(&self) -> Mode {
        self.scene.borrow().mode
    }

    /// The area (picture pixels).
    pub fn area(&self) -> Option<Rect> {
        self.scene.borrow().area
    }

    /// The frozen picture, or the `area` of it (picture pixels): width, height, pixels.
    pub fn take(&self, area: Option<Rect>) -> (u32, u32, Vec<u8>) {
        let scene = self.scene.borrow();
        let p = &scene.picture;
        match area.map(|a| a.intersect(&scene.bounds())) {
            None => (p.width, p.height, p.pixels.to_vec()),
            Some(r) if r.is_empty() => (0, 0, Vec::new()),
            Some(r) => (
                r.w as u32,
                r.h as u32,
                crate::screenshot::crop(&p.pixels, p.width, r),
            ),
        }
    }

    /// The window that would be taken (its identifier).
    pub fn window(&self) -> Option<String> {
        let scene = self.scene.borrow();
        scene
            .window
            .and_then(|i| scene.picture.windows.get(i))
            .map(|w| w.identifier.clone())
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    /// Where the bar is (logical).
    pub fn bar_rect(&self) -> Option<Rect> {
        self.bar
            .and_then(|b| self.ui.tree().get(b))
            .map(|n| n.rect())
    }

    /// Where the menu is (logical), while it is open.
    pub fn menu_rect(&self) -> Option<Rect> {
        self.menu
            .and_then(|m| self.ui.tree().get(m))
            .map(|n| n.rect())
    }

    /// A control's node and rectangle (logical), if it is in the tree.
    pub fn control(&self, control: Control) -> Option<(NodeId, Rect)> {
        let (id, _) = self.controls.iter().find(|(_, c)| *c == control)?;
        Some((*id, self.ui.tree().get(*id)?.rect()))
    }

    /// The damage since the last call (device pixels, as `Ctl::damage` takes it), the
    /// tree's own included.
    pub fn take_damage(&mut self) -> Vec<Rect> {
        let mut out = std::mem::take(&mut self.damage);
        out.extend(self.ui.take_damage().rects().iter().copied());
        out
    }

    /// The whole surface (device pixels).
    fn all(&self) -> Rect {
        Rect::sized(self.size.0 as i32, self.size.1 as i32)
    }

    /// Picture pixels to logical (for the damage).
    fn to_logical(&self, r: Rect) -> Rect {
        let k = self.per_logical.max(f64::EPSILON);
        let x0 = (f64::from(r.x) / k).floor() as i32;
        let y0 = (f64::from(r.y) / k).floor() as i32;
        let x1 = (f64::from(r.right()) / k).ceil() as i32;
        let y1 = (f64::from(r.bottom()) / k).ceil() as i32;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Logical to picture pixels, clamped to the picture.
    fn to_picture(&self, x: f64, y: f64) -> (i32, i32) {
        let b = self.scene.borrow().bounds();
        let px = (x * self.per_logical).round() as i32;
        let py = (y * self.per_logical).round() as i32;
        (px.clamp(0, b.w), py.clamp(0, b.h))
    }

    /// Whether the bar sits at the top: the area reaches under its place at the bottom.
    fn bar_on_top(&self, bar_height: i32) -> bool {
        let scene = self.scene.borrow();
        if scene.mode != Mode::Area {
            return false;
        }
        let Some(area) = scene.area else {
            return false;
        };
        let area = self.to_logical(area);
        let bottom = self.bar_bottom_gap();
        let place = Rect::new(
            0,
            self.logical.1 - bottom - bar_height,
            self.logical.0,
            bar_height,
        );
        !area.intersect(&place).is_empty()
    }

    /// The space under the bar at the bottom: 8 above a bottom dock, else 13.
    fn bar_bottom_gap(&self) -> i32 {
        match self.dock.side {
            crate::dock::Side::Bottom => self.dock.zone + ABOVE_DOCK,
            _ => ABOVE_EDGE,
        }
    }

    fn rebuild(&mut self) {
        let focus = self
            .ui
            .focused()
            .and_then(|f| self.controls.iter().find(|(n, _)| *n == f))
            .map(|(_, c)| *c);
        let visible = self.ui.focus_visible();
        self.build(focus, visible);
    }

    /// Builds the tree from the state, puts the focus back on `focus` (with the ring
    /// when `visible`) and marks everything to be drawn.
    fn build(&mut self, focus: Option<Control>, visible: bool) {
        let theme = self.theme;
        let ink = Ink::of(&theme);
        let root = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Flex(1))
            .radius(0.0)
            .painter(Rc::new(Frozen(self.scene.clone())));
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        ui.set_scale(self.ui.scale());
        if !self.scene.borrow().lead {
            // Another monitor's: the frozen picture only.
            View::configure(&mut ui, self.size);
            let _ = ui.take_events();
            let _ = ui.take_damage();
            self.scene.borrow_mut().hole = None;
            self.ui = ui;
            self.controls = Vec::new();
            self.bar = None;
            self.menu = None;
            self.damage.push(self.all());
            return;
        }
        let root = ui.root();
        let mut controls = Vec::new();
        // The bar, in a full-size column that places it.
        let place = ui.add(
            root,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center),
        );
        let on_top = self.bar_on_top(BAR_HEIGHT);
        if !on_top {
            ui.add(place, Node::spacer().width(Size::Fixed(1)));
        } else {
            ui.add(
                place,
                Node::row().height(Size::Fixed(TOP)).width(Size::Fixed(1)),
            );
        }
        let bar = ui.add(
            place,
            glass(
                Node::row()
                    .height(Size::Fixed(BAR_HEIGHT))
                    .padding(Insets::all(BAR_PADDING))
                    .spacing(BAR_GAP)
                    .align(Align::Center)
                    .named("Screenshot"),
                &theme,
                BAR_RADIUS,
            ),
        );
        if !on_top {
            ui.add(
                place,
                Node::row()
                    .height(Size::Fixed(self.bar_bottom_gap()))
                    .width(Size::Fixed(1)),
            );
        }
        let close = ui.add(
            bar,
            Node::row()
                .width(Size::Fixed(CLOSE))
                .height(Size::Fixed(CLOSE))
                .align(Align::Center)
                .radius(CLOSE_RADIUS)
                .pressable("Close"),
        );
        ui.add(
            close,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Center),
        );
        let close_inner = ui.tree().get(close).map(|n| n.children()[0]);
        if let Some(inner) = close_inner {
            ui.add(inner, Node::spacer());
            ui.add(
                inner,
                Node::icon(glyph::close() as Rc<dyn IconSource>)
                    .icon_size(CLOSE_GLYPH)
                    .level(ink.glyph()),
            );
            ui.add(inner, Node::spacer());
        }
        controls.push((close, Control::Close));
        let track = ui.add(
            bar,
            Node::row()
                .padding(Insets::all(TRACK_PADDING))
                .spacing(TRACK_GAP)
                .align(Align::Center)
                .fill(ink.fill(false))
                .radius(TRACK_RADIUS)
                .named("What to capture"),
        );
        let mode = self.scene.borrow().mode;
        for (m, name, g) in [
            (Mode::Area, "Area", glyph::area()),
            (Mode::Window, "Window", glyph::window()),
            (Mode::Screen, "Screen", glyph::screen()),
        ] {
            let chosen = m == mode;
            let mut part = Node::row()
                .height(Size::Fixed(PART_HEIGHT))
                .padding(Insets {
                    top: 0,
                    right: PART_PADDING,
                    bottom: 0,
                    left: PART_PADDING,
                })
                .spacing(PART_GAP)
                .align(Align::Center)
                .radius(PART_RADIUS)
                .pressable(name)
                .checked(chosen);
            if chosen {
                part = part.fill(Paint::Accent);
            }
            let part = ui.add(track, part);
            let level = if chosen {
                ink.on_accent()
            } else {
                ink.secondary()
            };
            ui.add(
                part,
                Node::icon(g as Rc<dyn IconSource>)
                    .icon_size(PART_GLYPH)
                    .level(level),
            );
            ui.add(
                part,
                Node::label(name)
                    .text_style(if chosen { PART_CHOSEN } else { PART })
                    .level(level),
            );
            controls.push((part, Control::Part(m)));
        }
        let mut options = Node::row()
            .height(Size::Fixed(CONTROL))
            .padding(Insets {
                top: 0,
                right: OPTIONS_PADDING,
                bottom: 0,
                left: OPTIONS_PADDING,
            })
            .spacing(OPTIONS_GAP)
            .align(Align::Center)
            .radius(CONTROL_RADIUS)
            .pressable("Options")
            .checked(self.menu_open);
        if self.menu_open {
            options = options.fill(ink.fill(true));
        }
        let options = ui.add(bar, options);
        ui.add(
            options,
            Node::label("Options").text_style(PART).level(ink.text()),
        );
        ui.add(
            options,
            Node::icon(glyph::chevron_down() as Rc<dyn IconSource>)
                .icon_size(CHEVRON)
                .level(ink.glyph()),
        );
        controls.push((options, Control::Options));
        let label = match self.remembered.delay {
            Delay::None => "Capture".to_owned(),
            d => format!("Capture in {} s", d.seconds()),
        };
        let capture = ui.add(
            bar,
            Node::row()
                .height(Size::Fixed(CONTROL))
                .padding(Insets {
                    top: 0,
                    right: CAPTURE_PADDING,
                    bottom: 0,
                    left: CAPTURE_PADDING,
                })
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(CONTROL_RADIUS)
                .pressable(label.clone()),
        );
        ui.add(
            capture,
            Node::label(label)
                .text_style(PART_CHOSEN)
                .level(ink.on_accent()),
        );
        controls.push((capture, Control::Capture));
        // The size of the area under it.
        let size_chip = {
            let scene = self.scene.borrow();
            (scene.mode == Mode::Area)
                .then_some(scene.area)
                .flatten()
                .map(|a| (a, self.to_logical(a)))
        };
        let mut chip = None;
        if let Some((a, l)) = size_chip {
            let text = format!("{} \u{d7} {}", a.w, a.h);
            let node = ui.add(
                root,
                Node::row()
                    .height(Size::Fixed(SIZE_HEIGHT))
                    .padding(Insets {
                        top: 0,
                        right: SIZE_PADDING,
                        bottom: 0,
                        left: SIZE_PADDING,
                    })
                    .align(Align::Center)
                    .fill(Paint::Token(sash_theme::Theme::DARK.dock_menu().chip))
                    .ring(Paint::Token(sash_theme::Theme::DARK.dock_menu().edge), 1.0)
                    .radius(SIZE_RADIUS)
                    .at(0, 0),
            );
            ui.add(
                node,
                Node::label(text)
                    .text_style(PART)
                    .level(TextLevel::Fixed(sash_theme::WHITE)),
            );
            chip = Some((node, l));
        }
        let mut menu = None;
        if self.menu_open {
            menu = Some(self.add_menu(&mut ui, &ink, &mut controls));
        }
        ui.set_focus(None);
        View::configure(&mut ui, self.size);
        // Place what follows other nodes: the chip under the area, the menu on Options.
        if let Some((node, l)) = chip {
            let (w, h) = ui.natural_size_of(node);
            let mut y = l.bottom() + RING + SIZE_BELOW;
            if y + h > self.logical.1 {
                // No room under it: inside its bottom edge.
                y = (l.bottom() - SIZE_BELOW - h).max(0);
            }
            let x = (l.x + (l.w - w) / 2).clamp(0, (self.logical.0 - w).max(0));
            ui.set_at(node, x, y);
        }
        let bar_rect = ui.tree().get(bar).map(|n| n.rect());
        if let (Some(m), Some(bar_rect)) = (menu, bar_rect) {
            let options = controls
                .iter()
                .find(|(_, c)| *c == Control::Options)
                .and_then(|(n, _)| ui.tree().get(*n))
                .map(|n| n.rect())
                .unwrap_or(bar_rect);
            let (w, h) = ui.natural_size_of(m);
            let x = (options.x + options.w / 2 - w / 2).clamp(0, (self.logical.0 - w).max(0));
            let y = if on_top {
                bar_rect.bottom() + MENU_ABOVE
            } else {
                bar_rect.y - MENU_ABOVE - h
            };
            ui.set_at(m, x, y.max(0));
        }
        View::configure(&mut ui, self.size);
        let node_of = |c: Control| controls.iter().find(|(_, k)| *k == c).map(|(n, _)| *n);
        let target = focus
            .and_then(node_of)
            .or_else(|| node_of(Control::Capture));
        if visible {
            ui.set_focus(target);
        } else {
            ui.focus_quietly(target);
        }
        if let Some((x, y)) = self.pointer {
            ui.pointer(Pointer::Motion { x, y }, Duration::ZERO);
        }
        let _ = ui.take_events();
        let _ = ui.take_damage();
        self.scene.borrow_mut().hole = if self.blur { bar_rect } else { None };
        self.ui = ui;
        self.controls = controls;
        self.bar = Some(bar);
        self.menu = menu;
        self.damage.push(self.all());
    }

    fn add_menu(&self, ui: &mut Ui, ink: &Ink, controls: &mut Vec<(NodeId, Control)>) -> NodeId {
        let root = ui.root();
        let menu = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(MENU_WIDTH))
                .padding(Insets::all(MENU_PADDING))
                .align(Align::Stretch)
                .fill(Paint::Popover)
                .radius(MENU_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .group()
                .named("Options")
                .at(0, 0),
        );
        let label = TextLevel::Fixed(self.theme.tokens.dock_menu().label);
        let header = ui.add(
            menu,
            Node::row()
                .height(Size::Fixed(MENU_HEADER))
                .padding(Insets {
                    top: 0,
                    right: MENU_ROW_PADDING,
                    bottom: 0,
                    left: MENU_ROW_PADDING,
                })
                .align(Align::Center),
        );
        ui.add(header, Node::label("Delay").text_style(PART).level(label));
        let row = |ui: &mut Ui,
                   name: &str,
                   ticked: Option<bool>,
                   disabled: bool,
                   value: Option<&str>,
                   control: Control,
                   controls: &mut Vec<(NodeId, Control)>| {
            let mut node = Node::row()
                .height(Size::Fixed(MENU_ROW))
                .padding(Insets {
                    top: 0,
                    right: MENU_ROW_PADDING,
                    bottom: 0,
                    left: MENU_ROW_PADDING,
                })
                .spacing(MENU_ROW_GAP)
                .align(Align::Center)
                .radius(MENU_ROW_RADIUS)
                .pressable(name.to_owned())
                .disabled(disabled);
            if let Some(on) = ticked {
                node = node.checked(on);
            }
            let r = ui.add(menu, node);
            if ticked == Some(true) {
                ui.add(
                    r,
                    Node::icon(glyph::tick() as Rc<dyn IconSource>)
                        .icon_size(TICK)
                        .level(ink.glyph()),
                );
            } else {
                ui.add(
                    r,
                    Node::row()
                        .width(Size::Fixed(TICK))
                        .height(Size::Fixed(TICK)),
                );
            }
            ui.add(
                r,
                Node::label(name.to_owned())
                    .text_style(PART)
                    .width(Size::Flex(1)),
            );
            if let Some(value) = value {
                let v = ui.add(r, Node::row().spacing(SAVE_TO_GAP).align(Align::Center));
                ui.add(
                    v,
                    Node::label(value.to_owned()).text_style(PART).level(label),
                );
                ui.add(
                    v,
                    Node::icon(glyph::chevron_right() as Rc<dyn IconSource>)
                        .icon_size(CHEVRON)
                        .level(label),
                );
            }
            controls.push((r, control));
        };
        for (d, name) in [
            (Delay::None, "None"),
            (Delay::Three, "3 seconds"),
            (Delay::Ten, "10 seconds"),
        ] {
            row(
                ui,
                name,
                Some(self.remembered.delay == d),
                false,
                None,
                Control::Delay(d),
                controls,
            );
        }
        line(ui, menu);
        // Pictures never have the cursor (sash-wm draws it in none): shown, not
        // available (an owner question).
        row(
            ui,
            "Show the pointer",
            Some(false),
            true,
            None,
            Control::Pointer,
            controls,
        );
        row(
            ui,
            "Copy to the clipboard",
            Some(self.remembered.copy),
            false,
            None,
            Control::Copy,
            controls,
        );
        line(ui, menu);
        // The folder chooser and a kept folder are not built (an owner question).
        row(
            ui,
            "Save to",
            None,
            true,
            Some(crate::screenshot::FOLDER),
            Control::SaveTo,
            controls,
        );
        menu
    }

    /// Input on the tool's surface.
    pub fn input(&mut self, input: Input) -> Outcome {
        match input {
            Input::Modifiers(m) => {
                self.shift = m.shift;
                self.ctrl = m.ctrl;
                Outcome::Choosing
            }
            Input::Text(text) => {
                match text.to_lowercase().as_str() {
                    "a" => self.set_mode(Mode::Area),
                    "w" => self.set_mode(Mode::Window),
                    "s" => self.set_mode(Mode::Screen),
                    " " => return self.enter(Key::Space),
                    _ => {}
                }
                Outcome::Choosing
            }
            Input::Key(Key::Escape) => {
                if self.menu_open {
                    self.close_menu(true);
                    Outcome::Choosing
                } else {
                    Outcome::Close
                }
            }
            Input::Key(key @ (Key::Enter | Key::Space)) => self.enter(key),
            Input::Key(Key::Tab | Key::BackTab) => {
                if let Input::Key(k) = input {
                    self.ui.key(k, Duration::ZERO);
                }
                self.handle()
            }
            Input::Key(key @ (Key::Up | Key::Down)) if self.menu_open => {
                self.ui.key(key, Duration::ZERO);
                self.handle()
            }
            Input::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down)) => {
                self.arrow(key);
                Outcome::Choosing
            }
            Input::Pointer(p) => self.pointer_input(p),
            _ => Outcome::Choosing,
        }
    }

    /// Enter or Space: the focused control when the keyboard put the ring on one, else
    /// Capture.
    fn enter(&mut self, key: Key) -> Outcome {
        if self.ui.focus_visible() {
            self.ui.key(key, Duration::ZERO);
            return self.handle();
        }
        if self.menu_open {
            self.close_menu(false);
        }
        self.capture()
    }

    /// What Capture takes now.
    pub fn capture(&mut self) -> Outcome {
        let scene = self.scene.borrow();
        let capture = match scene.mode {
            // Nothing drawn: the whole screen (as the old selector).
            Mode::Area => match scene.area {
                Some(a) => Capture::Area(a),
                None => Capture::Screen,
            },
            Mode::Screen => Capture::Screen,
            Mode::Window => match scene.window.and_then(|i| scene.picture.windows.get(i)) {
                Some(w) => Capture::Window(w.identifier.clone(), w.rect),
                None => return Outcome::Choosing,
            },
        };
        Outcome::Capture(capture, self.remembered.delay)
    }

    /// The tree's events: a control was activated.
    fn handle(&mut self) -> Outcome {
        let mut out = Outcome::Choosing;
        for event in self.ui.take_events() {
            let UiEvent::Activated(id) = event else {
                continue;
            };
            let Some(control) = self
                .controls
                .iter()
                .find(|(n, _)| *n == id)
                .map(|(_, c)| *c)
            else {
                continue;
            };
            match control {
                Control::Close => return Outcome::Close,
                Control::Part(m) => self.set_mode(m),
                Control::Options => {
                    if self.menu_open {
                        self.close_menu(self.ui.focus_visible());
                    } else {
                        self.open_menu();
                    }
                }
                Control::Capture => {
                    out = self.capture();
                }
                Control::Delay(d) => {
                    self.remembered.delay = d;
                    self.close_menu(self.ui.focus_visible());
                }
                Control::Copy => {
                    self.remembered.copy = !self.remembered.copy;
                    self.close_menu(self.ui.focus_visible());
                }
                Control::Pointer | Control::SaveTo => {}
            }
        }
        out
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if self.scene.borrow().mode == mode {
            return;
        }
        self.scene.borrow_mut().mode = mode;
        self.remembered.mode = mode;
        self.drag = None;
        self.rebuild();
    }

    fn open_menu(&mut self) {
        let visible = self.ui.focus_visible();
        self.menu_open = true;
        // The keyboard goes to the menu's first row that can be chosen.
        self.build(Some(Control::Delay(self.remembered.delay)), visible);
    }

    fn close_menu(&mut self, visible: bool) {
        self.menu_open = false;
        self.build(Some(Control::Options), visible);
    }

    /// Changes the area (picture pixels); the bar moves when it comes to be in its way.
    fn set_area(&mut self, next: Option<Rect>) {
        let bounds = self.scene.borrow().bounds();
        let next = next.map(|r| r.intersect(&bounds)).filter(|r| !r.is_empty());
        let before = std::mem::replace(&mut self.scene.borrow_mut().area, next);
        if before == next {
            return;
        }
        self.remembered.area = next;
        // The size under it, and the bar's place, are part of the tree.
        self.rebuild();
    }

    fn arrow(&mut self, key: Key) {
        match self.mode() {
            Mode::Area => {
                let b = self.scene.borrow().bounds();
                let step = if self.shift { STEP_SHIFT } else { STEP };
                let step = (f64::from(step) * self.per_logical).round().max(1.0) as i32;
                let (dx, dy) = match key {
                    Key::Left => (-step, 0),
                    Key::Right => (step, 0),
                    Key::Up => (0, -step),
                    _ => (0, step),
                };
                let next = match self.area() {
                    // The first arrow: a centred area half the screen's size.
                    None => Rect::new(b.w / 4, b.h / 4, b.w / 2, b.h / 2),
                    // Ctrl: resize from the bottom right corner (PROPOSAL).
                    Some(r) if self.ctrl => {
                        Rect::new(r.x, r.y, (r.w + dx).max(step), (r.h + dy).max(step))
                    }
                    Some(r) => Rect::new(
                        (r.x + dx).clamp(0, (b.w - r.w).max(0)),
                        (r.y + dy).clamp(0, (b.h - r.h).max(0)),
                        r.w,
                        r.h,
                    ),
                };
                self.set_area(Some(next));
            }
            Mode::Window => {
                // The arrows step through the windows, topmost first (PROPOSAL).
                let n = self.scene.borrow().picture.windows.len();
                if n == 0 {
                    return;
                }
                let now = self.scene.borrow().window.unwrap_or(0);
                let next = match key {
                    Key::Left | Key::Up => (now + n - 1) % n,
                    _ => (now + 1) % n,
                };
                self.set_window(Some(next));
            }
            Mode::Screen => {}
        }
    }

    fn set_window(&mut self, next: Option<usize>) {
        let before = std::mem::replace(&mut self.scene.borrow_mut().window, next);
        if before != next {
            self.damage.push(self.all());
        }
    }

    /// The window under (x, y) (picture pixels): the topmost whose frame holds it.
    fn window_at(&self, x: i32, y: i32) -> Option<usize> {
        self.scene
            .borrow()
            .picture
            .windows
            .iter()
            .position(|w: &ShotWindow| w.rect.contains(x, y))
    }

    /// Whether (x, y) (logical) is on the bar or the open menu.
    fn on_panels(&self, x: f64, y: f64) -> bool {
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        self.bar_rect().is_some_and(|r| r.contains(x, y))
            || self.menu_rect().is_some_and(|r| r.contains(x, y))
    }

    /// The handle under (x, y) (logical), if the area has one there.
    fn handle_at(&self, x: f64, y: f64) -> Option<usize> {
        let area = self.area()?;
        let l = self.to_logical(area);
        handle_centres(l).iter().position(|&(cx, cy)| {
            (x - f64::from(cx)).abs() <= f64::from(HANDLE_GRAB / 2)
                && (y - f64::from(cy)).abs() <= f64::from(HANDLE_GRAB / 2)
        })
    }

    fn pointer_input(&mut self, p: Pointer) -> Outcome {
        match p {
            Pointer::Motion { x, y } => {
                self.pointer = Some((x, y));
                if let Some(drag) = self.drag {
                    self.drag_to(drag, x, y);
                    return Outcome::Choosing;
                }
                self.ui.pointer(p, Duration::ZERO);
                if self.mode() == Mode::Window && !self.on_panels(x, y) {
                    let (px, py) = self.to_picture(x, y);
                    let w = self.window_at(px, py);
                    if w.is_some() {
                        self.set_window(w);
                    }
                }
                Outcome::Choosing
            }
            Pointer::Press { x, y } => {
                self.pointer = Some((x, y));
                if self.on_panels(x, y) {
                    self.ui.pointer(p, Duration::ZERO);
                    return self.handle();
                }
                if self.menu_open {
                    // A press outside the menu closes it, and does nothing else.
                    self.close_menu(false);
                    return Outcome::Choosing;
                }
                let at = self.to_picture(x, y);
                match self.mode() {
                    Mode::Area => {
                        self.drag = Some(match (self.handle_at(x, y), self.area()) {
                            (Some(i), Some(a)) => Drag::Resizing(i, at, a),
                            (None, Some(a)) if a.contains(at.0, at.1) => Drag::Moving(at, a),
                            _ => Drag::Drawing(at),
                        });
                    }
                    Mode::Window => {
                        let w = self.window_at(at.0, at.1);
                        if w.is_some() {
                            self.set_window(w);
                            return self.capture();
                        }
                    }
                    Mode::Screen => return self.capture(),
                }
                Outcome::Choosing
            }
            Pointer::Release { x, y } => {
                if let Some(drag) = self.drag.take() {
                    self.drag_to(drag, x, y);
                    return Outcome::Choosing;
                }
                self.ui.pointer(p, Duration::ZERO);
                self.handle()
            }
            other => {
                self.ui.pointer(other, Duration::ZERO);
                self.handle()
            }
        }
    }

    fn drag_to(&mut self, drag: Drag, x: f64, y: f64) {
        let (px, py) = self.to_picture(x, y);
        let b = self.scene.borrow().bounds();
        match drag {
            Drag::Drawing((ax, ay)) => {
                let r = Rect::new(ax.min(px), ay.min(py), (ax - px).abs(), (ay - py).abs());
                if r.w >= MIN_DRAG || r.h >= MIN_DRAG {
                    self.set_area(Some(r));
                }
            }
            Drag::Moving((ax, ay), a) => {
                let nx = (a.x + px - ax).clamp(0, (b.w - a.w).max(0));
                let ny = (a.y + py - ay).clamp(0, (b.h - a.h).max(0));
                self.set_area(Some(Rect::new(nx, ny, a.w, a.h)));
            }
            Drag::Resizing(i, (ax, ay), a) => {
                let (l, t, r, bo) = handle_edges(i);
                let (dx, dy) = (px - ax, py - ay);
                let mut x0 = a.x;
                let mut y0 = a.y;
                let mut x1 = a.right();
                let mut y1 = a.bottom();
                if l {
                    x0 += dx;
                }
                if r {
                    x1 += dx;
                }
                if t {
                    y0 += dy;
                }
                if bo {
                    y1 += dy;
                }
                // Dragged past the other edge, it turns over.
                let next = Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
                self.set_area(Some(next));
            }
        }
    }
}

/// The menu's line: 1 px, 5 above and below, 8 in from the sides.
fn line(ui: &mut Ui, menu: NodeId) {
    let around = ui.add(
        menu,
        Node::column().padding(Insets {
            top: MENU_LINE.0,
            right: MENU_LINE.1,
            bottom: MENU_LINE.0,
            left: MENU_LINE.1,
        }),
    );
    ui.add(
        around,
        Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(1))
            .fill(Paint::Hairline)
            .radius(0.0),
    );
}

/// The tool's surface: the whole output, above everything, with the keyboard.
pub fn tool_spec() -> PanelSpec {
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: true,
            bottom: true,
            left: true,
            right: true,
        },
        size: (0, 0),
        exclusive_zone: -1,
        margin: 0,
        margins: None,
        namespace: "screenshot".into(),
        keyboard: Keyboard::Exclusive,
        output: None,
    }
}

/// The countdown: the bar shrunk to the count, in the bar's place; the screen works as
/// usual under it (it takes the keyboard only when clicked).
pub struct Countdown {
    pub ui: Ui,
    count: NodeId,
    label: NodeId,
    cancel: NodeId,
    left: u32,
}

impl Countdown {
    pub fn new(theme: Theme, seconds: u32) -> Self {
        let ink = Ink::of(&theme);
        let root = glass(
            Node::row()
                .height(Size::Fixed(BAR_HEIGHT))
                .padding(Insets::all(BAR_PADDING))
                .spacing(COUNT_GAP)
                .align(Align::Center)
                .group()
                .named("Screenshot countdown"),
            &theme,
            BAR_RADIUS,
        );
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        let root = ui.root();
        let count = ui.add(
            root,
            Node::column()
                .width(Size::Fixed(COUNT))
                .height(Size::Fixed(COUNT))
                .align(Align::Center)
                .fill(Paint::Accent)
                .radius(COUNT as f32 / 2.0),
        );
        ui.add(count, Node::spacer());
        let digits = ui.add(
            count,
            Node::label(seconds.to_string())
                .text_style(COUNT_TEXT)
                .level(ink.on_accent()),
        );
        ui.add(count, Node::spacer());
        let label_box = ui.add(
            root,
            Node::row().padding(Insets {
                top: 0,
                right: COUNT_LABEL_RIGHT,
                bottom: 0,
                left: 0,
            }),
        );
        let label = ui.add(
            label_box,
            Node::label(Self::words(seconds))
                .text_style(PART)
                .level(ink.text()),
        );
        let cancel = ui.add(
            root,
            Node::row()
                .height(Size::Fixed(CONTROL))
                .padding(Insets {
                    top: 0,
                    right: CAPTURE_PADDING,
                    bottom: 0,
                    left: CAPTURE_PADDING,
                })
                .align(Align::Center)
                .fill(ink.fill(false))
                .radius(CONTROL_RADIUS)
                .pressable("Cancel"),
        );
        ui.add(
            cancel,
            Node::label("Cancel").text_style(PART).level(ink.text()),
        );
        ui.focus_quietly(Some(cancel));
        Self {
            ui,
            count: digits,
            label,
            cancel,
            left: seconds,
        }
    }

    fn words(seconds: u32) -> String {
        match seconds {
            1 => "Capturing in 1 second".to_owned(),
            n => format!("Capturing in {n} seconds"),
        }
    }

    pub fn left(&self) -> u32 {
        self.left
    }

    /// A second went by: true when the count reached 0.
    pub fn tick(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.ui.set_text(self.count, self.left.to_string());
        self.ui.set_text(self.label, Self::words(self.left));
        self.left == 0
    }

    /// True when Cancel or Escape was used.
    pub fn input(&mut self, input: Input) -> bool {
        let mut cancel = matches!(input, Input::Key(Key::Escape));
        View::input(&mut self.ui, input, Duration::ZERO);
        for e in self.ui.take_events() {
            match e {
                UiEvent::Activated(n) if n == self.cancel => cancel = true,
                UiEvent::Escape => cancel = true,
                _ => {}
            }
        }
        cancel
    }

    /// Its size (logical).
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        (w.max(1) as u32, h.max(1) as u32)
    }
}

/// The countdown's surface: at the bottom centre, in the bar's place, on the overlay
/// layer (above a fullscreen window) without the keyboard until clicked.
pub fn countdown_spec(size: (u32, u32), dock: DockPlace) -> PanelSpec {
    let bottom = match dock.side {
        crate::dock::Side::Bottom => dock.zone + ABOVE_DOCK,
        _ => ABOVE_EDGE,
    };
    PanelSpec {
        layer: Layer::Overlay,
        anchor: Edges {
            top: false,
            bottom: true,
            left: false,
            right: false,
        },
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: Some([0, 0, bottom, 0]),
        namespace: "screenshot-countdown".into(),
        keyboard: Keyboard::OnDemand,
        output: None,
    }
}

/// The card's picture: the shot cut to the slot's shape (the middle of it, as
/// object-fit: cover), from a small copy kept for it.
/// The card's picture as last drawn: its size and pixels.
type Drawn = ((u32, u32), Rc<Vec<u8>>);

pub struct CardPicture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    drawn: RefCell<Option<Drawn>>,
}

/// A small copy of a premultiplied RGBA picture for the card, big enough to cover a
/// `max` slot (made on the saving worker).
pub fn card_copy(pixels: &[u8], width: u32, height: u32, max: (u32, u32)) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 {
        return (0, 0, Vec::new());
    }
    let k = (f64::from(max.0) / f64::from(width))
        .max(f64::from(max.1) / f64::from(height))
        .min(1.0);
    let w = ((f64::from(width) * k).round() as u32).max(1);
    let h = ((f64::from(height) * k).round() as u32).max(1);
    (
        w,
        h,
        crate::notifications::resize(pixels, width, height, w, h),
    )
}

impl CardPicture {
    /// A copy at most `max` per side of a premultiplied RGBA picture.
    pub fn new(pixels: &[u8], width: u32, height: u32, max: (u32, u32)) -> Self {
        let (w, h, small) = card_copy(pixels, width, height, max);
        Self::from_small(small, w, h)
    }

    /// From a copy made already (`card_copy`).
    pub fn from_small(pixels: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            pixels,
            drawn: RefCell::new(None),
        }
    }

    /// The slot's width for a picture of this shape: 89 high, 55 to 144 wide.
    pub fn slot_width(width: u32, height: u32) -> i32 {
        let w = f64::from(CARD_PICTURE_HEIGHT) * f64::from(width) / f64::from(height.max(1));
        (w.round() as i32).clamp(CARD_PICTURE_MIN, CARD_PICTURE_MAX)
    }
}

impl PictureSource for CardPicture {
    fn raster(&self, width: u32, height: u32) -> Option<Rc<Vec<u8>>> {
        if let Some((size, pixels)) = &*self.drawn.borrow()
            && *size == (width, height)
        {
            return Some(pixels.clone());
        }
        // Cut the middle to the slot's shape, then scale it to the slot.
        let (sw, sh) = (f64::from(self.width), f64::from(self.height));
        let want = f64::from(width) / f64::from(height.max(1));
        let (cw, ch) = if sw / sh > want {
            ((sh * want).round().max(1.0), sh)
        } else {
            (sw, (sw / want).round().max(1.0))
        };
        let (cw, ch) = (cw as u32, ch as u32);
        let cx = (self.width - cw.min(self.width)) / 2;
        let cy = (self.height - ch.min(self.height)) / 2;
        let mut cut = Vec::with_capacity((cw * ch * 4) as usize);
        for y in cy..cy + ch {
            let start = ((y * self.width + cx) * 4) as usize;
            cut.extend_from_slice(&self.pixels[start..start + (cw * 4) as usize]);
        }
        let out = Rc::new(crate::notifications::resize(&cut, cw, ch, width, height));
        *self.drawn.borrow_mut() = Some(((width, height), out.clone()));
        Some(out)
    }
}

/// What the card says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardState {
    /// Saved (and copied when the option is on).
    Saved { copied: bool },
    /// Not saved, copied only.
    Copied,
    /// Moved to the Trash by Delete: Undo brings it back.
    Trashed,
}

/// What a press on the card asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    Open,
    ShowInFiles,
    Delete,
    Undo,
    Close,
}

/// The card after a shot: the picture, what happened and where, Open, Show in Files and
/// Delete (Undo after Delete).
pub struct Card {
    pub ui: Ui,
    actions: Vec<(NodeId, CardAction)>,
    picture: Rc<CardPicture>,
    slot: i32,
    theme: Theme,
    state: CardState,
    /// Whether Delete is offered (there is a Trash to put it in).
    delete: bool,
}

impl Card {
    pub fn new(theme: Theme, picture: Rc<CardPicture>, slot: i32, state: CardState) -> Self {
        let mut card = Self {
            ui: Ui::new(Node::column(), theme, Surface::Page),
            actions: Vec::new(),
            picture,
            slot,
            theme,
            state,
            delete: true,
        };
        card.build();
        card
    }

    /// Offers Delete or not (there is no Trash to put the picture in).
    pub fn set_delete(&mut self, delete: bool) {
        if self.delete != delete {
            self.delete = delete;
            self.build();
        }
    }

    pub fn state(&self) -> CardState {
        self.state
    }

    pub fn set_state(&mut self, state: CardState) {
        if self.state != state {
            self.state = state;
            self.build();
        }
    }

    fn build(&mut self) {
        let theme = self.theme;
        let ink = Ink::of(&theme);
        let root = glass(
            Node::column()
                .width(Size::Fixed(CARD_WIDTH))
                .padding(Insets::all(CARD_PADDING))
                .spacing(CARD_GAP)
                .align(Align::Stretch)
                .group()
                .named("Screenshot"),
            &theme,
            CARD_RADIUS,
        );
        let mut ui = Ui::new(root, theme, Surface::Page);
        ui.set_transparent();
        ui.set_scale(self.ui.scale());
        let root = ui.root();
        let mut actions = Vec::new();
        let top = ui.add(root, Node::row().spacing(CARD_GAP).align(Align::Center));
        let trashed = self.state == CardState::Trashed;
        let open_picture = Node::row()
            .width(Size::Fixed(self.slot))
            .height(Size::Fixed(CARD_PICTURE_HEIGHT))
            .radius(CARD_PICTURE_RADIUS)
            .fill(Paint::Token(theme.tokens.dock_menu().backdrop))
            .picture(self.picture.clone() as Rc<dyn PictureSource>)
            .ring(Paint::Token(theme.tokens.dock_menu().edge), 1.0);
        if trashed {
            ui.add(top, open_picture);
        } else {
            let n = ui.add(top, open_picture.pressable("Open the screenshot"));
            actions.push((n, CardAction::Open));
        }
        let words = ui.add(top, Node::column().width(Size::Flex(1)).align(Align::Start));
        let (title, second, third) = match self.state {
            CardState::Saved { copied } => (
                "Screenshot saved",
                copied.then_some("Copied to the clipboard"),
                Some("Pictures / Screenshots"),
            ),
            CardState::Copied => ("Screenshot copied", Some("It could not be saved"), None),
            CardState::Trashed => ("Moved to the Trash", None, Some("Pictures / Screenshots")),
        };
        let line = |ui: &mut Ui, text: &str, style: TextStyle, level: TextLevel| {
            let row = ui.add(
                words,
                Node::row()
                    .height(Size::Fixed(CARD_LINE))
                    .align(Align::Center),
            );
            ui.add(
                row,
                Node::label(text.to_owned()).text_style(style).level(level),
            );
        };
        line(&mut ui, title, PART_CHOSEN, ink.text());
        if let Some(t) = second {
            line(&mut ui, t, PART, ink.secondary());
        }
        if let Some(t) = third {
            line(&mut ui, t, PART, ink.third());
        }
        let buttons = ui.add(
            root,
            Node::row()
                .spacing(CARD_BUTTON_GAP)
                .align(Align::Center)
                .group()
                .named("Screenshot actions"),
        );
        let button = |ui: &mut Ui, name: &str, action: CardAction, actions: &mut Vec<_>| {
            let n = ui.add(
                buttons,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CARD_BUTTON))
                    .align(Align::Center)
                    .fill(ink.fill(false))
                    .radius(CARD_BUTTON_RADIUS)
                    .pressable(name.to_owned()),
            );
            ui.add(n, Node::spacer());
            ui.add(
                n,
                Node::label(name.to_owned())
                    .text_style(PART)
                    .level(ink.text()),
            );
            ui.add(n, Node::spacer());
            actions.push((n, action));
        };
        match self.state {
            CardState::Trashed => button(&mut ui, "Undo", CardAction::Undo, &mut actions),
            CardState::Copied => {}
            CardState::Saved { .. } => {
                button(&mut ui, "Open", CardAction::Open, &mut actions);
                button(
                    &mut ui,
                    "Show in Files",
                    CardAction::ShowInFiles,
                    &mut actions,
                );
            }
        }
        if matches!(self.state, CardState::Saved { .. }) && self.delete {
            let delete = ui.add(
                buttons,
                Node::column()
                    .width(Size::Fixed(CARD_BUTTON))
                    .height(Size::Fixed(CARD_BUTTON))
                    .align(Align::Center)
                    .fill(ink.fill(false))
                    .radius(CARD_BUTTON_RADIUS)
                    .pressable("Delete"),
            );
            ui.add(delete, Node::spacer());
            ui.add(
                delete,
                Node::icon(glyph::trash() as Rc<dyn IconSource>)
                    .icon_size(CARD_GLYPH)
                    .level(ink.glyph()),
            );
            ui.add(delete, Node::spacer());
            actions.push((delete, CardAction::Delete));
        }
        if self.state == CardState::Copied {
            ui.remove(buttons);
        }
        let size = self.size_of(&mut ui);
        let scale = ui.scale();
        View::configure(
            &mut ui,
            (
                (size.0 as f32 * scale).round() as u32,
                (size.1 as f32 * scale).round() as u32,
            ),
        );
        self.ui = ui;
        self.actions = actions;
    }

    fn size_of(&self, ui: &mut Ui) -> (u32, u32) {
        let (w, h) = ui.natural_size();
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// Its size (logical).
    pub fn size(&mut self) -> (u32, u32) {
        let (w, h) = self.ui.natural_size();
        (w.max(1) as u32, h.max(1) as u32)
    }

    /// The button doing `action` (tests).
    pub fn node(&self, action: CardAction) -> Option<NodeId> {
        self.actions
            .iter()
            .rev()
            .find(|(_, a)| *a == action)
            .map(|(n, _)| *n)
    }

    /// Input on the card: what it asks for.
    pub fn input(&mut self, input: Input) -> Vec<CardAction> {
        let escape = matches!(input, Input::Key(Key::Escape));
        View::input(&mut self.ui, input, Duration::ZERO);
        let mut out = Vec::new();
        for e in self.ui.take_events() {
            match e {
                UiEvent::Activated(n) => {
                    if let Some((_, a)) = self.actions.iter().find(|(id, _)| *id == n) {
                        out.push(*a);
                    }
                }
                UiEvent::Escape => out.push(CardAction::Close),
                _ => {}
            }
        }
        if escape && !out.contains(&CardAction::Close) {
            out.push(CardAction::Close);
        }
        out
    }
}

/// The card's surface: the top right, 21 from the top and the right (the toasts'
/// place), above windows, taking the keyboard only when clicked.
pub fn card_spec(size: (u32, u32)) -> PanelSpec {
    PanelSpec {
        layer: Layer::Top,
        anchor: Edges {
            top: true,
            bottom: false,
            left: false,
            right: true,
        },
        size,
        exclusive_zone: 0,
        margin: 0,
        margins: Some([CARD_MARGIN, CARD_MARGIN, 0, 0]),
        namespace: "screenshot-card".into(),
        keyboard: Keyboard::OnDemand,
        output: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sash_ui::{Modifiers, app::ScreenshotKind};

    const W: u32 = 1280;
    const H: u32 = 800;

    fn picture() -> Screenshot {
        Screenshot {
            id: 0,
            kind: ScreenshotKind::Region,
            width: W,
            height: H,
            pixels: (0..W * H * 4).map(|i| (i % 251) as u8).collect(),
            windows: vec![
                ShotWindow {
                    identifier: "front".into(),
                    rect: Rect::new(700, 120, 460, 360),
                },
                ShotWindow {
                    identifier: "back".into(),
                    rect: Rect::new(80, 60, 640, 520),
                },
            ],
        }
    }

    fn dock() -> DockPlace {
        DockPlace {
            side: crate::dock::Side::Bottom,
            zone: 94,
        }
    }

    fn tool(remembered: Remembered) -> Tool {
        let mut t = Tool::new(Theme::dark(), picture(), remembered, dock());
        t.configure((W, H));
        t
    }

    /// A click: what the press or the release led to.
    fn press(t: &mut Tool, x: f64, y: f64) -> Outcome {
        t.input(Input::Pointer(Pointer::Motion { x, y }));
        match t.input(Input::Pointer(Pointer::Press { x, y })) {
            Outcome::Choosing => t.input(Input::Pointer(Pointer::Release { x, y })),
            other => other,
        }
    }

    fn centre(r: Rect) -> (f64, f64) {
        (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
    }

    /// The bar's outer edge and shadows are on the frozen picture while the bar is glass
    /// (sash-wm cannot draw them under this surface): the row above it at least the outer
    /// edge's 10% darker, the one below darker still (both shadows hang down). Without
    /// blur the bar is solid and the picture untouched.
    #[test]
    fn a_glass_bar_has_its_shadow_on_the_picture() {
        let mut t = tool(Remembered::default());
        let draw = |t: &mut Tool| {
            let mut pixels = vec![0; (W * H * 4) as usize];
            let full = Rect::sized(W as i32, H as i32);
            let mut canvas = Canvas::new(&mut pixels, W, H, full).expect("canvas");
            t.ui.draw(&mut canvas);
            pixels
        };
        let plain = draw(&mut t);
        t.set_blur(true);
        let hole = t.scene.borrow().hole.expect("glass");
        let glass = draw(&mut t);
        // How much darker a row is around the bar's middle, all channels but alpha.
        let darker = |y: i32| {
            let sum = |p: &[u8]| -> f32 {
                let x = hole.x + hole.w / 2;
                (x - 20..x + 20)
                    .flat_map(|x| (0..3).map(move |c| ((y * W as i32 + x) * 4 + c) as usize))
                    .map(|i| f32::from(p[i]))
                    .sum()
            };
            1.0 - sum(&glass) / sum(&plain)
        };
        let (above, below) = (darker(hole.y - 1), darker(hole.y + hole.h));
        assert!((0.10..0.25).contains(&above), "{above}");
        assert!(below > above + 0.10 && below < 0.45, "{below}");
        assert_eq!(darker(hole.y - 120), 0.0, "far above it");
    }

    #[test]
    fn a_drag_draws_the_area_and_enter_takes_it() {
        let mut t = tool(Remembered::default());
        assert_eq!(t.area(), None);
        t.input(Input::Pointer(Pointer::Press { x: 100.0, y: 100.0 }));
        t.input(Input::Pointer(Pointer::Motion { x: 300.0, y: 200.0 }));
        t.input(Input::Pointer(Pointer::Release { x: 300.0, y: 200.0 }));
        assert_eq!(t.area(), Some(Rect::new(100, 100, 200, 100)));
        assert_eq!(
            t.input(Input::Key(Key::Enter)),
            Outcome::Capture(Capture::Area(Rect::new(100, 100, 200, 100)), Delay::None)
        );
        // Moved by dragging inside, resized by a handle (the bottom right corner).
        t.input(Input::Pointer(Pointer::Press { x: 150.0, y: 150.0 }));
        t.input(Input::Pointer(Pointer::Release { x: 160.0, y: 170.0 }));
        assert_eq!(t.area(), Some(Rect::new(110, 120, 200, 100)));
        t.input(Input::Pointer(Pointer::Press { x: 310.0, y: 220.0 }));
        t.input(Input::Pointer(Pointer::Release { x: 400.0, y: 300.0 }));
        assert_eq!(t.area(), Some(Rect::new(110, 120, 290, 180)));
        // The bar moves to the top when the area reaches under it.
        let bottom = t.bar_rect().expect("bar");
        assert!(bottom.y > 600);
        t.input(Input::Pointer(Pointer::Press { x: 300.0, y: 250.0 }));
        t.input(Input::Pointer(Pointer::Release { x: 300.0, y: 780.0 }));
        assert_eq!(t.bar_rect().expect("bar").y, TOP);
        assert_eq!(t.remembered().area, t.area(), "kept for the next time");
    }

    #[test]
    fn the_keyboard_alone_is_enough() {
        let mut t = tool(Remembered::default());
        // The first arrow: a centred area half the screen; Shift moves 10.
        t.input(Input::Key(Key::Right));
        assert_eq!(t.area(), Some(Rect::new(320, 200, 640, 400)));
        t.input(Input::Modifiers(Modifiers {
            shift: true,
            ..Default::default()
        }));
        t.input(Input::Key(Key::Down));
        assert_eq!(t.area(), Some(Rect::new(320, 210, 640, 400)));
        t.input(Input::Modifiers(Modifiers {
            ctrl: true,
            ..Default::default()
        }));
        t.input(Input::Key(Key::Left));
        assert_eq!(
            t.area(),
            Some(Rect::new(320, 210, 639, 400)),
            "Ctrl resizes"
        );
        t.input(Input::Modifiers(Modifiers::default()));
        // The letters choose the mode; the arrows step through the windows.
        t.input(Input::Text("w".into()));
        assert_eq!(t.mode(), Mode::Window);
        assert_eq!(t.window().as_deref(), Some("front"), "the topmost first");
        t.input(Input::Key(Key::Right));
        assert_eq!(t.window().as_deref(), Some("back"));
        assert_eq!(
            t.input(Input::Key(Key::Enter)),
            Outcome::Capture(
                Capture::Window("back".into(), Rect::new(80, 60, 640, 520)),
                Delay::None
            )
        );
        t.input(Input::Text("S".into()));
        assert_eq!(
            t.input(Input::Key(Key::Space)),
            Outcome::Capture(Capture::Screen, Delay::None)
        );
        // Tab walks the bar: Close, the three parts, Options, Capture.
        let mut seen = Vec::new();
        for _ in 0..6 {
            t.input(Input::Key(Key::Tab));
            let f = t.ui.focused().expect("focus");
            seen.push(t.controls.iter().find(|(n, _)| *n == f).map(|(_, c)| *c));
        }
        assert_eq!(
            seen,
            [
                Some(Control::Close),
                Some(Control::Part(Mode::Area)),
                Some(Control::Part(Mode::Window)),
                Some(Control::Part(Mode::Screen)),
                Some(Control::Options),
                Some(Control::Capture),
            ]
        );
        // Enter on Options (focused by the keyboard) opens the menu; Down and Enter
        // choose 10 seconds; Escape closes the menu, then the tool.
        t.input(Input::Key(Key::BackTab));
        t.input(Input::Key(Key::Enter));
        assert!(t.menu_open());
        t.input(Input::Key(Key::Down));
        t.input(Input::Key(Key::Down));
        t.input(Input::Key(Key::Enter));
        assert!(!t.menu_open());
        assert_eq!(t.remembered().delay, Delay::Ten);
        t.input(Input::Key(Key::Tab));
        assert_eq!(
            t.input(Input::Key(Key::Enter)),
            Outcome::Capture(Capture::Screen, Delay::Ten)
        );
        let mut t = tool(Remembered::default());
        t.input(Input::Key(Key::Tab));
        t.input(Input::Key(Key::Tab));
        t.input(Input::Key(Key::Tab));
        t.input(Input::Key(Key::Tab));
        t.input(Input::Key(Key::Tab));
        t.input(Input::Key(Key::Enter));
        assert!(t.menu_open());
        assert_eq!(t.input(Input::Key(Key::Escape)), Outcome::Choosing);
        assert!(!t.menu_open());
        assert_eq!(t.input(Input::Key(Key::Escape)), Outcome::Close);
    }

    #[test]
    fn the_bar_and_the_menu_by_pointer() {
        let mut t = tool(Remembered::default());
        let (_, window) = t.control(Control::Part(Mode::Window)).expect("window");
        let (x, y) = centre(window);
        press(&mut t, x, y);
        assert_eq!(t.mode(), Mode::Window);
        // A click on a window takes it.
        assert_eq!(
            press(&mut t, 900.0, 200.0),
            Outcome::Capture(
                Capture::Window("front".into(), Rect::new(700, 120, 460, 360)),
                Delay::None
            )
        );
        let (_, options) = t.control(Control::Options).expect("options");
        let (x, y) = centre(options);
        press(&mut t, x, y);
        assert!(t.menu_open());
        let menu = t.menu_rect().expect("menu");
        assert_eq!(menu.w, MENU_WIDTH);
        assert_eq!(menu.bottom() + MENU_ABOVE, t.bar_rect().expect("bar").y);
        let (_, copy) = t.control(Control::Copy).expect("copy");
        let (x, y) = centre(copy);
        press(&mut t, x, y);
        assert!(!t.remembered().copy);
        assert!(!t.menu_open(), "a choice closes the menu");
        // The disabled rows do nothing; a press outside closes the menu and takes
        // nothing.
        let (_, options) = t.control(Control::Options).expect("options");
        let (x, y) = centre(options);
        press(&mut t, x, y);
        let (_, pointer) = t.control(Control::Pointer).expect("pointer");
        let (x, y) = centre(pointer);
        assert_eq!(press(&mut t, x, y), Outcome::Choosing);
        assert!(t.menu_open());
        assert_eq!(press(&mut t, 20.0, 20.0), Outcome::Choosing);
        assert!(!t.menu_open());
        let (_, close) = t.control(Control::Close).expect("close");
        let (x, y) = centre(close);
        assert_eq!(press(&mut t, x, y), Outcome::Close);
        // Screen mode: a click anywhere takes it all; Capture with no area too.
        let mut t = tool(Remembered::default());
        let (_, capture) = t.control(Control::Capture).expect("capture");
        let (x, y) = centre(capture);
        assert_eq!(
            press(&mut t, x, y),
            Outcome::Capture(Capture::Screen, Delay::None)
        );
        t.set_mode(Mode::Screen);
        assert_eq!(
            press(&mut t, 30.0, 30.0),
            Outcome::Capture(Capture::Screen, Delay::None)
        );
    }

    #[test]
    fn what_is_taken_is_the_frozen_picture() {
        let t = tool(Remembered::default());
        let (w, h, all) = t.take(None);
        assert_eq!((w, h), (W, H));
        assert_eq!(all, picture().pixels);
        let (w, h, part) = t.take(Some(Rect::new(10, 20, 30, 40)));
        assert_eq!((w, h), (30, 40));
        assert_eq!(
            part,
            crate::screenshot::crop(&picture().pixels, W, Rect::new(10, 20, 30, 40))
        );
        assert_eq!(t.take(Some(Rect::new(2000, 0, 5, 5))).0, 0);
    }

    #[test]
    fn the_countdown_counts_and_cancels() {
        let mut c = Countdown::new(Theme::dark(), 3);
        assert_eq!(c.left(), 3);
        assert!(!c.tick());
        assert!(!c.tick());
        assert!(c.tick());
        let mut c = Countdown::new(Theme::dark(), 10);
        assert!(c.input(Input::Key(Key::Escape)));
        let mut c = Countdown::new(Theme::dark(), 10);
        c.ui.set_focus(Some(c.cancel));
        assert!(c.input(Input::Key(Key::Enter)));
    }

    #[test]
    fn the_card_offers_what_its_state_allows() {
        let small = Rc::new(CardPicture::new(&picture().pixels, W, H, (432, 267)));
        let slot = CardPicture::slot_width(W, H);
        assert_eq!(slot, 142);
        assert_eq!(CardPicture::slot_width(100, 1000), CARD_PICTURE_MIN);
        assert_eq!(CardPicture::slot_width(4000, 100), CARD_PICTURE_MAX);
        let mut card = Card::new(
            Theme::dark(),
            small,
            slot,
            CardState::Saved { copied: true },
        );
        assert!(card.node(CardAction::Open).is_some());
        assert!(card.node(CardAction::ShowInFiles).is_some());
        assert!(card.node(CardAction::Delete).is_some());
        assert!(card.ui.issues().is_empty(), "{:?}", card.ui.issues());
        let delete = card.node(CardAction::Delete).expect("delete");
        card.ui.set_focus(Some(delete));
        assert_eq!(card.input(Input::Key(Key::Enter)), [CardAction::Delete]);
        card.set_state(CardState::Trashed);
        assert!(card.node(CardAction::Delete).is_none());
        assert!(card.node(CardAction::Undo).is_some());
        assert_eq!(card.input(Input::Key(Key::Escape)), [CardAction::Close]);
    }
}
