// SPDX-License-Identifier: Apache-2.0

//! The window's widgets (docs/design.md, "TERMINAL"): the sheet and the cells under them,
//! the bar with the tabs, the search, what a link opens in, the pill at the bottom, the
//! questions and the menus.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use sash_text::{ClientText, Family, Style, TextStack};
use sash_theme::Color;
use sash_ui::{
    AccessRole, Canvas, Insets, Paint, Painter, Rect, Size, Symbol, Text, TextLevel, TextStyle,
    canvas::ShadowMask,
    controls::{self, Tone},
    icon::SymbolIcon,
    theme::{Overlay, color},
    tree::{Align, Node, NodeId},
    window_bar::{self, Bar, Entry, HEIGHT as BAR, Mark, Place, Row, Thing},
};

use super::{
    Do, Menu, PADDING, Passing, Question, TerminalApp, links::Hover, search::Search, tab::Tab,
};
use crate::{
    find,
    grid::{self, Picture},
    opener::Target,
    paste,
};

/// A window at least this wide has room for the tab's name, the plus, the dots and 55 to drag
/// by. In a narrower tile the name gives way, not the plus (PROPOSAL).
const NAME_FROM: i32 = 167;
/// The pill: 44 high with buttons, 34 without (docs/design.md, "TERMINAL").
const PILL: i32 = 44;
const LOW_PILL: i32 = 34;
const PILL_SIDE: i32 = 17;
const LOW_SIDE: i32 = 13;
/// Before its glyph, and between that and the words.
const GLYPH_SIDE: i32 = 10;
const GLYPH_GAP: i32 = 8;
const GLYPH: i32 = 17;
const PILL_GAP: i32 = 13;
const PILL_BUTTON: i32 = 34;
const PILL_BUTTON_SIDE: i32 = 13;
const PILL_END: i32 = 5;
const PILL_SHADOW: (i32, f32) = (8, 34.0);
const LINE: i32 = 18;

/// The search's box: from the window's right edge and below the bar; its height, its padding
/// (right, left), between its things, the field as wide as there is room for, the buttons.
const BOX_AWAY: i32 = 8;
const BOX: i32 = 44;
const BOX_SIDE: (i32, i32) = (5, 13);
const BOX_GAP: i32 = 3;
const BOX_RADIUS: f32 = 13.0;
const FIELD: i32 = 118;
const FIELD_LEAST: i32 = 55;
const BOX_BUTTON: i32 = 28;
const BOX_BUTTON_RADIUS: f32 = 8.0;

/// What a link opens in: the box under it.
const TIP: i32 = 28;
const TIP_SIDE: i32 = 10;
const TIP_RADIUS: f32 = 8.0;
const TIP_SHADOW: (i32, f32) = (8, 21.0);
const TIP_BELOW: i32 = 4;

/// A question's card.
const CARD: i32 = 377;
const CARD_PADDING: i32 = 21;
const CARD_RADIUS: f32 = 21.0;
const CARD_SHADOW: (i32, f32) = (13, 55.0);
const TITLE: i32 = 22;
const ABOUT_ABOVE: i32 = 3;
const QUOTE_ABOVE: i32 = 13;
const QUOTE_PADDING: (i32, i32) = (8, 13);
const QUOTE_RADIUS: f32 = 8.0;
const QUOTE_LINE: i32 = 17;
const QUOTE_TEXT: f32 = 13.0;
const BUTTONS_ABOVE: i32 = 21;
const BUTTONS_GAP: i32 = 8;
const BUTTON_SIDE: i32 = 16;
const BUTTON_RADIUS: f32 = 8.0;
/// How far a shadow has room.
const REACH: i32 = 89;
/// Between what floats and the window's edge.
const EDGE: i32 = 5;

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

/// The sheet, from `top` on, and above it the bar's own tone where the compositor draws
/// none (full screen).
struct Sheet {
    bar: Option<Color>,
    sheet: Color,
}

/// Sets `rect` to `color`: nothing is under the sheet, and blending the whole window with
/// nothing takes longer than its letters.
fn lay(canvas: &mut Canvas, rect: Rect, color: Color) {
    let Some(block) = canvas.block(rect) else {
        return;
    };
    let (from, to) = (block.rect.x as usize * 4, block.rect.right() as usize * 4);
    let color = grid::packed(color).to_le_bytes();
    for row in block.rows.chunks_exact_mut(block.stride) {
        row[from..to].as_chunks_mut().0.fill(color);
    }
}

