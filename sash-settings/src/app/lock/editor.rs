// SPDX-License-Identifier: Apache-2.0

//! The widget editor (the owner's mockup 47): the whole screen on top, the band of the
//! three places below it zoomed, drawn by the lock screen's own code with the free cells
//! as plates. Over the band: a plus on every free spot (a press lists the widgets, then
//! their sizes; the widget lands on the spot), the widgets (a press selects one: a 2 px
//! accent ring, handles on the corners, the sides and the top, its size and a bin above
//! it). A selected widget is dragged to move it and its handles to resize it, snapped to
//! whole cells (`lock_presets::geometry::snap`) with the size named while dragging.
//!
//! Every mouse action has a key (CLAUDE.md, "UI"): Tab reaches every plus and widget;
//! Enter on a plus adds there; on a widget the arrows move it a cell (into the next
//! place at an edge), Shift and the arrows resize it (Right and Down grow, Left and Up
//! shrink), Delete or Backspace removes it, Escape lets go of the selection.

use sash_shell::lock_presets::{Kind, Place, Placed, Preset, Span, geometry};
use sash_ui::{
    Align, Input, Key, Node, NodeId, Paint, Pointer, Size, TextStyle, controls::MenuItem,
    icon::Symbol, theme::TextLevel,
};

use super::super::{
    CARD_RADIUS, FocusAfter, PageAction, Reaction, SettingsApp, Target, hairline, space,
};
use super::{Action, Shape};

/// The band view (mockup 47: 780 x 250 at 0.4455): the screen's px it shows, from
/// CROP_LEFT left of the band and CROP_TOP above it (PROPOSAL: the mockup's 60, and 34
/// above the upper row).
pub(super) const CROP: (i32, i32) = (1751, 561);
pub(super) const CROP_LEFT: i32 = 60;
pub(super) const CROP_TOP: i32 = 34;
/// The selection (mockup 47): a 2 px accent ring of radius 11; handles 10 round on the
/// corners, 6 x 20 on the sides and 20 x 6 on the top, white with a 1.5 px accent ring;
/// a press within HANDLE_HIT view px of one takes it (PROPOSAL).
const RING: f32 = 2.0;
const RING_RADIUS: f32 = 11.0;
const HANDLE: i32 = 10;
const HANDLE_BAR: (i32, i32) = (6, 20);
const HANDLE_RING: f32 = 1.5;
const HANDLE_HIT: f64 = 13.0;
/// The size label (mockup 47): 30 high, radius 9, the popover colour, padding 0 3 0 10,
/// the size 13/600, a divider, the bin 24 square of radius 6 on the danger at 20%; 6
/// above the ring (PROPOSAL; under it where the band has no room above).
const LABEL: i32 = 30;
const LABEL_RADIUS: f32 = 9.0;
const LABEL_GAP: i32 = 6;
const BIN: i32 = 24;
const BIN_RADIUS: f32 = 6.0;
const BIN_FILL: u8 = 20;
/// The plus on a free spot: 21 (the Add tile's glyph).
const PLUS: i32 = 21;
/// A press turns into a drag past this many view px (PROPOSAL).
const DRAG_START: f64 = 4.0;
/// The add menu: as wide as the slider row (291).
const ADD_MENU_WIDTH: i32 = 291;
/// The add menu (`SettingsApp::open`).
pub(super) const ADD_MENU: &str = "lock.widgets.add";

/// What a drag holds: the whole widget, or some of its edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Move,
    Edges {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    kind: Kind,
    grip: Grip,
    /// Where it started, in band px, and the widget as it was.
    from: (f64, f64),
    was: Placed,
    moved: bool,
    /// Where it would land now (place, column, row, size), when that is allowed.
    to: Option<(Place, u8, u8, Span)>,
}

/// The editor's state.
#[derive(Default)]
pub(in super::super) struct BandState {
    /// The selected widget (one of a kind in a preset).
    chosen: Option<Kind>,
    /// The spot whose plus opened the add menu, and the kind picked there.
    adding: Option<(Place, u8, u8, Option<Kind>)>,
    drag: Option<Drag>,
    /// Shift is held (Shift and the arrows resize).
    shift: bool,
    /// The band's node, and the plus nodes with their spots.
    node: Option<NodeId>,
}

