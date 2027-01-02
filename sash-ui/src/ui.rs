// SPDX-License-Identifier: Apache-2.0

//! The widget host: a tree, its layout, focus, hover and press state, animations, and
//! drawing limited to damage. It is a [`View`], so a [`crate::Panel`] shows it.
//!
//! Logical state changes at once: a key or click moves focus, presses or activates
//! before anything is drawn, and the next input acts on the new state. Only the drawn
//! ring position and hover fills follow over [`crate::anim::ANIMATION`], on the time the
//! caller passes in. Every change marks just the widgets it touches.

mod segments;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use sash_text::{ClientText, Image, Line, TextStack};

use crate::{
    anim::Tween,
    canvas::{Canvas, Color, ShadowMask, to_device},
    controls,
    damage::Damage,
    focus,
    geometry::Rect,
    icon::IconRaster,
    input::{Input, Key, Pointer},
    layout::{layout, stuck_at},
    panel::View,
    scroll::{self, Glide, Go, Rows},
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{
        Button, ButtonStyle, CAPTION_HEIGHT, ICON_GAP, Icon, Issue, Kind, Node, NodeId, Reacts,
        Semantics, TILE_OUT, TILE_TOP, Text, TextStyle, Tree,
    },
};

/// The focus ring (docs/design.md, through sash-theme): 2 px wide, 3 px outside the
/// widget (logical pixels).
pub const RING_WIDTH: i32 = crate::theme::FOCUS_RING_WIDTH;
pub const RING_GAP: i32 = crate::theme::FOCUS_RING_OFFSET;
/// Chrome radius (docs/design.md): min(shorter side x RADIUS_FACTOR, MAX_RADIUS).
pub const RADIUS_FACTOR: f32 = 0.236;
pub const MAX_RADIUS: f32 = 21.0;
/// The spec's hand-set exception: the dock and the launcher panel.
pub const PANEL_RADIUS: f32 = 34.0;
/// A scroll container's bar: its distance from the container's right, top and bottom
/// edges (PROPOSAL: the long menu's 5).
pub const SCROLL_BAR_INSET: i32 = 5;

/// The radius of a widget at `rect` (device pixels) at `scale`.
pub fn radius(rect: Rect, scale: f32) -> f32 {
    (rect.w.min(rect.h) as f32 * RADIUS_FACTOR).min(MAX_RADIUS * scale)
}

/// What happened, for the app to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A click, Enter or Space on a widget; on a text field Enter only.
    Activated(NodeId),
    /// Escape with nothing open to close.
    Escape,
    /// A text field's text changed (by typing or Backspace).
    TextChanged(NodeId),
    /// The wheel turned (logical pixels, positive down).
    Scroll(i32),
    /// A widget's context menu was asked for: a right-click on it, or the Menu key
    /// (Shift+F10) while it has focus.
    Menu(NodeId),
    /// A slider's value changed (by the pointer or the arrow keys).
    Changed(NodeId),
}

struct CachedText {
    key: (u32, [u8; 4], i32, u32),
    image: Image,
    height: f32,
    ascent: f32,
    /// The advance width (logical).
    advance: f32,
}

/// Lines shaped lately, kept while pages are built again (a list that scrolls is, for
/// every row that comes to show): the same text in the same style and width is shaped
/// once. Labels only, never what is typed into a field.
#[derive(Default)]
struct Lines {
    new: HashMap<LineKey, Rc<Line>>,
    /// The ones before those: dropped when `new` is full, but for what was used again.
    old: HashMap<LineKey, Rc<Line>>,
}

/// The text, its style and the width it is cut to.
type LineKey = (
    ClientText,
    (u32, u16, sash_text::Family, u32, bool),
    Option<u32>,
);

impl Lines {
    /// Lines in each half.
    const MOST: usize = 1024;

    fn get(
        &mut self,
        stack: &mut TextStack,
        text: ClientText,
        style: sash_text::Style,
        width: Option<f32>,
    ) -> Rc<Line> {
        let look = (
            style.size.to_bits(),
            style.weight,
            style.family,
            style.tracking.to_bits(),
            style.slant,
        );
        let key = (text, look, width.map(f32::to_bits));
        if let Some(line) = self.new.get(&key) {
            return line.clone();
        }
        let line = self
            .old
            .remove(&key)
            .unwrap_or_else(|| Rc::new(stack.line(&key.0, style, width)));
        if self.new.len() >= Self::MOST {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.insert(key, line.clone());
        line
    }
}

pub struct Ui {
    tree: Tree,
    /// Where the focused text field's caret was last drawn (logical x).
    field_caret: Option<(NodeId, i32)>,
    /// The theme as the app gave it.
    theme: Theme,
    /// The tokens drawn with: `theme`, or its glass version on a glass surface.
    drawn: Theme,
    background: Surface,
    /// A panel shape: the background is a rounded rectangle of this radius with a
    /// hairline edge, transparent outside (the dock, the launcher); None fills all.
    panel_radius: Option<f32>,
    /// The panel is glass (docs/design.md, "PANELS"): the tint over the compositor's
    /// blur, an inner edge and a top highlight; else the opaque background.
    glass: bool,
    /// What the glass is (`set_glass_kind`): its tint, edge and tokens.
    glass_kind: sash_theme::Glass,
    /// Widgets that touch each other (`set_flush`).
    flush: bool,
    /// The widget whose own widgets are flush, in a surface that is not (`set_flush_in`).
    flush_in: Vec<NodeId>,
    /// The rows at the top left clear for the compositor's bar (`set_clear_top`), logical.
    clear_top: i32,
    /// The rows at the top a dialog leaves free (`set_dialog_top`), logical.
    dialog_top: i32,
    /// Nothing is drawn behind the widgets (a full-screen overlay whose own fill
    /// dims what is under it: the authentication prompt).
    transparent: bool,
    /// Draws the widgets over what the caller drew first (no background, nothing
    /// cleared): the lock screen's wallpaper.
    overlay: bool,
    /// A press reached no interactive widget (`take_press_away`).
    pressed_away: bool,
    scale: f32,
    /// Logical size.
    size: (i32, i32),
    text: TextStack,
    focus: Option<NodeId>,
    focus_visible: bool,
    /// The widget each group was last focused at, by its outermost group.
    roving: HashMap<NodeId, NodeId>,
    hover: Option<NodeId>,
    pressed: Option<NodeId>,
    /// The pressed widget when the page was built again under the press: its name and place.
    /// The same one there at the release is clicked.
    pressed_gone: Option<(Text, Rect)>,
    ring: Tween<Rect>,
    ring_shown: bool,
    fades: HashMap<NodeId, Tween<f32>>,
    /// The same for what is pressed.
    presses: HashMap<NodeId, Tween<f32>>,
    /// Switches whose knob is on its way: how far to the right it is, 0 to 1.
    knobs: HashMap<NodeId, Tween<f32>>,
    /// Switches taken away since the last drawing, as they were drawn, and the ones
    /// added: a page built again goes on with the knob where it was (`carry_knobs`).
    knobs_gone: Vec<GoneKnob>,
    knobs_new: Vec<NodeId>,
    /// Switches drawn at least once, or built again for one that was: only what was seen
    /// on the other side slides.
    knobs_seen: HashSet<NodeId>,
    /// Knobs told to go that no frame has shown yet: they set out with it (`move_knob`).
    knobs_waiting: HashSet<NodeId>,
    /// Whether the clock was moved since the last of them was told.
    knobs_set_out: bool,
    /// The fills of the segmented controls seen, the ones taken away since the last
    /// drawing and the groups added (`segments.rs`).
    fills: HashMap<NodeId, segments::Fill>,
    fills_gone: Vec<segments::GoneFill>,
    fills_new: Vec<NodeId>,
    /// A choice or the layout changed: the fills follow with the next frame.
    fills_stale: bool,
    /// Widgets drawn with everything inside them at an opacity (`fade`).
    opacity: HashMap<NodeId, Tween<f32>>,
    /// Widgets drawn away from their place, gliding back to it (logical offsets):
    /// their layout, hit-testing and focus are already final.
    slides: HashMap<NodeId, Tween<(f32, f32)>>,
    /// Something shows only while it is pointed at (`Node::on_point`).
    any_on_point: bool,
    /// A widget held by the pointer: drawn at this offset from its place, above the
    /// rest, until it is put down.
    lifted: Option<(NodeId, (f32, f32))>,
    /// Scroll containers gliding to their offset, by their key (scroll.rs): the tree is
    /// laid out where they end; only the drawing and what is hit follow.
    glides: HashMap<&'static str, Glide>,
    /// A key is being handled: a list follows the focus it moves.
    rows_follow: bool,
    /// While drawing: how far down the widget being drawn still is, device pixels.
    slid: i32,
    now: Duration,
    /// Device pixels.
    damage: Damage,
    events: Vec<UiEvent>,
    texts: HashMap<NodeId, CachedText>,
    lines: Lines,
    icons: HashMap<(NodeId, u32), Option<Rc<IconRaster>>>,
    /// Open batches (`begin_batch`): while any is open, changes to the tree are laid
    /// out and checked once, when the last one ends.
    batches: u32,
    /// A change waits for the end of the batch.
    stale: bool,
    /// Focus moved inside a batch: the ring moves (and glides) once the batch is laid
    /// out, to where the widget ends up.
    ring_pending: bool,
    /// Focus moved by the keyboard inside a batch: its scroll containers bring it
    /// into view once the batch is laid out.
    reveal_pending: bool,
    /// Where the pointer was last (logical): the wheel scrolls what is under it.
    pointer_at: Option<(f64, f64)>,
    /// Scrolling less than a pixel, and less than a row of a list that moves by rows
    /// (`wheel_rows`), kept for the next event: a slow scroll adds up.
    wheel_part: f64,
    wheel_row_part: f64,
    /// Shift is held: sliders move by one stop.
    shift: bool,
    /// Tests: how many times the tree was laid out.
    #[cfg(test)]
    layouts: usize,
}

impl Ui {
    pub fn new(root: Node, theme: Theme, background: Surface) -> Self {
        let ui = Self {
            field_caret: None,
            tree: Tree::new(root),
            theme,
            drawn: theme,
            background,
            panel_radius: None,
            glass: false,
            glass_kind: sash_theme::Glass::Window,
            flush: false,
            flush_in: Vec::new(),
            clear_top: 0,
            dialog_top: 0,
            transparent: false,
            overlay: false,
            pressed_away: false,
            scale: 1.0,
            size: (0, 0),
            text: TextStack::new(),
            focus: None,
            focus_visible: false,
            roving: HashMap::new(),
            hover: None,
            pressed: None,
            pressed_gone: None,
            ring: Tween::at(Rect::default()),
            ring_shown: false,
            fades: HashMap::new(),
            presses: HashMap::new(),
            knobs: HashMap::new(),
            knobs_gone: Vec::new(),
            knobs_new: Vec::new(),
            knobs_seen: HashSet::new(),
            knobs_waiting: HashSet::new(),
            knobs_set_out: false,
            fills: HashMap::new(),
            fills_gone: Vec::new(),
            fills_new: Vec::new(),
            fills_stale: false,
            opacity: HashMap::new(),
            slides: HashMap::new(),
            any_on_point: false,
            lifted: None,
            glides: HashMap::new(),
            rows_follow: false,
            slid: 0,
            now: Duration::ZERO,
            damage: Damage::default(),
            events: Vec::new(),
            texts: HashMap::new(),
            lines: Lines::default(),
            icons: HashMap::new(),
            batches: 0,
            stale: false,
            ring_pending: false,
            reveal_pending: false,
            pointer_at: None,
            wheel_part: 0.0,
            wheel_row_part: 0.0,
            shift: false,
            #[cfg(test)]
            layouts: 0,
        };
        ui.check();
        ui
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn root(&self) -> NodeId {
        self.tree.root()
    }

    /// The theme the app gave (not its glass version).
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The tokens as drawn: on a glass surface, their glass version.
    fn drawn_theme(&self) -> Theme {
        if self.glass || self.glass_kind != sash_theme::Glass::Window {
            Theme {
                tokens: self.theme.tokens.placed(self.glass_kind),
            }
        } else {
            self.theme
        }
    }

    /// The tokens `id` is drawn with: inside a glass window's opaque page, card or menu
    /// with the plain fills and lines (docs/design.md, "PANELS": the light glass's white
    /// ones would not show there).
    fn theme_at(&self, id: NodeId) -> Theme {
        if !self.glass || self.glass_kind != sash_theme::Glass::Window {
            return self.drawn_theme();
        }
        let mut next = Some(id);
        while let Some(node) = next.and_then(|n| self.tree.get(n)) {
            if let Kind::Container(c) = &node.kind
                && (c.plate
                    || matches!(
                        c.decor.fill,
                        Some(crate::tree::Paint::Surface(_) | crate::tree::Paint::Popover)
                    ))
            {
                return Theme {
                    tokens: self.theme.tokens.on_glass_page(),
                };
            }
            next = node.parent();
        }
        self.drawn_theme()
    }

    /// Adds `node` as the last child of `parent`.
    pub fn add(&mut self, parent: NodeId, node: Node) -> NodeId {
        let switch = matches!(node.kind, Kind::Toggle(_)) && !self.knobs_gone.is_empty();
        let segments = segments::is_group(&node) && !self.fills_gone.is_empty();
        self.any_on_point |= node.on_point;
        let id = self.tree.add(parent, node);
        if segments {
            self.fills_new.push(id);
        }
        if switch {
            self.knobs_new.push(id);
        }
        self.settle();
        id
    }

    /// Puts `id` at place `at` among its parent's children: a row added above the others
    /// of a list.
    pub fn place(&mut self, id: NodeId, at: usize) {
        self.tree.place(id, at);
        self.settle();
    }

    /// Starts a batch of changes (a page built again): until the matching
    /// `end_batch`, adding, removing and changing text do not lay the tree out, so a
    /// page of N widgets is laid out once instead of N times. Positions read inside a
    /// batch are the ones from before it. Batches nest.
    pub fn begin_batch(&mut self) {
        self.batches += 1;
    }

    /// Ends a batch: the tree is checked and laid out once, if anything changed.
    pub fn end_batch(&mut self) {
        self.batches = self.batches.saturating_sub(1);
        if self.batches > 0 {
            return;
        }
        if self.stale {
            self.stale = false;
            self.check();
            self.relayout();
        }
        if self.reveal_pending {
            self.reveal_pending = false;
            self.reveal_focus();
        }
        if self.ring_pending {
            self.ring_pending = false;
            self.update_ring();
        }
    }

    /// After a change to the tree: checked and laid out now, or at the end of the
    /// open batch.
    fn settle(&mut self) {
        if self.batches > 0 {
            self.stale = true;
        } else {
            self.check();
            self.relayout();
        }
    }

    /// Removes `id` and its subtree; focus moves on if it was inside.
    pub fn remove(&mut self, id: NodeId) {
        if id == self.root() {
            return;
        }
        let before = focus::focusables(&self.tree);
        // `id` and everything under it.
        let mut gone = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            if let Some(node) = self.tree.get(n) {
                gone.push(n);
                stack.extend(node.children());
            }
        }
        for &n in &gone {
            if let Some(rect) = self.tree.get(n).map(Node::rect) {
                self.mark(rect);
            }
            self.texts.remove(&n);
            self.texts.remove(&detail_slot(n));
            self.fades.remove(&n);
            self.presses.remove(&n);
            self.keep_knob(n);
            self.keep_fill(n);
            self.opacity.remove(&n);
            if let Some(drawn) = self.drawn_rect(n) {
                self.mark_moving(drawn);
            }
            self.slides.remove(&n);
            if self.lifted.is_some_and(|(l, _)| l == n) {
                self.lifted = None;
            }
        }
        if let Some(node) = self.pressed.filter(|p| gone.contains(p)) {
            let node = self.tree.get(node);
            self.pressed_gone = node.and_then(|n| Some((n.name()?.clone(), n.rect())));
        }
        if !self.icons.is_empty() {
            let gone: std::collections::HashSet<NodeId> = gone.iter().copied().collect();
            self.icons.retain(|(i, _), _| !gone.contains(i));
        }
        self.tree.remove(id);
        self.roving
            .retain(|stop, at| !gone.contains(stop) && !gone.contains(at));
        if self.hover.is_some_and(|h| gone.contains(&h)) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|p| gone.contains(&p)) {
            self.pressed = None;
        }
        self.keep_focus(&before);
        self.settle();
    }