impl Painter for Sheet {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let above = (BAR as f32 * canvas.scale()).round() as i32;
        if let Some(bar) = self.bar {
            lay(canvas, Rect::new(rect.x, rect.y, rect.w, above), bar);
        }
        let below = Rect::new(rect.x, rect.y + above, rect.w, rect.h - above);
        lay(canvas, below, self.sheet);
    }
}

struct Cells(Rc<RefCell<Picture>>);

impl Painter for Cells {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        self.0.borrow().paint(canvas, rect);
    }
}

/// A shadow around a box that leaves `pad` (left, top, right, bottom) free.
struct Shadow {
    pad: Rc<Cell<[i32; 4]>>,
    radius: f32,
    fall: (i32, f32),
    color: Color,
}

impl Painter for Shadow {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let px = |v: i32| (v as f32 * s).round() as i32;
        let [l, t, r, b] = self.pad.get().map(px);
        let shape = Rect::new(rect.x + l, rect.y + t, rect.w - l - r, rect.h - t - b);
        let radius = self.radius * s;
        let mask = ShadowMask::new(shape, radius, px(self.fall.0), self.fall.1 * s);
        canvas.shadow(&mask, shape, radius, color(self.color));
    }
}

/// The lines about to be pasted, in the terminal's type, "sudo" in the danger colour.
struct Quote {
    stack: RefCell<TextStack>,
    /// Each line and where its "sudo" is.
    lines: Vec<(String, Option<std::ops::Range<usize>>)>,
    ink: Color,
    danger: Color,
}

impl Painter for Quote {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let px = |v: i32| (v as f32 * s).round() as i32;
        let (down, side) = QUOTE_PADDING;
        let mut stack = self.stack.borrow_mut();
        let style = Style {
            family: Family::JetBrainsMono,
            ..Style::new(QUOTE_TEXT, 400)
        };
        let right = rect.right() - px(side);
        for (i, (line, sudo)) in self.lines.iter().enumerate() {
            let y = rect.y + px(down + i as i32 * QUOTE_LINE);
            let mut x = rect.x + px(side);
            let word = sudo.clone().unwrap_or(line.len()..line.len());
            let parts = [
                (&line[..word.start], self.ink),
                (&line[word.clone()], self.danger),
                (&line[word.end..], self.ink),
            ];
            for (part, ink) in parts.into_iter().filter(|p| !p.0.is_empty()) {
                let room = (right - x) as f32 / s;
                if room <= 0.0 {
                    break;
                }
                let set = stack.line(&ClientText::from(part), style, Some(room));
                let up = (QUOTE_LINE as f32 * s - set.height() * s) / 2.0;
                let image = stack.draw(&set, s, ink.rgba8());
                canvas.text(&image, x, y + up.round() as i32);
                x += (set.width() * s).round() as i32;
            }
        }
    }
}

impl TerminalApp {
    fn icon(&self, symbol: Symbol) -> Node {
        Node::icon(SymbolIcon::new(self.icons.clone(), symbol))
    }

    pub(super) fn rebuild(&mut self) {
        let had = self.ui.focused().and_then(|f| self.target(f));
        let edit = self.field.and_then(|f| self.ui.field_edit(f));
        self.ui.begin_batch();
        let root = self.ui.root();
        let children = self.ui.tree().get(root).map(|n| n.children().to_vec());
        for c in children.unwrap_or_default() {
            self.ui.remove(c);
        }
        self.targets.clear();
        self.moved.clear();
        self.bar_items.clear();
        (self.grid, self.pill, self.menu_node) = (None, None, None);
        (self.search_box, self.field) = (None, None);

        let (w, h) = self.size;
        let fixed = |node: Node, r: Rect| {
            node.at(r.x, r.y)
                .width(Size::Fixed(r.w.max(1)))
                .height(Size::Fixed(r.h.max(1)))
        };
        // The compositor paints the tone behind the first 34 rows of a window whose bar is
        // the app's, buttons or none, but not of a full screen.
        let granted = self.look.bar_buttons.is_some() && !self.look.fullscreen;
        let sheet = Sheet {
            bar: (!granted).then(|| self.bar_tone()),
            sheet: self.sheet(),
        };
        let whole = Rect::new(0, 0, w, h);
        self.ui
            .add(root, fixed(Node::stack(), whole).painter(Rc::new(sheet)));
        let top = self.text_top();
        let area = Rect::new(PADDING, top, w - 2 * PADDING, h - top - PADDING);
        let cells = fixed(Node::stack(), area).painter(Rc::new(Cells(self.picture.clone())));
        self.grid = Some(self.ui.add(root, cells.group().named("Screen")));

        let layer = fixed(Node::stack(), whole);
        let layer = self.ui.add(root, layer);
        self.build_bar(layer);
        // Laid out: the menu goes under the bar's dots.
        self.ui.end_batch();
        self.ui.begin_batch();
        self.bar_items = match self.bar.take() {
            Some((built, place)) => built.items(&self.ui, place, self.menu.is_some()),
            None => Vec::new(),
        };
        if self.link.is_some() {
            self.build_tip(layer);
        }
        self.build_pill(layer);
        if self.tab.search.is_some() {
            self.build_search(layer);
        }
        if let Some(question) = self.question.clone() {
            self.build_question(layer, &question);
        }
        if let Some(menu) = self.menu {
            self.build_menu(layer, menu);
        }
        self.ui.end_batch();

        // Who has the keys, when the shell has not.
        let first = match (self.menu, &self.question) {
            (Some(_), _) => self.menu_node.and_then(|m| {
                let in_menu = |t: &&(NodeId, Do)| self.ui.is_within(t.0, m);
                self.targets.iter().find(in_menu).map(|t| t.0)
            }),
            (None, Some(_)) => self.control(Do::Cancel),
            (None, None) if self.typing_search => self.field,
            (None, None) if self.tab.ended => self.control(Do::StartAgain),
            _ => None,
        };
        let same = had
            .filter(|_| first.is_some())
            .and_then(|d| self.control(d));
        match same {
            Some(node) => self.ui.refocus(Some(node)),
            None => self.ui.focus_quietly(first),
        }
        if let Some(field) = self.field {
            if std::mem::take(&mut self.search_all) {
                self.ui.select_all_field(field);
            } else if let Some(edit) = edit {
                self.ui.set_field_edit(field, edit);
            }
        }
    }

