// SPDX-License-Identifier: Apache-2.0

//! What opens over the page: an event's details, everything on a day, the new event's
//! line, every field of an event, the repeat editor, the day picker, lists, the menu on
//! an event, a calendar's editor, the question about a repeating event, and the note at
//! the bottom.

use std::rc::Rc;

use sash_theme::CalendarColor;
use sash_ui::{
    AccessRole, Node, NodeId, Rect, Size, Symbol, Text, TextLevel, TextStyle,
    controls::Tone,
    theme::{Overlay, TextLevel as Level},
    tree::{Align, Insets, Paint},
};

use super::{
    BAR, CalendarApp, Kind, ListOf, PickFor, STEP, Target, View, What, client,
    frame::CELL,
    insets,
    parts::{
        CONTROL, Look, RADIUS, ROW_GLYPH, Tints, day_words, from_now, gap, hairline, length,
        when_words,
    },
};
use crate::{
    date::{Date, Wall, clock},
    phrase,
    repeat::{DAYS, Freq, Rule},
    store::{Key, MAX_NAME, Occurrence, Source, nth_weekday},
};

/// Kept from the window's edges, and between a card and what it opened from.
const EDGE: i32 = 8;
const DETAILS: i32 = 343;
const LINE_CARD: i32 = 386;
const FORM: i32 = 440;
const DAY_LIST: i32 = 280;
const MENU: i32 = 233;
const LIST_HEIGHT: i32 = 300;
/// The words before a form's fields.
const LABEL: i32 = 89;
const FIELD_HEIGHT: i32 = 55;
/// The field's own room before and after its text.
const FIELD_INSET: (i32, i32) = (21, 13);

/// A new line in the notes, which are edited on one line.
pub(super) const NEW_LINE: &str = "↵";

enum Side {
    Beside,
    Below,
}

pub(super) struct ListRow {
    label: Text,
    detail: Option<String>,
    color: Option<CalendarColor>,
    pub chosen: bool,
}

impl ListRow {
    fn new(label: impl Into<Text>, chosen: bool) -> Self {
        Self {
            label: label.into(),
            detail: None,
            color: None,
            chosen,
        }
    }
}

/// The unit of a repeat, one or several.
fn unit(freq: Freq, n: u32) -> &'static str {
    match (freq, n == 1) {
        (Freq::Daily, true) => "day",
        (Freq::Daily, false) => "days",
        (Freq::Weekly, true) => "week",
        (Freq::Weekly, false) => "weeks",
        (Freq::Monthly, true) => "month",
        (Freq::Monthly, false) => "months",
        (Freq::Yearly, true) => "year",
        (Freq::Yearly, false) => "years",
    }
}

const FREQS: [Freq; 4] = [Freq::Daily, Freq::Weekly, Freq::Monthly, Freq::Yearly];

impl CalendarApp {
    pub(super) fn build_over(&mut self, layer: NodeId, i: usize) {
        let from = self.over[i].from.clone();
        enum Is {
            Details(Key),
            DayList(Date),
            Editor,
            Repeat(Rule),
            Pick(PickFor, Date),
            List(ListOf),
            Menu(Key, Option<(i32, i32)>),
            BarMenu(super::BarMenu),
            Which(bool),
            Add,
            Calendar,
        }
        let is = match &self.over[i].what {
            What::Details(k) => Is::Details(k.clone()),
            What::DayList(d) => Is::DayList(*d),
            What::Editor => Is::Editor,
            What::Repeat(r) => Is::Repeat(r.clone()),
            What::Pick(p, m) => Is::Pick(*p, *m),
            What::List(l) => Is::List(*l),
            What::Menu(k, at) => Is::Menu(k.clone(), *at),
            What::BarMenu(which) => Is::BarMenu(*which),
            What::Which(c) => Is::Which(matches!(c, super::Change::Delete(_))),
            What::Add => Is::Add,
            What::Calendar(_) => Is::Calendar,
        };
        let anchor = self.anchor(&from);
        match is {
            Is::Details(key) => {
                let card = self.card(layer, DETAILS, "Event");
                if let Some(occ) = self.store.occurrence(&key) {
                    self.build_details(card, &occ, false);
                } else {
                    self.text(
                        card,
                        "That is not there any more",
                        TextStyle::SMALL,
                        TextLevel::Secondary,
                    );
                }
                self.place(card, anchor, Side::Beside);
            }
            Is::DayList(day) => {
                let card = self.card(layer, DAY_LIST, "Everything on this day");
                self.build_day_list(card, day);
                self.place(card, anchor, Side::Beside);
            }
            Is::Editor => {
                let full = self.editing.as_ref().is_some_and(|e| e.full);
                let anchor = self
                    .node_of(&Target::Preview)
                    .and_then(|n| self.ui.tree().get(n))
                    .map(Node::rect)
                    .filter(|r| r.w > 0 && r.h > 0)
                    .or(anchor);
                let card = if full {
                    self.build_form(layer)
                } else {
                    self.build_line(layer)
                };
                self.place(card, anchor, Side::Beside);
            }
            Is::Repeat(rule) => {
                let card = self.build_repeat(layer, &rule);
                self.place(card, None, Side::Beside);
            }
            Is::Pick(which, month) => {
                let card = self.build_picker(layer, which, month);
                self.place(card, anchor, Side::Below);
            }
            Is::List(list) => {
                let card = self.build_list(layer, list, anchor);
                self.place(card, anchor, Side::Below);
            }
            Is::Menu(key, at) => {
                let at = at.map(|(x, y)| Rect::new(x, y, 0, 0)).or(anchor);
                let card = self.build_menu(layer, &key);
                self.place(card, at, Side::Below);
            }
            Is::BarMenu(which) => self.build_bar_menu(layer, which, anchor),
            Is::Which(delete) => {
                // Not over the bar: the compositor's buttons stay there.
                let (w, h) = self.size;
                self.ui.add(
                    layer,
                    Node::stack()
                        .at(0, BAR)
                        .width(Size::Fixed(w))
                        .height(Size::Fixed((h - BAR).max(1)))
                        .fill(Paint::Scrim)
                        .radius(0.0),
                );
                let card = self.build_which(layer, delete);
                self.place(card, None, Side::Below);
            }
            Is::Add => {
                let card = self.build_add(layer);
                self.place(card, anchor, Side::Below);
            }
            Is::Calendar => {
                let card = self.build_calendar(layer);
                self.place(card, anchor, Side::Below);
            }
        }
    }