impl BandState {
    /// Forgets the nodes of the last build.
    pub(super) fn reset_nodes(&mut self) {
        self.node = None;
    }

    /// Forgets the selection, the add menu and a drag (the editor closed).
    pub(super) fn clear(&mut self) {
        self.chosen = None;
        self.adding = None;
        self.drag = None;
    }
}

fn act(a: Action) -> Target {
    Target::Act(PageAction::Lock(a))
}

/// A widget's rectangle in the band: where a drag would put it, else its own.
fn band_rect(w: &Placed, drag: Option<&Drag>) -> geometry::Rect {
    match drag.filter(|d| d.kind == w.kind).and_then(|d| d.to) {
        Some((place, col, row, span)) => geometry::area(place, col, row, span),
        None => geometry::widget(w),
    }
}

/// "1 row, 2 cells wide" for a size.
fn size_detail(span: Span) -> String {
    let rows = if span.rows == 1 {
        "1 row".to_owned()
    } else {
        format!("{} rows", span.rows)
    };
    let cols = if span.cols == 1 {
        "1 cell wide".to_owned()
    } else {
        format!("{} cells wide", span.cols)
    };
    format!("{rows}, {cols}")
}

fn kind_detail(kind: Kind) -> &'static str {
    match kind {
        Kind::Music => "What is playing, with controls",
        Kind::Calendar => "Today and this month",
        Kind::WorldClock => "The time somewhere else",
    }
}

fn kind_symbol(kind: Kind) -> Symbol {
    match kind {
        Kind::Music => Symbol::Play,
        Kind::Calendar => Symbol::Calendar,
        Kind::WorldClock => Symbol::Clock,
    }
}

/// The spots a plus shows on: a side place's free cells one by one, the centre whole.
fn spots(preset: &Preset) -> Vec<(Place, u8, u8, Span)> {
    let mut out = Vec::new();
    for place in Place::ALL {
        if place == Place::Centre {
            if preset.is_free(place, 0, 0) && preset.is_free(place, 1, 0) {
                out.push((place, 0, 0, Span::new(2, 1)));
            }
            continue;
        }
        for (c, r) in preset.free_cells(place) {
            out.push((place, c, r, Span::new(1, 1)));
        }
    }
    out
}

/// The kinds that can be added on a spot (one of a kind, a size that fits there).
fn addable(preset: &Preset, place: Place, col: u8, row: u8) -> Vec<Kind> {
    let layout = preset.layout();
    Kind::ALL
        .into_iter()
        .filter(|&k| !layout.iter().any(|w| w.kind == k))
        .filter(|&k| !preset.sizes_at(k, place, col, row).is_empty())
        .collect()
}

/// The places beside `place` towards `dx` (-1 left, 1 right), nearest first.
fn beside(place: Place, dx: i8) -> Vec<Place> {
    let at = Place::ALL.iter().position(|&p| p == place).unwrap_or(0) as i8;
    let mut out = Vec::new();
    let mut i = at + dx;
    while (0..3).contains(&i) {
        out.push(Place::ALL[i as usize]);
        i += dx;
    }
    out
}

impl SettingsApp {
    /// The editor: Back, the screen, the band with its labels, a line on how it works,
    /// then Start over (and the world clock's cities when it is placed).
    pub(super) fn widget_editor(&mut self, column: NodeId, slot: usize) {
        let preset = self.presets()[slot - 1]
            .clone()
            .unwrap_or_else(Preset::empty);
        let layout = preset.layout();
        // A widget that went (another view removed it) is no longer selected.
        if let Some(k) = self.lock.band.chosen
            && !layout.iter().any(|w| w.kind == k)
        {
            self.lock.band.chosen = None;
        }
        self.sub_header(column, Target::LockCustomize(None), "Widgets");
        self.ui.add(column, space(21));
        self.screen_preview(column, &preset);
        self.ui.add(column, space(21));
        self.band_view(column, &preset);
        self.place_labels(column);
        self.ui.add(column, space(13));
        for line in [
            "Click the plus on a free spot to add a widget there. Click a widget to select it:",
            "drag it to move it, drag an edge or a corner to resize it, or use the bin to remove it.",
            "With the keyboard: Enter on a plus adds; on a widget the arrows move it, Shift and the",
            "arrows resize it, Delete removes it.",
        ] {
            self.ui.add(
                column,
                Node::label(line)
                    .level(TextLevel::Secondary)
                    .width(Size::Flex(1)),
            );
        }
        self.ui.add(column, space(21));
        let group = self.group(column);
        if layout.iter().any(|w| w.kind == Kind::WorldClock) {
            let n = if preset.cities.is_empty() {
                sash_shell::lock_presets::DEFAULT_CITIES.len()
            } else {
                preset.cities.len()
            };
            self.sub_row(
                group,
                "World clock cities",
                Some("The world clock shows the first ones, one a cell"),
                Some(format!("{n} {}", if n == 1 { "city" } else { "cities" }).into()),
                act(Action::Cities(true)),
            );
            self.ui.add(group, hairline());
        }
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Start over", Some("Back to Music only"));
        let reset = self.ui.add(row, Node::button("Reset").named("Start over"));
        self.targets.push((reset, act(Action::StartOver)));
    }