    /// Changes a widget's fill, ring and radius (an outline that marks it) and draws it
    /// again.
    pub fn set_paint(
        &mut self,
        id: NodeId,
        fill: Option<crate::tree::Paint>,
        ring: Option<(crate::tree::Paint, f32)>,
        radius: Option<f32>,
    ) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let crate::tree::Kind::Container(c) = &mut node.kind else {
            return;
        };
        c.decor.fill = fill;
        c.decor.ring = ring;
        c.decor.radius = radius;
        let rect = node.rect();
        self.mark(rect);
    }

    /// Changes a widget's height and lays the tree out again (at once: a caller that
    /// wants the move drawn slides what moved, `slide_by`).
    pub fn set_height(&mut self, id: NodeId, height: crate::tree::Size) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if node.height == height {
            return;
        }
        node.height = height;
        self.settle();
    }

    /// Changes a widget's width and lays the tree out again (as `set_height`).
    pub fn set_width(&mut self, id: NodeId, width: crate::tree::Size) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if node.width == width {
            return;
        }
        node.width = width;
        self.settle();
    }

    /// Moves a widget placed with `Node::at` to (x, y) from its stack parent's inner
    /// corner and lays the tree out again (the screenshot tool's menu and size, placed
    /// once the bar's controls have a place).
    pub fn set_at(&mut self, id: NodeId, x: i32, y: i32) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if node.at.is_none() || node.at == Some((x, y)) {
            return;
        }
        node.at = Some((x, y));
        self.mark_all();
        self.settle();
    }

    /// An inert widget (and everything inside it) is still drawn, but cannot be focused
    /// or hit and is not announced: one that is fading out.
    pub fn set_inert(&mut self, id: NodeId, inert: bool) {
        let before = focus::focusables(&self.tree);
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if node.inert == inert {
            return;
        }
        node.inert = inert;
        if inert {
            let inside: Vec<NodeId> = self
                .tree
                .order()
                .into_iter()
                .filter(|&n| self.is_within(n, id))
                .collect();
            if self.hover.is_some_and(|h| inside.contains(&h)) {
                self.set_hover(None);
            }
            if self.pressed.is_some_and(|p| inside.contains(&p)) {
                self.pressed = None;
            }
        }
        self.keep_focus(&before);
    }

    /// `id` and everything inside it go to `to` (0 to 1) opacity over `duration`
    /// from `now`, from the opacity drawn now (a zero duration: at once). Only the
    /// drawing changes.
    pub fn fade(&mut self, id: NodeId, to: f32, now: Duration, duration: Duration) {
        self.advance(now);
        let to = to.clamp(0.0, 1.0);
        let from = self.opacity.get(&id).map_or(1.0, |t| t.value(self.now));
        let mut tween = Tween::at(from).lasting(duration);
        if duration.is_zero() {
            tween.jump(to);
        } else {
            tween.retarget(to, now);
        }
        self.opacity.insert(id, tween);
        if let Some(drawn) = self.drawn_rect(id) {
            self.mark_moving(drawn);
        }
    }

    /// The opacity `id` is drawn at now: its own and its ancestors' (`fade`).
    pub fn drawn_opacity(&self, id: NodeId) -> f32 {
        let mut alpha = 1.0;
        let mut next = (self.any_on_point || !self.opacity.is_empty()).then_some(id);
        while let Some(n) = next {
            alpha *= self.own_opacity(n);
            next = self.tree.get(n).and_then(Node::parent);
        }
        alpha
    }

    fn own_opacity(&self, id: NodeId) -> f32 {
        let faded = self.opacity.get(&id);
        let faded = faded.map_or(1.0, |t| t.value(self.now).clamp(0.0, 1.0));
        if self.tree.get(id).is_some_and(|n| n.on_point) {
            faded * self.point_scope(id).map_or(1.0, |s| self.pointed(s))
        } else {
            faded
        }
    }

    /// The nearest widget from `id` up whose parts show while it is pointed at.
    fn point_scope(&self, id: NodeId) -> Option<NodeId> {
        let mut next = self.any_on_point.then_some(id);
        while let Some(n) = next {
            let node = self.tree.get(n)?;
            if node.points {
                return Some(n);
            }
            next = node.parent;
        }
        None
    }

    /// How much `scope` is pointed at, 0 to 1; whole with the keyboard in it.
    fn pointed(&self, scope: NodeId) -> f32 {
        let has = |id: &NodeId| self.is_within(*id, scope);
        if self.focus_visible && self.focus.as_ref().is_some_and(has) {
            return 1.0;
        }
        let on = self.fades.iter().filter(|(id, _)| has(id));
        on.map(|(_, t)| t.value(self.now))
            .sum::<f32>()
            .clamp(0.0, 1.0)
    }

    /// `id` and every widget inside it glide from `offset` (logical) to their places
    /// over `duration` from `now` (see `slide_from`), from where each is drawn now
    /// (a slide still running goes on from its current offset).
    pub fn slide_by(&mut self, id: NodeId, offset: (i32, i32), now: Duration, duration: Duration) {
        self.advance(now);
        let inside: Vec<NodeId> = self
            .tree
            .order()
            .into_iter()
            .filter(|&n| self.is_within(n, id))
            .collect();
        for n in inside {
            let Some(r) = self.tree.get(n).map(Node::rect) else {
                continue;
            };
            let (dx, dy) = self.offset(n);
            let from = Rect::new(
                r.x + offset.0 + dx.round() as i32,
                r.y + offset.1 + dy.round() as i32,
                r.w,
                r.h,
            );
            self.slide_from(n, from, now, duration);
        }
    }

    pub fn set_disabled(&mut self, id: NodeId, disabled: bool) {
        let before = focus::focusables(&self.tree);
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if node.disabled == disabled {
            return;
        }
        node.disabled = disabled;
        let gone: Vec<NodeId> = self
            .tree
            .order()
            .into_iter()
            .filter(|&n| self.is_within(n, id))
            .collect();
        for n in gone {
            if let Some(rect) = self.tree.get(n).map(Node::rect) {
                self.mark(rect);
            }
            if disabled && self.hover == Some(n) {
                self.set_hover(None);
            }
            if disabled && self.pressed == Some(n) {
                self.set_pressed(None);
            }
        }
        self.keep_focus(&before);
    }

    /// Changes the theme (the appearance and accent settings): everything is drawn
    /// again.
    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.drawn = self.drawn_theme();
            self.texts.clear();
            self.mark_all();
        }
    }

    /// Draws the background as a rounded panel of `radius` (logical) with a hairline
    /// edge, transparent outside it (the dock and the launcher: 34).
    pub fn set_panel(&mut self, radius: f32) {
        self.panel_radius = Some(radius);
        self.mark_all();
    }

    /// Glass or the opaque background (the glass effect setting; the compositor
    /// blurs behind it only when the app asked, `Ctl::set_blur`).
    pub fn set_glass(&mut self, glass: bool) {
        if self.glass != glass {
            self.glass = glass;
            self.drawn = self.drawn_theme();
            self.texts.clear();
            self.mark_all();
        }
    }

    /// What this panel is: the dock, a panel or a menu (docs/design.md, "SHARED PANEL
    /// AND MENU LOOK"). Its tokens hold with the glass effect off too: only the tint
    /// becomes solid then. `Glass::Window` (the default) is the glass of a window.
    pub fn set_glass_kind(&mut self, kind: sash_theme::Glass) {
        if self.glass_kind != kind {
            self.glass_kind = kind;
            self.drawn = self.drawn_theme();
            self.texts.clear();
            self.mark_all();
        }
    }

    /// Whether this is a panel or a menu of the shell (`set_glass_kind`), not a window.
    pub(crate) fn is_panel(&self) -> bool {
        self.glass_kind != sash_theme::Glass::Window
    }

    /// For a panel whose cells and rows touch (the launcher, design 78): what is pointed
    /// at is lit without a hairline, and the focus ring is drawn inside the widget over
    /// that same light, so neither reaches a neighbour.
    pub fn set_flush(&mut self) {
        self.flush = true;
    }

    /// As `set_flush`, only for the widgets inside `id` (the window bar: 3 apart).
    pub fn set_flush_in(&mut self, id: NodeId) {
        self.flush_in.retain(|n| self.tree.get(*n).is_some());
        self.flush_in.push(id);
    }

    fn is_flush(&self, id: NodeId) -> bool {
        self.flush || self.flush_in.iter().any(|f| self.is_within(id, *f))
    }

    /// Dialogs (`controls::add_dialog`) keep off the top `rows`: the window's bar, by which
    /// it is still moved and closed.
    pub fn set_dialog_top(&mut self, rows: i32) {
        self.dialog_top = rows;
    }

    pub(crate) fn dialog_top(&self) -> i32 {
        self.dialog_top
    }

    /// Leaves the top `rows` (logical) of a window's background clear: the compositor's
    /// bar shows there, behind the widgets (`window_bar::Place::clear_top`).
    pub fn set_clear_top(&mut self, rows: i32) {
        if self.clear_top != rows {
            self.clear_top = rows;
            self.mark_all();
        }
    }

    /// How far outside the widget `id` its focus ring's outer edge is.
    fn ring_out(&self, id: NodeId) -> i32 {
        if self.is_flush(id) {
            0
        } else {
            RING_GAP + RING_WIDTH
        }
    }

    /// Draws no background: what is under the surface shows through.
    /// Widgets only, over what the caller drew into the clip before `draw`.
    pub fn set_overlay(&mut self) {
        self.overlay = true;
    }

    /// Everything is drawn again (a process-wide look changed: the transparency).
    pub fn redraw_all(&mut self) {
        self.mark_all();
    }

    pub fn set_transparent(&mut self) {
        self.transparent = true;
        self.mark_all();
    }

    pub fn glass(&self) -> bool {
        self.glass
    }

    /// A paint as the canvas's colour.
    pub fn paint(&self, paint: crate::tree::Paint) -> Color {
        use crate::tree::Paint;
        let theme = self.drawn;
        match paint {
            Paint::Surface(s) => theme.surface_color(s),
            Paint::Overlay(o) => theme.overlay(o),
            Paint::Accent => theme.accent(),
            Paint::AccentAt(percent) => {
                let c = theme.accent();
                c.with_alpha(f32::from(c.a) / 255.0 * f32::from(percent.min(100)) / 100.0)
            }
            Paint::Hairline => theme.hairline(),
            Paint::Text(level) => theme.text(level),
            Paint::TextAt(level, percent) => {
                let c = theme.text(level);
                c.with_alpha(f32::from(c.a) / 255.0 * f32::from(percent.min(100)) / 100.0)
            }
            Paint::Token(token) => crate::theme::color(token),
            Paint::Popover => crate::theme::color(theme.tokens.popover),
            Paint::DangerAt(percent) => {
                let c = crate::theme::color(theme.tokens.danger);
                c.with_alpha(f32::from(c.a) / 255.0 * f32::from(percent.min(100)) / 100.0)
            }
            Paint::Scrim => crate::theme::color(sash_theme::DIALOG_SCRIM),
        }
    }

    /// Changes a container's paint.
    pub fn set_decor(&mut self, id: NodeId, decor: crate::tree::Decor) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::Container(c) = &mut node.kind else {
            return;
        };
        if c.decor != decor {
            c.decor = decor;
            let r = node.rect;
            self.mark(r);
        }
    }

    /// Changes a pressable's on/chosen state.
    pub fn set_checked(&mut self, id: NodeId, on: bool) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        match &mut node.kind {
            Kind::Container(c) if c.checked != Some(on) => c.checked = Some(on),
            Kind::Button(b) if b.chosen != Some(on) => b.chosen = Some(on),
            Kind::Toggle(t) if t.on != on => {
                t.on = on;
                let r = node.rect;
                self.mark(r);
                let from = self
                    .knobs
                    .remove(&id)
                    .unwrap_or_else(|| Tween::at(f32::from(!on)));
                if self.knobs_seen.contains(&id) {
                    self.move_knob(id, from, on);
                }
                return;
            }
            _ => return,
        }
        let r = node.rect;
        self.mark(r);
        self.segment_changed(id);
    }

    /// The knob of switch `id` goes on from where `from` has it to its side. A change of
    /// side sets out with the first frame that shows it: this may be long after the last
    /// one (a change from elsewhere), when the clock here still stands at that.
    fn move_knob(&mut self, id: NodeId, mut from: Tween<f32>, on: bool) {
        let turns = from.target() != f32::from(on);
        from.follow(f32::from(on), self.now);
        if from.running(self.now) {
            self.knobs.insert(id, from);
            if turns {
                self.wait_for_frame(id);
            }
        }
    }

    fn wait_for_frame(&mut self, id: NodeId) {
        self.knobs_waiting.insert(id);
        self.knobs_set_out = false;
    }

    /// Goes on for `old`, the same page built before in a `Ui` of its own (once this one
    /// is laid out): the switches in both slide from where `old` showed their knobs, and
    /// the segmented controls from where it showed their fills.
    pub fn go_on_from(&mut self, mut old: Ui) {
        self.now = self.now.max(old.now);
        for id in old.tree.order() {
            old.keep_knob(id);
            old.keep_fill(id);
        }
        self.fills_gone = std::mem::take(&mut old.fills_gone);
        self.knobs_gone = std::mem::take(&mut old.knobs_gone);
        let tree = &self.tree;
        let switch = |id: &NodeId| {
            tree.get(*id)
                .is_some_and(|n| matches!(n.kind, Kind::Toggle(_)))
        };
        self.knobs_new = tree.order().into_iter().filter(switch).collect();
        let groups = |id: &NodeId| tree.get(*id).is_some_and(segments::is_group);
        self.fills_new = tree.order().into_iter().filter(groups).collect();
        self.carry_knobs();
        self.carry_fills();
    }

    /// How far to the right the knob of a switch that is `on` is drawn, 0 to 1.
    pub fn drawn_knob(&self, id: NodeId, on: bool) -> f32 {
        self.knobs
            .get(&id)
            .map_or(f32::from(on), |t| t.value(self.now))
    }

    /// Before switch `id` is taken away: where its knob is, for the same switch of the
    /// page built again.
    fn keep_knob(&mut self, id: NodeId) {
        let moving = self.knobs.remove(&id);
        let waiting = self.knobs_waiting.remove(&id);
        if !self.knobs_seen.remove(&id) {
            return;
        }
        let Some(node) = self.tree.get(id) else {
            return;
        };
        if let (Kind::Toggle(t), Some(name)) = (&node.kind, node.name())
            && node.rect.w > 0
        {
            self.knobs_gone.push(GoneKnob {
                name: name.clone(),
                rect: node.rect,
                at: moving.unwrap_or_else(|| Tween::at(f32::from(t.on))),
                waiting,
            });
        }
    }

    /// After the page was laid out: a switch built again where one of its name stood
    /// (the nearest, when rows share a name) shows the knob where that one had it, and
    /// it goes on from there. It counts as seen, as that one was: a page may be built
    /// several times before it is drawn (a press, then sash-wm's answer).
    fn carry_knobs(&mut self) {
        let mut new = std::mem::take(&mut self.knobs_new);
        new.retain(|&id| {
            let Some(node) = self.tree.get(id) else {
                return false;
            };
            let (Kind::Toggle(t), Some(name)) = (&node.kind, node.name()) else {
                return false;
            };
            let (on, rect) = (t.on, node.rect);
            let same = self.knobs_gone.iter().enumerate();
            let same = same.filter(|(_, g)| g.name == *name && g.rect.x == rect.x);
            let Some((i, _)) = same.min_by_key(|(_, g)| (g.rect.y - rect.y).abs()) else {
                return true;
            };
            let gone = self.knobs_gone.swap_remove(i);
            self.knobs_seen.insert(id);
            self.move_knob(id, gone.at, on);
            if gone.waiting && self.knobs.contains_key(&id) {
                self.wait_for_frame(id);
            }
            false
        });
        self.knobs_new = new;
    }

    /// Changes a pressable's, a button's or an icon's accessible name (a play button
    /// that becomes pause keeps its focus and press).
    pub fn set_name(&mut self, id: NodeId, name: impl Into<Text>) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        match &mut node.kind {
            Kind::Container(c) => c.name = Some(name.into()),
            Kind::Button(b) => b.name = Some(name.into()),
            Kind::Icon(i) => i.name = Some(name.into()),
            Kind::Toggle(t) => t.name = Some(name.into()),
            Kind::Slider(s) => s.name = Some(name.into()),
            _ => {}
        }
    }

    /// A toggle's state, or a pressable's chosen state.
    pub fn is_on(&self, id: NodeId) -> Option<bool> {
        match &self.tree.get(id)?.kind {
            Kind::Toggle(t) => Some(t.on),
            Kind::Container(c) => c.checked,
            Kind::Button(b) => b.chosen,
            _ => None,
        }
    }

    /// Changes a label's level or an icon's tint.
    pub fn set_level(&mut self, id: NodeId, level: TextLevel) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        match &mut node.kind {
            Kind::Label(l) if l.level != level => l.level = level,
            Kind::Icon(i) if i.level != Some(level) => i.level = Some(level),
            _ => return,
        }
        let r = node.rect;
        self.texts.remove(&id);
        self.mark(r);
    }

    pub fn slider_value(&self, id: NodeId) -> Option<u16> {
        match &self.tree.get(id)?.kind {
            Kind::Slider(s) => Some(s.value),
            _ => None,
        }
    }

    /// Sets a slider's value (clamped); reports `Changed` when it moved and `report`.
    fn move_slider(&mut self, id: NodeId, value: u16, report: bool) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::Slider(s) = &mut node.kind else {
            return;
        };
        let value = value.min(s.stops.saturating_sub(1));
        if s.value == value {
            return;
        }
        s.value = value;
        let r = node.rect;
        self.mark(r);
        self.keep_ring();
        if report {
            self.events.push(UiEvent::Changed(id));
        }
    }

    pub fn set_slider_value(&mut self, id: NodeId, value: u16) {
        self.move_slider(id, value, false);
    }

    /// Changes how a panel's slider is drawn (muted or not); its value stays.
    pub fn set_slider_line(&mut self, id: NodeId, look: crate::tree::LineLook) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        if let Kind::Slider(s) = &mut node.kind
            && s.line != Some(look)
        {
            s.line = Some(look);
            let r = node.rect;
            self.mark(r);
        }
    }

    /// Changes level bar `id`'s glyph and look (the indicator: volume or brightness,
    /// muted or not).
    pub fn set_bar(
        &mut self,
        id: NodeId,
        glyph: std::rc::Rc<dyn crate::icon::IconSource>,
        look: crate::tree::BarLook,
    ) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::Slider(s) = &mut node.kind else {
            return;
        };
        s.bar = Some(crate::tree::BarGlyph(glyph));
        s.look = Some(look);
        let r = node.rect;
        // The glyph's raster is cached under the bar's node.
        self.icons.retain(|(n, _), _| *n != id);
        self.mark(r);
    }

    /// The stop under x (logical) on slider `id`.
    fn slider_stop(&self, id: NodeId, x: f64) -> Option<u16> {
        let node = self.tree.get(id)?;
        let Kind::Slider(s) = &node.kind else {
            return None;
        };
        let r = node.rect;
        // A level bar is all track (the indicator's from its least fill); a slider's
        // ends are half a knob in.
        let bar = s.bar.is_some() || s.compact;
        let (from, to) = match (bar, &s.look) {
            (true, Some(look)) => (f64::from(look.floor.clamp(0, r.w)), 0.0),
            (true, None) => (0.0, 0.0),
            (false, _) => {
                let half = f64::from(crate::tree::SLIDER_KNOB) / 2.0;
                (half, half)
            }
        };
        let span = (f64::from(r.w) - from - to).max(1.0);
        let k = ((x - f64::from(r.x) - from) / span).clamp(0.0, 1.0);
        let step = f64::from(if self.shift { 1 } else { s.step });
        let stop = (k * f64::from(s.stops - 1) / step).round() * step;
        Some((stop as u16).min(s.stops - 1))
    }

    /// Slider `id` by its step (one stop while Shift is held), up or down.
    fn step_slider(&mut self, id: NodeId, steps: i32) {
        let Some(Kind::Slider(s)) = self.tree.get(id).map(|n| &n.kind) else {
            return;
        };
        let by = i32::from(if self.shift { 1 } else { s.step });
        let to = (i32::from(s.value) + steps.saturating_mul(by)).clamp(0, i32::from(s.stops - 1));
        self.move_slider(id, to as u16, true);
    }

    /// The panel slider under the pointer: the wheel moves it.
    fn wheel_slider(&self) -> Option<NodeId> {
        let (x, y) = self.pointer_at?;
        self.hit(x, y).filter(|&id| {
            matches!(self.tree.get(id).map(|n| &n.kind),
                Some(Kind::Slider(s)) if s.line.is_some())
        })
    }

    /// Changes a dock tile's marks, count and whether its menu or panel is open.
    pub fn set_tile(&mut self, id: NodeId, marks: crate::tree::Marks, count: u32, lit: bool) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::Button(b) = &mut node.kind else {
            return;
        };
        if (b.marks, b.count, b.lit) == (marks, count, lit) {
            return;
        }
        (b.marks, b.count, b.lit) = (marks, count, lit);
        let r = node.rect;
        self.texts.remove(&detail_slot(id));
        self.mark_moving(r);
    }

    /// Marks `rect` (logical pixels) to be drawn again: an app's painter changed
    /// what it shows there.
    pub fn repaint(&mut self, rect: Rect) {
        self.mark(rect);
    }

    /// Changes a tile's or an icon's picture.
    pub fn set_icon(&mut self, id: NodeId, source: std::rc::Rc<dyn crate::icon::IconSource>) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        match &mut node.kind {
            Kind::Icon(i) => i.source = source,
            Kind::Button(Button { icon: Some(i), .. }) => i.source = source,
            _ => return,
        }
        let rect = node.rect;
        self.icons.retain(|(n, _), _| *n != id);
        self.mark(rect);
    }

    /// Changes a label's or a button's text.
    /// The interface font size or the icon theme changed: lays out again and draws
    /// everything again, with text shaped and icons loaded afresh.
    pub fn text_changed(&mut self) {
        self.texts.clear();
        self.icons_changed();
    }

    /// The icon theme changed: every icon is loaded again.
    pub fn icons_changed(&mut self) {
        self.icons.clear();
        self.settle();
        self.mark_all();
    }

    pub fn set_text(&mut self, id: NodeId, text: impl Into<Text>) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        match &mut node.kind {
            Kind::Label(l) => l.text = text.into(),
            Kind::Button(b) => b.label = Some(text.into()),
            _ => return,
        }
        let rect = node.rect;
        self.texts.remove(&id);
        self.mark(rect);
        self.settle();
    }

    /// Device pixels per logical pixel (1, 1.5, 2, ...).
    /// The scale the tree is drawn at.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 && scale != self.scale {
            self.scale = scale;
            self.mark_all();
        }
    }

    /// The logical size last given (`resize` or a configure).
    pub fn logical_size(&self) -> (i32, i32) {
        self.size
    }

    /// The logical size of the surface.
    pub fn resize(&mut self, width: i32, height: i32) {
        if self.size != (width, height) {
            self.size = (width.max(0), height.max(0));
            // A glide does not go on in another window: it is at its place.
            self.glides.clear();
            self.settle();
            self.mark_all();
        }
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focus
    }

    /// Whether the focused widget is a masked text field (a password).
    pub fn masked_field_focused(&self) -> bool {
        self.focus
            .and_then(|f| self.tree.get(f))
            .is_some_and(|n| matches!(&n.kind, crate::tree::Kind::TextField(t) if t.masked))
    }

    /// Whether the focus ring is shown (keyboard focus).
    pub fn focus_visible(&self) -> bool {
        self.focus_visible && self.focus.is_some()
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.hover
    }

    pub fn pressed(&self) -> Option<NodeId> {
        self.pressed
    }

    /// Moves keyboard focus to `id` (with the ring), or clears it.
    pub fn set_focus(&mut self, id: Option<NodeId>) {
        let id = id.filter(|&i| self.tree.is_focusable(i));
        self.move_focus(id, true);
    }

    /// Moves keyboard focus to `id`, the ring shown only if it was shown before: a
    /// page built again puts the focus back where it was, never turning the ring on
    /// after a click (the ring is for the keyboard).
    pub fn refocus(&mut self, id: Option<NodeId>) {
        let id = id.filter(|&i| self.tree.is_focusable(i));
        self.move_focus(id, self.focus_visible);
    }

    /// Moves keyboard focus to `id` without the ring (after a click: an app that
    /// rebuilds its widgets puts the focus back where the pointer left it).
    pub fn focus_quietly(&mut self, id: Option<NodeId>) {
        let id = id.filter(|&i| self.tree.is_focusable(i));
        self.move_focus(id, false);
    }

    pub fn issues(&self) -> Vec<Issue> {
        self.tree.issues()
    }

    /// The tree as an assistive technology sees it, in reading order.
    pub fn semantics(&self) -> Vec<Semantics<'_>> {
        self.tree
            .order()
            .into_iter()
            .filter(|&id| !self.tree.is_inert(id))
            .filter_map(|id| {
                let node = self.tree.get(id)?;
                Some(Semantics {
                    id,
                    role: node.role()?,
                    name: node.name(),
                    rect: node.rect,
                    focusable: self.tree.is_focusable(id),
                    focused: self.focus == Some(id),
                    disabled: self.tree.is_disabled(id),
                    pressed: self.pressed == Some(id),
                    checked: self.is_on(id),
                    value: match &node.kind {
                        Kind::Slider(s) => Some((s.value, s.stops)),
                        _ => None,
                    },
                    actions: node.actions(),
                })
            })
            .collect()
    }

    /// Whether a press reached no interactive widget since the last call (an open
    /// menu closes on it).
    pub fn take_press_away(&mut self) -> bool {
        std::mem::take(&mut self.pressed_away)
    }

    pub fn take_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }

    /// What changed since the last call, in device pixels.
    pub fn take_damage(&mut self) -> Damage {
        std::mem::take(&mut self.damage)
    }

    /// The focus ring where it is drawn now (logical), if shown.
    pub fn drawn_ring(&self) -> Option<Rect> {
        self.ring_shown.then(|| self.ring.value(self.now))
    }

    /// Where the ring is heading (logical), if shown.
    pub fn ring_target(&self) -> Option<Rect> {
        self.ring_shown.then(|| self.ring.target())
    }

    /// The drawn hover fill of `id`, 0 to 1.
    pub fn drawn_hover(&self, id: NodeId) -> f32 {
        self.fades.get(&id).map_or(0.0, |t| t.value(self.now))
    }

    /// How much of the pressed look `id` is drawn with, 0 to 1.
    pub fn drawn_press(&self, id: NodeId) -> f32 {
        self.presses.get(&id).map_or(0.0, |t| t.value(self.now))
    }

    pub fn animating(&self) -> bool {
        (self.ring_shown && self.ring.running(self.now))
            || self
                .fades
                .values()
                .chain(self.presses.values())
                .chain(self.knobs.values())
                .any(|t| t.running(self.now))
            || self.fills_running()
            || self.opacity.values().any(|t| t.running(self.now))
            || self.slides.values().any(|t| t.running(self.now))
            || self.scrolling()
    }

    /// Whether a scroll container or list is gliding to its place.
    pub fn scrolling(&self) -> bool {
        !self.glides.is_empty()
    }

    /// The offset `id` is drawn at now, from its place.
    fn offset(&self, id: NodeId) -> (f32, f32) {
        match self.lifted {
            Some((l, offset)) if l == id => offset,
            _ => self
                .slides
                .get(&id)
                .map_or((0.0, 0.0), |t| t.value(self.now)),
        }
    }

    /// Where `id` is drawn now (logical): its place, moved by a slide or a lift.
    pub fn drawn_rect(&self, id: NodeId) -> Option<Rect> {
        let r = self.tree.get(id)?.rect();
        let (dx, dy) = self.offset(id);
        Some(Rect::new(
            r.x + dx.round() as i32,
            r.y + dy.round() as i32,
            r.w,
            r.h,
        ))
    }

    /// Where all of `id` is drawn now (logical): its frame, moved by a slide or a
    /// lift (what shows of it is cut by its clip).
    fn drawn_frame(&self, id: NodeId) -> Option<Rect> {
        let r = self.tree.get(id)?.frame;
        let (dx, dy) = self.offset(id);
        Some(Rect::new(
            r.x + dx.round() as i32,
            r.y + dy.round() as i32,
            r.w,
            r.h,
        ))
    }

    /// `id` glides from `from` (logical) to its place over `duration`, starting at
    /// `now`. Only the drawing moves: its place counts for everything else at once.
    pub fn slide_from(&mut self, id: NodeId, from: Rect, now: Duration, duration: Duration) {
        self.advance(now);
        let Some(place) = self.tree.get(id).map(Node::rect) else {
            return;
        };
        if let Some(drawn) = self.drawn_rect(id) {
            self.mark_moving(drawn);
        }
        let offset = ((from.x - place.x) as f32, (from.y - place.y) as f32);
        let mut tween = Tween::at(offset).lasting(duration);
        tween.retarget((0.0, 0.0), now);
        self.slides.insert(id, tween);
        self.mark_moving(Rect::new(from.x, from.y, place.w, place.h));
    }

    /// Holds `id` at `offset` from its place (logical), drawn above the rest; `None`
    /// puts the held widget down where it is (no glide: see `slide_from`).
    pub fn lift(&mut self, held: Option<(NodeId, (f32, f32))>) {
        if let Some(drawn) = self.lifted.and_then(|(id, _)| self.drawn_rect(id)) {
            self.mark_moving(drawn);
        }
        if let Some((id, _)) = held {
            self.slides.remove(&id);
        }
        self.lifted = held;
        if let Some(drawn) = held.and_then(|(id, _)| self.drawn_rect(id)) {
            self.mark_moving(drawn);
        }
    }

    /// The widget held by the pointer, if any.
    pub fn lifted(&self) -> Option<NodeId> {
        self.lifted.map(|(id, _)| id)
    }

    /// Moves the clock to `now` and marks what the running animations change.
    pub fn advance(&mut self, now: Duration) {
        let then = self.now;
        self.follow_choices();
        if now <= then {
            return;
        }
        self.mark_fills(then);
        if self.ring_shown && self.ring.running(then) {
            self.mark(self.ring.value(then));
            self.mark(self.ring.value(now));
        }
        let sliding: Vec<NodeId> = self
            .knobs
            .iter()
            .filter(|(_, t)| t.running(then))
            .map(|(&id, _)| id)
            .collect();
        for id in sliding {
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
        let fading: Vec<NodeId> = self
            .fades
            .iter()
            .chain(self.presses.iter())
            .filter(|(_, t)| t.running(then))
            .map(|(&id, _)| id)
            .collect();
        for id in fading {
            self.mark_state(id);
        }
        let fading: Vec<NodeId> = self
            .opacity
            .iter()
            .filter(|(_, t)| t.running(then))
            .map(|(&id, _)| id)
            .collect();
        for id in fading {
            if let Some(drawn) = self.drawn_rect(id) {
                self.mark_moving(drawn);
            }
        }
        let sliding: Vec<NodeId> = self
            .slides
            .iter()
            .filter(|(_, t)| t.running(then))
            .map(|(&id, _)| id)
            .collect();
        for id in sliding {
            if let Some(drawn) = self.drawn_rect(id) {
                self.mark_moving(drawn);
            }
        }
        self.now = now;
        for id in &self.knobs_waiting {
            if let Some(knob) = self.knobs.get_mut(id) {
                knob.set_out(now);
            }
        }
        self.set_out_fills();
        self.knobs_set_out = true;
        self.fades.retain(|_, t| t.running(now) || t.target() > 0.0);
        self.presses
            .retain(|_, t| t.running(now) || t.target() > 0.0);
        self.knobs.retain(|_, t| t.running(now));
        self.opacity
            .retain(|_, t| t.running(now) || t.target() < 1.0);
        self.slides.retain(|_, t| t.running(now));
        for id in self.slides.keys().copied().collect::<Vec<_>>() {
            if let Some(drawn) = self.drawn_rect(id) {
                self.mark_moving(drawn);
            }
        }
        if self.scrolling() {
            self.advance_glides();
        }
    }

    /// The scrolling part of `advance`: what glides is drawn again, and what came under a
    /// still pointer is pointed at.
    fn advance_glides(&mut self) {
        for key in self.glides.keys().copied().collect::<Vec<_>>() {
            self.mark_container(key);
            if let Some(g) = self.glides.get_mut(key) {
                g.advance(self.now);
                if !g.running() {
                    self.glides.remove(key);
                }
            }
        }
        if let Some((x, y)) = self.pointer_at.filter(|_| self.pressed.is_none()) {
            let hit = self.hit(x, y);
            self.set_hover(hit);
        }
    }

    pub fn key(&mut self, key: Key, now: Duration) {
        self.rows_follow = true;
        self.key_pressed(key, now);
        self.rows_follow = false;
    }

    fn key_pressed(&mut self, key: Key, now: Duration) {
        self.advance(now);
        match key {
            Key::Tab | Key::BackTab => {
                let to = focus::tab(&self.tree, self.focus, key == Key::BackTab, &self.roving);
                self.move_focus(to, true);
            }
            Key::Left | Key::Right | Key::Home | Key::End
                if let Some(id) = self.focus.filter(|&f| {
                    matches!(self.tree.get(f).map(|n| &n.kind), Some(Kind::Slider(_)))
                        && !self.tree.is_disabled(f)
                }) =>
            {
                match key {
                    Key::Left => self.step_slider(id, -1),
                    Key::Right => self.step_slider(id, 1),
                    Key::Home => self.move_slider(id, 0, true),
                    _ => self.move_slider(id, u16::MAX, true),
                }
                self.move_focus(Some(id), true);
            }
            // In a field whose text is all selected (or its first part), these only end
            // the selection (the caret goes to the end; the field has no other caret
            // position a key can reach).
            Key::Left | Key::Right | Key::Home | Key::End
                if self.focused_field().is_some_and(|f| {
                    self.field_edit(f)
                        .is_some_and(|e| e.all_selected || e.selected_prefix.is_some())
                }) =>
            {
                if let Some(id) = self.focused_field() {
                    self.set_field_edit(id, crate::tree::FieldEdit::default());
                }
            }
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => {
                let to = self.focus.and_then(|f| focus::arrow(&self.tree, f, key));
                // An arrow shows the ring even when it moves nothing.
                self.move_focus(to.or(self.focus), true);
            }
            Key::Enter | Key::Space => {
                if let Some(f) = self.focus.filter(|&f| self.tree.is_focusable(f)) {
                    self.events.push(UiEvent::Activated(f));
                }
            }
            Key::Escape => self.events.push(UiEvent::Escape),
            Key::Menu => {
                if let Some(f) = self.focus.filter(|&f| self.tree.is_focusable(f)) {
                    self.events.push(UiEvent::Menu(f));
                }
            }
            // Editing keys act on a focused text field (the caret is at the end, or
            // where a replaced first part ended: Backspace removes the character before
            // it).
            Key::Backspace => {
                if let Some(id) = self.focused_field() {
                    let edit = self.field_edit(id).unwrap_or_default();
                    if edit.all_selected {
                        self.set_all_selected(id, false);
                        self.edit_field(id, String::clear);
                    } else if let Some(n) = edit.selected_prefix {
                        self.edit_field(id, |text| text.replace_range(..n.min(text.len()), ""));
                        self.set_caret(id, Some(0));
                    } else if let Some(at) = edit.caret {
                        let mut to = at;
                        self.edit_field(id, |text| {
                            let at = at.min(text.len());
                            if let Some(c) = text[..at].chars().next_back() {
                                to = at - c.len_utf8();
                                text.replace_range(to..at, "");
                            }
                        });
                        self.set_caret(id, Some(to));
                    } else {
                        self.edit_field(id, |text| {
                            text.pop();
                        });
                    }
                }
            }
            // The page keys scroll the scroll container the focus is in a page (what
            // shows less a line of 34); apps act on them too (Files moves its selection
            // a page; its list is not a scroll container).
            Key::PageUp | Key::PageDown => self.page_scroll(key == Key::PageDown),
            // Apps act on these themselves (Files: Delete moves to the Trash in F2).
            Key::Delete | Key::F2 | Key::F3 | Key::F6 => {}
        }
    }

    /// The focused node if it is a text field.
    fn focused_field(&self) -> Option<NodeId> {
        self.focus
            .filter(|f| matches!(self.tree.get(*f).map(|n| &n.kind), Some(Kind::TextField(_))))
    }

    fn edit_field(&mut self, id: NodeId, change: impl FnOnce(&mut String)) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::TextField(field) = &mut node.kind else {
            return;
        };
        // Compared by content: a text replaced by one of the same length ("~" by "/")
        // changed too.
        let before = field.text.clone();
        let limit = field.limit;
        // A password never moves to a larger buffer while it is typed (the old one would
        // be freed with it inside): room for the longest text, made once.
        if field.secret && field.text.capacity() < limit.saturating_mul(4) {
            let mut roomy = String::with_capacity(limit.saturating_mul(4));
            roomy.push_str(&field.text);
            crate::tree::wipe(std::mem::replace(&mut field.text, roomy));
        }
        change(&mut field.text);
        if field.text.chars().count() > limit {
            let end = field
                .text
                .char_indices()
                .nth(limit)
                .map_or(field.text.len(), |(i, _)| i);
            field.text.truncate(end);
        }
        let changed = field.text != before;
        if field.secret {
            // Shortened, the buffer still holds what was removed past its end.
            if field.text.len() < before.len() && field.text.capacity() > 0 {
                let mut clean = String::with_capacity(field.text.capacity());
                clean.push_str(&field.text);
                crate::tree::wipe(std::mem::replace(&mut field.text, clean));
            }
            crate::tree::wipe(before);
        }
        // Any change puts the caret back at the end (a caller that knows better sets it
        // after: typing over a selected first part).
        field.selected_prefix = None;
        field.caret = None;
        let rect = node.rect;
        if changed {
            self.texts.remove(&id);
            self.mark(rect);
            self.events.push(UiEvent::TextChanged(id));
        }
    }

    /// Typed text goes to the focused text field.
    pub fn type_text(&mut self, text: &str, now: Duration) {
        self.advance(now);
        if let Some(id) = self.focused_field() {
            // Typing over a selected text replaces it.
            let edit = self.field_edit(id).unwrap_or_default();
            self.set_all_selected(id, false);
            if let Some(n) = edit.selected_prefix {
                let mut end = 0;
                self.edit_field(id, |t| {
                    let n = n.min(t.len());
                    t.replace_range(..n, text);
                    end = text.len();
                });
                self.set_caret(id, Some(end));
            } else if let Some(at) = edit.caret {
                let mut end = at;
                self.edit_field(id, |t| {
                    let at = at.min(t.len());
                    t.insert_str(at, text);
                    end = at + text.len();
                });
                self.set_caret(id, Some(end));
            } else {
                self.edit_field(id, |t| {
                    if edit.all_selected {
                        t.clear();
                    }
                    t.push_str(text);
                });
            }
        }
    }

    /// A text field's selection and caret.
    pub fn field_edit(&self, id: NodeId) -> Option<crate::tree::FieldEdit> {
        match self.tree.get(id).map(|n| &n.kind) {
            Some(Kind::TextField(f)) => Some(crate::tree::FieldEdit {
                all_selected: f.all_selected,
                selected_prefix: f.selected_prefix,
                caret: f.caret,
            }),
            _ => None,
        }
    }

    /// Sets a text field's selection and caret (an app making the field again after a
    /// rebuild). A prefix or caret that is not on a character boundary of the text is
    /// dropped (the end).
    pub fn set_field_edit(&mut self, id: NodeId, edit: crate::tree::FieldEdit) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::TextField(field) = &mut node.kind else {
            return;
        };
        let fits = |at: Option<usize>| {
            at.filter(|&n| n <= field.text.len() && field.text.is_char_boundary(n))
        };
        let prefix = fits(edit.selected_prefix).filter(|&n| n > 0 && n < field.text.len());
        let caret = fits(edit.caret).filter(|&n| n < field.text.len());
        let all = edit.all_selected && prefix.is_none();
        if (field.all_selected, field.selected_prefix, field.caret) != (all, prefix, caret) {
            field.all_selected = all;
            field.selected_prefix = prefix;
            field.caret = caret;
            let rect = node.rect;
            self.mark(rect);
        }
    }

    /// Selects only the first `bytes` of a text field's text (a file name without its
    /// extension); typing replaces them. All of it when `bytes` covers the text; nothing
    /// when it is 0 or not on a character boundary.
    pub fn select_field_prefix(&mut self, id: NodeId, bytes: usize) {
        let len = self.field_text(id).map_or(0, str::len);
        let edit = if bytes >= len {
            crate::tree::FieldEdit {
                all_selected: len > 0,
                ..Default::default()
            }
        } else {
            crate::tree::FieldEdit {
                selected_prefix: Some(bytes),
                ..Default::default()
            }
        };
        self.set_field_edit(id, edit);
    }

    fn set_caret(&mut self, id: NodeId, caret: Option<usize>) {
        self.set_field_edit(
            id,
            crate::tree::FieldEdit {
                caret,
                ..Default::default()
            },
        );
    }

    /// Selects a text field's whole text (Files' path bar when it opens); typing then
    /// replaces it. Ends when the text is edited or the selection is ended by a key.
    pub fn select_all_field(&mut self, id: NodeId) {
        self.set_all_selected(id, true);
    }

    /// Whether a text field's whole text is selected.
    pub fn field_all_selected(&self, id: NodeId) -> bool {
        matches!(
            self.tree.get(id).map(|n| &n.kind),
            Some(Kind::TextField(f)) if f.all_selected
        )
    }

    fn set_all_selected(&mut self, id: NodeId, on: bool) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::TextField(field) = &mut node.kind else {
            return;
        };
        if on {
            field.selected_prefix = None;
            field.caret = None;
        }
        if field.all_selected != on {
            field.all_selected = on;
            let rect = node.rect;
            self.mark(rect);
        }
    }

    /// What the user typed into a text field.
    pub fn field_text(&self, id: NodeId) -> Option<&str> {
        match self.tree.get(id).map(|n| &n.kind) {
            Some(Kind::TextField(f)) => Some(&f.text),
            _ => None,
        }
    }

    /// Puts `text` in a text field (an app keeping what was typed across a rebuild).
    pub fn set_field_text(&mut self, id: NodeId, text: &str) {
        self.edit_field(id, |t| {
            t.clear();
            t.push_str(text);
        });
    }

    /// Takes what was typed out of a text field, which is empty after: a password moves
    /// to its caller without a copy left behind (the caller wipes it).
    pub fn take_field_text(&mut self, id: NodeId) -> String {
        let mut taken = String::new();
        self.edit_field(id, |t| taken = std::mem::take(t));
        taken
    }

    /// Makes a text field a password field (dots) or a plain one, with `placeholder`
    /// (its accessible name too): the login screen's prompts, secret or visible.
    pub fn set_field_masked(&mut self, id: NodeId, masked: bool, placeholder: Text) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::TextField(field) = &mut node.kind else {
            return;
        };
        if field.masked == masked && field.placeholder == placeholder {
            return;
        }
        field.masked = masked;
        field.secret |= masked;
        field.placeholder = placeholder;
        let rect = node.rect;
        self.texts.remove(&id);
        self.mark(rect);
    }

    /// Empties a text field (the launcher on closing).
    pub fn clear_field(&mut self, id: NodeId) {
        self.edit_field(id, String::clear);
    }

    pub fn pointer(&mut self, event: Pointer, now: Duration) {
        self.advance(now);
        match event {
            Pointer::Motion { x, y } => {
                self.pointer_at = Some((x, y));
                // A held slider follows the pointer.
                if let Some(id) = self.pressed
                    && let Some(stop) = self.slider_stop(id, x)
                {
                    self.move_slider(id, stop, true);
                    return;
                }
                let hit = self.hit(x, y);
                self.set_hover(hit);
            }
            Pointer::Leave => {
                self.pointer_at = None;
                self.set_hover(None);
                self.set_pressed(None);
            }
            Pointer::Press { x, y } => {
                self.pointer_at = Some((x, y));
                self.stop_glides(x, y);
                let hit = self.hit(x, y);
                self.set_hover(hit);
                if let Some(id) = hit {
                    self.set_pressed(Some(id));
                    // A click focuses without the ring.
                    self.move_focus(Some(id), false);
                    if let Some(stop) = self.slider_stop(id, x) {
                        self.move_slider(id, stop, true);
                    }
                } else {
                    self.pressed_away = true;
                }
            }
            // The scroll container under the pointer that can move that way takes the
            // wheel; else the app acts on it (its own lists).
            Pointer::Scroll { dy } if self.wheel_slider().is_some() => {
                let rows = self.wheel_rows(dy);
                if let Some(id) = self.wheel_slider().filter(|_| rows != 0) {
                    self.step_slider(id, -rows);
                }
            }
            Pointer::Scroll { dy } => {
                if self.wheel_part * dy < 0.0 {
                    self.wheel_part = 0.0;
                }
                let whole = (self.wheel_part + dy).trunc();
                self.wheel_part += dy - whole;
                let by = whole as i32;
                if by != 0 && !self.scroll_under_pointer(by) {
                    self.events.push(UiEvent::Scroll(by));
                }
            }
            // Apps act on it themselves (the Text Editor's long lines).
            Pointer::ScrollSideways { .. } => {}
            // Apps act on it themselves (the dock's new window).
            Pointer::Middle { x, y } => self.stop_glides(x, y),
            Pointer::Menu { x, y } => {
                self.stop_glides(x, y);
                let hit = self.hit(x, y);
                self.set_hover(hit);
                // A press of the primary button in progress is dropped (no activation).
                self.set_pressed(None);
                if let Some(id) = hit {
                    self.move_focus(Some(id), false);
                    self.events.push(UiEvent::Menu(id));
                }
            }
            Pointer::Release { x, y } => {
                let hit = self.hit(x, y);
                let slider = self
                    .pressed
                    .is_some_and(|p| self.slider_stop(p, 0.0).is_some());
                let again = self.pressed_gone.take().and_then(|(name, rect)| {
                    let node = self.tree.get(hit?)?;
                    (node.name() == Some(&name) && node.rect() == rect).then_some(hit?)
                });
                let pressed = self.pressed.or(again);
                // A click in a text field only puts the keyboard there: activating a field
                // is Enter, which sends what was typed.
                let field =
                    |id| matches!(self.tree.get(id).map(|n| &n.kind), Some(Kind::TextField(_)));
                if let Some(id) = pressed.filter(|&p| Some(p) == hit && !slider && !field(p)) {
                    self.events.push(UiEvent::Activated(id));
                }
                self.set_pressed(None);
                self.set_hover(hit);
            }
        }
    }

    /// The topmost enabled interactive widget at (x, y), logical pixels: while something
    /// glides, the one drawn there.
    pub fn hit(&self, x: f64, y: f64) -> Option<NodeId> {
        let order = self.tree.paint_order();
        for &id in order.iter().rev() {
            if self.tree.is_focusable(id) && self.shows_at(id, x, y) {
                return Some(id);
            }
            // What sticks covers what is under it.
            if self.tree.get(id).is_some_and(|n| n.pin.is_some()) && self.shows_at(id, x, y) {
                return None;
            }
        }
        // Anywhere in a row works its control (`Node::whole`).
        let mut from_top = order.iter().rev().copied();
        from_top.find_map(|id| self.tree.works(id).filter(|_| self.shows_at(id, x, y)))
    }

    /// Whether `id` is drawn at (x, y), logical pixels (gliding with what it scrolls in).
    fn shows_at(&self, id: NodeId, x: f64, y: f64) -> bool {
        let Some(node) = self.tree.get(id) else {
            return false;
        };
        let inside = |r: Rect, y: f64| r.contains(x.floor() as i32, y.floor() as i32);
        let Some(port) = node.port.filter(|_| self.scrolling()) else {
            return inside(node.rect, y);
        };
        let own = y - f64::from(self.glide_left(id));
        inside(node.frame, own)
            && node.port_clip.is_none_or(|c| inside(c, own))
            && self.shows_at(port, x, y)
    }

    /// How far below its place `id` is drawn, as the scroll containers it is in glide
    /// (logical pixels).
    fn glide_left(&self, id: NodeId) -> f32 {
        self.glides_over(id).sum()
    }

    /// The same in whole device pixels at `scale`: all of a container's content moves by
    /// the same pixels, so nothing in it shimmers.
    fn glide_shift(&self, id: NodeId, scale: f32) -> i32 {
        // Staying at the top, exactly there.
        if let Some((node, port)) = self.stays(id) {
            let y = |id| self.tree.get(id).map_or(0, |n: &Node| n.frame.y);
            let dev = |v: i32| to_device(Rect::new(0, v, 1, 1), scale).y;
            return dev(y(port)) - dev(y(node)) + self.glide_shift(port, scale);
        }
        self.glides_over(id)
            .map(|left| (left * scale).round() as i32)
            .sum()
    }

    /// What each gliding scroll container `id` is in has left to go, innermost first.
    fn glides_over(&self, id: NodeId) -> impl Iterator<Item = f32> + '_ {
        let first = self.scrolling().then_some(id);
        let up = |c: &NodeId| self.tree.get(*c).and_then(|n| n.port);
        std::iter::successors(first, up).filter_map(|n| {
            let node = self.tree.get(n)?;
            let (drawn, target) = self.offsets(node.port?)?;
            Some(match self.pin_of(node) {
                Some(pin) => stuck_at(pin, drawn) - stuck_at(pin, target),
                None => target - drawn,
            })
        })
    }

    /// Where the scroll container `port` is drawn and where it goes, while it glides.
    fn offsets(&self, port: NodeId) -> Option<(f32, f32)> {
        let key = self.scroll_key(port)?;
        let glide = self.glides.get(key)?;
        let max = self.tree.scroll_max.get(key).copied().unwrap_or(0) as f32;
        let drawn = glide.value(self.now).clamp(0.0, max.max(0.0));
        Some((drawn, glide.target()))
    }

    fn pin_of(&self, node: &Node) -> Option<(i32, i32)> {
        self.tree.get(node.stuck_in?)?.pin
    }

    /// What `id` sticks with while that is drawn right at the top of its scroll container,
    /// gliding there; and the container.
    fn stays(&self, id: NodeId) -> Option<(NodeId, NodeId)> {
        let node = self.tree.get(id)?;
        let (head, port) = (node.stuck_in?, node.port?);
        let (drawn, _) = self.offsets(port).filter(|_| self.scrolling())?;
        (stuck_at(self.pin_of(node)?, drawn) == 0.0).then_some((head, port))
    }

    /// Whether what sticks as `pin` in `port` is drawn away from its place.
    fn is_stuck(&self, pin: (i32, i32), port: NodeId) -> bool {
        let drawn = self.offsets(port).map(|o| o.0);
        let drawn = drawn.unwrap_or_else(|| self.tree.offset_of(port) as f32);
        pin.1 > pin.0 && drawn > pin.0 as f32
    }

    /// What `id` is cut by where it is drawn, device pixels (its `clip` at rest).
    fn drawn_cut(&self, id: NodeId, s: f32) -> Option<Rect> {
        let node = self.tree.get(id)?;
        let Some(port) = node.port.filter(|_| self.scrolling()) else {
            return node.clip.map(|c| to_device(c, s));
        };
        let down = |r: Rect, id: NodeId| {
            let d = to_device(r, s);
            Rect::new(d.x, d.y + self.glide_shift(id, s), d.w, d.h)
        };
        let mut cut = down(self.tree.get(port)?.frame, port);
        if let Some(c) = self.drawn_cut(port, s) {
            cut = cut.intersect(&c);
        }
        if let Some(c) = node.port_clip {
            cut = cut.intersect(&down(c, id));
        }
        Some(cut)
    }

    /// A press at (x, y): what glides there stops where it is drawn, so what is pressed is
    /// what was seen and it stays under the pointer.
    fn stop_glides(&mut self, x: f64, y: f64) {
        for key in self.glides.keys().copied().collect::<Vec<_>>() {
            let there = self
                .scroll_container(key)
                .is_some_and(|id| self.shows_at(id, x, y));
            if there && let Some(mut g) = self.glides.remove(key) {
                g.stop(self.now);
                self.put_glide(key, g);
            }
        }
    }

    /// Debug builds: every interactive widget has an accessible name (the scan is
    /// skipped in release builds, where the assertion would not fire anyway).
    fn check(&self) {
        if cfg!(debug_assertions) {
            let issues = self.tree.issues();
            debug_assert!(
                issues.is_empty(),
                "interactive widgets without an accessible name: {issues:?}"
            );
        }
    }

    /// Whether `node` is `ancestor` or inside it.
    pub fn is_within(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut next = Some(node);
        while let Some(n) = next {
            if n == ancestor {
                return true;
            }
            next = self.tree.get(n).and_then(Node::parent);
        }
        false
    }

    /// The keyboard goes to the next tab stop after everything in `area`, or before it: a
    /// list that builds only the rows that show moves it inside itself.
    pub fn tab_past(&mut self, area: NodeId, back: bool) {
        let to = focus::past(&self.tree, area, back, &self.roving);
        self.move_focus(to, true);
    }

    fn keep_focus(&mut self, before: &[NodeId]) {
        if let Some(f) = self.focus.filter(|&f| !self.tree.is_focusable(f)) {
            let to = focus::successor(&self.tree, before, f);
            let visible = self.focus_visible;
            self.move_focus(to, visible);
        }
    }

    fn move_focus(&mut self, to: Option<NodeId>, visible: bool) {
        if let Some(id) = to {
            let stop = focus::outermost_group(&self.tree, id).unwrap_or(id);
            self.roving.insert(stop, id);
        }
        let before = self.focus.filter(|_| self.any_on_point);
        self.focus = to;
        self.focus_visible = visible;
        for id in [before, to].into_iter().flatten() {
            self.mark_scope(id);
        }
        // A keyboard move brings the widget into view in its scroll containers.
        if visible && to.is_some() {
            if self.batches > 0 {
                self.reveal_pending = true;
            } else {
                self.reveal_focus();
            }
        }
        self.update_ring();
    }

    /// Layout checks for tests (an empty list: none): every widget that shows lies
    /// inside the window and inside what shows of its parent, at any window size.
    pub fn layout_issues(&self) -> Vec<String> {
        let window = Rect::sized(self.size.0, self.size.1);
        let inside = |r: Rect, a: Rect| {
            r.x >= a.x && r.y >= a.y && r.right() <= a.right() && r.bottom() <= a.bottom()
        };
        let mut out = Vec::new();
        for id in self.tree.order() {
            let Some(n) = self.tree.get(id) else { continue };
            let r = n.rect;
            if r.w <= 0 || r.h <= 0 {
                continue;
            }
            // What sticks lies in its scroll container, not in its line.
            if n.pin.is_some() {
                continue;
            }
            if !inside(r, window) {
                out.push(format!("{id:?} {r:?} outside the window {window:?}"));
            }
            if let Some(p) = n.parent.and_then(|p| self.tree.get(p))
                && !inside(
                    r,
                    Rect::new(
                        p.rect.x - n.bleed.0.max(0),
                        p.rect.y,
                        p.rect.w + n.bleed.0.max(0) + n.bleed.1.max(0),
                        p.rect.h,
                    ),
                )
            {
                out.push(format!("{id:?} {r:?} outside its parent {:?}", p.rect));
            }
        }
        out
    }

    /// Whether all of `id` shows (tests: a widget the keyboard moved to is in view;
    /// one taller than its scroll container shows its top).
    pub fn fully_shown(&self, id: NodeId) -> bool {
        let Some(n) = self.tree.get(id) else {
            return false;
        };
        let f = n.frame;
        let area = n.clip.map_or(Rect::sized(self.size.0, self.size.1), |c| {
            c.intersect(&Rect::sized(self.size.0, self.size.1))
        });
        f.w > 0
            && f.h > 0
            && f.x >= area.x
            && f.y >= area.y
            && f.right() <= area.right()
            && (f.bottom() <= area.bottom() || (f.h > area.h && f.y == area.y))
    }

    /// The offset of the scroll container `key` (logical pixels down) and how far it
    /// can scroll; None if no laid-out container has that key.
    pub fn scroll_offset(&self, key: &'static str) -> Option<(i32, i32)> {
        let max = *self.tree.scroll_max.get(key)?;
        Some((self.tree.scrolls.get(key).copied().unwrap_or(0), max))
    }

    /// Scrolls the container `key` to `offset` (kept within its range), redrawn: at once
    /// (another page, a drag). `scroll_to` glides.
    pub fn set_scroll_offset(&mut self, key: &'static str, offset: i32) {
        let Some((_, max)) = self.scroll_offset(key) else {
            return;
        };
        self.put_glide(key, Glide::at(offset.clamp(0, max) as f32));
    }

    /// Scrolls the container `key` to `offset` (kept within its range), gliding there.
    pub fn scroll_to(&mut self, key: &'static str, offset: i32) {
        let Some((_, max)) = self.scroll_offset(key) else {
            return;
        };
        let (mut glide, view) = (self.take_glide(key), self.view_height(key));
        glide.to(offset.clamp(0, max) as f32, view, self.now);
        self.put_glide(key, glide);
    }

    /// Where container `key` is drawn now (logical pixels down): on its way to its
    /// offset while it glides.
    pub fn drawn_scroll(&self, key: &'static str) -> f32 {
        let to = self.tree.scrolls.get(key).copied().unwrap_or(0) as f32;
        self.glides.get(key).map_or(to, |g| g.value(self.now))
    }

    /// The glide of container `key`, taken out to be changed (`put_glide`).
    fn take_glide(&mut self, key: &'static str) -> Glide {
        self.glides
            .remove(key)
            .unwrap_or_else(|| Glide::at(self.tree.scrolls.get(key).copied().unwrap_or(0) as f32))
    }

    /// Container `key` goes where `glide` says: laid out there at once, drawn on its way.
    fn put_glide(&mut self, key: &'static str, glide: Glide) {
        let to = glide.target().round() as i32;
        let before = self.tree.scrolls.get(key).copied().unwrap_or(0);
        if glide.running() {
            self.glides.insert(key, glide);
        } else if self.glides.remove(key).is_none() && to == before {
            return;
        }
        self.tree.scrolls.insert(key, to);
        // Its scroll bar moves too: the container is drawn again.
        self.mark_container(key);
        if to == before {
            return;
        }
        if self.batches > 0 {
            self.stale = true;
        } else {
            self.relayout();
        }
    }

    fn mark_container(&mut self, key: &'static str) {
        if let Some(r) = self
            .scroll_container(key)
            .and_then(|id| self.tree.get(id))
            .map(Node::rect)
        {
            self.mark(r);
        }
    }

    /// The height container `key` shows.
    fn view_height(&self, key: &'static str) -> f32 {
        self.scroll_container(key)
            .and_then(|id| self.tree.get(id))
            .map_or(0, |n| n.frame.h) as f32
    }

    // ---- Lists that build only the rows that show ------------------------------------

    /// Says what a list's scroll container `key` holds, before its rows are built: the
    /// `heights` of all its rows in order, the last one that can be at the top (`last`),
    /// the height it shows, and the row now at the `top`, reached as `go` says. Returns
    /// the rows to build and the room to leave before the first (a spacer of that
    /// height): the ones that show, also on the way there. Once the way is behind them
    /// `rows_stale` says so.
    pub fn place_rows(
        &mut self,
        key: &'static str,
        heights: impl Iterator<Item = i32>,
        last: usize,
        view: i32,
        top: usize,
        go: Go,
    ) -> (std::ops::Range<usize>, i32) {
        let mut rows = Rows::new(heights, last, view);
        let known = self.tree.rows.get(key).map(|r| r.part);
        rows.part = known.unwrap_or(0.0);
        let at = self.tree.scrolls.get(key).copied().unwrap_or(0);
        let px = |to: i32| to.clamp(0, rows.max());
        let (to, go) = match go {
            Go::GlideTo(to) => (px(to), Go::Glide),
            Go::JumpTo(to) => (px(to), Go::Jump),
            go => (rows.top_of(top), go),
        };
        let there = at <= rows.max() && rows.top_of(rows.nearest(at as f32)) == to;
        if go != Go::Keep && at != to || !there {
            let mut g = self.take_glide(key);
            if go == Go::Glide && known.is_some() {
                g.to(to as f32, view as f32, self.now);
            } else {
                g.jump(to as f32);
            }
            self.tree.scrolls.insert(key, to);
            if g.running() {
                self.glides.insert(key, g);
            }
        }
        rows.built = self.rows_needed(key, &rows);
        let (first, end) = rows.built;
        let before = rows.start_of(first);
        self.tree.rows.insert(key, rows);
        self.stale = true;
        if self.batches == 0 {
            self.stale = false;
            self.relayout();
        }
        (first..end, before)
    }

    /// The rows that show of list `key` from where it is drawn to where it goes.
    fn rows_needed(&self, key: &'static str, rows: &Rows) -> (usize, usize) {
        let to = self.tree.scrolls.get(key).copied().unwrap_or(0) as f32;
        let from = self.glides.get(key).map_or(to, |g| g.value(self.now));
        let max = rows.max() as f32;
        rows.covering(from.clamp(0.0, max), to.clamp(0.0, max))
    }

    /// Whether list `key` must be built again: rows are missing on its way, or it came to
    /// rest and has more than show (not while a button is held: its press stays).
    pub fn rows_stale(&self, key: &'static str) -> bool {
        let Some(rows) = self.tree.rows.get(key) else {
            return false;
        };
        let (first, end) = self.rows_needed(key, rows);
        let (a, b) = rows.built;
        first < a
            || end > b
            || ((first, end) != (a, b) && !self.glides.contains_key(key) && self.pressed.is_none())
    }

    /// After a list was built again as it scrolled: the widget now under a still pointer is
    /// pointed at, with no fade (the one it replaces was).
    pub fn point_again(&mut self) {
        let Some((x, y)) = self.pointer_at else {
            return;
        };
        if self.hover.is_some() || self.pressed.is_some() {
            return;
        }
        if let Some(id) = self.hit(x, y) {
            self.fades.insert(id, Tween::at(1.0));
            self.hover = Some(id);
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
    }

    /// The row of list `key` at the top (where it is going).
    pub fn row_at_top(&self, key: &'static str) -> Option<usize> {
        let rows = self.tree.rows.get(key)?;
        Some(rows.nearest(self.tree.scrolls.get(key).copied().unwrap_or(0) as f32))
    }

    /// How many rows list `key` has.
    pub fn row_count(&self, key: &'static str) -> Option<usize> {
        self.tree.rows.get(key).map(Rows::count)
    }

    /// Scrolls list `key` by whole rows (the wheel): from where it is going, or, turning,
    /// from where it is drawn.
    pub fn roll_rows(&mut self, key: &'static str, by: isize) {
        if by == 0 || !self.tree.rows.contains_key(key) {
            return;
        }
        let mut glide = self.take_glide(key);
        let rows = &self.tree.rows[key];
        let from = rows.nearest(glide.base(by as f32, self.now));
        let to = rows.top_of(from.saturating_add_signed(by)) as f32;
        glide.to(to, rows.view() as f32, self.now);
        self.put_glide(key, glide);
    }

    /// Scrolls list `key` by `dy` logical pixels, like a page and not by its rows: for a
    /// list whose rows are higher than what a wheel's notch goes (Files' icons). Returns
    /// false if there is no such list.
    pub fn scroll_rows(&mut self, key: &'static str, dy: impl Into<f64>) -> bool {
        if !self.tree.rows.contains_key(key) {
            return false;
        }
        let mut glide = self.take_glide(key);
        let rows = self.tree.rows.get_mut(key).expect("just looked up");
        let by = rows.whole_px(dy.into() as f32);
        glide.wheel(by, 0.0..=rows.max() as f32, rows.view() as f32, self.now);
        self.put_glide(key, glide);
        // What is under the pointer now.
        if let Some((x, y)) = self.pointer_at {
            let hit = self.hit(x, y);
            self.set_hover(hit);
        }
        true
    }

    /// A finger's small step of `dy` over list `key` (`scroll::fine`) moves it along at
    /// once, `row` pixels of travel for a row; false for a wheel's notch, or with smooth
    /// scrolling off: the list then moves by whole rows (`roll_rows`).
    pub fn follow_rows(&mut self, key: &'static str, dy: impl Into<f64>, row: i32) -> bool {
        if !scroll::fine() || !scroll::smooth() || !self.tree.rows.contains_key(key) {
            return false;
        }
        let mut glide = self.take_glide(key);
        let Some(rows) = self.tree.rows.get_mut(key) else {
            return false;
        };
        let by = dy.into() as f32 * rows.height_at(glide.target()) as f32 / row.max(1) as f32;
        let whole = rows.whole_px(by);
        let (max, view) = (rows.max() as f32, rows.view() as f32);
        glide.wheel(whole, 0.0..=max, view, self.now);
        self.put_glide(key, glide);
        true
    }

    fn scroll_container(&self, key: &'static str) -> Option<NodeId> {
        self.tree.order().into_iter().find(|&id| {
            matches!(self.tree.get(id).map(|n| &n.kind),
                Some(Kind::Container(c)) if c.scroll == Some(key))
        })
    }

    /// The scroll key of `id` if it is a scroll container.
    fn scroll_key(&self, id: NodeId) -> Option<&'static str> {
        match self.tree.get(id).map(|n| &n.kind) {
            Some(Kind::Container(c)) => c.scroll,
            _ => None,
        }
    }

    /// The rows a list that moves by whole rows goes for a scroll of `dy` logical
    /// pixels (positive down): one a wheel notch at the normal scroll speed, and what is
    /// left over counts towards the next.
    pub fn wheel_rows(&mut self, dy: impl Into<f64>) -> i32 {
        let dy = dy.into();
        if self.wheel_row_part * dy < 0.0 {
            self.wheel_row_part = 0.0;
        }
        let sum = self.wheel_row_part + dy;
        let rows = (sum / crate::input::WHEEL_NOTCH).trunc();
        self.wheel_row_part = sum - rows * crate::input::WHEEL_NOTCH;
        rows as i32
    }

    /// The wheel over a scroll container: the innermost one under the pointer that
    /// can still move that way scrolls by `by` (logical pixels). False: none could.
    fn scroll_under_pointer(&mut self, by: i32) -> bool {
        let Some((x, y)) = self.pointer_at else {
            return false;
        };
        let under = self.tree.order().into_iter().rev().find(|&id| {
            self.shows_at(id, x, y)
                && self
                    .scroll_key(id)
                    // A list goes by its own rows: its app moves it.
                    .filter(|k| !self.tree.rows.contains_key(k))
                    .and_then(|k| self.scroll_offset(k))
                    .is_some_and(|(at, max)| if by > 0 { at < max } else { by < 0 && at > 0 })
        });
        let Some(key) = under.and_then(|id| self.scroll_key(id)) else {
            return false;
        };
        let (_, max) = self.scroll_offset(key).unwrap_or_default();
        let (mut glide, view) = (self.take_glide(key), self.view_height(key));
        glide.wheel(by as f32, 0.0..=max as f32, view, self.now);
        self.put_glide(key, glide);
        // What is under the pointer now.
        let hit = self.hit(x, y);
        self.set_hover(hit);
        true
    }

    /// Page Down (or Up): the innermost scroll container holding the focus scrolls by
    /// what shows of it less a line (34).
    fn page_scroll(&mut self, down: bool) {
        let mut next = self.focus;
        while let Some(id) = next {
            next = self.tree.get(id).and_then(Node::parent);
            let Some(key) = self.scroll_key(id) else {
                continue;
            };
            let Some((at, max)) = self.scroll_offset(key) else {
                continue;
            };
            // A list's app moves its own rows.
            if max == 0 || self.tree.rows.contains_key(key) {
                continue;
            }
            let page = self.tree.get(id).map_or(0, |n| {
                (n.frame.h - crate::tree::BUTTON_HEIGHT).max(crate::tree::BUTTON_HEIGHT)
            });
            self.scroll_to(key, if down { at + page } else { at - page });
            return;
        }
    }

    /// What the focus ring of `id` is cut by, device pixels: what shows of the innermost
    /// scroll container holding it. A list's rows reach its edges: beside them, and at
    /// rest above and below, the ring has the room it needs.
    fn ring_cut(&self, id: NodeId, s: f32) -> Option<Rect> {
        let port = self.tree.get(id)?.port?;
        let mut r = self.tree.get(port)?.rect;
        let key = self.scroll_key(port)?;
        let mut covered = i32::MIN;
        if self.tree.get(id)?.stuck_in.is_none() {
            // Under the headings that stay at the top.
            for n in self.tree.order() {
                let Some(node) = self.tree.get(n).filter(|n| n.port == Some(port)) else {
                    continue;
                };
                if node.pin.is_some_and(|p| self.is_stuck(p, port)) {
                    let mut at = to_device(node.frame, s);
                    at.y += self.glide_shift(n, s);
                    covered = covered.max(at.bottom());
                }
            }
        }
        if self.tree.rows.contains_key(key) {
            let out = self.ring_out(id);
            let up = if self.glides.contains_key(key) {
                0
            } else {
                out
            };
            r = Rect::new(r.x - out, r.y - up, r.w + 2 * out, r.h + 2 * up);
        }
        let mut d = to_device(r, s);
        d.y += self.glide_shift(port, s);
        let bottom = d.bottom();
        if covered > d.y {
            d.y = covered;
            d.h = (bottom - covered).max(0);
        }
        Some(d)
    }

    /// Brings the focused widget (with its focus ring) into view in each scroll
    /// container it is in, innermost first.
    fn reveal_focus(&mut self) {
        let Some(focus) = self.focus else { return };
        self.reveal(focus);
    }

    /// Scrolls the scroll containers holding `id` so that it shows (a screen reader's
    /// "scroll into view").
    pub fn scroll_into_view(&mut self, id: NodeId) {
        if self.tree.get(id).is_some() {
            self.rows_follow = true;
            self.reveal(id);
            self.rows_follow = false;
        }
    }

    fn reveal(&mut self, focus: NodeId) {
        let mut next = self.tree.get(focus).and_then(Node::parent);
        while let Some(id) = next {
            next = self.tree.get(id).and_then(Node::parent);
            let Some(key) = self.scroll_key(id) else {
                continue;
            };
            // What stays at its top shows there.
            if self
                .tree
                .get(focus)
                .is_some_and(|n| n.port == Some(id) && n.stuck_in.is_some())
            {
                continue;
            }
            // The widget and its ring (around the part that shows its state).
            let (Some(view), Some(widget), Some(part)) = (
                self.tree.get(id).map(|n| n.frame),
                self.tree.get(focus).map(|n| n.frame),
                self.tree.get(self.state_part(focus)).map(|n| n.frame),
            ) else {
                return;
            };
            let out = self.ring_out(focus);
            let top = widget.y.min(part.y - out);
            let bottom = widget.bottom().max(part.bottom() + out);
            let Some((at, _)) = self.scroll_offset(key) else {
                continue;
            };
            let by = if top < view.y {
                top - view.y
            } else if bottom > view.bottom() {
                // As far as the bottom shows, never past its top.
                (bottom - view.bottom()).min(top - view.y)
            } else {
                0
            };
            // A list comes to rest on a whole row, and only a key moves it here: its app
            // building it again with the same row focused does not.
            let to = match self.tree.rows.get(key) {
                Some(_) if !self.rows_follow => continue,
                Some(rows) if by != 0 => rows.whole(at + by, by > 0),
                _ => at + by,
            };
            if by != 0 {
                self.scroll_to(key, to);
            }
        }
    }

    /// Where a pressable shows its state: its child marked `shows_state`, else itself.
    fn state_part(&self, id: NodeId) -> NodeId {
        let Some(node) = self.tree.get(id) else {
            return id;
        };
        node.children
            .iter()
            .copied()
            .find(|&c| {
                matches!(self.tree.get(c).map(|n| &n.kind),
                    Some(Kind::Container(k)) if k.shows_state)
            })
            .unwrap_or(id)
    }

    fn ring_rect(&self, id: NodeId) -> Option<Rect> {
        let node = self.tree.get(id)?;
        if node.own_focus || matches!(&node.kind, Kind::Container(c) if c.editable) {
            return None;
        }
        let part = self.tree.get(self.state_part(id))?;
        let r = match &part.kind {
            // Around the knob: that is what the arrows move.
            Kind::Slider(sl) if !sl.is_bar() => sl.knob(part.frame),
            _ => part.frame,
        };
        let out = self.ring_out(id);
        Some(Rect::new(
            r.x - out,
            r.y - out,
            r.w + 2 * out,
            r.h + 2 * out,
        ))
    }

    fn update_ring(&mut self) {
        if self.batches > 0 {
            self.ring_pending = true;
            return;
        }
        let target = if self.focus_visible {
            self.focus.and_then(|f| self.ring_rect(f))
        } else {
            None
        };
        match (self.ring_shown, target) {
            (true, None) => {
                self.mark(self.ring.value(self.now));
                self.ring_shown = false;
            }
            (false, None) => {}
            (false, Some(t)) => {
                self.ring.jump(t);
                self.ring_shown = true;
                self.mark(t);
            }
            (true, Some(t)) => {
                if t != self.ring.target() {
                    self.mark(self.ring.value(self.now));
                    self.ring.follow(t, self.now);
                    self.mark(t);
                }
            }
        }
    }

    fn set_hover(&mut self, to: Option<NodeId>) {
        if to == self.hover {
            return;
        }
        let now = self.now;
        for (id, target) in [(self.hover, 0.0), (to, 1.0)] {
            let Some(id) = id else { continue };
            self.fades
                .entry(id)
                .or_insert(Tween::at(1.0 - target))
                .follow(target, now);
            self.mark_state(id);
        }
        self.hover = to;
    }

    fn set_pressed(&mut self, to: Option<NodeId>) {
        self.pressed_gone = None;
        if to == self.pressed {
            return;
        }
        let now = self.now;
        for (id, target) in [(self.pressed, 0.0), (to, 1.0)] {
            let Some(id) = id else { continue };
            self.presses
                .entry(id)
                .or_insert(Tween::at(1.0 - target))
                .follow(target, now);
            self.mark_state(id);
        }
        self.pressed = to;
    }

    /// Marks where `id` shows that it is pointed at or pressed: itself, and the row that
    /// shows it.
    fn mark_state(&mut self, id: NodeId) {
        for id in [Some(id), self.tree.row_working(id)].into_iter().flatten() {
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
        self.mark_scope(id);
    }

    /// Marks what shows only while `id` is pointed at or has the keyboard.
    fn mark_scope(&mut self, id: NodeId) {
        let scope = self.point_scope(id).and_then(|s| self.tree.get(s));
        if let Some(rect) = scope.map(Node::rect) {
            self.mark(rect);
        }
    }

    /// `text` broken at spaces into at most `lines` lines of `width` logical pixels in
    /// `style` (sash-text's wrap: the last line is the rest, drawn cut with an
    /// ellipsis by a label of that width).
    pub fn wrap(
        &mut self,
        text: &sash_text::ClientText,
        style: TextStyle,
        width: i32,
        lines: usize,
    ) -> Vec<sash_text::ClientText> {
        self.text.wrap(text, style.text(), width as f32, lines)
    }

    /// `text` broken as [`Ui::wrap`] does, each line in pieces of one style
    /// (sash-text's `wrap_styled`; bold pieces at `bold_weight`).
    pub fn wrap_styled(
        &mut self,
        text: &sash_text::StyledText,
        style: TextStyle,
        bold_weight: u16,
        width: i32,
        lines: usize,
    ) -> Vec<Vec<sash_text::Segment>> {
        self.text
            .wrap_styled(text, style.text(), bold_weight, width as f32, lines)
    }

    /// The advance width of `text` set on one line in `style` (logical pixels): an
    /// app laying out styled runs itself (a notification body's markup).
    pub fn text_width(&mut self, text: &sash_text::ClientText, style: TextStyle) -> f32 {
        self.text.line(text, style.text(), None).width()
    }

    /// The size the content takes (logical pixels): what a panel sized to its content
    /// asks the compositor for (the dock).
    pub fn natural_size(&mut self) -> (i32, i32) {
        let (text, lines) = (&mut self.text, &mut self.lines);
        crate::layout::natural_size(&self.tree, &mut |_, node| measure(text, lines, node))
    }

    /// The size `id`'s content takes (logical pixels), whatever the surface's size.
    pub fn natural_size_of(&mut self, id: NodeId) -> (i32, i32) {
        let (text, lines) = (&mut self.text, &mut self.lines);
        crate::layout::natural_size_of(&self.tree, id, &mut |_, node| measure(text, lines, node))
    }

    fn relayout(&mut self) {
        #[cfg(test)]
        {
            self.layouts += 1;
        }
        let before: HashMap<NodeId, (Rect, Rect)> = self
            .tree
            .order()
            .into_iter()
            .filter_map(|id| {
                let n = self.tree.get(id)?;
                Some((id, (n.rect, n.frame)))
            })
            .collect();
        let (text, lines) = (&mut self.text, &mut self.lines);
        layout(
            &mut self.tree,
            Rect::sized(self.size.0, self.size.1),
            &mut |_, node| measure(text, lines, node),
        );
        // A glide whose place is gone (a shorter page) ends: it is where layout put it.
        let tree = &self.tree;
        self.glides.retain(|key, g| {
            tree.scroll_max.contains_key(key)
                && tree.scrolls.get(key).copied().unwrap_or(0) == g.target().round() as i32
        });
        for id in self.tree.order() {
            let Some((now, frame)) = self.tree.get(id).map(|n| (n.rect, n.frame)) else {
                continue;
            };
            match before.get(&id) {
                Some(&(old, old_frame)) if old == now && old_frame == frame => {}
                Some(&(old, _)) => {
                    self.mark(old);
                    self.mark(now);
                    // The cached line depends on the width only (a scroll moves it).
                    if old.w != now.w {
                        self.texts.remove(&id);
                    }
                }
                None => self.mark(now),
            }
        }
        self.carry_knobs();
        self.carry_fills();
        self.keep_ring();
    }

    /// The ring stays on its widget when that moved (another layout, a slider's knob).
    fn keep_ring(&mut self) {
        if self.ring_shown
            && !self.ring_pending
            && let Some(t) = self.focus.and_then(|f| self.ring_rect(f))
            && t != self.ring.target()
        {
            self.mark(self.ring.value(self.now));
            self.ring.jump(t);
            self.mark(t);
        }
    }

    fn device_size(&self) -> Rect {
        to_device(Rect::sized(self.size.0, self.size.1), self.scale)
    }

    /// Marks a logical rectangle, with room for the focus ring and anti-aliasing.
    fn mark(&mut self, rect: Rect) {
        if rect.w <= 0 && rect.h <= 0 {
            return;
        }
        let out = RING_GAP + RING_WIDTH + 1;
        let grown = Rect::new(
            rect.x - out,
            rect.y - out,
            rect.w + 2 * out,
            rect.h + 2 * out,
        );
        let device = to_device(grown, self.scale).intersect(&self.device_size());
        self.damage.add(device);
    }

    /// Marks a moving widget's drawn rectangle with what is drawn outside it (a tile's
    /// marks, count and lit square).
    fn mark_moving(&mut self, rect: Rect) {
        let o = TILE_OUT;
        self.mark(Rect::new(
            rect.x - o,
            rect.y - o,
            rect.w + 2 * o,
            rect.h + 2 * o,
        ));
    }

    fn mark_all(&mut self) {
        self.damage = Damage::full(self.device_size());
    }

    /// Draws everything inside the canvas's clip, at the canvas's scale.
    pub fn draw(&mut self, canvas: &mut Canvas) {
        debug_assert_eq!(self.batches, 0, "drawn inside an open batch");
        self.knobs_gone.clear();
        self.knobs_new.clear();
        self.fills_gone.clear();
        self.fills_new.clear();
        // Changed and drawn before any frame: they set out with the first one.
        self.follow_choices();
        self.fills_shown(true);
        if self.knobs_set_out {
            self.knobs_waiting.clear();
        }
        let s = canvas.scale();
        let clip = canvas.clip();
        let full = to_device(Rect::sized(self.size.0, self.size.1), s);
        let hairline = crate::canvas::hairline(s);
        match (self.panel_radius, self.glass) {
            _ if self.overlay => {}
            _ if self.transparent => canvas.clear(),
            (None, false) => canvas.fill(clip, self.drawn.surface_color(self.background)),
            (None, true) => {
                // A glass window's content (Settings): the tint, under the window's own
                // outline (the compositor draws it).
                canvas.clear();
                canvas.fill(clip, crate::theme::glass_tint(self.drawn.tokens.glass));
            }
            (Some(radius), glass) if self.glass_kind != sash_theme::Glass::Window => {
                let r = radius * s;
                let tint = self.drawn.tokens.glass;
                let tint = if glass {
                    crate::theme::glass_tint(tint)
                } else {
                    crate::theme::color(tint.at(100))
                };
                canvas.clear();
                canvas.fill_rounded(full, r, tint);
                if glass {
                    canvas.glass_edge(full, r, &self.theme.tokens.glass_edge());
                } else {
                    // The glass effect off: the solid look has its own lines.
                    let (edge, highlight) = self.theme.tokens.solid_edge_of(self.glass_kind);
                    canvas.ring(full, r, hairline, crate::theme::color(edge));
                    let top = Rect::new(
                        full.x + r.ceil() as i32,
                        full.y + hairline,
                        (full.w - 2 * r.ceil() as i32).max(0),
                        hairline,
                    );
                    canvas.fill(top, crate::theme::color(highlight));
                }
            }
            (Some(radius), false) => {
                let r = radius * s;
                canvas.fill_rounded(full, r, self.drawn.surface_color(self.background));
                canvas.ring(full, r, hairline, self.drawn.hairline());
            }
            (Some(radius), true) => {
                // The tint over the blur and the glass's edge (docs/design.md, "THE EDGE OF
                // THE GLASS").
                let r = radius * s;
                canvas.clear();
                canvas.fill_rounded(full, r, crate::theme::glass_tint(self.drawn.tokens.glass));
                canvas.glass_edge(full, r, &self.theme.tokens.glass_edge());
            }
        }
        if self.clear_top > 0 {
            let top = to_device(Rect::new(0, 0, self.size.0, self.clear_top), s);
            let before = canvas.narrow_clip(top);
            canvas.clear();
            canvas.restore_clip(before);
        }
        let out = RING_GAP + RING_WIDTH + 1;
        // The held widget is drawn last, above the rest.
        let mut order = self.tree.paint_order();
        if let Some(held) = self.lifted() {
            order.retain(|&id| id != held);
            order.push(held);
        }
        // Neighbours are mostly in the same container: its glide is looked up once.
        let mut last = None;
        let visible: Vec<(NodeId, Rect, Option<Rect>, i32, Kind)> = order
            .into_iter()
            .filter_map(|id| {
                let node = self.tree.get(id)?;
                let r = self.drawn_frame(id)?;
                if self.drawn_opacity(id) <= 0.0 {
                    return None;
                }
                // Cut off by a scroll container or a parent it does not fit in: what
                // shows of it, if anything, in device pixels.
                let gliding = self.scrolling() && node.port.is_some();
                let moved = gliding.then(|| match last {
                    Some((within, moved))
                        if within == (node.port, node.port_clip, node.stuck_in) =>
                    {
                        moved
                    }
                    _ => {
                        let moved = (self.drawn_cut(id, s), self.glide_shift(id, s));
                        last = Some(((node.port, node.port_clip, node.stuck_in), moved));
                        moved
                    }
                });
                let cut = match node.clip {
                    Some(_) if gliding => moved.and_then(|m| m.0),
                    Some(_) if node.rect.w <= 0 || node.rect.h <= 0 => return None,
                    Some(c) => Some(to_device(c, s)),
                    None => None,
                };
                let shift = moved.map_or(0, |m| m.1);
                // A tile's marks, count and lit square lie outside its rectangle.
                let extra = match &node.kind {
                    Kind::Button(Button {
                        style: ButtonStyle::Tile { .. },
                        ..
                    }) => TILE_OUT,
                    _ => 0,
                };
                let o = out + extra;
                let grown = Rect::new(r.x - o, r.y - o, r.w + 2 * o, r.h + 2 * o);
                let area = cut.map_or(clip, |c| c.intersect(&clip));
                let mut drawn = to_device(grown, s);
                drawn.y += shift;
                if drawn.intersect(&area).is_empty() {
                    return None;
                }
                Some((id, r, cut, shift, node.kind.clone()))
            })
            .collect();
        // A container's outline is drawn above its children (an outline is the box's
        // edge: a child reaching the edge, like the small window in a theme card, must
        // not hide it): held here until the drawing leaves the container's subtree.
        // A faded widget (`fade`) is drawn over a copy of what was under it, then
        // blended back towards that copy once its subtree is drawn; both kinds of
        // pending work are closed in order when the drawing leaves their subtree.
        let mut open: Vec<Open> = Vec::new();
        let close = |canvas: &mut Canvas, item: Open| match item {
            Open::Outline(_, d, r, width, color, cut) => {
                let before = cut.map(|c| canvas.narrow_clip(c));
                canvas.ring(d, r, width, color);
                if let Some(b) = before {
                    canvas.restore_clip(b);
                }
            }
            Open::Group(_, d, saved, alpha) => canvas.blend_back(d, &saved, alpha),
            Open::Bar(_, d, r, color, shown) => {
                let before = canvas.narrow_clip(shown);
                canvas.fill_rounded(d, r, color);
                canvas.restore_clip(before);
            }
        };
        for (id, rect, cut, shift, kind) in visible {
            while let Some(owner) = open.last().map(Open::owner) {
                if self.is_within(id, owner) {
                    break;
                }
                let item = open.pop().expect("an open item");
                close(canvas, item);
            }
            self.slid = shift;
            if let Some(alpha) = Some(self.own_opacity(id)).filter(|a| *a < 1.0) {
                let grown = Rect::new(
                    rect.x - out,
                    rect.y - out,
                    rect.w + 2 * out,
                    rect.h + 2 * out,
                );
                let d = self.dev(grown, s).intersect(&clip);
                let saved = canvas.snapshot(d);
                open.push(Open::Group(id, d, saved, alpha));
            }
            self.drawn = self.theme_at(id);
            let disabled = self.tree.is_disabled(id);
            let before = cut.map(|c| canvas.narrow_clip(c));
            if let Kind::Container(c) = &kind
                && let Some(bar) = self.scroll_bar(id, c, s)
            {
                open.push(bar);
            }
            match kind {
                Kind::Container(c) => {
                    if let Some((d, r, width, color)) =
                        self.draw_container(canvas, id, &c, rect, disabled)
                    {
                        open.push(Open::Outline(id, d, r, width, color, cut));
                    }
                    let node = self.tree.get(id);
                    let pin = node.and_then(|n| n.pin.zip(n.port));
                    if pin.is_some_and(|(pin, port)| self.is_stuck(pin, port)) {
                        let line = Rect::new(rect.x, rect.bottom() - 1, rect.w, 1);
                        canvas.fill(self.dev(line, s), self.drawn.hairline());
                    }
                }
                Kind::Toggle(t) => self.draw_toggle(canvas, id, t.on, rect, disabled),
                Kind::Slider(sl) => self.draw_slider(canvas, id, &sl, rect, disabled),
                Kind::TextField(f) => self.draw_field(canvas, id, &f, rect),
                Kind::Separator => {
                    canvas.fill(self.dev(rect, s), self.drawn.hairline());
                }
                Kind::Label(l) => {
                    let level = if disabled {
                        TextLevel::Secondary
                    } else {
                        l.level
                    };
                    let parent = self.tree.get(id).and_then(Node::parent);
                    let color = self
                        .segment_color(parent)
                        .filter(|_| !disabled)
                        .unwrap_or_else(|| self.drawn.text(level));
                    let rect = if l.end {
                        let width = self
                            .text
                            .line(&l.text.shaped(), l.style.text(), Some(rect.w as f32))
                            .width()
                            .ceil() as i32;
                        let x = rect.x + (rect.w - width).max(0);
                        Rect::new(x, rect.y, rect.w - (x - rect.x), rect.h)
                    } else {
                        rect
                    };
                    self.draw_text(canvas, id, &l.text, rect, color, l.style);
                }
                Kind::Icon(i) => {
                    let level = if disabled {
                        TextLevel::Secondary
                    } else {
                        i.level.unwrap_or(TextLevel::Primary)
                    };
                    let parent = self.tree.get(id).and_then(Node::parent);
                    let color = self
                        .segment_color(parent)
                        .filter(|_| !disabled)
                        .unwrap_or_else(|| self.drawn.text(level));
                    self.draw_icon(canvas, id, &i, rect, color);
                }
                Kind::Button(b) => self.draw_button(canvas, id, &b, rect, disabled),
            }
            if let Some(b) = before {
                canvas.restore_clip(b);
            }
        }
        while let Some(item) = open.pop() {
            close(canvas, item);
        }
        self.slid = self.focus.map_or(0, |f| self.glide_shift(f, s));
        self.drawn = self.drawn_theme();
        let ring_alpha = self.focus.map_or(1.0, |f| self.drawn_opacity(f));
        // A bare field among flush widgets shows the keyboard with its caret alone.
        let caret_only = self.focus.is_some_and(|f| {
            self.is_flush(f)
                && self
                    .tree
                    .get(f)
                    .is_some_and(|n| matches!(&n.kind, Kind::TextField(t) if t.bare))
        });
        if self.ring_shown && ring_alpha > 0.0 && !caret_only {
            // With its widget where that is drawn (a widget gliding to its place).
            let (dx, dy) = self.focus.map_or((0.0, 0.0), |f| self.offset(f));
            let at = self.ring.value(self.now);
            let at = Rect::new(
                at.x + dx.round() as i32,
                at.y + dy.round() as i32,
                at.w,
                at.h,
            );
            let r = self.dev(at, s);
            let width = ((RING_WIDTH as f32 * s).round() as i32).max(1);
            let outset = (self.focus.map_or(0, |f| self.ring_out(f)) as f32 * s).round();
            // Concentric with the widget's corners: its radius (its own, when it has
            // one, as its container is drawn) plus the outset.
            let o = outset as i32;
            let widget = Rect::new(r.x + o, r.y + o, r.w - 2 * o, r.h - 2 * o);
            let own = self
                .focus
                .and_then(|f| self.tree.get(self.state_part(f)))
                .and_then(|n| match &n.kind {
                    Kind::Container(c) => c.decor.radius,
                    Kind::Toggle(_) => Some(crate::tree::TOGGLE.1 as f32 / 2.0),
                    Kind::Slider(sl) => Some(sl.radius()),
                    Kind::Button(b) if b.style == ButtonStyle::Icon => {
                        Some(controls::CONTROL_RADIUS)
                    }
                    _ => None,
                });
            let radius = own.map_or_else(|| radius(widget, s), |r| r * s) + outset;
            let accent = self.drawn.accent();
            // Inside the part of the scroll container its widget scrolls in, once it is
            // there (gliding, it is between two places). Outside scroll containers the
            // ring may stand past its widget's parent, as it always has.
            let cut = self
                .focus
                .filter(|_| !self.ring.running(self.now))
                .and_then(|f| self.ring_cut(f, s))
                .map(|c| canvas.narrow_clip(c));
            canvas.ring(
                r,
                radius,
                width,
                accent.with_alpha(f32::from(accent.a) / 255.0 * ring_alpha),
            );
            if let Some(b) = cut {
                canvas.restore_clip(b);
            }
        }
        self.slid = 0;
    }

    /// `rect` in device pixels where the widget being drawn is (`slid`).
    fn dev(&self, rect: Rect, s: f32) -> Rect {
        let d = to_device(rect, s);
        Rect::new(d.x, d.y + self.slid, d.w, d.h)
    }

    /// A scroll container's bar while its content is taller than it (PROPOSAL, the
    /// long menu's bar: 3 wide, faint, rounded; 5 in from the container's right edge,
    /// top and bottom, as long as the part shown, at least 4 times its width).
    fn scroll_bar(&self, id: NodeId, c: &crate::tree::Container, s: f32) -> Option<Open> {
        let key = c.scroll?;
        let (at, max) = self.scroll_offset(key)?;
        // A list that builds only its rows has none (as before it glided).
        if max <= 0 || self.tree.rows.contains_key(key) {
            return None;
        }
        let at = self
            .glides
            .get(key)
            .map_or(at as f32, |g| g.value(self.now).clamp(0.0, max as f32));
        let node = self.tree.get(id)?;
        let view = node.frame;
        let track = view.h - 2 * SCROLL_BAR_INSET;
        if track <= 0 {
            return None;
        }
        let tall = view.h + max;
        let thumb = (i64::from(track) * i64::from(view.h) / i64::from(tall)) as i32;
        let thumb = thumb.max(controls::MENU_BAR * 4).min(track);
        let top = f64::from(track - thumb) * f64::from(at) / f64::from(max);
        let bar = Rect::new(
            view.right() - SCROLL_BAR_INSET - controls::MENU_BAR,
            view.y + SCROLL_BAR_INSET + top as i32,
            controls::MENU_BAR,
            thumb,
        );
        let mut bar = self.dev(bar, s);
        // On its way it moves by device pixels, not whole logical ones.
        if self.glides.contains_key(key) {
            bar.y += (top.fract() * f64::from(s)).round() as i32;
        }
        let shown = self.dev(node.rect, s);
        if bar.intersect(&shown).is_empty() {
            return None;
        }
        Some(Open::Bar(
            id,
            bar,
            controls::MENU_BAR as f32 * s / 2.0,
            self.drawn.text(TextLevel::Faint),
            shown,
        ))
    }

    /// A container's paint, then a pressable's state: hover the 5% fill with a hairline,
    /// pressed the 8% fill a pixel smaller (a change of shape, never only colour).
    /// Returns its outline (device rectangle, radius, width, colour), which the caller
    /// draws once the container's children are drawn.
    fn draw_container(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        c: &crate::tree::Container,
        rect: Rect,
        off: bool,
    ) -> Option<(Rect, f32, i32, Color)> {
        let s = canvas.scale();
        let d = self.dev(rect, s);
        let px = |v: f32| ((v * s).round() as i32).max(1);
        if c.plate {
            canvas.fill_rounded(d, radius(d, s), self.drawn.surface_color(Surface::Raised));
        }
        let decor = c.off.filter(|_| off).unwrap_or(c.decor);
        let r = decor.radius.map_or_else(|| radius(d, s), |r| r * s);
        if let Some(fill) = decor.fill {
            canvas.fill_rounded(d, r, self.paint(fill));
        }
        self.draw_fill(canvas, id, c, rect);
        if let Some(picture) = &c.picture
            && d.w > 0
            && d.h > 0
            && let Some(pixels) = picture.0.raster(d.w as u32, d.h as u32)
        {
            canvas.pixels_rounded(&pixels, d.w as u32, d.h as u32, d.x, d.y, r);
        }
        if let Some(painter) = &c.painter
            && !d.intersect(&canvas.clip()).is_empty()
        {
            let before = canvas.narrow_clip(d);
            painter.0.paint(canvas, d);
            canvas.restore_clip(before);
        }
        let mut outline = decor
            .ring
            .map(|(paint, width)| (d, r, px(width), self.paint(paint)));
        // The node whose hover and press are shown here: a pressable showing its own,
        // or the pressable parent of a part that shows it.
        let owner = if c.shows_state {
            self.tree.get(id).and_then(|n| n.parent).filter(|&p| {
                matches!(self.tree.get(p).map(|n| &n.kind),
                        Some(Kind::Container(k)) if k.pressable)
                    && !self.tree.is_disabled(p)
            })
        } else if c.whole && !c.pressable {
            self.tree.works(id)
        } else if c.pressable
            && !c.editable
            && !off
            && self.state_part(id) == id
            && self.tree.row_working(id).is_none()
        {
            Some(id)
        } else {
            None
        };
        let Some(owner) = owner else {
            return outline;
        };
        match c.reacts {
            Reacts::Not => {}
            Reacts::Press => {
                let k = self.drawn_press(owner).clamp(0.0, 1.0);
                let c = self.drawn.overlay(Overlay::Pressed);
                canvas.fill_rounded(d, r, c.with_alpha(f32::from(c.a) / 255.0 * k));
            }
            Reacts::Line(paint) => {
                if let Some((_, _, _, line)) = &mut outline {
                    *line = line.mix(self.paint(paint), self.lights(owner).0);
                }
            }
            Reacts::Half => {
                let whole = self.tree.get(id).and_then(|n| n.parent);
                let whole = whole.and_then(|p| self.tree.get(p));
                if let Some(Kind::Container(p)) = whole.map(|n| &n.kind) {
                    let r = p.decor.radius.unwrap_or_default() * s;
                    let all = self.dev(whole.map_or(rect, |n| n.frame), s);
                    let before = canvas.narrow_clip(d);
                    self.draw_light(canvas, owner, all, r);
                    canvas.restore_clip(before);
                }
            }
            Reacts::Fill => self.draw_light(canvas, owner, d, r),
        }
        outline
    }

    /// How much of the pointed at and of the pressed look `id` is drawn with: pressed,
    /// it has only the second.
    fn lights(&self, id: NodeId) -> (f32, f32) {
        let press = self.drawn_press(id).clamp(0.0, 1.0);
        (self.drawn_hover(id).clamp(0.0, 1.0) * (1.0 - press), press)
    }

    /// Over what is there (docs/design.md, "STATES"): 5% while `id` is pointed at, 8%
    /// while it is pressed. Among flush widgets the keyboard shows the first too.
    fn draw_light(&self, canvas: &mut Canvas, id: NodeId, at: Rect, radius: f32) {
        let (mut hover, press) = self.lights(id);
        if hover + press == 0.0 && self.focus_visible && self.focus == Some(id) && self.is_flush(id)
        {
            hover = 1.0;
        }
        for (k, level) in [(hover, Overlay::Hover), (press, Overlay::Pressed)] {
            if k > 0.0 {
                let c = self.drawn.overlay(level);
                canvas.fill_rounded(at, radius, c.with_alpha(f32::from(c.a) / 255.0 * k));
            }
        }
    }

    /// A switch (docs/design.md, "SWITCH"): 44 x 25; on the accent, off 12%; the knob 21,
    /// white, 2 from the edge, on the side of its state. On its way there the track is as
    /// much of each as the knob is. Disabled: an outline and a grey knob.
    fn draw_toggle(&mut self, canvas: &mut Canvas, id: NodeId, on: bool, rect: Rect, off: bool) {
        let s = canvas.scale();
        let (w, h) = crate::tree::TOGGLE;
        let track = Rect::new(rect.x, rect.y + (rect.h - h) / 2, w, h);
        let d = self.dev(track, s);
        let r = h as f32 / 2.0 * s;
        let theme = self.drawn;
        let at = self.drawn_knob(id, on);
        self.knobs_seen.insert(id);
        if off {
            let line = crate::tree::OFF_LINE * s;
            canvas.ring(d, r, (line.round() as i32).max(1), theme.hairline());
        } else {
            for (k, c) in [
                (1.0 - at, theme.overlay(Overlay::Strong)),
                (at, theme.accent()),
            ] {
                if k > 0.0 {
                    canvas.fill_rounded(d, r, c.with_alpha(f32::from(c.a) / 255.0 * k));
                }
            }
            // A row that is pressed for it shows its light.
            if self.tree.row_working(id).is_none() {
                self.draw_light(canvas, id, d, r);
            }
        }
        let k = crate::tree::TOGGLE_KNOB;
        let inset = (h - k) / 2;
        let mut knob = self.dev(Rect::new(track.x + inset, track.y + inset, k, k), s);
        let right = self.dev(Rect::new(track.right() - inset - k, track.y, k, k), s);
        knob.x += ((right.x - knob.x) as f32 * at).round() as i32;
        let r = knob.w as f32 / 2.0;
        if off {
            canvas.fill_rounded(knob, r, theme.text(TextLevel::Secondary));
            return;
        }
        let shade = crate::theme::color(sash_theme::SWITCH_SHADOW);
        let shadow = ShadowMask::new(knob, r, s.round() as i32, 2.0 * s);
        canvas.shadow(&shadow, knob, r, shade);
        canvas.fill_rounded(knob, r, crate::theme::color(sash_theme::KNOB));
    }

    /// A slider (docs/design.md, "SLIDER"): the track 5 high over the whole width at 12%,
    /// the accent to the value (from the middle, when it has one), the knob 17, white,
    /// with a line just outside it and a small shadow.
    fn draw_slider(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        sl: &crate::tree::Slider,
        rect: Rect,
        off: bool,
    ) {
        use crate::tree;
        if sl.is_bar() {
            self.draw_level_bar(canvas, id, sl, sl.bar.clone(), rect, off);
            return;
        }
        let s = canvas.scale();
        let theme = self.drawn;
        let t = tree::SLIDER_TRACK;
        let cy = rect.y + rect.h / 2;
        let bar = |x: i32, w: i32| self.dev(Rect::new(rect.x + x, cy - t / 2, w, t), s);
        let r = t as f32 / 2.0 * s;
        let track = sl
            .seek
            .map_or_else(|| theme.overlay(Overlay::Strong), crate::theme::color);
        canvas.fill_rounded(bar(0, rect.w), r, track);
        let level = sl.part(rect.w);
        let (from, long) = if sl.centred {
            let middle = rect.w / 2;
            let (w, h) = tree::SLIDER_MIDDLE;
            let mark = Rect::new(rect.x + middle, cy - h / 2, w, h);
            canvas.fill(self.dev(mark, s), theme.text(TextLevel::Muted));
            (middle.min(level), (level - middle).abs())
        } else {
            (0, if level > 0 { level.max(t) } else { 0 })
        };
        if long > 0 {
            let ink = match sl.line {
                _ if off => theme.text(TextLevel::Secondary),
                Some(tree::LineLook::Muted) => theme.text(TextLevel::Tertiary),
                _ => theme.accent(),
            };
            canvas.fill_rounded(bar(from, long), r, ink);
        }
        if !off {
            self.draw_light(canvas, id, bar(0, rect.w), r);
        }
        let knob = self.dev(sl.knob(rect), s);
        if off {
            // Nothing of the track shows through its grey.
            raised_knob(canvas, knob, theme.surface_color(Surface::Raised));
            let grey = theme.text(TextLevel::Secondary);
            canvas.fill_rounded(knob, knob.w as f32 / 2.0, grey);
            return;
        }
        let white = crate::theme::color(sash_theme::KNOB);
        match theme.tokens.knob_edge(self.glass_kind) {
            Some(edge) if sl.line.is_none() => {
                knob_line(canvas, knob, crate::theme::color(edge));
                canvas.fill_rounded(knob, knob.w as f32 / 2.0, white);
            }
            // Over a picture (a seek bar) it shows by itself.
            _ if sl.seek.is_some() => canvas.fill_rounded(knob, knob.w as f32 / 2.0, white),
            _ => raised_knob(canvas, knob, white),
        }
    }

    fn draw_button(&mut self, canvas: &mut Canvas, id: NodeId, b: &Button, rect: Rect, off: bool) {
        match b.style {
            ButtonStyle::Tile { caption } => self.draw_tile(canvas, id, b, rect, caption, off),
            ButtonStyle::Row => self.draw_row(canvas, id, b, rect, off),
            ButtonStyle::Icon => self.draw_icon_button(canvas, id, b, rect, off),
        }
    }

    /// Only an icon (docs/design.md, "BUTTONS"): nothing around it until it is pointed at
    /// or pressed; the chosen one keeps 12%. Disabled: an outline and secondary ink.
    fn draw_icon_button(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        b: &Button,
        rect: Rect,
        off: bool,
    ) {
        let s = canvas.scale();
        let d = self.dev(rect, s);
        let r = controls::CONTROL_RADIUS * s;
        let theme = self.drawn;
        if b.chosen == Some(true) {
            canvas.fill_rounded(d, r, theme.overlay(Overlay::Strong));
        }
        if off {
            canvas.ring(d, r, crate::canvas::hairline(s), theme.hairline());
        } else {
            self.draw_light(canvas, id, d, r);
        }
        if let Some(icon) = &b.icon {
            let ink = theme.text(if off {
                TextLevel::Secondary
            } else {
                icon.level.unwrap_or(TextLevel::Primary)
            });
            self.draw_icon(canvas, id, icon, rect, ink);
        }
    }

    /// An app tile (docs/design.md, "Dock" and "Launcher"): hover is the 5% fill with
    /// a hairline edge, pressed the 8% fill (a change of shape, never only colour);
    /// the icon on top, the caption centred under it, the indicator below the icon.
    fn draw_tile(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        b: &Button,
        rect: Rect,
        caption: bool,
        off: bool,
    ) {
        let s = canvas.scale();
        let theme = self.drawn;
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let hover = self.drawn_hover(id);
        let pressed = self.pressed == Some(id);
        let cell = self.dev(rect, s);
        let cell_radius = radius(cell, s);
        if let Some(halo) = b.halo {
            // The dock's lit square: only a fill, its shape shows only while lit.
            let o = halo.out;
            let square = Rect::new(rect.x - o, rect.y - o, rect.w + 2 * o, rect.h + 2 * o);
            let square = self.dev(square, s);
            if !off && (b.lit || pressed) {
                canvas.fill_rounded(square, halo.radius * s, theme.overlay(Overlay::Strong));
            } else if !off && hover > 0.0 {
                let c = theme.overlay(Overlay::Hover);
                let a = f32::from(c.a) / 255.0 * hover.clamp(0.0, 1.0);
                canvas.fill_rounded(square, halo.radius * s, c.with_alpha(a));
            }
        } else if !off && pressed {
            canvas.fill_rounded(cell, cell_radius, theme.overlay(Overlay::Pressed));
        } else if !off && hover > 0.0 {
            let k = hover.clamp(0.0, 1.0);
            let c = theme.overlay(Overlay::Hover);
            canvas.fill_rounded(cell, cell_radius, c.with_alpha(f32::from(c.a) / 255.0 * k));
            let h = theme.hairline();
            canvas.ring(
                cell,
                cell_radius,
                px(1),
                h.with_alpha(f32::from(h.a) / 255.0 * k),
            );
        }
        let Some(icon) = &b.icon else {
            return;
        };
        // A captioned tile taller than its icon and caption keeps the icon up to 12
        // from its top (the launcher's cells, docs/design.md "PANELS").
        let top = if caption {
            (rect.h - icon.size - CAPTION_HEIGHT).clamp(0, TILE_TOP)
        } else {
            0
        };
        let rect = Rect::new(rect.x, rect.y + top, rect.w, rect.h - top);
        let level = if off {
            TextLevel::Secondary
        } else {
            TextLevel::Primary
        };
        let icon_slot = Rect::new(rect.x, rect.y, rect.w, icon.size);
        let plate_px = ((icon.size as f32 * s).round() as u32).max(1);
        let is_glyph = matches!(
            self.icon_raster(id, icon, plate_px, s).as_deref(),
            Some(IconRaster::Mask(_))
        );
        if is_glyph && b.bare {
            // The dock's launcher: the glyph alone, 40 in the 55 tile (docs/design.md,
            // "DOCK").
            let glyph = Icon {
                level: None,
                source: icon.source.clone(),
                size: (icon.size * 8 / 11).max(1),
                name: None,
            };
            let ink = theme.text(level);
            self.draw_icon(canvas, id, &glyph, icon_slot, ink);
        } else if is_glyph {
            // A built-in glyph sits on the stand-in plate (docs/design.md, "Icons"):
            // the ink gradient, the inner edge, the top highlight, the glyph at about
            // 60% of the plate in white 96%.
            let plate = self.dev(
                Rect::new(
                    rect.x + (rect.w - icon.size) / 2,
                    rect.y,
                    icon.size,
                    icon.size,
                ),
                s,
            );
            let r = (plate.w as f32 * crate::ui::RADIUS_FACTOR).min(MAX_RADIUS * s);
            let c = crate::theme::color;
            canvas.fill_rounded_gradient(
                plate,
                r,
                c(sash_theme::ICON_PLATE_TOP),
                c(sash_theme::ICON_PLATE_BOTTOM),
            );
            canvas.ring(plate, r, px(1), c(sash_theme::ICON_PLATE_EDGE));
            let top = Rect::new(
                plate.x + r as i32,
                plate.y + px(1),
                plate.w - 2 * r as i32,
                px(1),
            );
            canvas.fill(top, c(sash_theme::ICON_PLATE_HIGHLIGHT));
            let glyph = Icon {
                level: None,
                source: icon.source.clone(),
                size: (icon.size * 3 / 5).max(1),
                name: None,
            };
            let ink = if off {
                theme.text(TextLevel::Secondary)
            } else {
                c(sash_theme::ICON_GLYPH)
            };
            self.draw_icon(canvas, id, &glyph, icon_slot, ink);
        } else {
            self.draw_icon(canvas, id, icon, icon_slot, theme.text(level));
        }
        if caption && let Some(label) = &b.label {
            let slot = Rect::new(rect.x, rect.y + icon.size, rect.w, CAPTION_HEIGHT);
            self.draw_text_centred(canvas, id, label, slot, theme.text(level));
        }
        let at = Rect::new(
            rect.x + (rect.w - icon.size) / 2,
            rect.y,
            icon.size,
            icon.size,
        );
        self.draw_marks(canvas, b, at);
        self.draw_count(canvas, id, b.count, at);
    }

    /// The marks of a dock tile whose icon is at `at`: one line per window, centred
    /// below the icon, or upright on the dock's outer edge.
    fn draw_marks(&self, canvas: &mut Canvas, b: &Button, at: Rect) {
        use crate::tree::{MARK, MARK_FRONT, MARK_GAP, MARK_OUT, MARK_RADIUS, MARK_WINDOW};
        use crate::tree::{Mark, MarkSide};
        let s = canvas.scale();
        let theme = self.drawn;
        let marks = || b.marks.iter().flatten();
        let long = |m: &Mark| match m {
            Mark::Front => MARK_FRONT,
            Mark::Window | Mark::Hidden => MARK_WINDOW,
        };
        let count = marks().count() as i32;
        if count == 0 {
            return;
        }
        let whole = marks().map(long).sum::<i32>() + (count - 1) * MARK_GAP;
        let below = b.mark_side == MarkSide::Below;
        let mut along = if below {
            at.x + (at.w - whole) / 2
        } else {
            at.y + (at.h - whole) / 2
        };
        for mark in marks() {
            let l = long(mark);
            let r = match b.mark_side {
                MarkSide::Below => Rect::new(along, at.bottom() + MARK_OUT, l, MARK),
                MarkSide::Left => Rect::new(at.x - MARK_OUT - MARK, along, MARK, l),
                MarkSide::Right => Rect::new(at.right() + MARK_OUT, along, MARK, l),
            };
            along += l + MARK_GAP;
            let color = match mark {
                Mark::Front => theme.accent(),
                Mark::Window => theme.text(TextLevel::Tertiary),
                Mark::Hidden => crate::theme::color(sash_theme::hidden_mark(theme.tokens.mode)),
            };
            let r = self.dev(r, s);
            let radius = (MARK_RADIUS * s).min(r.w.min(r.h) as f32 / 2.0);
            canvas.fill_rounded(r, radius, color);
        }
    }

    /// How much is waiting for a dock tile, over its icon's top right corner.
    fn draw_count(&mut self, canvas: &mut Canvas, id: NodeId, count: u32, at: Rect) {
        use crate::tree::{COUNT_HEIGHT, COUNT_OUT, COUNT_PADDING, COUNT_RADIUS};
        if count == 0 {
            return;
        }
        let text = Text::from(if count > 99 {
            "99+".to_owned()
        } else {
            count.to_string()
        });
        let s = canvas.scale();
        let width = self
            .text
            .line(&text.shaped(), TextStyle::HEADER.text(), None)
            .width();
        let w = (width.ceil() as i32 + 2 * COUNT_PADDING).max(COUNT_HEIGHT);
        let r = Rect::new(
            at.right() + COUNT_OUT - w,
            at.y - COUNT_OUT,
            w,
            COUNT_HEIGHT,
        );
        let theme = self.drawn;
        canvas.fill_rounded(self.dev(r, s), COUNT_RADIUS * s, theme.accent());
        let slot = Rect::new(r.x + (r.w - width.ceil() as i32) / 2, r.y, r.w, r.h);
        self.draw_text(
            canvas,
            detail_slot(id),
            &text,
            slot,
            theme.text(TextLevel::OnAccent),
            TextStyle::HEADER,
        );
    }

    /// A list row: hover and pressed as flat buttons; the icon (on the plate when it is
    /// a glyph), the label in 17 px, the detail under it in 13 px secondary.
    fn draw_row(&mut self, canvas: &mut Canvas, id: NodeId, b: &Button, rect: Rect, off: bool) {
        let s = canvas.scale();
        let theme = self.drawn;
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let r = self.dev(rect, s);
        let rad = radius(r, s);
        if !off && self.pressed == Some(id) {
            canvas.fill_rounded(r, rad, theme.overlay(Overlay::Pressed));
        } else if !off && self.drawn_hover(id) > 0.0 {
            let k = self.drawn_hover(id).clamp(0.0, 1.0);
            let c = theme.overlay(Overlay::Hover);
            canvas.fill_rounded(r, rad, c.with_alpha(f32::from(c.a) / 255.0 * k));
            let h = theme.hairline();
            canvas.ring(r, rad, px(1), h.with_alpha(f32::from(h.a) / 255.0 * k));
        }
        let pad = (rect.h - crate::tree::ROW_ICON) / 2;
        if let Some(icon) = &b.icon {
            let slot = Rect::new(rect.x + pad, rect.y, icon.size, rect.h);
            self.draw_icon(canvas, id, icon, slot, theme.text(TextLevel::Primary));
        }
        let x = rect.x + pad + crate::tree::ROW_ICON + ICON_GAP + 5;
        let w = (rect.right() - x - pad).max(0);
        if let Some(label) = &b.label {
            let slot = Rect::new(x, rect.y + 6, w, 24);
            self.draw_text(
                canvas,
                id,
                label,
                slot,
                theme.text(TextLevel::Primary),
                TextStyle::BODY,
            );
        }
        if let Some(detail) = &b.detail {
            // A second cache slot for the detail line: its id's bit pattern turned.
            let slot = Rect::new(x, rect.y + 30, w, 18);
            let detail_id = detail_slot(id);
            self.draw_text(
                canvas,
                detail_id,
                detail,
                slot,
                theme.text(TextLevel::Secondary),
                TextStyle::SMALL,
            );
        }
    }

    /// A text field: the raised fill and a hairline (the accent ring shows focus), the
    /// icon, the text in 21 px or the placeholder in the secondary colour.
    fn draw_field(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        f: &crate::tree::TextField,
        rect: Rect,
    ) {
        let s = canvas.scale();
        let theme = self.drawn;
        let r = self.dev(rect, s);
        // docs/design.md, "PANELS": fill white 8%, radius 13, padding 0 13 0 21, gap 13;
        // the compact field radius 8, padding 0 10, gap 10, 13 px text.
        let (corner, left, right, gap, style) = if f.small {
            (8.0, 10, 10, 10, TextStyle::SMALL)
        } else {
            (13.0, 21, 13, 13, TextStyle::LARGE)
        };
        if !f.bare {
            canvas.fill_rounded(r, corner * s, theme.overlay(Overlay::Pressed));
        }
        let mut x = rect.x + left;
        if let Some(icon) = &f.icon {
            let slot = Rect::new(x, rect.y, icon.size, rect.h);
            self.draw_icon(canvas, id, icon, slot, theme.text(TextLevel::Secondary));
            x += icon.size + gap;
        }
        let slot = Rect::new(x, rect.y, (rect.right() - x - right).max(0), rect.h);
        // The caret: 2 wide, the middle 40% of the field, the accent; at the start of an
        // empty field (over the placeholder) so a focused field shows it is ready.
        let shift = self.slid;
        let caret = |at: i32| {
            let d = to_device(
                Rect::new(at, rect.y + rect.h * 3 / 10, 2, rect.h * 4 / 10),
                s,
            );
            Rect::new(d.x, d.y + shift, d.w, d.h)
        };
        let focused = self.focus == Some(id);
        let mut caret_x = slot.x - 1;
        if f.text.is_empty() {
            let placeholder = f.placeholder.clone();
            self.draw_text(
                canvas,
                id,
                &placeholder,
                slot,
                theme.text(TextLevel::Secondary),
                style,
            );
            if focused {
                canvas.fill(caret(slot.x - 1), theme.accent());
            }
        } else {
            // What the user typed is their own text (not a client's): shaped as such;
            // a password only as dots.
            let typed = if f.masked {
                Text::from("\u{2022}".repeat(f.text.chars().count()))
            } else {
                Text::from(f.text.clone())
            };
            // The caret after the text.
            let (width, height) = {
                let line = self
                    .text
                    .line(&typed.shaped(), style.text(), Some(slot.w as f32));
                (line.width().ceil() as i32, line.height().ceil() as i32)
            };
            // The whole text selected: the selection (the accent at 35%, as the Text
            // Editor's) behind it, the text's line high (docs/design.md, "FILES").
            if f.all_selected && focused && !f.masked {
                let top = rect.y + (rect.h - height) / 2;
                canvas.fill(
                    self.dev(Rect::new(slot.x, top, width.min(slot.w), height), s),
                    crate::theme::color(theme.tokens.code().selection),
                );
            }
            // The width of the text's first `n` bytes (a selected first part, a caret
            // inside the text); never for a password.
            let mut width_to = |n: usize| -> i32 {
                let part = Text::from(f.text[..n.min(f.text.len())].to_owned());
                let line = self
                    .text
                    .line(&part.shaped(), style.text(), Some(slot.w as f32));
                (line.width().ceil() as i32).min(slot.w)
            };
            let selected_part = f
                .selected_prefix
                .filter(|_| focused && !f.masked)
                .map(&mut width_to);
            let caret_at = match (selected_part, f.caret.filter(|_| !f.masked)) {
                (Some(w), _) => w,
                (None, Some(at)) => width_to(at),
                (None, None) => width,
            };
            if let Some(w) = selected_part {
                let top = rect.y + (rect.h - height) / 2;
                canvas.fill(
                    self.dev(Rect::new(slot.x, top, w, height), s),
                    crate::theme::color(theme.tokens.code().selection),
                );
            }
            self.draw_text(
                canvas,
                id,
                &typed,
                slot,
                theme.text(TextLevel::Primary),
                style,
            );
            if focused {
                canvas.fill(caret(slot.x + caret_at + 1), theme.accent());
            }
            caret_x = slot.x + caret_at + 1;
        }
        if focused {
            self.field_caret = Some((id, caret_x));
        }
    }

    /// The focused text field's cursor, as high as the field, so what opens beside it
    /// is clear of the field (`App::text_cursor`).
    pub fn text_cursor(&self) -> Option<crate::app::TextCursor> {
        let id = self.focused_field()?;
        let node = self.tree.get(id)?;
        let rect = node.rect;
        let x = match self.field_caret {
            Some((at, x)) if at == id => x.clamp(rect.x, rect.right()),
            _ => rect.x,
        };
        Some(crate::app::TextCursor {
            rect: Rect::new(x, rect.y, 2, rect.h),
            secret: self.masked_field_focused(),
        })
    }

    /// Draws `text` centred in `slot` (a tile's caption), cut with an ellipsis.
    fn draw_text_centred(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        text: &Text,
        slot: Rect,
        color: Color,
    ) {
        let width = {
            let line = self
                .text
                .line(&text.shaped(), TextStyle::SMALL.text(), Some(slot.w as f32));
            line.width().ceil() as i32
        };
        let x = slot.x + ((slot.w - width) / 2).max(0);
        let slot = Rect::new(x, slot.y, slot.w - (x - slot.x), slot.h);
        self.draw_text(canvas, id, text, slot, color, TextStyle::SMALL);
    }

    /// Draws `text` in `slot` (logical), left-aligned, centred vertically, cut with an
    /// ellipsis at the slot's width.
    fn draw_text(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        text: &Text,
        slot: Rect,
        color: Color,
        style: TextStyle,
    ) {
        let s = canvas.scale();
        let key = (s.to_bits(), color.rgba(), slot.w, crate::tree::font_size());
        if self.texts.get(&id).is_none_or(|c| c.key != key) {
            let (style, width) = (style.text(), Some(slot.w as f32));
            let typed = self
                .tree
                .get(id)
                .is_some_and(|n| matches!(n.kind, Kind::TextField(_)));
            let line = if typed {
                Rc::new(self.text.line(&text.shaped(), style, width))
            } else {
                self.lines.get(&mut self.text, text.shaped(), style, width)
            };
            let image = self.text.draw(&line, s, color.rgba());
            self.texts.insert(
                id,
                CachedText {
                    key,
                    image,
                    height: line.height(),
                    ascent: line.ascent(),
                    advance: line.width(),
                },
            );
        }
        let cached = &self.texts[&id];
        let top = slot.y as f32 + (slot.h as f32 - cached.height) / 2.0;
        let x = (slot.x as f32 * s).round() as i32;
        let y = (top * s).round() as i32 + self.slid;
        canvas.text(&cached.image, x, y);
        if style.underline {
            // One line (1 px at 1x, growing with the scale) 2 px under the baseline,
            // the width of the text as drawn.
            let thick = (s.round() as i32).max(1);
            let under = ((top + cached.ascent + 2.0) * s).round() as i32 + self.slid;
            let width = (cached.advance * s).round() as i32;
            canvas.fill(Rect::new(x, under, width.max(0), thick), color);
        }
    }

    /// The raster of `icon` at `px` device pixels (cached per widget and size).
    fn icon_raster(&mut self, id: NodeId, icon: &Icon, px: u32, s: f32) -> Option<Rc<IconRaster>> {
        self.icons
            .entry((id, px))
            .or_insert_with(|| icon.source.raster(px, s))
            .clone()
    }

    /// Draws `icon` centred in `slot` (logical).
    fn draw_icon(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        icon: &Icon,
        slot: Rect,
        color: Color,
    ) {
        self.draw_icon_at(canvas, id, icon, slot, color, 1.0);
    }

    /// A level bar (docs/design.md, "LEVEL BAR"): 12%, the accent to the level, cut
    /// straight; the glyph 20 at 10 (on the accent's text colour where the level covers
    /// it).
    fn draw_level_bar(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        sl: &crate::tree::Slider,
        glyph: Option<crate::tree::BarGlyph>,
        rect: Rect,
        off: bool,
    ) {
        use crate::tree::{COMPACT_BAR_RADIUS, LEVEL_BAR_GLYPH, LEVEL_BAR_INSET, LEVEL_BAR_RADIUS};
        let s = canvas.scale();
        let theme = self.drawn;
        let radius = if sl.compact {
            COMPACT_BAR_RADIUS
        } else {
            LEVEL_BAR_RADIUS
        }
        .min(rect.h as f32 / 2.0);
        canvas.fill_rounded(
            self.dev(rect, s),
            radius * s,
            match &sl.look {
                Some(look) => crate::theme::color(look.track),
                None => theme.overlay(Overlay::Strong),
            },
        );
        let last = i64::from(sl.stops.max(2) - 1);
        let level = match &sl.look {
            // The indicator: never narrower than its floor, even at 0.
            Some(look) => {
                let floor = look.floor.clamp(0, rect.w);
                floor + (i64::from(rect.w - floor) * i64::from(sl.value) / last) as i32
            }
            None => (i64::from(rect.w) * i64::from(sl.value) / last) as i32,
        };
        let muted = sl.look.is_some_and(|l| l.muted);
        if level > 0 && !off {
            let to = |w: i32| self.dev(Rect::new(rect.x, rect.y, w, rect.h), s);
            let part = sl.look.as_ref().map(|look| {
                (
                    to(level.max((radius * 2.0) as i32).min(rect.w)),
                    crate::theme::color(if look.muted {
                        look.muted_fill
                    } else {
                        theme.tokens.accent
                    }),
                )
            });
            if let Some((at, ink)) = part {
                canvas.fill_rounded(at, radius * s, ink);
            } else {
                let before = canvas.narrow_clip(to(level));
                canvas.fill_rounded(to(rect.w), radius * s, theme.accent());
                canvas.restore_clip(before);
            }
        }
        if !off {
            self.draw_light(canvas, id, self.dev(rect, s), radius * s);
        }
        let Some(glyph) = glyph else {
            return;
        };
        let covered = !off && !muted && level >= LEVEL_BAR_INSET + LEVEL_BAR_GLYPH;
        let colour = theme.text(if off {
            TextLevel::Secondary
        } else if covered {
            TextLevel::OnAccent
        } else {
            TextLevel::Primary
        });
        let icon = Icon {
            source: glyph.0,
            size: LEVEL_BAR_GLYPH,
            level: None,
            name: None,
        };
        let slot = Rect::new(
            rect.x + LEVEL_BAR_INSET,
            rect.y + (rect.h - LEVEL_BAR_GLYPH) / 2,
            LEVEL_BAR_GLYPH,
            LEVEL_BAR_GLYPH,
        );
        // The glyph's raster is cached under the bar's own node.
        self.draw_icon(canvas, id, &icon, slot, colour);
    }

    /// `draw_icon` at `opacity` (0 to 1).
    fn draw_icon_at(
        &mut self,
        canvas: &mut Canvas,
        id: NodeId,
        icon: &Icon,
        slot: Rect,
        color: Color,
        opacity: f32,
    ) {
        let color = color.with_alpha(f32::from(color.a) / 255.0 * opacity.clamp(0.0, 1.0));
        let s = canvas.scale();
        let px = ((icon.size as f32 * s).round() as u32).max(1);
        let d = self.dev(slot, s);
        let raster = self
            .icons
            .entry((id, px))
            .or_insert_with(|| icon.source.raster(px, s));
        let x = d.x + (d.w - px as i32) / 2;
        let y = d.y + (d.h - px as i32) / 2;
        match raster.as_deref() {
            Some(IconRaster::Mask(alpha)) => canvas.mask(alpha, px, x, y, color),
            Some(IconRaster::Color(rgba)) => canvas.image_at(rgba, px, x, y, opacity),
            None => {}
        }
    }
}

