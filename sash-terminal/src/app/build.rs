// SPDX-License-Identifier: Apache-2.0

//! The window's widgets (docs/design.md, "TERMINAL"): the sheet and the cells under them,
//! the bar, the pill at the bottom, the questions and the menus.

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
    window_bar::{self, Bar, Entry, HEIGHT as BAR, Place, Row, Thing},
};

use super::{Do, Menu, PADDING, Passing, Question, TerminalApp};
use crate::{
    grid::{self, Picture},
    paste,
};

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
    top: i32,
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
        let row = (BAR as f32 * canvas.scale()).round() as i32;
        let above = if self.top > 0 || self.bar.is_some() {
            row
        } else {
            0
        };
        if let Some(bar) = self.bar {
            lay(canvas, Rect::new(rect.x, rect.y, rect.w, row), bar);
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
            top: if granted { BAR } else { 0 },
            bar: (!granted && self.has_row()).then(|| self.bar_tone()),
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
        if self.has_row() {
            self.build_bar(layer);
        }
        // Laid out: the menu goes under the bar's dots.
        self.ui.end_batch();
        self.ui.begin_batch();
        self.bar_items = match self.bar.take() {
            Some((built, place)) => built.items(&self.ui, place, self.menu.is_some()),
            None => Vec::new(),
        };
        self.build_pill(layer);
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
            (None, None) if self.ended => self.control(Do::StartAgain),
            _ => None,
        };
        let same = had
            .filter(|_| first.is_some())
            .and_then(|d| self.control(d));
        match same {
            Some(node) => self.ui.refocus(Some(node)),
            None => self.ui.focus_quietly(first),
        }
    }

    fn build_bar(&mut self, layer: NodeId) {
        let holder = Node::column()
            .at(0, 0)
            .width(Size::Fixed(self.size.0.max(1)));
        let holder = self.ui.add(layer, holder.height(Size::Fixed(BAR)));
        let front = &self.front;
        // What the kernel says, in this order: what matters most to the one typing.
        let middle = if front.hidden {
            Thing::Sign(Symbol::Lock, "Hidden as you type".into())
        } else if front.admin {
            Thing::Sign(Symbol::Shield, "Administrator".into())
        } else {
            let name = front.program.as_ref().or(front.folder.as_ref());
            Thing::Label(name.map_or("Terminal".into(), |n| ClientText::from(n.as_str()).into()))
        };
        let bar = Bar {
            from: 0,
            left: Vec::new(),
            middle: Some(middle),
            right: Vec::new(),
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
        let mut built = if self.front.admin {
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

    /// What the pill says (tests).
    pub fn pill_text(&self) -> Option<String> {
        Some(match self.passing {
            _ if self.failed => "The shell could not start".into(),
            _ if self.ended => "The shell has ended".into(),
            Some(Passing::Size(n)) => n.to_string(),
            Some(Passing::Says(words)) => words.into(),
            None if self.is_back => "Back to the bottom".into(),
            None => return None,
        })
    }

    fn build_pill(&mut self, layer: NodeId) {
        let Some(words) = self.pill_text() else {
            return;
        };
        let (w, h) = self.size;
        let buttons = self.ended;
        let back = !buttons && self.passing.is_none();
        let text = ClientText::from(words.as_str());
        let wide = self.ui.text_width(&text, TextStyle::LABEL).ceil() as i32;
        let answers = [("Start again", Do::StartAgain), ("Close", Do::CloseWindow)];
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

    /// A question's title and what it says below (tests, and the card).
    fn question_words(&self, question: &Question) -> (String, String) {
        match question {
            Question::Close => {
                let name = self.front.program.as_deref().unwrap_or("A program");
                (
                    "Close this window?".into(),
                    format!("{name} is still running and will be stopped."),
                )
            }
            Question::Paste(text) => {
                let lines = text.lines().count();
                let sudo = text.lines().filter(|l| paste::sudo(l).is_some()).count();
                let title = if lines == 1 {
                    "Paste this line?".into()
                } else {
                    format!("Paste {lines} lines?")
                };
                let mode = self.engine.mode();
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
        let top = if self.has_row() { BAR } else { 0 };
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
        let program = self.front.program.as_deref();
        let name = match question {
            Question::Close => ClientText::from(program.unwrap_or("A program")),
            Question::Paste(_) => ClientText::from(""),
        };
        let bold = self.ui.text_width(&name, TextStyle::HEADER).ceil() as i32;
        const STILL: &str = " is still running and will be stopped.";
        let rest = self.ui.text_width(&STILL.into(), TextStyle::SMALL).ceil() as i32;
        if *question == Question::Close && bold + rest <= inner {
            let row = self.ui.add(card, Node::row().height(Size::Fixed(LINE)));
            let name = Node::label(name).text_style(TextStyle::HEADER);
            self.ui.add(row, name);
            let still = Node::label(STILL).text_style(TextStyle::SMALL);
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
            Question::Close => {
                let button = Node::row()
                    .height(Size::Fixed(controls::CONTROL_HEIGHT))
                    .padding(insets(0, BUTTON_SIDE, 0, BUTTON_SIDE))
                    .align(Align::Center)
                    .radius(BUTTON_RADIUS)
                    .fill(Paint::Overlay(Overlay::Hover))
                    .pressable("Close");
                let id = self.ui.add(row, button);
                let label = Node::label("Close").text_style(TextStyle::HEADER);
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
        let new = Row::new("New window", Do::NewWindow).keys("Ctrl+Shift+N");
        let clear = Row::new("Clear", Do::Clear).keys("Ctrl+Shift+K");
        let size = Entry::Stepper {
            name: "Text size".into(),
            value: self.text.to_string().into(),
            less: ("Smaller text".into(), Do::Smaller),
            more: ("Larger text".into(), Do::Larger),
        };
        let mut own = Vec::new();
        if menu != Menu::Bar {
            let copy = Row::new("Copy", Do::Copy).keys("Ctrl+Shift+C");
            let paste = Row::new("Paste", Do::Paste).keys("Ctrl+Shift+V");
            own.push(Entry::Row(copy.disabled(!self.engine.has_selection())));
            own.push(Entry::Row(paste.disabled(self.shell.is_none())));
        }
        if menu == Menu::Bar || !self.has_row() {
            // Without a bar this is the only menu.
            if !own.is_empty() {
                own.push(Entry::Divider);
            }
            own.extend([Entry::Row(new), Entry::Row(clear), Entry::Divider, size]);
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

fn answer_style(i: usize) -> TextStyle {
    if i == 0 {
        TextStyle::HEADER
    } else {
        TextStyle::LABEL
    }
}