    /// Where a control stands (None: nowhere on the window).
    fn anchor(&self, target: &Target) -> Option<Rect> {
        let rect = self.ui.tree().get(self.node_of(target)?)?.rect();
        (rect.w > 0 && rect.h > 0).then_some(rect)
    }

    /// An empty card, 21 inside.
    fn card(&mut self, layer: NodeId, width: i32, name: &'static str) -> NodeId {
        self.card_with(layer, width, name, Insets::all(21), 21.0)
    }

    fn card_with(
        &mut self,
        layer: NodeId,
        width: i32,
        name: &'static str,
        padding: Insets,
        radius: f32,
    ) -> NodeId {
        let width = width.min(self.size.0 - 2 * EDGE);
        self.ui.add(
            layer,
            Node::column()
                .at(0, 0)
                .width(Size::Fixed(width))
                .padding(padding)
                .fill(Paint::Popover)
                .radius(radius)
                .ring(Paint::Hairline, 1.0)
                .scrolls("calendar.card")
                .named(name)
                .access_role(AccessRole::Dialog),
        )
    }

    /// Puts a card by what it opened from, inside the window; it scrolls when it is
    /// higher than that, and it never covers the bar (the compositor's buttons are over
    /// it). With no anchor it stands in the middle.
    fn place(&mut self, card: NodeId, anchor: Option<Rect>, side: Side) {
        let (w, h) = self.size;
        let (cw, ch) = self.ui.natural_size_of(card);
        let least = self
            .ui
            .tree()
            .get(card)
            .and_then(|n| match n.height {
                Size::Fixed(h) => Some(h),
                _ => None,
            })
            .unwrap_or(ch);
        let top = BAR + EDGE;
        let ch = least.min(h - top - EDGE);
        let (x, y) = match (anchor, side) {
            (None, _) => ((w - cw) / 2, (h + BAR - ch) / 2),
            (Some(a), Side::Beside) => {
                let x = if a.right() + EDGE + cw + EDGE <= w {
                    a.right() + EDGE
                } else if a.x - EDGE - cw >= EDGE {
                    a.x - EDGE - cw
                } else {
                    (w - cw) / 2
                };
                (x, a.y)
            }
            (Some(a), Side::Below) => {
                let below = a.bottom() + 5;
                let y = if below + ch + EDGE <= h || a.y - 5 - ch < top {
                    below
                } else {
                    a.y - 5 - ch
                };
                (a.x, y)
            }
        };
        let x = x.min(w - EDGE - cw).max(EDGE);
        let y = y.min(h - EDGE - ch).max(top);
        self.ui.set_height(card, Size::Fixed(ch));
        self.ui.set_at(card, x, y);
    }