    fn build_bar(&mut self, layer: NodeId) {
        let holder = Node::column()
            .at(0, 0)
            .width(Size::Fixed(self.size.0.max(1)));
        let holder = self.ui.add(layer, holder.height(Size::Fixed(BAR)));
        let tab = |t: &Tab| {
            let (mark, name) = t.name();
            window_bar::Tab {
                name: ClientText::from(name.as_str()).into(),
                action: Do::Tab(t.id),
                close: Do::CloseTab(t.id),
                unsaved: false,
                pointed: self.hover_tab == Some(t.id),
                mark,
            }
        };
        let (mut left, mut middle) = (Vec::new(), None);
        if self.rest.is_empty() {
            let (mark, name) = self.tab.name();
            let name = ClientText::from(name.as_str()).into();
            middle = match mark {
                Some(Mark::Glyph(symbol, _)) => Some(Thing::Sign(symbol, name)),
                _ if self.size.0 < NAME_FROM => None,
                _ => Some(Thing::Label(name)),
            };
        } else {
            let tabs = self.tabs().map(tab).collect();
            left.push(Thing::Tabs(tabs, self.shown, self.tab_first));
        }
        let new = window_bar::Button::glyph(Symbol::Plus, "New tab", Do::NewTab);
        let bar = Bar {
            from: 0,
            left,
            middle,
            right: vec![Thing::Button(new.keys("Ctrl+Shift+T"))],
            menu: Do::Menu,
            has_menu: true,
            menu_open: self.menu == Some(Menu::Bar),
        };
        // The sheet paints what the compositor does not.
        let place = Place {
            buttons: Some(self.look.bar_buttons.unwrap_or(0)),
            focused: self.look.focused,
        };
        let icons = self.icons.clone();
        let mut built = if self.tab.front.admin {
            let inks = self.theme.tokens.terminal().on_admin;
            let tone = self.bar_tone();
            window_bar::add_toned(&mut self.ui, holder, &icons, &bar, place, tone, inks)
        } else {
            window_bar::add(&mut self.ui, holder, &icons, &bar, place)
        };
        self.targets.extend(built.controls.iter().copied());
        self.moved = std::mem::take(&mut built.moved);
        self.bar = Some((built, place));
    }

    pub(super) fn pill_rect(&self) -> Option<Rect> {
        Some(self.ui.tree().get(self.pill?)?.rect())
    }

    pub(super) fn menu_rect(&self) -> Option<Rect> {
        Some(self.ui.tree().get(self.menu_node?)?.rect())
    }

    pub(super) fn search_rect(&self) -> Option<Rect> {
        Some(self.ui.tree().get(self.search_box?)?.rect())
    }