/// A slider's knob as every window and panel shows it: with a faint line just outside it
/// and a small shadow, so it stands out on a white page too.
fn raised_knob(canvas: &mut Canvas, knob: Rect, ink: Color) {
    use crate::theme::color;
    let s = canvas.scale();
    let r = knob.w as f32 / 2.0;
    let shadow = ShadowMask::new(knob, r, s.round() as i32, 3.0 * s);
    canvas.shadow(&shadow, knob, r, color(sash_theme::KNOB_SHADOW));
    knob_line(canvas, knob, color(sash_theme::KNOB_LINE));
    canvas.fill_rounded(knob, r, ink);
}

/// The line one logical pixel wide just outside a slider's round knob.
fn knob_line(canvas: &mut Canvas, knob: Rect, ink: crate::canvas::Color) {
    let hair = (canvas.scale().round() as i32).max(1);
    let around = Rect::new(
        knob.x - hair,
        knob.y - hair,
        knob.w + 2 * hair,
        knob.h + 2 * hair,
    );
    canvas.ring(around, knob.w as f32 / 2.0 + hair as f32, hair, ink);
}

fn measure(text: &mut TextStack, lines: &mut Lines, node: &Node) -> (i32, i32) {
    let (label, style) = match &node.kind {
        Kind::Label(l) => (&l.text, l.style),
        Kind::Button(Button { label: Some(l), .. }) => (l, TextStyle::SMALL),
        _ => return (0, 0),
    };
    let shaped = match (&node.kind, label) {
        // Every figure as wide as DM Sans's widest, the 0.
        (Kind::Label(crate::tree::Label { steady: true, .. }), Text::Own(t)) => {
            sash_text::ClientText::from(t.replace(|c: char| c.is_ascii_digit(), "0").as_str())
        }
        _ => label.shaped(),
    };
    let line = lines.get(text, shaped, style.text(), None);
    (line.width().ceil() as i32, line.height().ceil() as i32)
}

