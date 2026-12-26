// SPDX-License-Identifier: Apache-2.0

//! Building the window (docs/design.md, "CALCULATOR"): the bar with the mode menu and
//! the History button, the display, the keypads, the History pane, Convert, and
//! the menus.

use sash_ui::{
    Text, Ui,
    theme::{Overlay, Surface, TextLevel},
    tree::{Align, Insets, Node, NodeId, Paint, Size, TextStyle},
    window_bar::{self, Bar, Built, Button, HEIGHT as BAR, Thing},
};

use super::{CalcApp, Choice, Control, Menu, MenuKind, Mode, PANE_EXTRA, Pad, glyphs::Glyph};
use crate::{
    eval::{Angle, Const, Func, Op, Post},
    history::When,
    number,
    units::Kind,
};

/// The History pane's head.
const HEAD: i32 = 55;
const BUTTON: i32 = 34;
const RADIUS: f32 = 8.0;
const CHEVRON: i32 = 15;
const DISPLAY_PADDING: i32 = 21;
const EXPRESSION_LINE: i32 = 21;
const RESULT_LINE: i32 = 64;
const RESULT_GAP: i32 = 8;
/// The result's size, then smaller steps while it does not fit (PROPOSAL: the
/// mockup shows only 55).
const RESULT_SIZES: [f32; 5] = [55.0, 44.0, 34.0, 28.0, 21.0];
const ERROR_SIZE: f32 = 26.0;
const CHIP: i32 = 28;
const CHIP_RADIUS: f32 = 7.0;
const PAD_SIDE: i32 = 21;
const GRID_GAP: i32 = 13;
const KEY: i32 = 55;
const KEY_GAP: i32 = 8;
const KEY_RADIUS: f32 = 13.0;
const OP_GLYPH: i32 = 23;
const SCI_GLYPH: i32 = 21;
/// A raised part of a key's label (PROPOSAL: the ramp's 11).
const SUP: f32 = 11.0;
const BASIC_GRID: u16 = 335;
const SCI_GRID: u16 = 220;
const PANE: i32 = 233;
const PANE_HEAD_LEFT: i32 = 21;
const PANE_SIDE: i32 = 13;
const ENTRY_PADDING: i32 = 8;
/// The entries' scroll container.
pub(super) const ENTRIES: &str = "calculator.entries";
const GROUP_GAP: i32 = 13;
/// An entry's height: padding, the sum at 13 and the result at 17 (line 1.3), 2 apart.
const ENTRY: i32 = 2 * ENTRY_PADDING + 17 + 2 + 23;
/// A group's header: 8 above, a line of 13 (1.3), 2 below.
const GROUP_HEAD: i32 = 8 + 17 + 2;
const CONVERT_TOP: i32 = 13;
const ROW: i32 = 55;
const ROW_RADIUS: f32 = 13.0;
const UNIT_CHEVRON: i32 = 13;
const ACTIVE_RING: f32 = 2.0;
pub const MENU_WIDTH: i32 = 196;
pub const MENU_RADIUS: f32 = 13.0;
const MENU_PADDING: i32 = 5;
const CHECK: i32 = 15;
/// Currency menus: codes in columns of this many (PROPOSAL: 31 currencies do not fit
/// one list).
const CURRENCY_COLUMNS: usize = 4;

fn insets(top: i32, right: i32, bottom: i32, left: i32) -> Insets {
    Insets {
        top,
        right,
        bottom,
        left,
    }
}

fn dm(size: f32, weight: u16) -> TextStyle {
    TextStyle::new(size, weight)
}

fn space(w: i32, h: i32) -> Node {
    Node::row().width(Size::Fixed(w)).height(Size::Fixed(h))
}

/// How a key looks.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    /// Digits: white 8%, 21/500.
    Digit,
    /// AC, ( ), %, the operators: white 12%, 17/600.
    Function,
    /// The scientific keys: white 5%, 17/500.
    Science,
    /// "=": the accent.
    Equals,
}

