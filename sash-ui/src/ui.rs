// SPDX-License-Identifier: Apache-2.0

//! The widget host: a tree, its layout, focus, hover and press state, animations, and
//! drawing limited to damage. It is a [`View`], so a [`crate::Panel`] shows it.
//!
//! Logical state changes at once: a key or click moves focus, presses or activates
//! before anything is drawn, and the next input acts on the new state. Only the drawn
//! ring position and hover fills follow over [`crate::anim::ANIMATION`], on the time the
//! caller passes in. Every change marks just the widgets it touches.

use std::{collections::HashMap, rc::Rc, time::Duration};

use sash_text::{Image, TextStack};

use crate::{
    anim::Tween,
    canvas::{Canvas, Color, to_device},
    damage::Damage,
    focus,
    geometry::Rect,
    icon::IconRaster,
    input::{Input, Key, Pointer},
    layout::layout,
    panel::View,
    theme::{Overlay, Surface, TextLevel, Theme},
    tree::{
        BUTTON_PADDING, Button, ButtonStyle, CAPTION_HEIGHT, DOT, ICON_GAP, INDICATOR_GAP, Icon,
        Indicator, Issue, Kind, MAX_FIELD_CHARS, Node, NodeId, PILL, Semantics, Text, TextStyle,
        Tree,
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

/// The radius of a widget at `rect` (device pixels) at `scale`.
pub fn radius(rect: Rect, scale: f32) -> f32 {
    (rect.w.min(rect.h) as f32 * RADIUS_FACTOR).min(MAX_RADIUS * scale)
}

/// What happened, for the app to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Activated(NodeId),
    /// Escape with nothing open to close.
    Escape,
    /// A text field's text changed (by typing or Backspace).
    TextChanged(NodeId),
    /// The wheel turned (logical pixels, positive down).
    Scroll(i32),
}

struct CachedText {
    key: (u32, [u8; 4], i32),
    image: Image,
    height: f32,
}

pub struct Ui {
    tree: Tree,
    theme: Theme,
    background: Surface,
    /// A panel shape: the background is a rounded rectangle of this radius with a
    /// hairline edge, transparent outside (the dock, the launcher); None fills all.
    panel_radius: Option<f32>,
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
    ring: Tween<Rect>,
    ring_shown: bool,
    fades: HashMap<NodeId, Tween<f32>>,
    now: Duration,
    /// Device pixels.
    damage: Damage,
    events: Vec<UiEvent>,
    texts: HashMap<NodeId, CachedText>,
    icons: HashMap<(NodeId, u32), Option<Rc<IconRaster>>>,
}

impl Ui {
    pub fn new(root: Node, theme: Theme, background: Surface) -> Self {
        let ui = Self {
            tree: Tree::new(root),
            theme,
            background,
            panel_radius: None,
            scale: 1.0,
            size: (0, 0),
            text: TextStack::new(),
            focus: None,
            focus_visible: false,
            roving: HashMap::new(),
            hover: None,
            pressed: None,
            ring: Tween::at(Rect::default()),
            ring_shown: false,
            fades: HashMap::new(),
            now: Duration::ZERO,
            damage: Damage::default(),
            events: Vec::new(),
            texts: HashMap::new(),
            icons: HashMap::new(),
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

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Adds `node` as the last child of `parent`.
    pub fn add(&mut self, parent: NodeId, node: Node) -> NodeId {
        let id = self.tree.add(parent, node);
        self.check();
        self.relayout();
        id
    }

    /// Removes `id` and its subtree; focus moves on if it was inside.
    pub fn remove(&mut self, id: NodeId) {
        if id == self.root() {
            return;
        }
        let before = focus::focusables(&self.tree);
        let gone: Vec<NodeId> = self
            .tree
            .order()
            .into_iter()
            .filter(|&n| self.is_within(n, id))
            .collect();
        for &n in &gone {
            if let Some(rect) = self.tree.get(n).map(Node::rect) {
                self.mark(rect);
            }
            self.texts.remove(&n);
            self.fades.remove(&n);
            self.icons.retain(|&(i, _), _| i != n);
        }
        self.tree.remove(id);
        if self.hover.is_some_and(|h| gone.contains(&h)) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|p| gone.contains(&p)) {
            self.pressed = None;
        }
        self.keep_focus(&before);
        self.relayout();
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
                self.pressed = None;
            }
        }
        self.keep_focus(&before);
    }

    /// Changes the theme (the appearance and accent settings): everything is drawn
    /// again.
    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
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

    /// Changes a tile's indicator.
    pub fn set_indicator(&mut self, id: NodeId, indicator: crate::tree::Indicator) {
        let Some(node) = self.tree.get_mut(id) else {
            return;
        };
        let Kind::Button(b) = &mut node.kind else {
            return;
        };
        if b.indicator == indicator {
            return;
        }
        b.indicator = indicator;
        let r = node.rect;
        let m = crate::tree::INDICATOR_GAP + crate::tree::PILL.0;
        self.mark(Rect::new(r.x - m, r.y - m, r.w + 2 * m, r.h + 2 * m));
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
        self.check();
        self.relayout();
    }

    /// Device pixels per logical pixel (1, 1.5, 2, ...).
    pub fn set_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 && scale != self.scale {
            self.scale = scale;
            self.mark_all();
        }
    }

    /// The logical size of the surface.
    pub fn resize(&mut self, width: i32, height: i32) {
        if self.size != (width, height) {
            self.size = (width.max(0), height.max(0));
            self.relayout();
            self.mark_all();
        }
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focus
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

    pub fn issues(&self) -> Vec<Issue> {
        self.tree.issues()
    }

    /// The tree as an assistive technology sees it, in reading order.
    pub fn semantics(&self) -> Vec<Semantics<'_>> {
        self.tree
            .order()
            .into_iter()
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
                    actions: node.actions(),
                })
            })
            .collect()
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

    pub fn animating(&self) -> bool {
        (self.ring_shown && self.ring.running(self.now))
            || self.fades.values().any(|t| t.running(self.now))
    }

    /// Moves the clock to `now` and marks what the running animations change.
    pub fn advance(&mut self, now: Duration) {
        let then = self.now;
        if now <= then {
            return;
        }
        if self.ring_shown && self.ring.running(then) {
            self.mark(self.ring.value(then));
            self.mark(self.ring.value(now));
        }
        let fading: Vec<NodeId> = self
            .fades
            .iter()
            .filter(|(_, t)| t.running(then))
            .map(|(&id, _)| id)
            .collect();
        for id in fading {
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
        self.now = now;
        self.fades.retain(|_, t| t.running(now) || t.target() > 0.0);
    }

    pub fn key(&mut self, key: Key, now: Duration) {
        self.advance(now);
        match key {
            Key::Tab | Key::BackTab => {
                let to = focus::tab(&self.tree, self.focus, key == Key::BackTab, &self.roving);
                self.move_focus(to, true);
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
            // Editing keys act on a focused text field (the caret is always at the
            // end: Backspace removes the last character).
            Key::Backspace => {
                if let Some(id) = self.focused_field() {
                    self.edit_field(id, |text| {
                        text.pop();
                    });
                }
            }
            Key::Delete => {}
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
        let before = field.text.len();
        change(&mut field.text);
        if field.text.chars().count() > MAX_FIELD_CHARS {
            let end = field
                .text
                .char_indices()
                .nth(MAX_FIELD_CHARS)
                .map_or(field.text.len(), |(i, _)| i);
            field.text.truncate(end);
        }
        let changed = field.text.len() != before;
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
            self.edit_field(id, |t| t.push_str(text));
        }
    }

    /// What the user typed into a text field.
    pub fn field_text(&self, id: NodeId) -> Option<&str> {
        match self.tree.get(id).map(|n| &n.kind) {
            Some(Kind::TextField(f)) => Some(&f.text),
            _ => None,
        }
    }

    /// Empties a text field (the launcher on closing).
    pub fn clear_field(&mut self, id: NodeId) {
        self.edit_field(id, String::clear);
    }

    pub fn pointer(&mut self, event: Pointer, now: Duration) {
        self.advance(now);
        match event {
            Pointer::Motion { x, y } => {
                let hit = self.hit(x, y);
                self.set_hover(hit);
            }
            Pointer::Leave => {
                self.set_hover(None);
                self.set_pressed(None);
            }
            Pointer::Press { x, y } => {
                let hit = self.hit(x, y);
                self.set_hover(hit);
                if let Some(id) = hit {
                    self.set_pressed(Some(id));
                    // A click focuses without the ring.
                    self.move_focus(Some(id), false);
                }
            }
            Pointer::Scroll { dy } => self.events.push(UiEvent::Scroll(dy.round() as i32)),
            Pointer::Release { x, y } => {
                let hit = self.hit(x, y);
                if let Some(id) = self.pressed.filter(|&p| Some(p) == hit) {
                    self.events.push(UiEvent::Activated(id));
                }
                self.set_pressed(None);
                self.set_hover(hit);
            }
        }
    }

    /// The topmost enabled interactive widget at (x, y), logical pixels.
    pub fn hit(&self, x: f64, y: f64) -> Option<NodeId> {
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        self.tree.order().into_iter().rev().find(|&id| {
            self.tree.is_focusable(id) && self.tree.get(id).is_some_and(|n| n.rect.contains(x, y))
        })
    }

    fn check(&self) {
        let issues = self.tree.issues();
        debug_assert!(
            issues.is_empty(),
            "interactive widgets without an accessible name: {issues:?}"
        );
    }

    fn is_within(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut next = Some(node);
        while let Some(n) = next {
            if n == ancestor {
                return true;
            }
            next = self.tree.get(n).and_then(Node::parent);
        }
        false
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
        self.focus = to;
        self.focus_visible = visible;
        self.update_ring();
    }

    fn ring_rect(&self, id: NodeId) -> Option<Rect> {
        let r = self.tree.get(id)?.rect;
        let out = RING_GAP + RING_WIDTH;
        Some(Rect::new(
            r.x - out,
            r.y - out,
            r.w + 2 * out,
            r.h + 2 * out,
        ))
    }

    fn update_ring(&mut self) {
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
                    self.ring.retarget(t, self.now);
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
                .retarget(target, now);
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
        self.hover = to;
    }

    fn set_pressed(&mut self, to: Option<NodeId>) {
        if to == self.pressed {
            return;
        }
        for id in [self.pressed, to].into_iter().flatten() {
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
        self.pressed = to;
    }

    /// The size the content takes (logical pixels): what a panel sized to its content
    /// asks the compositor for (the dock).
    pub fn natural_size(&mut self) -> (i32, i32) {
        let text = &mut self.text;
        crate::layout::natural_size(&self.tree, &mut |_, node| measure(text, node))
    }

    fn relayout(&mut self) {
        let before: HashMap<NodeId, Rect> = self
            .tree
            .order()
            .into_iter()
            .filter_map(|id| Some((id, self.tree.get(id)?.rect)))
            .collect();
        let text = &mut self.text;
        layout(
            &mut self.tree,
            Rect::sized(self.size.0, self.size.1),
            &mut |_, node| measure(text, node),
        );
        for id in self.tree.order() {
            let Some(now) = self.tree.get(id).map(Node::rect) else {
                continue;
            };
            match before.get(&id) {
                Some(old) if *old == now => {}
                Some(&old) => {
                    self.mark(old);
                    self.mark(now);
                    self.texts.remove(&id);
                }
                None => self.mark(now),
            }
        }
        if self.ring_shown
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

    fn mark_all(&mut self) {
        self.damage = Damage::full(self.device_size());
    }

    /// Draws everything inside the canvas's clip, at the canvas's scale.
    pub fn draw(&mut self, canvas: &mut Canvas) {
        let s = canvas.scale();
        let clip = canvas.clip();
        match self.panel_radius {
            None => canvas.fill(clip, self.theme.surface_color(self.background)),
            Some(radius) => {
                let full = to_device(Rect::sized(self.size.0, self.size.1), s);
                let r = radius * s;
                canvas.fill_rounded(full, r, self.theme.surface_color(self.background));
                canvas.ring(full, r, (s.round() as i32).max(1), self.theme.hairline());
            }
        }
        let out = RING_GAP + RING_WIDTH + 1;
        let visible: Vec<(NodeId, Rect, Kind)> = self
            .tree
            .order()
            .into_iter()
            .filter_map(|id| {
                let node = self.tree.get(id)?;
                let r = node.rect;
                // A tile's indicator lies outside its rectangle (below or beside).
                let extra = match &node.kind {
                    Kind::Button(Button {
                        style: ButtonStyle::Tile { .. },
                        ..
                    }) => INDICATOR_GAP + PILL.0,
                    _ => 0,
                };
                let o = out + extra;
                let grown = Rect::new(r.x - o, r.y - o, r.w + 2 * o, r.h + 2 * o);
                if to_device(grown, s).intersect(&clip).is_empty() {
                    return None;
                }
                Some((id, r, node.kind.clone()))
            })
            .collect();
        for (id, rect, kind) in visible {
            let disabled = self.tree.is_disabled(id);
            match kind {
                Kind::Container(c) => {
                    if c.plate {
                        let d = to_device(rect, s);
                        canvas.fill_rounded(
                            d,
                            radius(d, s),
                            self.theme.surface_color(Surface::Raised),
                        );
                    }
                }
                Kind::TextField(f) => self.draw_field(canvas, id, &f, rect),
                Kind::Separator => {
                    canvas.fill(to_device(rect, s), self.theme.hairline());
                }
                Kind::Label(l) => {
                    let level = if disabled {
                        TextLevel::Secondary
                    } else {
                        l.level
                    };
                    let color = self.theme.text(level);
                    self.draw_text(canvas, id, &l.text, rect, color, l.style);
                }
                Kind::Icon(i) => {
                    let level = if disabled {
                        TextLevel::Secondary
                    } else {
                        TextLevel::Primary
                    };
                    let color = self.theme.text(level);
                    self.draw_icon(canvas, id, &i, rect, color);
                }
                Kind::Button(b) => self.draw_button(canvas, id, &b, rect, disabled),
            }
        }
        if self.ring_shown {
            let r = to_device(self.ring.value(self.now), s);
            let width = ((RING_WIDTH as f32 * s).round() as i32).max(1);
            let outset = ((RING_GAP + RING_WIDTH) as f32 * s).round();
            // Concentric with the widget's corners: its radius plus the outset.
            let o = outset as i32;
            let widget = Rect::new(r.x + o, r.y + o, r.w - 2 * o, r.h - 2 * o);
            let radius = radius(widget, s) + outset;
            canvas.ring(r, radius, width, self.theme.accent());
        }
    }

    fn draw_button(&mut self, canvas: &mut Canvas, id: NodeId, b: &Button, rect: Rect, off: bool) {
        let s = canvas.scale();
        let r = to_device(rect, s);
        let radius = radius(r, s);
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let inset = |r: Rect, d: i32| Rect::new(r.x + d, r.y + d, r.w - 2 * d, r.h - 2 * d);
        let hover = self.drawn_hover(id);
        let pressed = self.pressed == Some(id);
        let theme = self.theme;
        // A colour at `k` (0..1) of its own alpha: hover fades in and out.
        let faded = |c: crate::canvas::Color, k: f32| {
            c.with_alpha(f32::from(c.a) / 255.0 * k.clamp(0.0, 1.0))
        };
        if let ButtonStyle::Tile { caption } = b.style {
            self.draw_tile(canvas, id, b, rect, caption, off);
            return;
        }
        if b.style == ButtonStyle::Row {
            self.draw_row(canvas, id, b, rect, off);
            return;
        }
        let content = match b.style {
            ButtonStyle::Tile { .. } | ButtonStyle::Row => unreachable!("drawn above"),
            ButtonStyle::Flat => {
                if off {
                    // Disabled: the secondary token, and no hover or pressed shape.
                } else if pressed {
                    // Pressed: the 8% fill, a pixel smaller (a change of shape).
                    canvas.fill_rounded(inset(r, px(1)), radius, theme.overlay(Overlay::Pressed));
                } else if hover > 0.0 {
                    // Hover: the 5% fill and a hairline edge (never only a fill).
                    canvas.fill_rounded(r, radius, faded(theme.overlay(Overlay::Hover), hover));
                    canvas.ring(r, radius, px(1), faded(theme.hairline(), hover));
                }
                theme.text(if off {
                    TextLevel::Secondary
                } else {
                    TextLevel::Primary
                })
            }
            ButtonStyle::Accent if off => {
                // Disabled: the outline only, no fill (a state shape), secondary text.
                canvas.ring(r, radius, px(1), theme.accent());
                theme.text(TextLevel::Secondary)
            }
            ButtonStyle::Accent => {
                let body = if pressed { inset(r, px(1)) } else { r };
                canvas.fill_rounded(body, radius, theme.accent_fill());
                // The outline marks the shape (owner, after E2: interactive shapes get
                // an outline or a state shape, never only a fill). Hover widens it to
                // 2 px: a change of shape.
                let width = if hover > 0.5 && !pressed {
                    px(2)
                } else {
                    px(1)
                };
                canvas.ring(r, radius, width, theme.accent());
                theme.on_accent()
            }
        };
        let mut x = rect.x + BUTTON_PADDING;
        match (&b.icon, &b.label) {
            (Some(icon), None) => self.draw_icon(canvas, id, icon, rect, content),
            (icon, Some(label)) => {
                if let Some(icon) = icon {
                    let slot = Rect::new(x, rect.y, icon.size, rect.h);
                    self.draw_icon(canvas, id, icon, slot, content);
                    x += icon.size + ICON_GAP;
                }
                let right = rect.right() - BUTTON_PADDING;
                let slot = Rect::new(x, rect.y, (right - x).max(0), rect.h);
                self.draw_text(canvas, id, label, slot, content, TextStyle::SMALL);
            }
            (None, None) => {}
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
        let theme = self.theme;
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let hover = self.drawn_hover(id);
        let pressed = self.pressed == Some(id);
        let cell = to_device(rect, s);
        let cell_radius = radius(cell, s);
        if !off && pressed {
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
        if is_glyph {
            // A built-in glyph sits on the stand-in plate (docs/design.md, "Icons"):
            // the ink gradient, the inner edge, the top highlight, the glyph at about
            // 60% of the plate in white 96%.
            let plate = to_device(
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
        // Below the icon, or on the dock's outer edge (a pill turned upright).
        let (w, h) = match (b.indicator, b.indicator_side) {
            (Indicator::None, _) => return,
            (Indicator::Dot, _) => (DOT, DOT),
            (Indicator::Pill, crate::tree::IndicatorSide::Below) => PILL,
            (Indicator::Pill, _) => (PILL.1, PILL.0),
        };
        let icon_rect = Rect::new(
            rect.x + (rect.w - icon.size) / 2,
            rect.y,
            icon.size,
            icon.size,
        );
        let (x, y) = match b.indicator_side {
            crate::tree::IndicatorSide::Below => (
                icon_rect.x + (icon.size - w) / 2,
                icon_rect.bottom() + INDICATOR_GAP,
            ),
            crate::tree::IndicatorSide::Left => (
                icon_rect.x - INDICATOR_GAP - w,
                icon_rect.y + (icon.size - h) / 2,
            ),
            crate::tree::IndicatorSide::Right => (
                icon_rect.right() + INDICATOR_GAP,
                icon_rect.y + (icon.size - h) / 2,
            ),
        };
        let mark = to_device(Rect::new(x, y, w, h), s);
        let color = if b.indicator == Indicator::Pill {
            theme.accent()
        } else {
            theme.text(TextLevel::Secondary)
        };
        canvas.fill_rounded(mark, w.min(h) as f32 * s / 2.0, color);
    }

    /// A list row: hover and pressed as flat buttons; the icon (on the plate when it is
    /// a glyph), the label in 17 px, the detail under it in 13 px secondary.
    fn draw_row(&mut self, canvas: &mut Canvas, id: NodeId, b: &Button, rect: Rect, off: bool) {
        let s = canvas.scale();
        let theme = self.theme;
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let r = to_device(rect, s);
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
            let detail_id = NodeId(!id.0);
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
        let theme = self.theme;
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let r = to_device(rect, s);
        let rad = (13.0 * s).min(radius(r, s));
        canvas.fill_rounded(r, rad, theme.surface_color(Surface::Raised));
        canvas.ring(r, rad, px(1), theme.hairline());
        let mut x = rect.x + BUTTON_PADDING;
        if let Some(icon) = &f.icon {
            let slot = Rect::new(x, rect.y, icon.size, rect.h);
            self.draw_icon(canvas, id, icon, slot, theme.text(TextLevel::Secondary));
            x += icon.size + ICON_GAP + 5;
        }
        let slot = Rect::new(
            x,
            rect.y,
            (rect.right() - x - BUTTON_PADDING).max(0),
            rect.h,
        );
        if f.text.is_empty() {
            let placeholder = f.placeholder.clone();
            self.draw_text(
                canvas,
                id,
                &placeholder,
                slot,
                theme.text(TextLevel::Secondary),
                TextStyle::LARGE,
            );
        } else {
            // What the user typed is their own text (not a client's): shaped as such.
            let typed = Text::from(f.text.clone());
            self.draw_text(
                canvas,
                id,
                &typed,
                slot,
                theme.text(TextLevel::Primary),
                TextStyle::LARGE,
            );
            // The caret after the text.
            let width = self
                .text
                .line(
                    &typed.shaped(),
                    TextStyle::LARGE.text(),
                    Some(slot.w as f32),
                )
                .width()
                .ceil() as i32;
            if self.focus == Some(id) {
                let caret = to_device(
                    Rect::new(slot.x + width + 1, rect.y + 16, 2, rect.h - 32),
                    s,
                );
                canvas.fill(caret, theme.accent());
            }
        }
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
        let key = (s.to_bits(), color.rgba(), slot.w);
        if self.texts.get(&id).is_none_or(|c| c.key != key) {
            let line = self
                .text
                .line(&text.shaped(), style.text(), Some(slot.w as f32));
            let image = self.text.draw(&line, s, color.rgba());
            self.texts.insert(
                id,
                CachedText {
                    key,
                    image,
                    height: line.height(),
                },
            );
        }
        let cached = &self.texts[&id];
        let top = slot.y as f32 + (slot.h as f32 - cached.height) / 2.0;
        let x = (slot.x as f32 * s).round() as i32;
        let y = (top * s).round() as i32;
        canvas.text(&cached.image, x, y);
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
        let s = canvas.scale();
        let px = ((icon.size as f32 * s).round() as u32).max(1);
        let raster = self
            .icons
            .entry((id, px))
            .or_insert_with(|| icon.source.raster(px, s));
        let d = to_device(slot, s);
        let x = d.x + (d.w - px as i32) / 2;
        let y = d.y + (d.h - px as i32) / 2;
        match raster.as_deref() {
            Some(IconRaster::Mask(alpha)) => canvas.mask(alpha, px, x, y, color),
            Some(IconRaster::Color(rgba)) => canvas.image(rgba, px, x, y),
            None => {}
        }
    }
}

fn measure(text: &mut TextStack, node: &Node) -> (i32, i32) {
    let (label, style) = match &node.kind {
        Kind::Label(l) => (&l.text, l.style),
        Kind::Button(Button { label: Some(l), .. }) => (l, TextStyle::SMALL),
        _ => return (0, 0),
    };
    let line = text.line(&label.shaped(), style.text(), None);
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
        }
        self.take_damage()
    }

    fn animating(&self) -> bool {
        Ui::animating(self)
    }

    fn frame(&mut self, now: Duration) -> Damage {
        self.advance(now);
        self.take_damage()
    }
}