    /// The box over the text: the field, how many there are, one back, one on, and out.
    fn build_search(&mut self, layer: NodeId) {
        let Some(Search { text, found, .. }) = &self.tab.search else {
            return;
        };
        let (text, none) = (text.clone(), found.is_empty());
        let count = self.search_count().unwrap_or_default();
        let w = self.size.0;
        let count = ClientText::from(count.as_str());
        let mut wide = self.ui.text_width(&count, TextStyle::LABEL).ceil() as i32;
        let rest = BOX_SIDE.0 + BOX_SIDE.1 + GLYPH + 3 * BOX_BUTTON + 4 * BOX_GAP;
        let most = w - 2 * BOX_AWAY - rest;
        let of_count = |wide: i32| {
            if wide > 0 {
                wide + BOX_SIDE.0 + BOX_GAP
            } else {
                0
            }
        };
        // On a narrow window the field gives way, then the count.
        if most - of_count(wide) < FIELD_LEAST {
            wide = 0;
        }
        let field = FIELD.min(most - of_count(wide)).max(1);
        let width = rest + field + of_count(wide);
        let top = BAR + BOX_AWAY;
        let at = Rect::new(w - BOX_AWAY - width, top, width, BOX);
        let look = self.theme.tokens.files();
        self.shadow(layer, at, BOX_RADIUS, PILL_SHADOW, look.pill_shadow);
        let node = Node::row()
            .at(at.x, at.y)
            .width(Size::Fixed(at.w))
            .height(Size::Fixed(at.h))
            .padding(insets(0, BOX_SIDE.0, 0, BOX_SIDE.1))
            .spacing(BOX_GAP)
            .align(Align::Center)
            .radius(BOX_RADIUS)
            .fill(Paint::Token(look.pill))
            .ring(Paint::Token(look.pill_line), 1.0)
            .group()
            .named("Search");
        let node = self.ui.add(layer, node);
        self.search_box = Some(node);
        let glass = self.icon(Symbol::Search).icon_size(GLYPH);
        self.ui.add(node, glass);
        let typed = Node::text_field("Search", None)
            .small()
            .bare()
            .limit(find::LONGEST)
            .width(Size::Fixed(field))
            .height(Size::Fixed(BOX_BUTTON))
            .access_role(AccessRole::SearchField);
        let id = self.ui.add(node, typed);
        self.ui.set_field_text(id, &text);
        self.field = Some(id);
        self.targets.push((id, Do::SearchField));
        if wide > 0 {
            let label = Node::row().padding(insets(0, BOX_SIDE.0, 0, 0));
            let label = self.ui.add(node, label);
            let count = Node::label(count).text_style(TextStyle::LABEL);
            self.ui.add(label, count.level(TextLevel::Secondary));
        }
        for (symbol, name, what) in [
            (Symbol::ChevronUp, "The one before", Do::Found { up: true }),
            (Symbol::ChevronDown, "The next one", Do::Found { up: false }),
            (Symbol::Close, "Stop searching", Do::SearchClose),
        ] {
            let side = (BOX_BUTTON - GLYPH) / 2;
            let button = Node::row()
                .width(Size::Fixed(BOX_BUTTON))
                .height(Size::Fixed(BOX_BUTTON))
                .padding(insets(0, side, 0, side))
                .align(Align::Center)
                .radius(BOX_BUTTON_RADIUS)
                .pressable(name)
                .disabled(none && what != Do::SearchClose);
            let id = self.ui.add(node, button);
            let glyph = self.icon(symbol).icon_size(GLYPH);
            self.ui.add(id, glyph);
            self.targets.push((id, what));
        }
    }

    /// What a click on the link under the pointer opens, right under it.
    fn build_tip(&mut self, layer: NodeId) {
        let Some(Hover {
            span,
            target: Some(target),
            ..
        }) = &self.link
        else {
            return;
        };
        let words = tip(target);
        let engine = &self.tab.engine;
        let above = engine.above() as i32;
        let cell = self.picture.borrow().cell();
        let px = |v: i32| (v as f32 / self.scale) as i32;
        let (w, h) = self.size;
        let top = self.text_top();
        // Its last line in view.
        let last = (span.to.0 as i32 - above).clamp(0, engine.size().lines as i32 - 1);
        let first = (span.from.0 as i32 - above).clamp(0, last);
        let column = if span.from.0 == span.to.0 {
            span.from.1
        } else {
            0
        };
        let wide = self.ui.text_width(&words, TextStyle::LABEL).ceil() as i32;
        let width = (wide + 2 * TIP_SIDE).min(w - 2 * EDGE);
        let x = PADDING + px(column as i32 * cell.width);
        let x = x.min(w - EDGE - width).max(EDGE);
        let mut y = top + px((last + 1) * cell.height) + TIP_BELOW;
        if y + TIP > h - EDGE {
            y = top + px(first * cell.height) - TIP_BELOW - TIP;
        }
        let at = Rect::new(x, y.max(0), width, TIP);
        let look = self.theme.tokens.files();
        self.shadow(layer, at, TIP_RADIUS, TIP_SHADOW, look.pill_shadow);
        let node = Node::row()
            .at(at.x, at.y)
            .width(Size::Fixed(at.w))
            .height(Size::Fixed(at.h))
            .padding(insets(0, TIP_SIDE, 0, TIP_SIDE))
            .align(Align::Center)
            .radius(TIP_RADIUS)
            .fill(Paint::Token(look.pill))
            .ring(Paint::Token(look.pill_line), 1.0);
        let node = self.ui.add(layer, node);
        let label = Node::label(words).text_style(TextStyle::LABEL);
        self.ui.add(node, label.width(Size::Flex(1)));
    }