enum Face {
    Text(&'static str),
    Glyph(Glyph, i32),
    /// A label with a raised one after it (xʸ, sin⁻¹: the fonts have no such
    /// superscripts).
    Sup(&'static str, &'static str),
}

impl CalcApp {
    pub(super) fn rebuild_now(&mut self) -> Built<Control> {
        let focused = self.ui.focused();
        let focused_control = focused.and_then(|f| self.control_of(f));
        self.targets.clear();
        let root = self.ui.root();
        let children = self
            .ui
            .tree()
            .get(root)
            .map(|n| n.children().to_vec())
            .unwrap_or_default();
        for c in children {
            self.ui.remove(c);
        }
        let base = self
            .ui
            .add(root, Node::row().width(Size::Flex(1)).height(Size::Flex(1)));
        let main = self.ui.add(
            base,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        let bar = self.build_bar(main);
        // Under the bar the content scrolls when the window is too short for it
        // (the display keeps its lines, the keys their size).
        let body = |app: &mut Self, key: &'static str| {
            app.ui.add(
                main,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Flex(1))
                    .scrolls(key),
            )
        };
        if self.mode == Mode::Convert {
            let body = body(self, "calculator.convert");
            self.build_convert(body);
        } else {
            if self.pane_alone() {
                // No room for both: History takes the window under the bar.
                self.build_pane(main, true);
            } else {
                let body = body(self, "calculator.keys");
                self.build_display(body);
                self.build_keypad(body);
                if self.pane {
                    self.build_pane(base, false);
                }
            }
        }
        let want = self.focus_after.take().or(focused_control);
        if let Some(c) = want {
            let node = self.node_of(&c);
            if node.is_some() {
                self.ui.refocus(node);
            }
        }
        bar
    }

    fn glyph(&self, glyph: Glyph, size: i32, level: TextLevel) -> Node {
        Node::icon(glyph.source()).icon_size(size).level(level)
    }

    // ---- The bar -------------------------------------------------------------------