    /// The band (mockup 47) and what sits on it.
    fn band_view(&mut self, column: NodeId, preset: &Preset) {
        let width = self.content_width;
        let k = width as f32 / CROP.0 as f32;
        let height = (CROP.1 as f32 * k).round() as i32;
        let picture = self.preview(preset, Shape::Band);
        let band = self.ui.add(
            column,
            Node::stack()
                .width(Size::Fixed(width))
                .height(Size::Fixed(height))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0)
                .picture(picture)
                .align(Align::Start)
                .named("Widget places"),
        );
        self.lock.band.node = Some(band);
        // Band px to the view's: each edge on its own, so neighbours keep their gaps.
        let to = |x: i32, origin: i32| ((x + origin) as f32 * k).round() as i32;
        let view = |r: geometry::Rect| {
            let (x0, y0) = (to(r.0, CROP_LEFT), to(r.1, CROP_TOP));
            let (x1, y1) = (to(r.0 + r.2, CROP_LEFT), to(r.1 + r.3, CROP_TOP));
            (x0, y0, x1 - x0, y1 - y0)
        };
        let layout = preset.layout();
        let drag = self.lock.band.drag;
        let adding = self
            .lock
            .band
            .adding
            .filter(|_| self.open == Some(ADD_MENU));
        // The pluses.
        let mut menu_anchor = None;
        for (place, col, row, span) in spots(preset) {
            if addable(preset, place, col, row).is_empty() {
                continue;
            }
            let (x, y, w, h) = view(geometry::area(place, col, row, span));
            let open = adding.is_some_and(|(p, c, r, _)| (p, c, r) == (place, col, row));
            let name = if place == Place::Centre {
                "Add a widget in the centre".to_owned()
            } else {
                format!(
                    "Add a widget on the {}, row {}, column {}",
                    place.label().to_lowercase(),
                    row + 1,
                    col + 1
                )
            };
            let mut node = Node::column()
                .at(x, y)
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .align(Align::Center)
                .radius(RING_RADIUS)
                .pressable(name)
                .checked(open);
            if open {
                node = node.ring(Paint::Accent, RING);
            }
            let id = self.ui.add(band, node);
            self.ui.add(id, Node::spacer());
            self.ui.add(
                id,
                Node::icon(self.symbol(Symbol::Plus))
                    .icon_size(PLUS)
                    .level(TextLevel::Fixed(sash_theme::LOCK_STATUS)),
            );
            self.ui.add(id, Node::spacer());
            self.targets.push((id, act(Action::AddAt(place, col, row))));
            // Escape or a press outside the menu gives the keyboard back to this plus
            // (the spot stays known after the menu closed).
            if self
                .lock
                .band
                .adding
                .is_some_and(|(p, c, r, _)| (p, c, r) == (place, col, row))
            {
                self.targets.push((id, Target::Open(ADD_MENU)));
            }
            if open {
                menu_anchor = Some(id);
            }
        }
        // The widgets (transparent: the picture draws them).
        let chosen = self.lock.band.chosen;
        let mut selected_rect = None;
        for w in &layout {
            let r = band_rect(w, drag.as_ref());
            let (x, y, vw, vh) = view(r);
            let selected = chosen == Some(w.kind);
            let name = format!(
                "{}, {}, {}",
                w.kind.label(),
                w.span().label(),
                w.place.label().to_lowercase()
            );
            let mut node = Node::column()
                .at(x, y)
                .width(Size::Fixed(vw))
                .height(Size::Fixed(vh))
                .radius(RING_RADIUS)
                .pressable(name)
                .checked(selected);
            if selected {
                node = node.ring(Paint::Accent, RING);
                selected_rect = Some(((x, y, vw, vh), *w));
            }
            let id = self.ui.add(band, node);
            self.targets.push((id, act(Action::Widget(w.kind))));
        }
        if let Some(((x, y, w, h), placed)) = selected_rect {
            self.handles(band, (x, y, w, h));
            let span = drag
                .filter(|d| d.kind == placed.kind)
                .and_then(|d| d.to)
                .map_or(placed.span(), |t| t.3);
            let resizing = drag.is_some_and(|d| d.moved && d.grip != Grip::Move);
            self.size_label(band, (x, y, w, h), height, &placed, span, resizing);
        }
        if let (Some(anchor), Some((place, col, row, kind))) = (menu_anchor, adding) {
            self.add_menu(anchor, preset, place, col, row, kind);
        }
    }

    /// The handles of the selected widget (view px): the corners, the sides, the top.
    fn handles(&mut self, band: NodeId, (x, y, w, h): (i32, i32, i32, i32)) {
        let dot = |cx: i32, cy: i32, (hw, hh): (i32, i32)| {
            Node::row()
                .at(cx - hw / 2, cy - hh / 2)
                .width(Size::Fixed(hw))
                .height(Size::Fixed(hh))
                .radius(hw.min(hh) as f32 / 2.0)
                .fill(Paint::Token(sash_theme::KNOB))
                .ring(Paint::Accent, HANDLE_RING)
        };
        let corner = (HANDLE, HANDLE);
        let side = HANDLE_BAR;
        let top = (HANDLE_BAR.1, HANDLE_BAR.0);
        for node in [
            dot(x, y, corner),
            dot(x + w, y, corner),
            dot(x, y + h, corner),
            dot(x + w, y + h, corner),
            dot(x, y + h / 2, side),
            dot(x + w, y + h / 2, side),
            dot(x + w / 2, y, top),
        ] {
            self.ui.add(band, node);
        }
    }

    /// The size above the selected widget, and its bin (not while resizing: then the
    /// size on the accent, as the mockup's resizing state).
    #[allow(clippy::too_many_arguments)]
    fn size_label(
        &mut self,
        band: NodeId,
        (x, y, w, h): (i32, i32, i32, i32),
        band_height: i32,
        placed: &Placed,
        span: Span,
        resizing: bool,
    ) {
        let width = if resizing { 44 } else { 78 };
        let above = y - LABEL_GAP - LABEL;
        let ly = if above >= LABEL_GAP {
            above
        } else {
            (y + h + LABEL_GAP).min(band_height - LABEL - LABEL_GAP)
        };
        let lx = (x + w - width).max(LABEL_GAP);
        let mut node = Node::row()
            .at(lx, ly)
            .width(Size::Fixed(width))
            .height(Size::Fixed(LABEL))
            .radius(LABEL_RADIUS)
            .spacing(3)
            .padding(super::super::insets(0, 3, 0, 10))
            .align(Align::Center);
        node = if resizing {
            node.fill(Paint::Accent)
        } else {
            node.fill(Paint::Popover).ring(Paint::Hairline, 1.0)
        };
        let label = self.ui.add(band, node);
        self.ui.add(
            label,
            Node::label(span.label())
                .text_style(TextStyle::HEADER)
                .level(if resizing {
                    TextLevel::OnAccent
                } else {
                    TextLevel::Primary
                })
                .width(Size::Flex(1)),
        );
        if resizing {
            return;
        }
        self.ui.add(
            label,
            Node::row()
                .width(Size::Fixed(1))
                .height(Size::Fixed(15))
                .fill(Paint::Hairline),
        );
        let bin = self.ui.add(
            label,
            Node::stack()
                .width(Size::Fixed(BIN))
                .height(Size::Fixed(BIN))
                .align(Align::Center)
                .radius(BIN_RADIUS)
                .fill(Paint::DangerAt(BIN_FILL))
                .pressable(format!("Remove {}", placed.kind.label())),
        );
        self.ui.add(
            bin,
            Node::icon(self.symbol(Symbol::Trash))
                .icon_size(super::super::GLYPH)
                .level(TextLevel::Danger),
        );
        self.targets.push((bin, act(Action::Remove(placed.kind))));
    }

    /// "Add a widget" (every kind that fits the spot), then "Pick a size".
    fn add_menu(
        &mut self,
        anchor: NodeId,
        preset: &Preset,
        place: Place,
        col: u8,
        row: u8,
        kind: Option<Kind>,
    ) {
        let (name, items, targets): (&'static str, Vec<MenuItem>, Vec<Target>) = match kind {
            None => {
                let (items, targets) = addable(preset, place, col, row)
                    .into_iter()
                    .map(|k| {
                        (
                            MenuItem::new(k.label())
                                .detail(kind_detail(k))
                                .icon(self.symbol(kind_symbol(k))),
                            act(Action::AddKind(Some(k))),
                        )
                    })
                    .unzip();
                ("Add a widget", items, targets)
            }
            Some(k) => {
                let (mut items, mut targets): (Vec<MenuItem>, Vec<Target>) = preset
                    .sizes_at(k, place, col, row)
                    .into_iter()
                    .map(|s| {
                        (
                            MenuItem::new(s.label()).detail(size_detail(s)),
                            act(Action::AddSize(s)),
                        )
                    })
                    .unzip();
                items.push(
                    MenuItem::new("Back to the widgets")
                        .icon(self.symbol(Symbol::ChevronLeft))
                        .leaves(),
                );
                targets.push(act(Action::AddKind(None)));
                ("Pick a size", items, targets)
            }
        };
        self.pend_menu(ADD_MENU, anchor, name, items, targets, ADD_MENU_WIDTH);
    }

    /// The three places' names under the band (13 muted, 8 below it).
    fn place_labels(&mut self, column: NodeId) {
        let k = self.content_width as f32 / CROP.0 as f32;
        let to = |x: i32| ((x + CROP_LEFT) as f32 * k).round() as i32;
        let labels = self.ui.add(
            column,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(28))
                .align(Align::Start),
        );
        for (place, text) in [
            (Place::Left, "Left, 6 spots"),
            (Place::Centre, "Centre, one wide widget"),
            (Place::Right, "Right, 6 spots"),
        ] {
            let (x, _, w, _) = geometry::place(place);
            let (x0, x1) = (to(x), to(x + w));
            let holder = self.ui.add(
                labels,
                Node::row()
                    .at(x0, 8)
                    .width(Size::Fixed(x1 - x0))
                    .height(Size::Fixed(20))
                    .align(Align::Center),
            );
            self.ui.add(holder, Node::spacer());
            self.ui
                .add(holder, Node::label(text).level(TextLevel::Muted));
            self.ui.add(holder, Node::spacer());
        }
    }

    /// The editor's actions.
    pub(super) fn editor_act(&mut self, action: Action, out: &mut Reaction) -> bool {
        match action {
            Action::Widget(kind) => {
                self.lock.band.chosen = Some(kind);
                self.focus_after = Some(FocusAfter::Target(act(Action::Widget(kind))));
            }
            Action::AddAt(place, col, row) => {
                self.lock.band.adding = Some((place, col, row, None));
                self.lock.band.chosen = None;
                self.open = Some(ADD_MENU);
            }
            Action::AddKind(kind) => {
                if let Some(a) = &mut self.lock.band.adding {
                    a.3 = kind;
                }
                self.menu.first = 0;
            }
            Action::AddSize(span) => {
                self.open = None;
                let Some((place, col, row, Some(kind))) = self.lock.band.adding.take() else {
                    return true;
                };
                if self.edit_preset(out, |p| p.add_at(kind, place, col, row, span).is_ok()) {
                    self.lock.band.chosen = Some(kind);
                    self.focus_after = Some(FocusAfter::Target(act(Action::Widget(kind))));
                }
            }
            Action::Remove(kind) => self.remove_widget(kind, out),
            Action::StartOver => {
                self.lock.band.clear();
                self.edit_preset(out, |p| {
                    p.reset();
                    true
                });
            }
            _ => return false,
        }
        true
    }

    /// Removes the widget of `kind`; the keyboard goes to the plus on its spot.
    fn remove_widget(&mut self, kind: Kind, out: &mut Reaction) {
        let (_, preset) = self.edited();
        let layout = preset.layout();
        let Some(i) = layout.iter().position(|w| w.kind == kind) else {
            return;
        };
        let w = layout[i];
        if self.edit_preset(out, |p| p.remove_at(i).is_ok()) {
            self.lock.band.chosen = None;
            let (col, row) = if w.place == Place::Centre {
                (0, 0)
            } else {
                (w.col, w.row)
            };
            self.focus_after = Some(FocusAfter::Target(act(Action::AddAt(w.place, col, row))));
        }
    }

    /// Moves the widget of `kind` a cell towards (`dx`, `dy`): within its place, else
    /// into the next place that takes it.
    fn move_by(&mut self, kind: Kind, dx: i8, dy: i8, out: &mut Reaction) -> bool {
        let (_, preset) = self.edited();
        let layout = preset.layout();
        let Some(i) = layout.iter().position(|w| w.kind == kind) else {
            return false;
        };
        let w = layout[i];
        let (cols, rows) = w.place.grid();
        let mut tries: Vec<(Place, u8, u8)> = Vec::new();
        let (c, r) = (
            i16::from(w.col) + i16::from(dx),
            i16::from(w.row) + i16::from(dy),
        );
        if (0..i16::from(cols)).contains(&c) && (0..i16::from(rows)).contains(&r) {
            tries.push((w.place, c as u8, r as u8));
        }
        if dx != 0 {
            for place in beside(w.place, dx) {
                let (pc, pr) = place.grid();
                // The lower row lines up across the places.
                let row = if w.place == Place::Centre {
                    pr.saturating_sub(w.rows)
                } else if place == Place::Centre {
                    0
                } else {
                    w.row
                };
                let col = if dx > 0 { 0 } else { pc.saturating_sub(w.cols) };
                tries.push((place, col, row));
            }
        }
        for (place, col, row) in tries {
            let mut p = preset.clone();
            if p.move_to(i, place, col, row).is_ok() {
                return self.edit_preset(out, |x| {
                    *x = p;
                    true
                });
            }
        }
        false
    }

    /// Resizes the widget of `kind` a cell: Right and Down grow (towards the left or up
    /// when there is no room), Left and Up shrink.
    fn resize_by(&mut self, kind: Kind, dx: i8, dy: i8, out: &mut Reaction) -> bool {
        let (_, preset) = self.edited();
        let layout = preset.layout();
        let Some(i) = layout.iter().position(|w| w.kind == kind) else {
            return false;
        };
        let w = layout[i];
        let cols = i16::from(w.cols) + i16::from(dx);
        let rows = i16::from(w.rows) + i16::from(dy);
        if cols < 1 || rows < 1 {
            return false;
        }
        let span = Span::new(cols as u8, rows as u8);
        let mut tries = vec![(w.col, w.row)];
        if dx > 0 && w.col > 0 {
            tries.push((w.col - 1, w.row));
        }
        if dy > 0 && w.row > 0 {
            tries.push((w.col, w.row - 1));
        }
        for (col, row) in tries {
            let mut p = preset.clone();
            if p.resize_to(i, col, row, span).is_ok() {
                return self.edit_preset(out, |x| {
                    *x = p;
                    true
                });
            }
        }
        false
    }

    /// Escape lets go of a drag or the selection first.
    pub(super) fn editor_escape(&mut self) -> bool {
        if self.lock.editing.is_none() || self.lock.cities || self.lock.city.is_some() {
            return false;
        }
        if self.lock.band.drag.take().is_some() {
            return true;
        }
        if let Some(kind) = self.lock.band.chosen.take() {
            self.focus_after = Some(FocusAfter::Target(act(Action::Widget(kind))));
            return true;
        }
        false
    }

    /// The band's view rectangle and its scale (view px per band px).
    fn band_frame(&self) -> Option<(sash_ui::Rect, f64)> {
        let node = self.lock.band.node?;
        let r = self.ui.tree().get(node)?.rect();
        (r.w > 0).then(|| (r, f64::from(r.w) / f64::from(CROP.0)))
    }

    /// Input the editor takes before the widgets (App::event calls it first): the
    /// keys on a focused widget, and presses and drags on the band. Some: taken, with
    /// what to send.
    pub fn lock_input(&mut self, input: &Input) -> Option<Reaction> {
        if let Input::Modifiers(m) = input {
            self.lock.band.shift = m.shift;
            return None;
        }
        if self.page != super::super::Page::LockScreen
            || self.lock.editing.is_none()
            || self.lock.cities
            || self.lock.city.is_some()
            || self.lock.gallery.is_some()
            || self.overlay_shown
        {
            return None;
        }
        let mut out = Reaction::default();
        match input {
            Input::Key(key) => {
                let focused = self.ui.focused()?;
                let Some(Target::Act(PageAction::Lock(Action::Widget(kind)))) =
                    self.target(focused)
                else {
                    return None;
                };
                let (dx, dy) = match key {
                    Key::Left => (-1, 0),
                    Key::Right => (1, 0),
                    Key::Up => (0, -1),
                    Key::Down => (0, 1),
                    Key::Delete | Key::Backspace => {
                        self.remove_widget(kind, &mut out);
                        self.rebuild();
                        return Some(out);
                    }
                    _ => return None,
                };
                self.lock.band.chosen = Some(kind);
                if self.lock.band.shift {
                    self.resize_by(kind, dx, dy, &mut out);
                } else {
                    self.move_by(kind, dx, dy, &mut out);
                }
                self.focus_after = Some(FocusAfter::Target(act(Action::Widget(kind))));
                self.rebuild();
                Some(out)
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                let (r, k) = self.band_frame()?;
                if !r.contains(*x as i32, *y as i32) {
                    return None;
                }
                // The pluses and the bin are buttons: the widgets take those presses.
                if let Some(hit) = self.ui.hit(*x, *y)
                    && matches!(
                        self.target(hit),
                        Some(Target::Act(PageAction::Lock(
                            Action::AddAt(..) | Action::Remove(_)
                        )))
                    )
                {
                    return None;
                }
                let bx = (x - f64::from(r.x)) / k - f64::from(CROP_LEFT);
                let by = (y - f64::from(r.y)) / k - f64::from(CROP_TOP);
                let (_, preset) = self.edited();
                let layout = preset.layout();
                let chosen = self
                    .lock
                    .band
                    .chosen
                    .and_then(|c| layout.iter().find(|w| w.kind == c).copied());
                let grip = chosen.and_then(|w| {
                    let (wx, wy, ww, wh) = geometry::widget(&w);
                    let (wx, wy, ww, wh) =
                        (f64::from(wx), f64::from(wy), f64::from(ww), f64::from(wh));
                    let near = |px: f64, py: f64| {
                        (bx - px).abs() * k <= HANDLE_HIT && (by - py).abs() * k <= HANDLE_HIT
                    };
                    let edges = |left, right, top, bottom| Grip::Edges {
                        left,
                        right,
                        top,
                        bottom,
                    };
                    [
                        (wx, wy, edges(true, false, true, false)),
                        (wx + ww, wy, edges(false, true, true, false)),
                        (wx, wy + wh, edges(true, false, false, true)),
                        (wx + ww, wy + wh, edges(false, true, false, true)),
                        (wx, wy + wh / 2.0, edges(true, false, false, false)),
                        (wx + ww, wy + wh / 2.0, edges(false, true, false, false)),
                        (wx + ww / 2.0, wy, edges(false, false, true, false)),
                    ]
                    .into_iter()
                    .find(|&(px, py, _)| near(px, py))
                    .map(|(.., g)| (w, g))
                });
                let hit = grip.or_else(|| {
                    layout
                        .iter()
                        .find(|w| {
                            let (wx, wy, ww, wh) = geometry::widget(w);
                            bx >= f64::from(wx)
                                && bx < f64::from(wx + ww)
                                && by >= f64::from(wy)
                                && by < f64::from(wy + wh)
                        })
                        .map(|w| (*w, Grip::Move))
                });
                match hit {
                    Some((w, grip)) => {
                        self.lock.band.chosen = Some(w.kind);
                        self.lock.band.drag = Some(Drag {
                            kind: w.kind,
                            grip,
                            from: (bx, by),
                            was: w,
                            moved: false,
                            to: None,
                        });
                    }
                    None => {
                        self.lock.band.chosen = None;
                        self.lock.band.drag = None;
                    }
                }
                self.rebuild();
                // A click selects without the focus ring; the keyboard edits it next.
                if let Some(kind) = self.lock.band.chosen {
                    let node = self
                        .targets
                        .iter()
                        .find(|(_, t)| *t == act(Action::Widget(kind)))
                        .map(|(n, _)| *n);
                    self.ui.focus_quietly(node);
                }
                Some(out)
            }
            Input::Pointer(Pointer::Motion { x, y }) => {
                let drag = self.lock.band.drag?;
                let (r, k) = self.band_frame()?;
                let bx = (x - f64::from(r.x)) / k - f64::from(CROP_LEFT);
                let by = (y - f64::from(r.y)) / k - f64::from(CROP_TOP);
                let (dx, dy) = (bx - drag.from.0, by - drag.from.1);
                if !drag.moved && dx.hypot(dy) * k < DRAG_START {
                    return Some(out);
                }
                let to = self.drop_at(&drag, dx, dy);
                // Over a spot it cannot take, it shows where it was (and stays there).
                let changed = !drag.moved || to != drag.to;
                if let Some(d) = &mut self.lock.band.drag {
                    d.moved = true;
                    d.to = to;
                }
                if changed {
                    self.rebuild_keeping_focus();
                }
                Some(out)
            }
            Input::Pointer(Pointer::Release { .. }) => {
                let drag = self.lock.band.drag.take()?;
                if drag.moved
                    && let Some((place, col, row, span)) = drag.to
                {
                    let (_, preset) = self.edited();
                    if let Some(i) = preset.layout().iter().position(|w| w.kind == drag.kind) {
                        let mut p = preset.clone();
                        let done = match drag.grip {
                            Grip::Move => p.move_to(i, place, col, row),
                            Grip::Edges { .. } => p.resize_to(i, col, row, span),
                        };
                        if done.is_ok() && p != preset {
                            self.edit_preset(&mut out, |x| {
                                *x = p;
                                true
                            });
                        }
                    }
                }
                self.rebuild_keeping_focus();
                Some(out)
            }
            Input::Pointer(Pointer::Leave) => {
                self.lock.band.drag.take()?;
                self.rebuild_keeping_focus();
                Some(out)
            }
            _ => None,
        }
    }

    /// Builds the page again, the keyboard (quietly) where it was.
    fn rebuild_keeping_focus(&mut self) {
        let target = self.ui.focused().and_then(|f| self.target(f));
        self.rebuild();
        if let Some(t) = target {
            let node = self.targets.iter().find(|(_, x)| *x == t).map(|(n, _)| *n);
            if node.is_some() {
                self.ui.focus_quietly(node);
            }
        }
    }

    /// Where a drag by (`dx`, `dy`) band px would put the widget, when allowed.
    fn drop_at(&self, drag: &Drag, dx: f64, dy: f64) -> Option<(Place, u8, u8, Span)> {
        let (_, preset) = self.edited();
        let layout = preset.layout();
        let i = layout.iter().position(|w| w.kind == drag.kind)?;
        let (x, y, w, h) = geometry::widget(&drag.was);
        let (x, y, w, h) = (f64::from(x), f64::from(y), f64::from(w), f64::from(h));
        let mut p = preset.clone();
        match drag.grip {
            Grip::Move => {
                // The cell under the moved widget's first cell's centre.
                let cx = x + dx + f64::from(geometry::CELL.0) / 2.0;
                let cy = y + dy + f64::from(geometry::CELL.1) / 2.0;
                let (place, col, row) = geometry::cell_at(cx as i32, cy as i32)?;
                let col = if place == Place::Centre { 0 } else { col };
                p.move_to(i, place, col, row).ok()?;
                Some((place, col, row, drag.was.span()))
            }
            Grip::Edges {
                left,
                right,
                top,
                bottom,
            } => {
                let (mut x0, mut y0, mut x1, mut y1) = (x, y, x + w, y + h);
                if left {
                    x0 = (x0 + dx).min(x1 - 1.0);
                }
                if right {
                    x1 = (x1 + dx).max(x0 + 1.0);
                }
                if top {
                    y0 = (y0 + dy).min(y1 - 1.0);
                }
                if bottom {
                    y1 = (y1 + dy).max(y0 + 1.0);
                }
                let rect = (
                    x0.round() as i32,
                    y0.round() as i32,
                    (x1 - x0).round() as i32,
                    (y1 - y0).round() as i32,
                );
                let (col, row, span) = geometry::snap(drag.was.place, rect);
                p.resize_to(i, col, row, span).ok()?;
                Some((drag.was.place, col, row, span))
            }
        }
    }
}