impl View for Ui {
    fn draw(&mut self, canvas: &mut Canvas) {
        Ui::draw(self, canvas);
    }

    fn configure(&mut self, size: (u32, u32)) {
        let w = (size.0 as f32 / self.scale).floor() as i32;
        let h = (size.1 as f32 / self.scale).floor() as i32;
        self.resize(w, h);
        // The panel draws everything after a configure itself.
        self.damage.clear();
    }

    fn input(&mut self, input: Input, now: Duration) -> Damage {
        match input {
            Input::Key(key) => self.key(key, now),
            Input::Pointer(p) => self.pointer(p, now),
            Input::Text(text) => self.type_text(&text, now),
            Input::Modifiers(m) => self.shift = m.shift,
            // Apps act on these themselves.
            Input::Shortcut(_) => {}
        }
        self.take_damage()
    }

    fn animating(&self) -> bool {
        Ui::animating(self)
    }

    fn frame(&mut self, now: Duration) -> Damage {
        self.advance(now);
        self.knobs_waiting.clear();
        self.fills_shown(false);
        self.take_damage()
    }
}

/// The text cache's second entry for a widget (a button's detail line): its id's bit
/// pattern turned, never the id of a widget in the tree.
fn detail_slot(id: NodeId) -> NodeId {
    NodeId(!id.0)
}