    /// What the pill says (tests).
    pub fn pill_text(&self) -> Option<String> {
        Some(match self.passing {
            _ if self.tab.failed => "The shell could not start".into(),
            _ if self.tab.ended => "The shell has ended".into(),
            Some(Passing::Size(n)) => n.to_string(),
            Some(Passing::Says(words)) => words.into(),
            None if self.tab.is_back => "Back to the bottom".into(),
            None => return None,
        })
    }

    fn build_pill(&mut self, layer: NodeId) {
        let Some(words) = self.pill_text() else {
            return;
        };
        let (w, h) = self.size;
        let buttons = self.tab.ended;
        let back = !buttons && self.passing.is_none();
        let text = ClientText::from(words.as_str());
        let wide = self.ui.text_width(&text, TextStyle::LABEL).ceil() as i32;
        let close = Do::CloseTab(self.tab.id);
        let answers = [("Start again", Do::StartAgain), ("Close", close)];
        let mut rest = match (buttons, back) {
            (true, _) => PILL_SIDE + PILL_GAP + PILL_END,
            (_, true) => GLYPH_SIDE + GLYPH + GLYPH_GAP + LOW_SIDE,
            _ => 2 * LOW_SIDE,
        };
        if buttons {
            for (i, (label, _)) in answers.iter().enumerate() {
                let style = answer_style(i);
                let label = ClientText::from(*label);
                rest += self.ui.text_width(&label, style).ceil() as i32 + 2 * PILL_BUTTON_SIDE;
            }
            rest += PILL_END;
        }
        // On a narrow window the words take more lines.
        let room = (w - 2 * EDGE - rest).max(1);
        let lines: Vec<Text> = if wide <= room {
            vec![words.clone().into()]
        } else {
            let lines = self.ui.wrap(&text, TextStyle::LABEL, room, 3);
            lines.into_iter().map(Text::from).collect()
        };
        let high = if buttons { PILL } else { LOW_PILL };
        let (pw, ph) = (
            rest + wide.min(room),
            high + (lines.len() as i32 - 1) * LINE,
        );
        let (x, y) = ((w - pw) / 2, h - PADDING - ph);
        let look = self.theme.tokens.files();
        let radius = high as f32 / 2.0;
        self.shadow(
            layer,
            Rect::new(x, y, pw, ph),
            radius,
            PILL_SHADOW,
            look.pill_shadow,
        );
        let left = match (buttons, back) {
            (true, _) => PILL_SIDE,
            (_, true) => GLYPH_SIDE,
            _ => LOW_SIDE,
        };
        let mut node = Node::row()
            .at(x, y)
            .width(Size::Fixed(pw))
            .height(Size::Fixed(ph))
            .padding(insets(0, 0, 0, left))
            .align(Align::Center)
            .radius(radius)
            .fill(Paint::Token(look.pill))
            .ring(Paint::Token(look.pill_line), 1.0);
        node = if back {
            node.spacing(GLYPH_GAP).pressable(words)
        } else {
            node.spacing(PILL_GAP).group().named("Status")
        };
        let pill = self.ui.add(layer, node);
        self.pill = Some(pill);
        if back {
            self.targets.push((pill, Do::ToBottom));
            let arrow = self.icon(Symbol::ArrowDown).icon_size(GLYPH);
            self.ui.add(pill, arrow);
        }
        let column = Node::column().width(Size::Fixed(wide.min(room)));
        let column = self.ui.add(pill, column);
        for line in lines {
            let line = Node::label(line).text_style(TextStyle::LABEL);
            self.ui.add(column, line.height(Size::Fixed(LINE)));
        }
        if !buttons {
            return;
        }
        let row = self.ui.add(pill, Node::row().spacing(PILL_END));
        for (i, (label, what)) in answers.into_iter().enumerate() {
            let (fill, level) = if i == 0 {
                (Paint::Accent, TextLevel::OnAccent)
            } else {
                (Paint::Overlay(Overlay::Hover), TextLevel::Primary)
            };
            let button = Node::row()
                .height(Size::Fixed(PILL_BUTTON))
                .padding(insets(0, PILL_BUTTON_SIDE, 0, PILL_BUTTON_SIDE))
                .align(Align::Center)
                .radius(PILL_BUTTON as f32 / 2.0)
                .fill(fill)
                .pressable(label);
            let id = self.ui.add(row, button);
            let label = Node::label(label).text_style(answer_style(i)).level(level);
            self.ui.add(id, label);
            self.targets.push((id, what));
        }
    }