    /// The window's bar (docs/design.md, "WINDOW BAR"): the mode in the middle, History at
    /// the right; it ends where the History pane starts.
    fn build_bar(&mut self, parent: NodeId) -> Built<Control> {
        let mut right = Vec::new();
        if self.mode != Mode::Convert {
            let button = Button::glyph(Glyph::History.source(), "History", Control::History);
            right.push(Thing::Button(button.on(self.pane).keys("Ctrl+H")));
        }
        let mode = |m: Mode| (m.label().into(), Control::Mode(m));
        let bar = Bar {
            from: 0,
            left: Vec::new(),
            middle: Some(Thing::Choice(window_bar::Choice {
                name: "Mode".into(),
                options: Mode::ALL.into_iter().map(mode).collect(),
                chosen: Mode::ALL.iter().position(|m| *m == self.mode),
                open: Control::ModeMenu,
                is_open: self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Mode),
                always_one: true,
            })),
            right,
            menu: Control::BarMenu,
            has_menu: false,
            menu_open: self.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Bar),
        };
        let (icons, width) = (self.icons.clone(), self.main_width());
        let mut built = window_bar::add_in(&mut self.ui, parent, &icons, &bar, self.bar, width);
        self.targets.extend(built.controls.iter().cloned());
        self.moved = std::mem::take(&mut built.moved);
        built
    }

    // ---- The display ---------------------------------------------------------------

    /// History is open but the window is narrower than its mode and the pane together
    /// (a tile): the pane is shown alone, the History button takes it away again.
    pub fn pane_alone(&self) -> bool {
        self.pane
            && self.mode != Mode::Convert
            && self.size().0 < (self.mode.width() + PANE_EXTRA) as i32
    }

    /// The main column's width (the window less the History pane).
    fn main_width(&self) -> i32 {
        let pane = if self.pane && self.mode != Mode::Convert && !self.pane_alone() {
            PANE + 1
        } else {
            0
        };
        (self.size().0 - pane).max(1)
    }

    /// The text's width at `style` (logical px).
    fn measure(&mut self, text: &str, style: TextStyle) -> i32 {
        let root = self.ui.root();
        let id = self
            .ui
            .add(root, Node::label(text.to_owned()).text_style(style));
        let w = self.ui.natural_size_of(id).0;
        self.ui.remove(id);
        w
    }

    /// `text` as it fits `width` at `style`: its end, with "…" in front when cut (a long
    /// sum shows what was typed last).
    fn fit_tail(&mut self, text: &str, style: TextStyle, width: i32) -> String {
        if self.measure(text, style) <= width {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        // The fewest characters dropped from the front that fit.
        while lo < hi {
            let mid = (lo + hi) / 2;
            let t: String = std::iter::once('…')
                .chain(chars[mid..].iter().copied())
                .collect();
            if self.measure(&t, style) <= width {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        std::iter::once('…')
            .chain(chars[lo..].iter().copied())
            .collect()
    }

    fn build_display(&mut self, parent: NodeId) {
        let display = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(Insets::all(DISPLAY_PADDING)),
        );
        self.ui.add(display, Node::spacer());
        let inner = self.main_width() - 2 * DISPLAY_PADDING;
        let expression = self.expression();
        let expression = self.fit_tail(&expression, dm(17.0, 400), inner);
        let line = self.ui.add(
            display,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(EXPRESSION_LINE))
                .align(Align::Center),
        );
        self.ui.add(line, Node::spacer());
        self.ui.add(
            line,
            Node::label(expression)
                .text_style(dm(17.0, 400))
                .level(TextLevel::Secondary),
        );
        self.ui.add(display, space(1, RESULT_GAP));
        let line = self.ui.add(
            display,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(RESULT_LINE))
                .align(Align::Center),
        );
        let mut room = inner;
        if self.mode == Mode::Scientific {
            let (label, name) = match self.angle {
                Angle::Deg => ("Deg", "Angle unit: degrees"),
                Angle::Rad => ("Rad", "Angle unit: radians"),
            };
            let chip = self.ui.add(
                line,
                Node::row()
                    .height(Size::Fixed(CHIP))
                    .padding(insets(0, 10, 0, 10))
                    .align(Align::Center)
                    .radius(CHIP_RADIUS)
                    .fill(Paint::Overlay(Overlay::Pressed))
                    .pressable(name),
            );
            self.ui
                .add(chip, Node::label(label).text_style(dm(13.0, 600)));
            self.targets.push((chip, Control::Angle));
            room -= self.ui.natural_size_of(chip).0 + 13;
        }
        self.ui.add(line, Node::spacer());
        let text = self.result();
        let style = if self.error.is_some() {
            dm(ERROR_SIZE, 500)
        } else {
            let mut chosen = dm(*RESULT_SIZES.last().unwrap(), 400);
            for size in RESULT_SIZES {
                if self.measure(&text, dm(size, 400)) <= room {
                    chosen = dm(size, 400);
                    break;
                }
            }
            chosen
        };
        let text = self.fit_tail(&text, style, room);
        self.ui.add(line, Node::label(text).text_style(style));
    }

    /// The result's size as drawn (tests: long results shrink).
    pub fn result_size(&mut self) -> f32 {
        let text = self.result();
        let mut room = self.main_width() - 2 * DISPLAY_PADDING;
        if self.mode == Mode::Scientific {
            room -= 13 + 2 * 10 + self.measure("Deg", dm(13.0, 600));
        }
        if self.error.is_some() {
            return ERROR_SIZE;
        }
        for size in RESULT_SIZES {
            if self.measure(&text, dm(size, 400)) <= room {
                return size;
            }
        }
        *RESULT_SIZES.last().unwrap()
    }

    // ---- The keypads ---------------------------------------------------------------

    fn pad_key(&mut self, parent: NodeId, face: Face, name: &str, pad: Pad, look: Look, on: bool) {
        let fill = match look {
            Look::Digit => Paint::Overlay(Overlay::Pressed),
            Look::Function => Paint::Overlay(Overlay::Strong),
            Look::Science if on => Paint::Overlay(Overlay::Strong),
            Look::Science => Paint::Overlay(Overlay::Hover),
            Look::Equals => Paint::Accent,
        };
        let mut node = Node::stack()
            .width(Size::Flex(1))
            .height(Size::Fixed(KEY))
            .align(Align::Center)
            .radius(KEY_RADIUS)
            .fill(fill)
            .pressable(name.to_owned());
        if pad == Pad::Second {
            node = node.checked(on);
            if on {
                node = node.ring(Paint::Token(self.theme.tokens.outline_focused), 1.0);
            }
        }
        let id = self.ui.add(parent, node);
        let level = if look == Look::Equals {
            TextLevel::OnAccent
        } else {
            TextLevel::Primary
        };
        let child = match face {
            Face::Text(t) => {
                let style = match look {
                    Look::Digit => dm(21.0, 500),
                    Look::Function => dm(17.0, 600),
                    Look::Science | Look::Equals => dm(17.0, 500),
                };
                Node::label(t).text_style(style).level(level)
            }
            Face::Glyph(g, size) => self.glyph(g, size, level),
            Face::Sup(base, sup) => {
                let row = self.ui.add(id, Node::row().align(Align::Start));
                self.ui.add(
                    row,
                    Node::label(base).text_style(dm(17.0, 500)).level(level),
                );
                self.ui
                    .add(row, Node::label(sup).text_style(dm(SUP, 500)).level(level));
                self.targets.push((id, Control::Pad(pad)));
                return;
            }
        };
        self.ui.add(id, child);
        self.targets.push((id, Control::Pad(pad)));
    }

    fn grid_row(&mut self, grid: NodeId) -> NodeId {
        self.ui
            .add(grid, Node::row().width(Size::Flex(1)).spacing(KEY_GAP))
    }

    fn build_keypad(&mut self, parent: NodeId) {
        let pad = self.ui.add(
            parent,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(0, PAD_SIDE, PAD_SIDE, PAD_SIDE))
                .spacing(GRID_GAP),
        );
        if self.mode == Mode::Scientific {
            let grid = self.ui.add(
                pad,
                Node::column().width(Size::Flex(SCI_GRID)).spacing(KEY_GAP),
            );
            self.science_keys(grid);
        }
        let grid = self.ui.add(
            pad,
            Node::column()
                .width(Size::Flex(BASIC_GRID))
                .spacing(KEY_GAP),
        );
        self.basic_keys(grid);
    }

    fn science_keys(&mut self, grid: NodeId) {
        use Face::{Glyph as G, Sup as S, Text as T};
        let second = self.second;
        let s = Look::Science;
        let rows: [[(Face, &str, Pad); 3]; 5] = [
            [
                (T("2nd"), "Second functions", Pad::Second),
                (G(Glyph::Pi, SCI_GLYPH), "Pi", Pad::Const(Const::Pi)),
                (T("e"), "Euler's number", Pad::Const(Const::E)),
            ],
            if second {
                [
                    (S("sin", "−1"), "Inverse sine", Pad::Func(Func::Asin)),
                    (S("cos", "−1"), "Inverse cosine", Pad::Func(Func::Acos)),
                    (S("tan", "−1"), "Inverse tangent", Pad::Func(Func::Atan)),
                ]
            } else {
                [
                    (T("sin"), "Sine", Pad::Func(Func::Sin)),
                    (T("cos"), "Cosine", Pad::Func(Func::Cos)),
                    (T("tan"), "Tangent", Pad::Func(Func::Tan)),
                ]
            },
            if second {
                [
                    (S("e", "x"), "e to the power of", Pad::PowerOf(Const::E)),
                    (S("10", "x"), "10 to the power of", Pad::Ten),
                    (T("³√"), "Cube root", Pad::Func(Func::Cbrt)),
                ]
            } else {
                [
                    (T("ln"), "Natural logarithm", Pad::Func(Func::Ln)),
                    (T("log"), "Logarithm", Pad::Func(Func::Log)),
                    (
                        G(Glyph::Sqrt, SCI_GLYPH),
                        "Square root",
                        Pad::Func(Func::Sqrt),
                    ),
                ]
            },
            [
                if second {
                    (T("x³"), "Cube", Pad::Post(Post::Cube))
                } else {
                    (T("x²"), "Square", Pad::Post(Post::Square))
                },
                (S("x", "y"), "Power", Pad::Op(Op::Pow)),
                (T("1/x"), "Reciprocal", Pad::Post(Post::Inverse)),
            ],
            [
                (T("|x|"), "Absolute value", Pad::Func(Func::Abs)),
                (T("x!"), "Factorial", Pad::Post(Post::Factorial)),
                (T("EE"), "Exponent", Pad::Exponent),
            ],
        ];
        for keys in rows {
            let row = self.grid_row(grid);
            for (face, name, pad) in keys {
                let on = pad == Pad::Second && second;
                self.pad_key(row, face, name, pad, s, on);
            }
        }
    }

    fn basic_keys(&mut self, grid: NodeId) {
        use Face::{Glyph as G, Text as T};
        let (f, d) = (Look::Function, Look::Digit);
        let clear = self.clear_label();
        let clear_name = if clear == "C" { "Clear" } else { "All clear" };
        let rows: [[(Face, &str, Pad, Look); 4]; 5] = [
            [
                (T(clear), clear_name, Pad::Clear, f),
                (T("( )"), "Parentheses", Pad::Paren, f),
                (T("%"), "Percent", Pad::Percent, f),
                (G(Glyph::Divide, OP_GLYPH), "Divide", Pad::Op(Op::Div), f),
            ],
            [
                (T("7"), "7", Pad::Digit('7'), d),
                (T("8"), "8", Pad::Digit('8'), d),
                (T("9"), "9", Pad::Digit('9'), d),
                (G(Glyph::Times, OP_GLYPH), "Multiply", Pad::Op(Op::Mul), f),
            ],
            [
                (T("4"), "4", Pad::Digit('4'), d),
                (T("5"), "5", Pad::Digit('5'), d),
                (T("6"), "6", Pad::Digit('6'), d),
                (G(Glyph::Minus, OP_GLYPH), "Subtract", Pad::Op(Op::Sub), f),
            ],
            [
                (T("1"), "1", Pad::Digit('1'), d),
                (T("2"), "2", Pad::Digit('2'), d),
                (T("3"), "3", Pad::Digit('3'), d),
                (G(Glyph::Plus, OP_GLYPH), "Add", Pad::Op(Op::Add), f),
            ],
            [
                (T("0"), "0", Pad::Digit('0'), d),
                (T("."), "Decimal point", Pad::Point, d),
                (
                    G(Glyph::Backspace, OP_GLYPH),
                    "Delete last",
                    Pad::Backspace,
                    d,
                ),
                (
                    G(Glyph::Equals, OP_GLYPH),
                    "Equals",
                    Pad::Equals,
                    Look::Equals,
                ),
            ],
        ];
        for keys in rows {
            let row = self.grid_row(grid);
            for (face, name, pad, look) in keys {
                self.pad_key(row, face, name, pad, look, false);
            }
        }
    }

    // ---- The History pane ----------------------------------------------------------

    fn build_pane(&mut self, parent: NodeId, alone: bool) {
        if !alone {
            self.ui.add(
                parent,
                Node::row()
                    .width(Size::Fixed(1))
                    .height(Size::Flex(1))
                    .fill(Paint::Overlay(Overlay::Pressed)),
            );
        }
        let pane = self.ui.add(
            parent,
            Node::column()
                .width(if alone {
                    Size::Flex(1)
                } else {
                    Size::Fixed(PANE)
                })
                .height(Size::Flex(1))
                .fill(Paint::Token(self.theme.tokens.calculator().pane))
                .radius(0.0),
        );
        let head = self.ui.add(
            pane,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(HEAD))
                .padding(insets(0, PANE_SIDE, 0, PANE_HEAD_LEFT))
                .align(Align::Center),
        );
        self.ui
            .add(head, Node::label("History").text_style(dm(13.0, 600)));
        self.ui.add(head, Node::spacer());
        let clear = self.ui.add(
            head,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 8, 0, 8))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable("Clear history")
                .disabled(self.history.entries.is_empty()),
        );
        self.ui.add(
            clear,
            Node::label("Clear")
                .text_style(dm(13.0, 500))
                .level(TextLevel::Secondary),
        );
        self.targets.push((clear, Control::ClearHistory));
        let list = self.ui.add(
            pane,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(0, PANE_SIDE, 0, PANE_SIDE))
                .align(Align::Stretch),
        );
        if self.history.entries.is_empty() {
            let note = self.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(Insets::all(ENTRY_PADDING)),
            );
            self.ui.add(
                note,
                Node::label("No sums yet")
                    .text_style(dm(13.0, 400))
                    .level(TextLevel::Tertiary),
            );
            return;
        }
        let now = self.now();
        let offset = self.zone_at(now);
        let above = if alone { BAR } else { 0 };
        let n = self.history.entries.len();
        self.history_top = self.history_top.min(n - 1);
        let groups: Vec<When> = (0..n)
            .map(|i| When::of(self.history.entries[n - 1 - i].at, now, offset))
            .collect();
        // The first entry's group stays over the list; the ones below come before
        // their first entry and scroll with it.
        self.group_head(list, groups[self.history_top]);
        let rows = self.ui.add(
            list,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .align(Align::Stretch)
                .scrolls(ENTRIES),
        );
        let ends = |i: usize| groups.get(i + 1).is_some_and(|g| *g != groups[i]);
        let (built, before) = self.ui.place_rows(
            ENTRIES,
            (0..n).map(|i| ENTRY + if ends(i) { GROUP_GAP + GROUP_HEAD } else { 0 }),
            n - 1,
            self.size().1 - above - HEAD - GROUP_HEAD,
            self.history_top,
            std::mem::take(&mut self.history_go),
        );
        if before > 0 {
            self.ui.add(rows, space(1, before));
        }
        for i in built {
            let entry = &self.history.entries[n - 1 - i];
            let (sum, result) = (entry.sum.clone(), number::show(entry.result));
            let inner = PANE - 2 * PANE_SIDE - 2 * ENTRY_PADDING;
            let sum_text = self.fit_tail(&sum, dm(13.0, 400), inner);
            let result_text = self.fit_tail(&result, dm(17.0, 600), inner);
            let e = self.ui.add(
                rows,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(ENTRY))
                    .padding(Insets::all(ENTRY_PADDING))
                    .spacing(2)
                    .align(Align::End)
                    .radius(RADIUS)
                    .pressable(format!("{sum} = {result}")),
            );
            self.ui.add(
                e,
                Node::label(sum_text)
                    .text_style(dm(13.0, 400))
                    .level(TextLevel::Secondary),
            );
            self.ui
                .add(e, Node::label(result_text).text_style(dm(17.0, 600)));
            self.targets.push((e, Control::Entry(i)));
            if ends(i) {
                self.ui.add(rows, space(1, GROUP_GAP));
                self.group_head(rows, groups[i + 1]);
            }
        }
    }

    /// The name of a group of entries ("Today").
    fn group_head(&mut self, list: NodeId, when: When) {
        let h = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(GROUP_HEAD))
                .padding(insets(8, 8, 2, 8)),
        );
        self.ui.add(
            h,
            Node::label(when.label())
                .text_style(dm(13.0, 600))
                .level(TextLevel::Tertiary),
        );
    }

    // ---- Convert -------------------------------------------------------------------

    fn rates_note(&self) -> Option<String> {
        if self.kind != Kind::Currency {
            return None;
        }
        Some(match &self.rates {
            super::RatesState::Ready(r) => format!("Rates from {}", r.day.short()),
            super::RatesState::Waiting => "Getting rates…".into(),
            super::RatesState::Offline => "Offline: no rates yet".into(),
            super::RatesState::Off => return None,
        })
    }

    fn build_convert(&mut self, parent: NodeId) {
        let body = self.ui.add(
            parent,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Flex(1))
                .padding(insets(CONVERT_TOP, PAD_SIDE, PAD_SIDE, PAD_SIDE))
                .align(Align::Stretch),
        );
        let top = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .align(Align::Center),
        );
        let picker = self.ui.add(
            top,
            Node::row()
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 8, 0, 12))
                .spacing(5)
                .align(Align::Center)
                .radius(RADIUS)
                .fill(Paint::Overlay(Overlay::Pressed))
                .pressable(format!("Convert: {}", self.kind.label())),
        );
        self.ui.add(
            picker,
            Node::label(self.kind.label()).text_style(dm(13.0, 500)),
        );
        let chevron = self.glyph(Glyph::Chevron, CHEVRON, TextLevel::Secondary);
        self.ui.add(picker, chevron);
        self.targets.push((picker, Control::KindMenu));
        self.ui.add(top, Node::spacer());
        if let Some(note) = self.rates_note() {
            self.ui.add(
                top,
                Node::label(note)
                    .text_style(dm(13.0, 400))
                    .level(TextLevel::Tertiary),
            );
        }
        self.ui.add(body, space(1, 13));
        for row in 0..2 {
            if row == 1 {
                self.ui.add(body, space(1, KEY_GAP));
            }
            self.conversion_row(body, row);
        }
        self.ui.add(body, Node::spacer());
        let grid = self
            .ui
            .add(body, Node::column().width(Size::Flex(1)).spacing(KEY_GAP));
        use Face::{Glyph as G, Text as T};
        let (f, d) = (Look::Function, Look::Digit);
        let rows: [[(Face, &str, Pad, Look); 4]; 4] = [
            [
                (T("7"), "7", Pad::Digit('7'), d),
                (T("8"), "8", Pad::Digit('8'), d),
                (T("9"), "9", Pad::Digit('9'), d),
                (
                    G(Glyph::Backspace, OP_GLYPH),
                    "Delete last",
                    Pad::Backspace,
                    f,
                ),
            ],
            [
                (T("4"), "4", Pad::Digit('4'), d),
                (T("5"), "5", Pad::Digit('5'), d),
                (T("6"), "6", Pad::Digit('6'), d),
                (T("AC"), "All clear", Pad::Clear, f),
            ],
            [
                (T("1"), "1", Pad::Digit('1'), d),
                (T("2"), "2", Pad::Digit('2'), d),
                (T("3"), "3", Pad::Digit('3'), d),
                (G(Glyph::Swap, SCI_GLYPH), "Swap units", Pad::Swap, f),
            ],
            [
                (T("±"), "Change sign", Pad::Sign, d),
                (T("0"), "0", Pad::Digit('0'), d),
                (T("."), "Decimal point", Pad::Point, d),
                (G(Glyph::Copy, SCI_GLYPH), "Copy result", Pad::Copy, f),
            ],
        ];
        for keys in rows {
            let row = self.grid_row(grid);
            for (face, name, pad, look) in keys {
                self.pad_key(row, face, name, pad, look, false);
            }
        }
    }

    fn conversion_row(&mut self, parent: NodeId, row: usize) {
        let active = row == self.active;
        let mut node = Node::row()
            .width(Size::Flex(1))
            .height(Size::Fixed(ROW))
            .padding(insets(0, 16, 0, 13))
            .align(Align::Center)
            .radius(ROW_RADIUS)
            .fill(Paint::Overlay(Overlay::Pressed));
        if active {
            node = node.ring(Paint::Accent, ACTIVE_RING);
        }
        let id = self.ui.add(parent, node);
        let code = self.units[row].clone();
        let name = self.unit_name(&code);
        let side = if row == 0 { "From" } else { "To" };
        let chip = self.ui.add(
            id,
            Node::column()
                .height(Size::Fixed(ROW - 12))
                .padding(insets(0, 4, 0, 4))
                .align(Align::Start)
                .radius(RADIUS)
                .pressable(format!("{side} unit: {code}, {name}"))
                .disabled(self.unit_choices().is_empty()),
        );
        self.ui.add(chip, Node::spacer());
        let line = self
            .ui
            .add(chip, Node::row().spacing(3).align(Align::Center));
        let shown = if self.kind == Kind::Currency && self.currency_codes().is_empty() {
            "—".to_owned()
        } else {
            code.clone()
        };
        self.ui
            .add(line, Node::label(shown).text_style(dm(13.0, 600)));
        let chevron = self.glyph(Glyph::SmallChevron, UNIT_CHEVRON, TextLevel::Secondary);
        self.ui.add(line, chevron);
        self.ui.add(
            chip,
            Node::label(name)
                .text_style(dm(13.0, 400))
                .level(TextLevel::Secondary),
        );
        self.ui.add(chip, Node::spacer());
        self.targets.push((chip, Control::UnitMenu(row)));
        let value = self.row_text(row);
        let value_name = if active {
            format!("{side}: {value} (typing here)")
        } else {
            format!("{side}: {value}")
        };
        let area = self.ui.add(
            id,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(ROW - 12))
                .padding(insets(0, 4, 0, 8))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(value_name)
                .checked(active),
        );
        self.ui.add(area, Node::spacer());
        let room = self.main_width() - 2 * PAD_SIDE - 16 - 13 - 80;
        let value = self.fit_tail(&value, dm(21.0, 500), room.max(40));
        self.ui
            .add(area, Node::label(value).text_style(dm(21.0, 500)));
        self.targets.push((area, Control::Row(row)));
    }

    // ---- Menus ---------------------------------------------------------------------

    pub fn build_menu(&self, kind: MenuKind) -> Menu {
        let name = match kind {
            MenuKind::Mode => "Mode",
            MenuKind::Bar => "Menu",
            MenuKind::Kind => "Convert",
            MenuKind::Unit(0) => "From unit",
            MenuKind::Unit(_) => "To unit",
        };
        let currency_grid = matches!(kind, MenuKind::Unit(_)) && self.kind == Kind::Currency;
        let mut root = Node::column()
            .padding(Insets::all(MENU_PADDING))
            .align(Align::Stretch)
            .named(name);
        if !currency_grid {
            root = root.group();
        }
        let mut ui = Ui::new(root, self.theme, Surface::Raised);
        ui.set_glass(self.glass);
        let root = ui.root();
        let mut rows = Vec::new();
        let mut current = None;
        let check = |ui: &mut Ui, parent: NodeId, on: bool| {
            let cell = ui.add(
                parent,
                Node::stack()
                    .width(Size::Fixed(CHECK))
                    .height(Size::Fixed(CHECK))
                    .align(Align::Center),
            );
            if on {
                ui.add(
                    cell,
                    Node::icon(Glyph::Check.source())
                        .icon_size(CHECK)
                        .level(TextLevel::Primary),
                );
            }
        };
        let row_node = |label: Text, on: bool| {
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(BUTTON))
                .padding(insets(0, 10, 0, 8))
                .spacing(8)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(label)
                .checked(on)
        };
        match kind {
            MenuKind::Bar => {
                for row in &self.moved {
                    let id = ui.add(root, row_node(row.name.clone(), row.checked == Some(true)));
                    check(&mut ui, id, row.checked == Some(true));
                    let label = Node::label(row.name.clone()).text_style(dm(13.0, 500));
                    ui.add(id, label.width(Size::Flex(1)));
                    rows.push((id, Choice::Do(row.action.clone())));
                }
            }
            MenuKind::Mode => {
                for m in Mode::ALL {
                    let on = m == self.mode;
                    let id = ui.add(root, row_node(m.label().into(), on));
                    check(&mut ui, id, on);
                    ui.add(
                        id,
                        Node::label(m.label())
                            .text_style(dm(13.0, 500))
                            .width(Size::Flex(1)),
                    );
                    ui.add(
                        id,
                        Node::label(m.shortcut())
                            .text_style(dm(13.0, 400))
                            .level(TextLevel::Tertiary),
                    );
                    if on {
                        current = Some(id);
                    }
                    rows.push((id, Choice::Mode(m)));
                }
            }
            MenuKind::Kind => {
                for k in self.kinds() {
                    let on = k == self.kind;
                    let id = ui.add(root, row_node(k.label().into(), on));
                    check(&mut ui, id, on);
                    ui.add(
                        id,
                        Node::label(k.label())
                            .text_style(dm(13.0, 500))
                            .width(Size::Flex(1)),
                    );
                    if on {
                        current = Some(id);
                    }
                    rows.push((id, Choice::Kind(k)));
                }
            }
            MenuKind::Unit(r) => {
                let chosen = self.units[r.min(1)].clone();
                let choices = self.unit_choices();
                if currency_grid {
                    for chunk in choices.chunks(CURRENCY_COLUMNS) {
                        let line = ui.add(root, Node::row().spacing(2));
                        for (code, name) in chunk {
                            let on = *code == chosen;
                            let id = ui.add(
                                line,
                                Node::row()
                                    .height(Size::Fixed(BUTTON))
                                    .padding(insets(0, 10, 0, 8))
                                    .spacing(8)
                                    .align(Align::Center)
                                    .radius(RADIUS)
                                    .pressable(format!("{code}, {name}"))
                                    .checked(on),
                            );
                            check(&mut ui, id, on);
                            ui.add(
                                id,
                                Node::label(code.clone())
                                    .text_style(dm(13.0, 500))
                                    .width(Size::Fixed(34)),
                            );
                            if on {
                                current = Some(id);
                            }
                            rows.push((id, Choice::Unit(code.clone())));
                        }
                    }
                } else {
                    for (code, name) in choices {
                        let on = code == chosen;
                        let id = ui.add(root, row_node(format!("{code}, {name}").into(), on));
                        check(&mut ui, id, on);
                        ui.add(id, Node::label(code.clone()).text_style(dm(13.0, 600)));
                        ui.add(
                            id,
                            Node::label(name)
                                .text_style(dm(13.0, 400))
                                .level(TextLevel::Secondary)
                                .width(Size::Flex(1)),
                        );
                        if on {
                            current = Some(id);
                        }
                        rows.push((id, Choice::Unit(code)));
                    }
                }
            }
        }
        if let Some(c) = current.or(rows.first().map(|(n, _)| *n)) {
            ui.set_focus(Some(c));
        }
        Menu {
            ui,
            surface: 0,
            kind,
            rows,
        }
    }
}