/// A switch taken away before its page was drawn again: its name, its place, its knob.
struct GoneKnob {
    name: Text,
    rect: Rect,
    at: Tween<f32>,
    /// No frame has shown its last turn yet.
    waiting: bool,
}

/// Drawing waiting for the end of a widget's subtree: a container's outline (drawn
/// above its children), or a faded widget's copy of what was under it.
enum Open {
    /// A container's outline (device rectangle, radius, width, colour, its clip).
    Outline(NodeId, Rect, f32, i32, Color, Option<Rect>),
    Group(NodeId, Rect, Vec<u8>, f32),
    /// A scroll container's bar, above its content (device rectangle, radius).
    Bar(NodeId, Rect, f32, Color, Rect),
}

impl Open {
    fn owner(&self) -> NodeId {
        match self {
            Open::Outline(id, ..) | Open::Group(id, ..) | Open::Bar(id, ..) => *id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::Tone;
    use crate::{
        Modifiers,
        tree::{Paint, Size},
    };

    /// A page: a column of rows, each a label and a button (made-up text).
    fn page(ui: &mut Ui, rows: usize) -> Vec<NodeId> {
        let column = ui.add(ui.root(), Node::column());
        let mut buttons = Vec::new();
        for i in 0..rows {
            let row = ui.add(column, Node::row());
            ui.add(row, Node::label(format!("Row {i}")));
            buttons.push(controls::add_button(
                ui,
                row,
                format!("Act {i}"),
                Tone::Plain,
                None,
            ));
        }
        buttons
    }

    fn sized() -> Ui {
        let mut ui = Ui::new(Node::column().named("Test"), Theme::dark(), Surface::Page);
        ui.resize(800, 4000);
        ui
    }

    /// The page built again between a press and its release (an answer came, a second
    /// passed) loses no click, and clicks nothing else that came under the pointer.
    #[test]
    fn a_page_built_again_under_a_press_keeps_the_click() {
        let mut ui = sized();
        let root = ui.root();
        let (x, y) = (5.0, 5.0);
        let build = |ui: &mut Ui, name: &'static str| {
            for old in ui.tree().get(root).unwrap().children().to_vec() {
                ui.remove(old);
            }
            controls::add_button(ui, root, name, Tone::Plain, None)
        };
        let mut clicked = |then: &'static str, leaves: bool| {
            build(&mut ui, "Menu");
            ui.pointer(Pointer::Press { x, y }, Duration::ZERO);
            let new = build(&mut ui, then);
            if leaves {
                ui.pointer(Pointer::Leave, Duration::ZERO);
            }
            ui.pointer(Pointer::Release { x, y }, Duration::ZERO);
            let events = ui.take_events();
            let hit = events.contains(&UiEvent::Activated(new));
            // Nothing is left of it for a release with no press.
            ui.pointer(Pointer::Release { x, y }, Duration::ZERO);
            assert!(ui.take_events().is_empty());
            hit
        };
        assert!(clicked("Menu", false));
        assert!(!clicked("Quit", false), "another button came there");
        assert!(!clicked("Menu", true));
    }