    /// A shadow under a box at `r`, as far as the window has room for it.
    /// Its room can be changed once the box's height is known.
    fn shadow(
        &mut self,
        layer: NodeId,
        r: Rect,
        radius: f32,
        fall: (i32, f32),
        color: Color,
    ) -> (NodeId, Rc<Cell<[i32; 4]>>) {
        let (w, h) = self.size;
        let pad = [
            r.x.clamp(0, REACH),
            r.y.clamp(0, REACH),
            (w - r.right()).clamp(0, REACH),
            (h - r.bottom()).clamp(0, REACH),
        ];
        let room = Rc::new(Cell::new(pad));
        let node = Node::row()
            .at(r.x - pad[0], r.y - pad[1])
            .width(Size::Fixed(r.w + pad[0] + pad[2]))
            .height(Size::Fixed(r.h + pad[1] + pad[3]))
            .painter(Rc::new(Shadow {
                pad: room.clone(),
                radius,
                fall,
                color,
            }));
        (self.ui.add(layer, node), room)
    }

    /// The programs a close would stop, and the rest of the sentence.
    fn stopped(&self, question: &Question) -> (String, &'static str) {
        let asked = |t: &&Tab| match question {
            Question::CloseTab(id) => t.id == *id,
            _ => true,
        };
        let names: Vec<&str> = self.tabs().filter(asked).filter_map(Tab::runs).collect();
        let names = match names[..] {
            [] => "A program".to_owned(),
            [one] => return (one.to_owned(), ONE),
            [one, two] => format!("{one} and {two}"),
            [one, two, ref more @ ..] => format!("{one}, {two} and {} more", more.len()),
        };
        let verb = if names == "A program" { ONE } else { MANY };
        (names, verb)
    }

    /// A question's title and what it says below (tests, and the card).
    fn question_words(&self, question: &Question) -> (String, String) {
        match question {
            Question::Close | Question::CloseTab(_) => {
                let (names, verb) = self.stopped(question);
                let what = match question {
                    Question::Close => "window",
                    _ => "tab",
                };
                (format!("Close this {what}?"), names + verb)
            }
            Question::Paste(text) => {
                let lines = text.lines().count();
                let sudo = text.lines().filter(|l| paste::sudo(l).is_some()).count();
                let title = if lines == 1 {
                    "Paste this line?".into()
                } else {
                    format!("Paste {lines} lines?")
                };
                let mode = self.tab.engine.mode();
                let held = mode.contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
                let runs = text.contains('\n') && !held;
                let many = match sudo {
                    1 => "one".to_owned(),
                    n => n.to_string(),
                };
                let about = match (lines, runs, sudo) {
                    (1, true, 0) => "It runs as soon as you paste it.".into(),
                    (1, true, _) => "It runs as soon as you paste it, as administrator.".into(),
                    (1, false, _) => "It asks to run as administrator.".into(),
                    (_, true, 0) => "They run as soon as you paste them.".into(),
                    (_, true, _) => {
                        format!("They run as soon as you paste them, {many} as administrator.")
                    }
                    (_, false, 1) => "One of them asks to run as administrator.".into(),
                    _ => format!("{many} of them ask to run as administrator."),
                };
                (title, about)
            }
        }
    }

    /// The question asked now, as its title and words (tests).
    pub fn asked(&self) -> Option<(String, String)> {
        self.question.as_ref().map(|q| self.question_words(q))
    }