    /// A row of a card: a glyph and what it is about.
    fn card_row(&mut self, card: NodeId, symbol: Symbol) -> NodeId {
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(6, 0, 6, 0))
                .spacing(13),
        );
        let icon = self.symbol(symbol);
        self.ui.add(
            row,
            Node::icon(icon)
                .icon_size(ROW_GLYPH)
                .level(Level::Secondary),
        );
        self.ui
            .add(row, Node::column().width(Size::Flex(1)).spacing(2))
    }

    /// The user's text over as many lines as it needs, `most` at most.
    fn lines(
        &mut self,
        parent: NodeId,
        text: &str,
        style: TextStyle,
        level: TextLevel,
        width: i32,
        most: usize,
    ) {
        let mut left = most;
        for part in text.split('\n') {
            if left == 0 {
                return;
            }
            let lines = self.ui.wrap(&client(part).shaped(), style, width, left);
            left -= lines.len().min(left);
            if lines.is_empty() {
                self.ui.add(parent, gap(8));
            }
            for line in lines {
                self.ui.add(
                    parent,
                    Node::label(line)
                        .text_style(style)
                        .level(level)
                        .width(Size::Fixed(width)),
                );
            }
        }
    }

    // ---- An event --------------------------------------------------------------------

    pub(super) fn build_details(&mut self, card: NodeId, occ: &Occurrence, pane: bool) {
        let inner = if pane {
            super::PANE - 52
        } else {
            DETAILS.min(self.size.0 - 2 * EDGE) - 42
        };
        let now = self.now();
        let head = self
            .ui
            .add(card, Node::row().width(Size::Flex(1)).spacing(8));
        let title = self.ui.add(head, Node::column().width(Size::Flex(1)));
        let room = if pane { inner - CONTROL - 8 } else { inner };
        let name = self.name_of(occ).to_owned();
        self.lines(title, &name, TextStyle::TITLE, TextLevel::Primary, room, 3);
        if pane {
            self.bare_square(head, Target::Close, Symbol::Close, "Close", CONTROL);
        }
        self.ui.add(card, gap(8));

        let row = self.card_row(card, Symbol::Clock);
        let when = when_words(occ.start, occ.end, occ.all_day, now.date());
        self.lines(
            row,
            &when,
            TextStyle::SMALL,
            TextLevel::Primary,
            inner - 30,
            2,
        );
        if let Some(words) = from_now(occ, now) {
            self.text(row, words, TextStyle::SMALL, TextLevel::Secondary);
        }
        let event = occ.event.clone();
        if let Some(rule) = &event.rule {
            let row = self.card_row(card, Symbol::Restart);
            let words = self.rule_words(rule, event.first_day());
            self.lines(
                row,
                &words,
                TextStyle::SMALL,
                TextLevel::Primary,
                inner - 30,
                3,
            );
        } else if event.unknown_rule {
            let row = self.card_row(card, Symbol::Restart);
            let words = "It repeats in a way Calendar does not know. Only this day shows.";
            self.lines(
                row,
                words,
                TextStyle::SMALL,
                TextLevel::Secondary,
                inner - 30,
                2,
            );
        }
        if !event.place.trim().is_empty() {
            let row = self.card_row(card, Symbol::Location);
            self.lines(
                row,
                &event.place,
                TextStyle::SMALL,
                TextLevel::Primary,
                inner - 30,
                3,
            );
        }
        let calendar = self
            .store
            .calendar(&occ.key.calendar)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let row = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(6, 0, 6, 0))
                .spacing(13)
                .align(Align::Center),
        );
        self.swatch(row, occ.color, ROW_GLYPH, 5.0);
        self.ui
            .add(row, Node::label(client(&calendar)).width(Size::Flex(1)));
        let fixed = !self.store.can_change(&occ.key);
        if fixed {
            let holidays = self
                .store
                .calendar(&occ.key.calendar)
                .is_some_and(|c| c.source == Source::Holidays);
            let (symbol, words) = if holidays {
                (Symbol::Flag, "A public holiday in Denmark. Read only")
            } else {
                (Symbol::World, "Follows a link, read only")
            };
            let row = self.card_row(card, symbol);
            self.lines(
                row,
                words,
                TextStyle::SMALL,
                TextLevel::Secondary,
                inner - 30,
                2,
            );
        }
        if !event.notes.trim().is_empty() {
            self.ui.add(card, gap(8));
            self.ui.add(
                card,
                Node::label("Notes")
                    .text_style(TextStyle::HEADER)
                    .access_role(AccessRole::Heading(3)),
            );
            self.ui.add(card, gap(5));
            let notes = self
                .ui
                .add(card, Node::column().width(Size::Flex(1)).spacing(5));
            let most = if pane { 55 } else { 8 };
            self.lines(
                notes,
                &event.notes,
                TextStyle::SMALL,
                TextLevel::Secondary,
                inner,
                most,
            );
        }
        if fixed {
            // The pane has its own way to close.
            if !pane {
                self.ui.add(card, gap(13));
                let close = self.button(card, Target::Close, "Close", Tone::Plain);
                self.ui.set_width(close, Size::Fixed(inner));
            }
            return;
        }
        self.ui.add(card, gap(13));
        let buttons = self
            .ui
            .add(card, Node::row().width(Size::Flex(1)).spacing(8));
        let edit = self.button(buttons, Target::Edit, "Edit", Tone::Plain);
        self.ui.set_width(edit, Size::Fixed(inner - CONTROL - 8));
        self.square(buttons, Target::Delete, Symbol::Trash, "Delete");
    }

    /// A repeat in words with its end: "Every week on Monday, until 18 December 2026".
    fn rule_words(&self, rule: &Rule, start: Date) -> String {
        let mut words = rule.words(start);
        match (rule.count, rule.until) {
            (Some(1), _) => words.push_str(", once"),
            (Some(n), _) => words.push_str(&format!(", {n} times")),
            (_, Some(until)) => {
                words.push_str(&format!(", until {}", self.until_day(until).full()));
            }
            _ => {}
        }
        words
    }

    fn build_day_list(&mut self, card: NodeId, day: Date) {
        let head = self
            .ui
            .add(card, Node::row().spacing(8).align(Align::Center));
        self.text(
            head,
            day.day().to_string(),
            TextStyle::DISPLAY,
            TextLevel::Primary,
        );
        self.text(head, day.day_name(), TextStyle::SMALL, TextLevel::Secondary);
        self.ui.add(card, gap(8));
        let list = self
            .ui
            .add(card, Node::column().width(Size::Flex(1)).spacing(3));
        let mut all = self.store.occurrences(day, day);
        all.sort_by_key(|o| (!o.is_bar(), o.start));
        for occ in &all {
            let target = Target::Event(occ.key.clone(), day);
            self.event_line(
                list,
                target,
                occ,
                None,
                (Size::Flex(1), 29),
                Look::Plain,
                true,
            );
        }
        self.ui.add(card, gap(13));
        let open = self.button(card, Target::Day(day), "Open the day", Tone::Plain);
        let width = DAY_LIST.min(self.size.0 - 2 * EDGE) - 42;
        self.ui.set_width(open, Size::Fixed(width));
    }

    // ---- A new event -------------------------------------------------------------------

    /// The line, what it was understood as, and the way to every field.
    fn build_line(&mut self, layer: NodeId) -> NodeId {
        let width = LINE_CARD.min(self.size.0 - 2 * EDGE);
        let card = self.card_with(layer, LINE_CARD, "New event", insets(8, 0, 21, 0), 21.0);
        let Some(e) = &self.editing else { return card };
        let (line, draft) = (e.line.clone(), e.draft.clone());
        let today = self.today();
        let spans = phrase::read(&line, today).spans;
        let field = self.ui.add(
            card,
            Node::stack()
                .width(Size::Fixed(width))
                .height(Size::Fixed(FIELD_HEIGHT))
                .align(Align::Start),
        );
        // Behind the words, where the field draws them.
        let room = width - FIELD_INSET.1;
        let mut tints = Vec::new();
        for span in spans {
            let mut at = |to: usize| {
                let text = client(&line[..to]).shaped();
                FIELD_INSET.0 + self.ui.text_width(&text, TextStyle::LARGE).round() as i32
            };
            let (a, b) = (at(span.start), at(span.end));
            if a < room {
                tints.push((a - 2, (b + 2).min(room)));
            }
        }
        let color = self.theme.tokens.accent.at(28);
        self.ui.add(
            field,
            Node::stack()
                .at(0, 0)
                .width(Size::Fixed(width))
                .height(Size::Fixed(FIELD_HEIGHT))
                .painter(Rc::new(Tints {
                    color,
                    spans: tints,
                    height: 29,
                })),
        );
        self.add_field(
            field,
            Target::Line,
            Node::text_field("What and when", None)
                .bare()
                .at(0, 0)
                .width(Size::Fixed(width))
                .limit(MAX_NAME),
            &line,
        );
        let body = self.ui.add(
            card,
            Node::column()
                .width(Size::Flex(1))
                .padding(insets(0, 21, 0, 21)),
        );
        self.ui.add(body, hairline());
        self.ui.add(body, gap(8));
        if line.is_empty() {
            self.text(
                body,
                "For example: Dinner with Maya Sunday at 17:30",
                TextStyle::SMALL,
                TextLevel::Secondary,
            );
            self.ui.add(body, gap(5));
        }

        // When: each part opens its picker.
        let row = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(40))
                .spacing(5)
                .align(Align::Center),
        );
        self.row_glyph(row, Symbol::Clock);
        let (first, last) = (draft.start.date(), Wall(draft.end.0 - 1).date());
        let several = draft.all_day && last > first;
        let day = |d: Date| {
            if several || d.year() != today.year() {
                d.short(today.year())
            } else {
                day_words(d, today)
            }
        };
        self.word(row, Target::Pick(PickFor::Start), "Day", day(first));
        if several {
            self.text(row, "to", TextStyle::SMALL, TextLevel::Secondary);
            self.word(row, Target::Pick(PickFor::End), "Last day", day(last));
        } else if draft.all_day {
            self.text(row, "All day", TextStyle::SMALL, TextLevel::Secondary);
        } else {
            self.word(
                row,
                Target::List(ListOf::StartTime),
                "Starts",
                draft.start.time(),
            );
            self.text(row, "to", TextStyle::SMALL, TextLevel::Secondary);
            self.word(row, Target::List(ListOf::EndTime), "Ends", draft.end.time());
        }
        if let Some(rule) = &draft.rule {
            let row = self.ui.add(
                body,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CONTROL))
                    .spacing(5)
                    .align(Align::Center),
            );
            self.row_glyph(row, Symbol::Restart);
            let words = self.rule_words(rule, first);
            self.ui.add(row, Node::label(words).width(Size::Flex(1)));
        }
        let row = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(40))
                .spacing(5)
                .align(Align::Center),
        );
        self.row_glyph(row, Symbol::Location);
        self.add_field(
            row,
            Target::Place,
            Node::text_field("Add a place", None)
                .small()
                .width(Size::Flex(1))
                .limit(MAX_NAME),
            &draft.place,
        );
        let row = self.ui.add(
            body,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(40))
                .spacing(5)
                .align(Align::Center),
        );
        self.row_glyph(row, Symbol::Calendar);
        self.calendar_dropdown(row, &draft.calendar, 168);
        self.ui.add(body, gap(13));
        let buttons = self
            .ui
            .add(body, Node::row().width(Size::Flex(1)).spacing(8));
        self.button(buttons, Target::MoreOptions, "More options", Tone::Plain);
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        self.button(buttons, Target::Close, "Cancel", Tone::Plain);
        self.button(buttons, Target::Save, "Add", Tone::Accent);
        card
    }

    fn row_glyph(&mut self, row: NodeId, symbol: Symbol) {
        let icon = self.symbol(symbol);
        self.ui.add(
            row,
            Node::icon(icon)
                .icon_size(ROW_GLYPH)
                .level(Level::Secondary),
        );
        self.ui.add(row, gap(3));
    }

    /// A word that opens its picker.
    fn word(&mut self, row: NodeId, target: Target, name: &'static str, text: String) {
        let open = self.over.iter().any(|o| o.from == target);
        let id = self.add(
            row,
            target,
            Node::row()
                .height(Size::Fixed(29))
                .padding(insets(0, 8, 0, 8))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(6.0)
                .pressable(name)
                .access_role(AccessRole::ComboBox)
                .value_text(text.clone())
                .expanded(open),
        );
        self.text(id, text, TextStyle::LABEL, TextLevel::Primary);
    }

    fn calendar_dropdown(&mut self, row: NodeId, id: &str, width: i32) {
        let (name, color) = self
            .store
            .calendar(id)
            .map(|c| (c.name.clone(), Some(c.color)))
            .unwrap_or_default();
        self.dropdown(
            row,
            Target::List(ListOf::Calendar),
            "Calendar",
            client(&name),
            color,
            width,
        );
    }

    /// A form's row: its label, and room for its fields.
    fn form_row(&mut self, form: NodeId, label: &'static str, wide: i32) -> NodeId {
        let row = self.ui.add(
            form,
            Node::row()
                .width(Size::Flex(1))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui.add(
            row,
            Node::label(label)
                .level(TextLevel::Secondary)
                .width(Size::Fixed(wide - 8)),
        );
        row
    }

    fn form(&mut self, layer: NodeId, title: &'static str) -> NodeId {
        let card = self.card_with(layer, FORM, title, Insets::all(26), 21.0);
        self.ui.add(
            card,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(2)),
        );
        self.ui.add(card, gap(13));
        self.ui
            .add(card, Node::column().width(Size::Flex(1)).spacing(10));
        card
    }

    /// The last thing added to a form: its rows.
    fn rows_of(&self, card: NodeId) -> NodeId {
        self.ui
            .tree()
            .get(card)
            .and_then(|n| n.children().last().copied())
            .unwrap_or(card)
    }

    /// Every field of an event.
    fn build_form(&mut self, layer: NodeId) -> NodeId {
        let Some(e) = &self.editing else {
            return self.card(layer, FORM, "Event");
        };
        let (new, draft) = (e.was.is_none(), e.draft.clone());
        let unknown = e.was.as_ref().is_some_and(|w| w.event.unknown_rule);
        let card = self.form(layer, if new { "New event" } else { "Change event" });
        let rows = self.rows_of(card);
        let year = self.today().year();
        let field = |app: &mut Self, target, label, hint: &'static str, text: &str, most| {
            let row = app.form_row(rows, label, LABEL);
            app.add_field(
                row,
                target,
                Node::text_field(hint, None)
                    .small()
                    .width(Size::Flex(1))
                    .limit(most),
                text,
            );
        };
        field(self, Target::Name, "Name", "Name", &draft.name, MAX_NAME);
        field(
            self,
            Target::Place,
            "Place",
            "Place",
            &draft.place,
            MAX_NAME,
        );
        let row = self.form_row(rows, "", LABEL);
        self.check(row, Target::AllDay, "All day", draft.all_day);
        let last = if draft.all_day {
            Wall(draft.end.0 - 1).date()
        } else {
            draft.end.date()
        };
        for (label, pick, name, day, list, time) in [
            (
                "Starts",
                PickFor::Start,
                "First day",
                draft.start.date(),
                ListOf::StartTime,
                draft.start.time(),
            ),
            (
                "Ends",
                PickFor::End,
                "Last day",
                last,
                ListOf::EndTime,
                draft.end.time(),
            ),
        ] {
            let row = self.form_row(rows, label, LABEL);
            self.dropdown(row, Target::Pick(pick), name, day.short(year), None, 0);
            if !draft.all_day {
                self.dropdown(row, Target::List(list), label, time, None, 96);
            }
        }
        let row = self.form_row(rows, "Repeats", LABEL);
        let words = match &draft.rule {
            None if unknown => "In its own way".to_owned(),
            None => "Does not repeat".to_owned(),
            Some(rule) => self.rule_words(rule, draft.start.date()),
        };
        self.dropdown(row, Target::List(ListOf::Repeat), "Repeats", words, None, 0);
        let row = self.form_row(rows, "Calendar", LABEL);
        self.calendar_dropdown(row, &draft.calendar, 0);
        let notes = draft.notes.replace('\n', NEW_LINE);
        field(
            self,
            Target::Notes,
            "Notes",
            "Notes (Enter starts a new line)",
            &notes,
            crate::store::MAX_NOTES,
        );
        let buttons = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 0, 0))
                .spacing(8),
        );
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        self.button(buttons, Target::Close, "Cancel", Tone::Plain);
        let save = if new { "Add" } else { "Save" };
        self.button(buttons, Target::Save, save, Tone::Accent);
        card
    }

    fn check(&mut self, parent: NodeId, target: Target, label: &'static str, on: bool) {
        let icons = self.loader.clone();
        let id = sash_ui::controls::add_checkbox(&mut self.ui, parent, label, on, &icons);
        self.targets.push((id, target));
    }

    // ---- Repeats, days and lists ---------------------------------------------------------

    fn build_repeat(&mut self, layer: NodeId, rule: &Rule) -> NodeId {
        let start = self
            .editing
            .as_ref()
            .map_or(self.day, |e| e.draft.start.date());
        let card = self.form(layer, "Repeat");
        let rows = self.rows_of(card);
        let row = self.form_row(rows, "Every", LABEL);
        self.dropdown(
            row,
            Target::List(ListOf::Interval),
            "How many",
            rule.interval.to_string(),
            None,
            72,
        );
        let words = unit(rule.freq, rule.interval);
        self.dropdown(row, Target::List(ListOf::Unit), "Of what", words, None, 130);
        if rule.freq == Freq::Weekly {
            // Seven days want more room than the other rows leave them.
            let label = LABEL - 26;
            let row = self.form_row(rows, "On", label);
            let days = self.ui.add(row, Node::row().spacing(3));
            let room = FORM.min(self.size.0 - 2 * EDGE) - 52 - label - 18;
            for (i, name) in DAYS.iter().enumerate() {
                let on = if rule.days.is_empty() {
                    start.weekday() == i as u8
                } else {
                    rule.days.iter().any(|d| d.1 == i as u8)
                };
                let id = self.add(
                    days,
                    Target::OnDay(i as u8),
                    Node::stack()
                        .width(Size::Fixed((room / 7).min(42)))
                        .height(Size::Fixed(CONTROL))
                        .align(Align::Center)
                        .fill(if on {
                            Paint::Accent
                        } else {
                            Paint::Overlay(Overlay::Pressed)
                        })
                        .radius(RADIUS)
                        .pressable(*name)
                        .checked(on),
                );
                let level = if on {
                    TextLevel::OnAccent
                } else {
                    TextLevel::Secondary
                };
                self.text(id, &name[..3], TextStyle::HEADER, level);
            }
        }
        if rule.freq == Freq::Monthly {
            let row = self.form_row(rows, "On", LABEL);
            let at = Rule {
                interval: 1,
                ..rule.clone()
            };
            let words = at.words(start);
            let words = words
                .strip_prefix("Every month on ")
                .unwrap_or(&words)
                .to_owned();
            self.dropdown(row, Target::List(ListOf::OnKind), "On", words, None, 210);
        }
        let row = self.form_row(rows, "Until", LABEL);
        let until = match (rule.count, rule.until) {
            (Some(1), _) => "After 1 time".to_owned(),
            (Some(n), _) => format!("After {n} times"),
            (_, Some(until)) => self.until_day(until).full(),
            _ => "Forever".to_owned(),
        };
        self.dropdown(row, Target::List(ListOf::Until), "Until", until, None, 210);
        self.ui.add(card, gap(21));
        let words = format!("{}.", self.rule_words(rule, start));
        let width = FORM.min(self.size.0 - 2 * EDGE) - 52;
        self.lines(
            card,
            &words,
            TextStyle::SMALL,
            TextLevel::Secondary,
            width,
            3,
        );
        let buttons = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 0, 0))
                .spacing(8),
        );
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        self.button(buttons, Target::Close, "Cancel", Tone::Plain);
        self.button(buttons, Target::RepeatDone, "Done", Tone::Accent);
        card
    }

    fn build_picker(&mut self, layer: NodeId, which: PickFor, month: Date) -> NodeId {
        let name = match which {
            PickFor::Start => "First day",
            PickFor::End => "Last day",
            PickFor::Until => "Until",
            PickFor::Copy => "Copy to",
        };
        let card = self.card_with(layer, 7 * CELL + 26, name, Insets::all(13), 13.0);
        if which == PickFor::Copy {
            let head = self.ui.add(card, Node::row().padding(insets(0, 0, 5, 10)));
            self.text(head, "Copy to", TextStyle::SMALL, TextLevel::Secondary);
        }
        let chosen = match which {
            PickFor::Copy => self.about_under().map(|o| o.start.date()),
            PickFor::Until => self
                .repeat_mut()
                .and_then(|r| r.until)
                .map(|u| self.until_day(u)),
            PickFor::Start => self.editing.as_ref().map(|e| e.draft.start.date()),
            PickFor::End => self.editing.as_ref().map(|e| {
                if e.draft.all_day {
                    Wall(e.draft.end.0 - 1).date()
                } else {
                    e.draft.end.date()
                }
            }),
        };
        // With none chosen, a day no month has shown.
        self.month_grid(card, month, Some(chosen.unwrap_or(Date::FIRST)));
        self.ui.add(card, gap(8));
        let row = self.ui.add(card, Node::row().spacing(5));
        self.button(row, Target::PickToday, "Today", Tone::Plain);
        self.button(row, Target::PickMonday, "Next Monday", Tone::Plain);
        card
    }

    /// The event the menu under the picker is about.
    fn about_under(&self) -> Option<Occurrence> {
        self.over.iter().rev().find_map(|o| match &o.what {
            What::Menu(key, _) => self.store.occurrence(key),
            _ => None,
        })
    }

    pub(super) fn list_rows(&self, list: ListOf) -> Vec<ListRow> {
        let start = self
            .editing
            .as_ref()
            .map_or(self.day, |e| e.draft.start.date());
        let rule = self.over.iter().rev().find_map(|o| match &o.what {
            What::Repeat(rule) => Some(rule),
            _ => None,
        });
        match list {
            ListOf::Views => View::SHOWN
                .iter()
                .map(|v| ListRow::new(v.name(), *v == self.view))
                .collect(),
            ListOf::Calendar => {
                let chosen = self.editing.as_ref().map(|e| e.draft.calendar.clone());
                self.writable()
                    .into_iter()
                    .map(|(id, name, color)| ListRow {
                        color: Some(color),
                        ..ListRow::new(client(&name), Some(id) == chosen)
                    })
                    .collect()
            }
            ListOf::StartTime => {
                let at = self
                    .editing
                    .as_ref()
                    .map(|e| e.draft.start.minute() / STEP * STEP);
                (0..1440 / STEP)
                    .map(|i| ListRow::new(clock(i * STEP), Some(i * STEP) == at))
                    .collect()
            }
            ListOf::EndTime => {
                let Some(e) = &self.editing else {
                    return Vec::new();
                };
                let long = e.draft.end.since(e.draft.start);
                (1..=1440 / STEP)
                    .map(|i| ListRow {
                        detail: Some(length(i * STEP)),
                        ..ListRow::new(e.draft.start.plus(i * STEP).time(), i * STEP == long)
                    })
                    .collect()
            }
            ListOf::Repeat => {
                let rule = self.editing.as_ref().and_then(|e| e.draft.rule.as_ref());
                let plain = rule.and_then(|r| {
                    FREQS
                        .iter()
                        .position(|f| *r == Rule::every(*f, 1))
                        .map(|i| i + 1)
                });
                let chosen = plain.unwrap_or(if rule.is_some() { 5 } else { 0 });
                [
                    "Does not repeat",
                    "Every day",
                    "Every week",
                    "Every month",
                    "Every year",
                    "Another way…",
                ]
                .iter()
                .enumerate()
                .map(|(i, t)| ListRow::new(*t, i == chosen))
                .collect()
            }
            ListOf::Interval => {
                let chosen = rule.map_or(1, |r| r.interval);
                // One read from a file may be longer.
                (1..=30.max(chosen))
                    .map(|n| ListRow::new(n.to_string(), n == chosen))
                    .collect()
            }
            ListOf::Unit => {
                let (freq, n) = rule.map_or((Freq::Weekly, 1), |r| (r.freq, r.interval));
                FREQS
                    .iter()
                    .map(|f| ListRow::new(unit(*f, n), *f == freq))
                    .collect()
            }
            ListOf::OnKind => {
                let days = rule.map(|r| r.days.as_slice()).unwrap_or_default();
                let (nth, last) = (nth_weekday(start, false), nth_weekday(start, true));
                let words = |n: i16| {
                    let mut r = Rule::every(Freq::Monthly, 1);
                    r.days = vec![(n, start.weekday())];
                    let words = r.words(start);
                    words
                        .strip_prefix("Every month on ")
                        .unwrap_or(&words)
                        .to_owned()
                };
                let mut rows = vec![
                    ListRow::new(format!("day {}", start.day()), days.is_empty()),
                    ListRow::new(words(nth), days == [(nth, start.weekday())]),
                ];
                if last == -1 {
                    rows.push(ListRow::new(words(last), days == [(last, start.weekday())]));
                }
                rows
            }
            ListOf::Until => {
                let (count, until) = rule.map_or((None, None), |r| (r.count, r.until));
                let mut rows = vec![
                    ListRow::new("Forever", count.is_none() && until.is_none()),
                    ListRow::new("A day…", count.is_none() && until.is_some()),
                ];
                if let Some(n) = count {
                    rows.push(ListRow::new(format!("After {n} times"), true));
                }
                rows
            }
        }
    }

    fn build_list(&mut self, layer: NodeId, list: ListOf, anchor: Option<Rect>) -> NodeId {
        let rows = self.list_rows(list);
        let least = match list {
            ListOf::EndTime => 180,
            ListOf::Interval => 72,
            ListOf::StartTime | ListOf::Views => 110,
            _ => 168,
        };
        let width = anchor.map_or(least, |a| a.w.max(least)).min(388);
        let card = self.card_with(layer, width, "Choices", Insets::all(5), 13.0);
        let height = (rows.len() as i32 * CONTROL + 10).min(LIST_HEIGHT);
        for (i, row) in rows.into_iter().enumerate() {
            let mut node = Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(CONTROL))
                .padding(insets(0, 10, 0, 10))
                .spacing(8)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(row.label.clone())
                .checked(row.chosen)
                .access_role(AccessRole::MenuItemRadio);
            if row.chosen {
                node = node.fill(Paint::Overlay(Overlay::Strong));
            }
            let id = self.add(card, Target::Row(i), node);
            if let Some(c) = row.color {
                self.swatch(id, c, ROW_GLYPH, 5.0);
            }
            self.ui.add(
                id,
                Node::label(row.label)
                    .text_style(TextStyle::LABEL)
                    .width(Size::Flex(1)),
            );
            if let Some(detail) = row.detail {
                self.text(id, detail, TextStyle::SMALL, TextLevel::Secondary);
            }
        }
        self.ui.set_height(card, Size::Fixed(height));
        card
    }

    // ---- The menu on an event --------------------------------------------------------------

    fn build_menu(&mut self, layer: NodeId, key: &Key) -> NodeId {
        let card = self.ui.add(
            layer,
            Node::column()
                .at(0, 0)
                .width(Size::Fixed(MENU))
                .padding(Insets::all(5))
                .fill(Paint::Popover)
                .radius(13.0)
                .ring(Paint::Hairline, 1.0)
                .scrolls("calendar.card")
                .named("Event")
                .access_role(AccessRole::Menu),
        );
        let row = |app: &mut Self, target, label: &'static str, key: &'static str, level| {
            let id = app.add(
                card,
                target,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CONTROL))
                    .padding(insets(0, 10, 0, 10))
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(label)
                    .access_role(AccessRole::MenuItem),
            );
            app.ui.add(
                id,
                Node::label(label)
                    .text_style(TextStyle::LABEL)
                    .level(level)
                    .width(Size::Flex(1)),
            );
            app.text(id, key, TextStyle::SMALL, TextLevel::Muted);
        };
        let divider = |app: &mut Self| {
            let line = app.ui.add(
                card,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(insets(5, 10, 5, 10)),
            );
            app.ui.add(line, hairline());
        };
        row(self, Target::Open, "Open", "Enter", TextLevel::Primary);
        if !self.store.can_change(key) {
            return card;
        }
        row(self, Target::Edit, "Edit", "E", TextLevel::Primary);
        row(
            self,
            Target::Copy,
            "Copy to another day",
            "",
            TextLevel::Primary,
        );
        divider(self);
        let head = self.ui.add(card, Node::row().padding(insets(3, 10, 5, 10)));
        self.text(head, "Calendar", TextStyle::SMALL, TextLevel::Secondary);
        let calendars = self.writable();
        // Seven to a row.
        for part in calendars.chunks(7) {
            let line = self
                .ui
                .add(card, Node::row().padding(insets(0, 0, 3, 10)).spacing(2));
            for (id, name, color) in part {
                let chosen = *id == key.calendar;
                self.color_choice(
                    line,
                    Target::MoveTo(id.clone()),
                    client(name),
                    *color,
                    29,
                    chosen,
                );
            }
        }
        divider(self);
        row(self, Target::Delete, "Delete", "Del", TextLevel::Danger);
        card
    }

    fn color_choice(
        &mut self,
        parent: NodeId,
        target: Target,
        name: impl Into<Text>,
        color: CalendarColor,
        size: i32,
        chosen: bool,
    ) {
        let id = self.add(
            parent,
            target,
            Node::stack()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size))
                .align(Align::Center)
                .fill(Paint::Token(color.color()))
                .radius(RADIUS)
                .pressable(name)
                .checked(chosen)
                .access_role(AccessRole::RadioButton),
        );
        if chosen {
            let tick = self.symbol(Symbol::Check);
            let ink = self.theme.tokens.calendar().on_color;
            self.ui.add(
                id,
                Node::icon(tick)
                    .icon_size(ROW_GLYPH)
                    .level(Level::Fixed(ink)),
            );
        }
    }

    // ---- The question, a calendar, the note --------------------------------------------------

    fn build_which(&mut self, layer: NodeId, delete: bool) -> NodeId {
        let (title, words) = if delete {
            (
                "Delete a repeating event",
                "Only the one on this day, or every one of them?",
            )
        } else {
            (
                "Change a repeating event",
                "Only the one on this day, or every one of them?",
            )
        };
        let card = self.card_with(layer, FORM, title, Insets::all(26), 21.0);
        self.ui.add(
            card,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(2)),
        );
        self.ui.add(card, gap(8));
        self.text(card, words, TextStyle::SMALL, TextLevel::Secondary);
        let buttons = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(26, 0, 0, 0))
                .spacing(8),
        );
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        self.button(buttons, Target::Close, "Cancel", Tone::Plain);
        let tone = if delete { Tone::Danger } else { Tone::Plain };
        self.button(buttons, Target::All, "All of them", tone);
        let tone = if delete { Tone::Danger } else { Tone::Accent };
        self.button(buttons, Target::This, "Only this one", tone);
        card
    }

    /// The ways to add a calendar.
    fn build_add(&mut self, layer: NodeId) -> NodeId {
        let padding = insets(21, 8, 8, 8);
        let card = self.card_with(layer, DETAILS, "Add a calendar", padding, 21.0);
        let head = self.ui.add(card, Node::row().padding(insets(0, 13, 8, 13)));
        self.ui.add(
            head,
            Node::label("Add a calendar")
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(2)),
        );
        let has = self.store.has_holidays();
        for (target, symbol, name, words, off) in [
            (
                Target::AddEmpty,
                Symbol::Calendar,
                super::HERE,
                "An empty one, for your own events",
                false,
            ),
            (
                Target::AddLink,
                Symbol::World,
                "By link",
                "Follow one on the internet, read only",
                false,
            ),
            (
                Target::AddHolidays,
                Symbol::Flag,
                "Danish holidays",
                if has {
                    "Added already"
                } else {
                    "The public holidays, read only"
                },
                has,
            ),
        ] {
            let row = self.add(
                card,
                target,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(FIELD_HEIGHT))
                    .padding(insets(0, 13, 0, 13))
                    .spacing(13)
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(name)
                    .disabled(off),
            );
            let icon = self.symbol(symbol);
            self.ui.add(
                row,
                Node::icon(icon)
                    .icon_size(ROW_GLYPH)
                    .level(Level::Secondary),
            );
            let both = self
                .ui
                .add(row, Node::column().width(Size::Flex(1)).spacing(2));
            let level = if off {
                TextLevel::Secondary
            } else {
                TextLevel::Primary
            };
            for (text, style, level) in [
                (name, TextStyle::HEADER, level),
                (words, TextStyle::SMALL, TextLevel::Secondary),
            ] {
                self.ui.add(
                    both,
                    Node::label(text)
                        .text_style(style)
                        .level(level)
                        .width(Size::Flex(1)),
                );
            }
        }
        card
    }

    fn build_calendar(&mut self, layer: NodeId) -> NodeId {
        let card = self.card(layer, DETAILS, "Calendar");
        let inner = DETAILS.min(self.size.0 - 2 * EDGE) - 42;
        let Some(edit) = self.calendar_mut() else {
            return card;
        };
        let (id, kind, name, color, default) = (
            edit.id.clone(),
            edit.kind,
            edit.name.clone(),
            edit.color,
            edit.default,
        );
        let (address, wrong) = (edit.address.clone(), edit.wrong);
        self.ui.add(
            card,
            Node::label(match (&id, kind) {
                (Some(_), _) => "Change calendar",
                (None, Kind::Link) => "Calendar by link",
                (None, _) => "New calendar",
            })
            .text_style(TextStyle::TITLE)
            .access_role(AccessRole::Heading(2)),
        );
        self.ui.add(card, gap(13));
        let words = |app: &mut Self, text: &str, level| {
            app.lines(card, text, TextStyle::SMALL, level, inner, 4);
        };
        if kind == Kind::Link {
            self.add_field(
                card,
                Target::Address,
                Node::text_field("Address", None)
                    .small()
                    .width(Size::Flex(1))
                    .limit(crate::link::MAX_ADDRESS),
                &address,
            );
            self.ui.add(card, gap(8));
            match wrong {
                Some(wrong) => words(self, wrong, TextLevel::Danger),
                None => words(
                    self,
                    "The link its owner shares (iCal or webcal). Anyone who has it can \
                     read the calendar.",
                    TextLevel::Secondary,
                ),
            }
            self.ui.add(card, gap(13));
        }
        let hint = if kind == Kind::Link {
            "Name (its own if left empty)"
        } else {
            "Name"
        };
        self.add_field(
            card,
            Target::CalendarName,
            Node::text_field(hint, None)
                .small()
                .width(Size::Flex(1))
                .limit(MAX_NAME),
            &name,
        );
        self.ui.add(card, gap(13));
        let row = self.ui.add(
            card,
            Node::row()
                .spacing(5)
                .group()
                .named("Colour")
                .access_role(AccessRole::RadioGroup),
        );
        for c in CalendarColor::ALL {
            self.color_choice(row, Target::Color(c), c.name(), c, 33, c == color);
        }
        self.ui.add(card, gap(13));
        // The one new events go to stays it until another is chosen.
        let is = id.is_some() && self.store.default_calendar().map(|d| &d.id) == id.as_ref();
        match kind {
            Kind::Here if is => {
                self.text(
                    card,
                    "New events go here",
                    TextStyle::SMALL,
                    TextLevel::Secondary,
                );
            }
            Kind::Here => {
                self.check(card, Target::NewEventsHere, "New events go here", default);
            }
            Kind::Link => {
                let state = id
                    .as_ref()
                    .and_then(|i| self.store.calendar(i))
                    .map(|c| self.link_words(c));
                let text = state.unwrap_or_else(|| "Its events are read only here".into());
                words(self, &text, TextLevel::Secondary);
            }
            Kind::Holidays => words(
                self,
                "Worked out on this computer, read only. Great Prayer Day is left out \
                 from 2024 on.",
                TextLevel::Secondary,
            ),
        }
        let buttons = self.ui.add(
            card,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(21, 0, 0, 0))
                .spacing(8),
        );
        if id.is_some() {
            self.button(buttons, Target::RemoveCalendar, "Remove", Tone::Danger);
        }
        self.ui.add(buttons, Node::spacer().height(Size::Fixed(1)));
        self.button(buttons, Target::Close, "Cancel", Tone::Plain);
        let done = if id.is_some() { "Done" } else { "Add" };
        self.button(buttons, Target::CalendarDone, done, Tone::Accent);
        card
    }

    pub(super) fn build_note(&mut self, layer: NodeId) {
        let Some(note) = &self.note else { return };
        let (text, undo) = (note.text, note.undo && self.store.can_undo());
        let pill = self.ui.add(
            layer,
            Node::row()
                .at(0, 0)
                .height(Size::Fixed(47))
                .padding(insets(0, if undo { 6 } else { 21 }, 0, 21))
                .spacing(13)
                .align(Align::Center)
                .fill(Paint::Popover)
                .radius(13.0)
                .ring(Paint::Hairline, 1.0),
        );
        self.text(pill, text, TextStyle::LABEL, TextLevel::Primary);
        if undo {
            self.button(pill, Target::Undo, "Undo", Tone::Plain);
        }
        let (w, _) = self.ui.natural_size_of(pill);
        self.ui
            .set_at(pill, (self.size.0 - w) / 2, self.size.1 - 47 - 21);
    }
}