    /// A password's buffer is made once and handed over whole; the field is empty after.
    #[test]
    fn a_password_leaves_its_field_whole() {
        let mut ui = Ui::new(Node::column(), Theme::dark(), Surface::Page);
        let root = ui.root();
        let field = ui.add(root, Node::text_field("Password", None).masked());
        ui.set_focus(Some(field));
        ui.type_text("m", Duration::ZERO);
        let at = ui.field_text(field).unwrap().as_ptr();
        for _ in 0..200 {
            ui.type_text("ø", Duration::ZERO);
        }
        assert_eq!(ui.field_text(field).unwrap().as_ptr(), at, "never moved");
        let text = ui.take_field_text(field);
        assert_eq!(text.as_ptr(), at, "handed over, not copied");
        assert_eq!(text.chars().count(), 201);
        assert_eq!(ui.field_text(field), Some(""));
    }

    /// What is beside a time that counts stays where it is, whatever its figures.
    #[test]
    fn a_steady_label_keeps_its_width() {
        let mut ui = sized();
        let row = ui.add(ui.root(), Node::row());
        let time = ui.add(row, Node::label("1:00").steady());
        let next = ui.add(row, Node::label("next"));
        let at = |ui: &Ui| ui.tree().get(next).unwrap().rect().x;
        let first = at(&ui);
        for t in ["1:11", "4:17", "8:08"] {
            ui.set_text(time, t);
            assert_eq!(at(&ui), first, "{t}");
        }
        for figure in '0'..='9' {
            let width =
                |ui: &mut Ui, t: String| ui.text_width(&t.as_str().into(), TextStyle::SMALL);
            assert!(width(&mut ui, figure.to_string()) <= width(&mut ui, "0".to_owned()));
        }
        ui.set_text(time, "10:00");
        assert!(at(&ui) > first, "a longer time takes more");
    }