    fn build_question(&mut self, layer: NodeId, question: &Question) {
        let (w, h) = self.size;
        let look = self.theme.tokens.files();
        let top = BAR;
        // Not over the bar: the window can still be moved and closed.
        self.ui.add(
            layer,
            Node::stack()
                .at(0, top)
                .width(Size::Fixed(w))
                .height(Size::Fixed((h - top).max(1)))
                .fill(Paint::Token(look.dialog_dim))
                .radius(0.0),
        );
        let (title, about) = self.question_words(question);
        let width = CARD.min(w - 2 * EDGE);
        let inner = width - 2 * CARD_PADDING;
        let x = (w - width) / 2;
        let at = Rect::new(x, top, width, 1);
        let (under, pad) = self.shadow(layer, at, CARD_RADIUS, CARD_SHADOW, look.dialog_shadow);
        let card = self.ui.add(
            layer,
            Node::column()
                .at(x, top)
                .width(Size::Fixed(width))
                .padding(insets(
                    CARD_PADDING,
                    CARD_PADDING,
                    CARD_PADDING,
                    CARD_PADDING,
                ))
                .fill(Paint::Popover)
                .radius(CARD_RADIUS)
                .ring(Paint::Token(look.pill_line), 1.0)
                .group()
                .named(title.clone())
                .access_role(AccessRole::Dialog)
                .scrolls("terminal.question"),
        );
        let title = Node::label(title)
            .text_style(TextStyle::SUBTITLE)
            .height(Size::Fixed(TITLE))
            .width(Size::Fixed(inner));
        self.ui.add(card, title.access_role(AccessRole::Heading(2)));
        self.gap(card, ABOUT_ABOVE);
        // The program's name stands out when it all fits on one line.
        let closes = !matches!(question, Question::Paste(_));
        let (names, still) = self.stopped(question);
        let name = ClientText::from(names.as_str());
        let bold = self.ui.text_width(&name, TextStyle::HEADER).ceil() as i32;
        let rest = self.ui.text_width(&still.into(), TextStyle::SMALL).ceil() as i32;
        if closes && bold + rest <= inner {
            let row = self.ui.add(card, Node::row().height(Size::Fixed(LINE)));
            let name = Node::label(name).text_style(TextStyle::HEADER);
            self.ui.add(row, name);
            let still = Node::label(still).text_style(TextStyle::SMALL);
            self.ui.add(row, still.level(TextLevel::Secondary));
        } else {
            let about = ClientText::from(about.as_str());
            for line in self.ui.wrap(&about, TextStyle::SMALL, inner, 4) {
                let line = Node::label(line).text_style(TextStyle::SMALL);
                let line = line.level(TextLevel::Secondary).height(Size::Fixed(LINE));
                self.ui.add(card, line);
            }
        }
        if let Question::Paste(text) = question {
            self.gap(card, QUOTE_ABOVE);
            self.quote(card, text, inner);
        }
        let row = Node::row()
            .width(Size::Fixed(inner))
            .padding(insets(BUTTONS_ABOVE, 0, 0, 0))
            .spacing(BUTTONS_GAP);
        let row = self.ui.add(card, row);
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        let cancel = controls::add_button(&mut self.ui, row, "Cancel", Tone::Plain, None);
        self.targets.push((cancel, Do::Cancel));
        let yes = match question {
            Question::Paste(_) => {
                controls::add_button(&mut self.ui, row, "Paste", Tone::Accent, None)
            }
            Question::Close | Question::CloseTab(_) => {
                let words = match question {
                    Question::Close => "Close",
                    _ => "Close tab",
                };
                let button = Node::row()
                    .height(Size::Fixed(controls::CONTROL_HEIGHT))
                    .padding(insets(0, BUTTON_SIDE, 0, BUTTON_SIDE))
                    .align(Align::Center)
                    .radius(BUTTON_RADIUS)
                    .fill(Paint::Overlay(Overlay::Hover))
                    .pressable(words);
                let id = self.ui.add(row, button);
                let label = Node::label(words).text_style(TextStyle::HEADER);
                self.ui.add(id, label.level(TextLevel::Danger));
                id
            }
        };
        self.targets.push((yes, Do::Yes));

        // Right under the bar, in the middle; what is higher than the window scrolls.
        let high = self.ui.natural_size_of(card).1.min((h - top - EDGE).max(1));
        self.ui.set_height(card, Size::Fixed(high));
        let below = (h - top - high).clamp(0, REACH);
        let [left, above, right, _] = pad.get();
        pad.set([left, above, right, below]);
        self.ui.set_height(under, Size::Fixed(above + high + below));
    }

    fn gap(&mut self, parent: NodeId, high: i32) {
        self.ui.add(
            parent,
            Node::spacer()
                .width(Size::Fixed(1))
                .height(Size::Fixed(high)),
        );
    }