    /// A group in a group is one item of the outer one: Up and Down leave a row of
    /// choices, Left and Right stay in it.
    #[test]
    fn arrows_leave_a_group_inside_a_group_across_its_axis() {
        let mut ui = Ui::new(
            Node::column().group().named("Menu"),
            Theme::dark(),
            Surface::Page,
        );
        let root = ui.root();
        let row = ui.add(root, Node::row().group());
        let choices = ["Left", "Bottom", "Right"]
            .map(|n| controls::add_button(&mut ui, row, n, Tone::Plain, None));
        let last = controls::add_button(&mut ui, root, "Last", Tone::Plain, None);
        ui.resize(400, 200);
        ui.set_focus(Some(choices[1]));
        for (key, want) in [
            (Key::Right, choices[2]),
            (Key::Right, choices[2]),
            (Key::Down, last),
            (Key::Left, last),
            (Key::Up, choices[0]),
            (Key::Up, choices[0]),
            (Key::End, choices[2]),
        ] {
            ui.key(key, Duration::ZERO);
            assert_eq!(ui.focused(), Some(want), "{key:?}");
        }
    }

    /// A focused masked field is a password (sash-wm then keeps typed characters from
    /// the screen reader); a plain field or a button is not.
    #[test]
    fn a_focused_masked_field_is_a_password() {
        let mut ui = sized();
        let root = ui.root();
        let plain = ui.add(root, Node::text_field("Name", None));
        let secret = ui.add(root, Node::text_field("Password", None).masked());
        let button = controls::add_button(&mut ui, root, "Go", Tone::Plain, None);
        assert!(!ui.masked_field_focused(), "nothing focused");
        for (node, masked) in [(plain, false), (secret, true), (button, false)] {
            ui.set_focus(Some(node));
            assert_eq!(ui.masked_field_focused(), masked);
        }
    }

    /// A line slider moves by its step with the arrows and the wheel, by one with Shift.
    #[test]
    fn a_line_slider_steps_and_moves_by_one_with_shift() {
        let mut ui = sized();
        let root = ui.root();
        let slider = ui.add(
            root,
            Node::slider(40, 101)
                .line(crate::tree::LineLook::Normal)
                .step(5)
                .width(Size::Fixed(200))
                .height(Size::Fixed(44))
                .named("Volume"),
        );
        ui.set_focus(Some(slider));
        let shift = |on| {
            Input::Modifiers(Modifiers {
                shift: on,
                ..Modifiers::default()
            })
        };
        ui.key(Key::Right, Duration::ZERO);
        assert_eq!(ui.slider_value(slider), Some(45));
        View::input(&mut ui, shift(true), Duration::ZERO);
        ui.key(Key::Left, Duration::ZERO);
        assert_eq!(ui.slider_value(slider), Some(44));
        let r = ui.tree().get(slider).unwrap().rect();
        let (x, y) = (f64::from(r.x + 20), f64::from(r.y + 2));
        ui.pointer(Pointer::Motion { x, y }, Duration::ZERO);
        ui.pointer(Pointer::Scroll { dy: -55.0 }, Duration::ZERO);
        assert_eq!(ui.slider_value(slider), Some(45));
        View::input(&mut ui, shift(false), Duration::ZERO);
        ui.pointer(Pointer::Scroll { dy: -55.0 }, Duration::ZERO);
        assert_eq!(ui.slider_value(slider), Some(50));
        // Anywhere on the row's height drags it.
        ui.pointer(Pointer::Press { x, y }, Duration::ZERO);
        let x = f64::from(r.right());
        ui.pointer(Pointer::Motion { x, y }, Duration::ZERO);
        ui.pointer(Pointer::Release { x, y }, Duration::ZERO);
        assert_eq!(ui.slider_value(slider), Some(100));
    }

    /// A field whose box shows the focus has no ring of its own.
    #[test]
    fn a_field_with_its_own_focus_has_no_ring() {
        let mut ui = sized();
        let root = ui.root();
        let plain = ui.add(root, Node::text_field("A", None));
        let own = ui.add(root, Node::text_field("B", None).bare().own_focus());
        ui.set_focus(Some(plain));
        assert!(ui.drawn_ring().is_some());
        ui.set_focus(Some(own));
        assert_eq!(ui.drawn_ring(), None);
    }

    /// A page built in a batch is laid out once, not once per widget, and ends up
    /// exactly where it would without the batch.
    #[test]
    fn a_batch_lays_the_page_out_once_and_in_the_same_place() {
        let mut plain = sized();
        let before = plain.layouts;
        let plain_buttons = page(&mut plain, 100);
        assert_eq!(plain.layouts - before, 401);

        let mut batched = sized();
        let before = batched.layouts;
        batched.begin_batch();
        batched.begin_batch();
        let buttons = page(&mut batched, 100);
        batched.end_batch();
        assert_eq!(batched.layouts, before, "laid out inside a batch");
        batched.end_batch();
        assert_eq!(batched.layouts - before, 1);

        for (a, b) in plain_buttons.iter().zip(&buttons) {
            assert_eq!(
                plain.tree().get(*a).map(Node::rect),
                batched.tree().get(*b).map(Node::rect)
            );
        }
        // Clearing in a batch: once too.
        let before = batched.layouts;
        batched.begin_batch();
        for b in buttons {
            batched.remove(b);
        }
        batched.end_batch();
        assert_eq!(batched.layouts - before, 1);
        // An empty batch lays nothing out.
        batched.begin_batch();
        batched.end_batch();
        assert_eq!(batched.layouts - before, 1);
    }

    /// A page built again and again keeps the tree's size (removed widgets' slots
    /// are used again), and an id kept from an earlier build finds nothing, even once
    /// its slot holds a new widget.
    #[test]
    fn a_page_built_again_reuses_slots_and_old_ids_find_nothing() {
        let mut ui = sized();
        let column = ui.add(ui.root(), Node::column());
        let build = |ui: &mut Ui| {
            ui.begin_batch();
            for child in ui
                .tree()
                .get(column)
                .map(|c| c.children().to_vec())
                .unwrap()
            {
                ui.remove(child);
            }
            let mut ids = Vec::new();
            for i in 0..50 {
                let row = ui.add(column, Node::row());
                ids.push(controls::add_button(
                    ui,
                    row,
                    format!("Act {i}"),
                    Tone::Plain,
                    None,
                ));
            }
            ui.end_batch();
            ids
        };
        let first = build(&mut ui);
        let size = ui.tree().capacity();
        let mut last = Vec::new();
        for _ in 0..100 {
            last = build(&mut ui);
        }
        assert_eq!(ui.tree().capacity(), size, "the tree grew");
        assert!(first.iter().all(|id| ui.tree().get(*id).is_none()));
        assert!(last.iter().all(|id| ui.tree().get(*id).is_some()));
        // The slots were used again: an old id and a live one share a slot.
        assert!(
            first
                .iter()
                .any(|old| last.iter().any(|new| old.slot() == new.slot()))
        );
        // A kept id does nothing to the widget now in its slot.
        let before = ui.tree().get(last[0]).map(|n| n.rect());
        ui.remove(first[0]);
        ui.set_focus(Some(first[0]));
        assert_eq!(ui.focused(), None);
        assert_eq!(ui.tree().get(last[0]).map(|n| n.rect()), before);
    }

    /// Focus moved inside a batch: the ring glides from where it was to where the
    /// widget ends up once the batch is laid out (not to a place from before it).
    #[test]
    fn focus_moved_in_a_batch_glides_the_ring_to_the_final_place() {
        let mut ui = sized();
        let buttons = page(&mut ui, 3);
        ui.set_focus(Some(buttons[0]));
        let start = ui.ring_target().expect("the ring");
        ui.begin_batch();
        // Widgets added after focus moved, inside the batch.
        let column = ui
            .tree()
            .get(buttons[0])
            .and_then(Node::parent)
            .and_then(|r| ui.tree().get(r).and_then(Node::parent));
        let column = column.expect("column");
        let row = ui.add(column, Node::row());
        let late = controls::add_button(&mut ui, row, "Late", Tone::Plain, None);
        ui.set_focus(Some(late));
        for i in 0..5 {
            ui.add(column, Node::label(format!("Below {i}")));
        }
        ui.end_batch();
        let target = ui.ring_target().expect("the ring");
        assert_eq!(Some(target), ui.ring_rect(late));
        assert_ne!(target, start);
        // Gliding: drawn where it started, not jumped.
        assert_eq!(ui.drawn_ring(), Some(start));
    }

    /// Inside a glass window's opaque page a fill is the plain overlay: the light glass's
    /// white one does not show there. On the glass itself it stays the glass's.
    #[test]
    fn an_opaque_page_in_a_glass_window_has_the_plain_fills() {
        let light = Theme::light();
        let square = || {
            Node::stack()
                .width(Size::Fixed(20))
                .height(Size::Fixed(20))
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(0.0)
        };
        let mut ui = Ui::new(Node::row(), light, Surface::Chrome);
        ui.set_glass(true);
        let root = ui.root();
        let on_glass = ui.add(root, square());
        let page = ui.add(
            root,
            Node::stack()
                .fill(Paint::Surface(Surface::Page))
                .radius(0.0),
        );
        let on_page = ui.add(page, square());
        View::configure(&mut ui, (60, 20));
        let mut pixels = vec![0u8; 60 * 20 * 4];
        let mut canvas = Canvas::new(&mut pixels, 60, 20, Rect::new(0, 0, 60, 20)).unwrap();
        ui.draw(&mut canvas);
        let at = |id: NodeId| {
            let r = ui.tree().get(id).unwrap().rect();
            let i = (((r.y + 10) * 60 + r.x + 10) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        // #1B2126 at 8% over the page, #FFFFFF.
        let [r, g, b] = at(on_page);
        assert!(
            (236..=238).contains(&r) && (236..=239).contains(&g) && b < 240,
            "{r} {g} {b}"
        );
        assert_ne!(at(on_glass), at(on_page));
    }
}