    /// The first lines about to be pasted, and always the first with "sudo".
    fn quote(&mut self, card: NodeId, text: &str, width: i32) {
        let of = |l: &str| {
            let l: String = l.chars().take(sash_text::MAX_GLYPHS).collect();
            let l = l.replace('\t', " ");
            let sudo = paste::sudo(&l);
            (l, sudo)
        };
        let mut lines: Vec<_> = text.lines().take(paste::SHOWN).map(of).collect();
        let all = text.lines().count();
        if lines.iter().all(|l| l.1.is_none())
            && let Some(line) = text.lines().find(|l| paste::sudo(l).is_some())
        {
            lines.pop();
            lines.push(of(line));
        }
        let t = self.theme.tokens.terminal();
        let high = lines.len() as i32 * QUOTE_LINE + 2 * QUOTE_PADDING.0;
        let more = all - lines.len();
        let node = Node::stack()
            .width(Size::Fixed(width))
            .height(Size::Fixed(high))
            .fill(Paint::Token(t.quote))
            .radius(QUOTE_RADIUS)
            .group()
            .named("What is pasted")
            .painter(Rc::new(Quote {
                stack: RefCell::new(TextStack::new()),
                lines,
                ink: t.text,
                danger: self.theme.tokens.danger,
            }));
        self.ui.add(card, node);
        if more > 0 {
            let words = if more == 1 {
                "and one more line".to_owned()
            } else {
                format!("and {more} more lines")
            };
            self.gap(card, ABOUT_ABOVE);
            let label = Node::label(words).text_style(TextStyle::SMALL);
            let label = label.level(TextLevel::Secondary).height(Size::Fixed(LINE));
            self.ui.add(card, label);
        }
    }

    fn build_menu(&mut self, layer: NodeId, menu: Menu) {
        let row =
            |name: &'static str, what: Do, keys: &'static str| Row::new(name, what).keys(keys);
        let search = row("Search", Do::Search, "Ctrl+Shift+F");
        let mut own = Vec::new();
        if menu != Menu::Bar {
            let copy = row("Copy", Do::Copy, "Ctrl+Shift+C");
            let paste = row("Paste", Do::Paste, "Ctrl+Shift+V");
            let folder = Row::new("Open this folder in Files", Do::OpenFolder);
            own.extend([
                Entry::Row(copy.disabled(!self.tab.engine.has_selection())),
                Entry::Row(paste.disabled(self.tab.shell.is_none())),
                Entry::Divider,
                Entry::Row(search.clone()),
                Entry::Row(folder.disabled(!self.can_open_folder())),
            ]);
        }
        if menu == Menu::Bar {
            own.extend([
                Entry::Row(row("New tab", Do::NewTab, "Ctrl+Shift+T")),
                Entry::Row(row("New window", Do::NewWindow, "Ctrl+Shift+N")),
                Entry::Divider,
                Entry::Row(search),
                Entry::Row(row("Clear", Do::Clear, "Ctrl+Shift+K")),
                Entry::Divider,
                Entry::Stepper {
                    name: "Text size".into(),
                    value: self.text.to_string().into(),
                    less: ("Smaller text".into(), Do::Smaller),
                    more: ("Larger text".into(), Do::Larger),
                },
            ]);
        }
        let (w, h) = self.size;
        let (anchor, entries) = match menu {
            Menu::Bar => {
                let dots = self.control(Do::Menu).and_then(|n| self.ui.tree().get(n));
                let dots = dots.map(|n| n.rect()).unwrap_or_default();
                (dots, window_bar::entries(&self.moved, own))
            }
            Menu::Text(x, y) => (Rect::new(x, y, 0, 0), own),
        };
        let icons = self.icons.clone();
        let (node, rows) =
            window_bar::add_menu(&mut self.ui, layer, anchor, false, "Menu", &entries, &icons);
        if let Menu::Text(x, y) = menu {
            // At the pointer, inside the window.
            let (mw, mh) = self.ui.natural_size_of(node);
            let high = mh.min(h - 2 * EDGE).max(1);
            self.ui.set_height(node, Size::Fixed(high));
            let x = x.min(w - EDGE - mw).max(EDGE);
            self.ui.set_at(node, x, y.min(h - EDGE - high).max(EDGE));
        }
        self.menu_node = Some(node);
        // Before the bar's: a row does what a control in the bar does too.
        self.targets.splice(0..0, rows);
    }
}

const ONE: &str = " is still running and will be stopped.";
const MANY: &str = " are still running and will be stopped.";

/// What the box under a link says.
pub(super) fn tip(target: &Target) -> ClientText {
    if target.web {
        return ClientText::from(target.what.as_str());
    }
    let line = match target.line {
        0 => String::new(),
        n => format!(", line {n}"),
    };
    target
        .app
        .prefixed("Ctrl and click opens it in")
        .suffixed(&line)
}

fn answer_style(i: usize) -> TextStyle {
    if i == 0 {
        TextStyle::HEADER
    } else {
        TextStyle::LABEL
    }
}
