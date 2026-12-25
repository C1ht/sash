// SPDX-License-Identifier: Apache-2.0

//! The clock panel (docs/design.md, "CLOCK PANEL AND NOTIFICATIONS (81)"):
//! the notifications waiting as plain rows, the month in six rows of a steady height, the chosen day's events and the
//! footer, with a line between the parts.
//!
//! A notification's time turns into a close button while the row is pointed at or has
//! the keyboard; a click opens it in its app, a swipe or a drag sideways clears it, and
//! so does Delete. Several from one app are one row until it is clicked. Three rows
//! show, more scroll in their part.
//!
//! Notification text, event names and places are client text: never logged.

use std::{rc::Rc, time::Duration};

use sash_calendar::date::Date;
use sash_text::ClientText;
use sash_ui::{
    Align, IconSource, Input, Insets, Key, Node, NodeId, Paint, Pointer, Size, Text, TextStyle,
    icon::Symbol,
    theme::{Overlay, TextLevel},
};

use super::{
    ListItem, PADDING, Popover, Request, SMALL_BUTTON, SMALL_RADIUS, TILE_RADIUS, Target, WIDTH,
    glyphs::Shape,
    quick::{CIRCLE_GAP, FOOTER_GLYPH, HEADING, SMALL},
    space, symmetric,
};
use crate::notifications::banner::{note_icon, notice_glyph};

const LINE: i32 = 18;
/// The heading: 34 high, its name 8 in; Do not disturb 34 round, 5 to Clear.
const HEAD_LEFT: i32 = 8;
const HEAD_GAP: i32 = 5;
/// A notification: 55 high at least, 9 10 9 8 around it, its icon 34.
const NOTE: i32 = 55;
const NOTE_TOP: i32 = 9;
const NOTE_RIGHT: i32 = 10;
const NOTE_LEFT: i32 = 8;
const NOTE_ICON: i32 = 34;
const NOTICE_GLYPH: i32 = 21;
const WORDS: i32 = WIDTH - 2 * PADDING - NOTE_LEFT - NOTE_RIGHT - NOTE_ICON - CIRCLE_GAP;
/// In an opened group: 47 high, 5 above and below; the app's icon 21.
const GROUPED: i32 = 47;
const GROUPED_TOP: i32 = 5;
const GROUP_ICON: i32 = 21;
const GROUP_GAP: i32 = 8;
/// The time's place while pointed at: 21 square, radius 6, its glyph 13.
const CLOSE: i32 = 21;
const CLOSE_RADIUS: f32 = 6.0;
const CLOSE_GLYPH: i32 = 13;
/// How far something's bar is: 5 high, 7 above and 3 below.
const TRACK: i32 = 5;
const TRACK_RADIUS: f32 = 3.0;
const TRACK_ABOVE: i32 = 7;
const TRACK_BELOW: i32 = 3;
/// Rows shown before the list scrolls, and how high an opened group may make it (the
/// design's own: its line, three of its rows and another notification).
const SHOWN: usize = 3;
const OPENED: i32 = SMALL_BUTTON + 3 * GROUPED + NOTE;
/// The month: the weekdays 25 high, six rows of 31, a day's circle 28, the mark 4.
const WEEKDAYS: i32 = 25;
const WEEK: i32 = 31;
const DAY: i32 = 28;
const MARK: i32 = 4;
const RING: f32 = 1.5;
/// An event: 44 high, its time in 42, 13 apart, lines of 17.
const EVENT: i32 = 44;
const EVENT_TIME: i32 = 42;
const EVENT_GAP: i32 = 13;
const EVENTS: usize = 2;
/// Two clicks on a day this close open Calendar on it (as Files' double click).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// A swipe or a drag clears past this (PROPOSAL); a press becomes a drag at 8.
const SWIPE: f64 = 89.0;
const DRAG: f64 = 8.0;
/// A row let go short of it glides back (the design's motion).
const BACK: Duration = Duration::from_millis(233);
/// Two sideways steps further apart than this are two swipes (PROPOSAL).
const SWIPE_ENDS: Duration = Duration::from_millis(300);

/// Something in the calendars, as the panel shows it. Its words are client text.
#[derive(Clone, PartialEq)]
pub struct DayEvent {
    pub first: Date,
    pub last: Date,
    /// When it starts, in minutes of the first day (None: all day).
    pub minute: Option<i64>,
    pub name: ClientText,
    /// Its place, else the first line of its notes.
    pub detail: ClientText,
}

/// A notification's row: what is pointed at, and what changes then.
pub(super) struct NoteRow {
    id: u32,
    outer: NodeId,
    time: Option<NodeId>,
    close: NodeId,
    lit: bool,
}

/// A row pulled sideways.
struct Pull {
    id: u32,
    /// Where the press was (None: a touchpad's or a wheel's swipe).
    from: Option<(f64, f64)>,
    by: f64,
    at: Duration,
}

#[derive(Default)]
pub(super) struct Clock {
    /// The first of the month shown, and the day chosen (None: today).
    month: Option<Date>,
    chosen: Option<Date>,
    /// What is in the calendars on the days shown (None: not read yet).
    events: Option<Vec<DayEvent>>,
    clicked: Option<(Date, Duration)>,
    pub(super) rows: Vec<NoteRow>,
    grid: Option<NodeId>,
    pull: Option<Pull>,
    /// A press being held: where, and the row under it.
    held: Option<(f64, f64, u32)>,
    pointer: Option<(f64, f64)>,
    now: Duration,
}

impl Clock {
    /// Forgets the nodes (the panel is made again).
    pub(super) fn cleared(&mut self) {
        self.rows.clear();
        self.grid = None;
    }
}

/// The notifications as shown: one block for an app with several.
enum Block {
    One(usize, usize),
    Group(Vec<usize>),
}

impl Popover {
    pub(super) fn today_date(&self) -> Option<Date> {
        let t = self.today?;
        Date::new(t.year, t.month + 1, t.day)
    }

    fn shown_month(&self) -> Date {
        self.clock
            .month
            .or_else(|| self.today_date().map(Date::month_start))
            .unwrap_or(Date::new(1970, 1, 1).unwrap_or(Date::FIRST))
    }

    /// The first and last day in the month's six rows (what the events are asked for).
    pub fn days_shown(&self) -> (Date, Date) {
        let first = self.shown_month().monday();
        (first, first.plus(41))
    }

    /// The day the footer and a double click open: the chosen one, else today.
    pub(super) fn clock_day(&self) -> Option<Date> {
        self.clock.chosen.or_else(|| self.today_date())
    }

    /// The days whose events the panel shows (None: it is no clock panel).
    pub fn days_wanted(&self) -> Option<crate::events::Days> {
        let (from, to) = self.days_shown();
        (self.kind == super::Kind::Calendar).then(|| crate::events::Days {
            from,
            to,
            day: self.clock_day(),
        })
    }

    /// What the calendars hold on `days` (an answer for days no longer wanted is
    /// dropped).
    pub fn set_events(&mut self, days: crate::events::Days, events: Vec<DayEvent>) {
        if self.days_wanted() == Some(days) && self.clock.events.as_ref() != Some(&events) {
            self.clock.events = Some(events);
            self.rebuild();
        }
    }

    fn on_day(&self, day: Date) -> impl Iterator<Item = &DayEvent> {
        self.clock
            .events
            .iter()
            .flatten()
            .filter(move |e| e.first <= day && day <= e.last)
    }

    /// Shows the month `by` further on.
    fn turn_month(&mut self, by: i32) {
        let month = self.shown_month().plus_months(by).month_start();
        self.clock.month = Some(month);
    }

    pub(super) fn build_clock(&mut self, root: NodeId) {
        let blocks = self.blocks();
        // What a small screen has no room for: the events go first, then the third
        // notification, the second, and in the end the panel scrolls.
        let heights: Vec<i32> = blocks.iter().map(|b| self.block_height(b)).collect();
        let open = blocks.iter().any(|b| matches!(b, Block::Group(_)));
        let list = |rows: usize| -> i32 {
            let all: i32 = heights.iter().sum();
            if open {
                all.min(OPENED - (SHOWN - rows) as i32 * NOTE)
            } else {
                heights.iter().take(rows).sum()
            }
        };
        let lines = self.event_rows();
        let events = HEADING + lines as i32 * EVENT + 17;
        let fixed = 2 * PADDING
            + SMALL_BUTTON
            + 17
            + SMALL_BUTTON
            + WEEKDAYS
            + 6 * WEEK
            + 17
            + SMALL_BUTTON;
        let room = self.max_height.unwrap_or(i32::MAX) - fixed;
        let (with_events, rows) = if list(SHOWN) + events <= room {
            (true, SHOWN)
        } else {
            let rows = (1..=SHOWN).rev().find(|&r| list(r) <= room).unwrap_or(1);
            (false, rows)
        };
        self.clock_heading(root);
        if !blocks.is_empty() {
            let all: i32 = heights.iter().sum();
            let height = list(rows);
            let mut part = Node::column()
                .width(Size::Flex(1))
                .align(Align::Stretch)
                .scrolls("notifications")
                .named("Notifications");
            if height < all {
                part = part.height(Size::Fixed(height));
            }
            let part = self.ui.add(root, part);
            for block in blocks {
                match block {
                    Block::One(i, more) => {
                        self.note_row(part, i, more, false);
                    }
                    Block::Group(notes) => {
                        self.group_line(part, notes[0]);
                        for i in notes {
                            self.note_row(part, i, 0, true);
                        }
                    }
                }
            }
        }
        self.line(root, 8, 8);
        self.month(root);
        self.line(root, 8, 8);
        if with_events {
            self.day(root, lines);
            self.line(root, 8, 8);
        }
        let row = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(SMALL_BUTTON))
                .width(Size::Flex(1))
                .align(Align::Center),
        );
        let open = self.calendar_app.then_some(Target::OpenCalendar);
        self.footer_button(row, Shape::Calendar, "Open Calendar", open);
        self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
        if let Some(city) = self.city.clone() {
            self.footer_note(row, city);
        }
    }

    fn clock_heading(&mut self, root: NodeId) {
        let none = self.notes.is_empty();
        let head = self.ui.add(
            root,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_BUTTON))
                .padding(Insets {
                    top: 0,
                    right: 0,
                    bottom: 0,
                    left: HEAD_LEFT,
                })
                .spacing(HEAD_GAP)
                .align(Align::Center),
        );
        self.ui.add(
            head,
            Node::label(if none {
                "No notifications"
            } else {
                "Notifications"
            })
            .text_style(TextStyle::SUBTITLE)
            .width(Size::Flex(1)),
        );
        let on = self.quick.do_not_disturb;
        let mut button = Node::stack()
            .width(Size::Fixed(SMALL_BUTTON))
            .height(Size::Fixed(SMALL_BUTTON))
            .align(Align::Center)
            .radius(SMALL_BUTTON as f32 / 2.0)
            .pressable("Do not disturb")
            .checked(on);
        if on {
            button = button.fill(Paint::Accent);
        }
        let button = self.ui.add(head, button);
        let moon = self.glyph(Shape::Moon, 1.8);
        self.ui.add(
            button,
            Node::icon(moon).icon_size(FOOTER_GLYPH).level(if on {
                TextLevel::OnAccent
            } else {
                TextLevel::Secondary
            }),
        );
        self.targets.push((button, Target::DoNotDisturb));
        if !none {
            self.quiet_button(head, "Clear", SMALL_BUTTON, SMALL_RADIUS, Target::ClearAll);
        }
    }

    /// A word as a button, with no fill of its own: 10 in, secondary.
    fn quiet_button(
        &mut self,
        parent: NodeId,
        label: &'static str,
        height: i32,
        radius: f32,
        target: Target,
    ) -> NodeId {
        let button = self.ui.add(
            parent,
            Node::row()
                .height(Size::Fixed(height))
                .padding(symmetric(0, NOTE_RIGHT))
                .align(Align::Center)
                .radius(radius)
                .pressable(label),
        );
        self.ui.add(
            button,
            Node::label(label)
                .text_style(TextStyle::LABEL)
                .level(TextLevel::Secondary),
        );
        self.targets.push((button, target));
        button
    }

    /// The notifications by app, each app where its first one is (important first,
    /// then the newest).
    fn blocks(&self) -> Vec<Block> {
        let notes = &self.notes;
        let mut done = vec![false; notes.len()];
        let mut out = Vec::new();
        for i in 0..notes.len() {
            if done[i] {
                continue;
            }
            let group: Vec<usize> = (i..notes.len())
                .filter(|&k| !done[k] && notes[k].same_app(&notes[i]))
                .collect();
            for &k in &group {
                done[k] = true;
            }
            done[i] = true;
            let open = self
                .notes_open
                .is_some_and(|id| group.iter().any(|&k| notes[k].id == id));
            out.push(if open && group.len() > 1 {
                Block::Group(group)
            } else {
                Block::One(i, group.len().saturating_sub(1))
            });
        }
        out
    }

    fn block_height(&self, block: &Block) -> i32 {
        match block {
            Block::One(i, more) => note_height(&self.notes[*i], *more, false),
            Block::Group(notes) => {
                SMALL_BUTTON
                    + notes
                        .iter()
                        .map(|&i| note_height(&self.notes[i], 0, true))
                        .sum::<i32>()
            }
        }
    }

    /// An opened app's line: its icon, its name and Show less.
    fn group_line(&mut self, list: NodeId, first: usize) {
        let note = self.notes[first].clone();
        let line = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(SMALL_BUTTON))
                .padding(Insets {
                    top: 0,
                    right: 0,
                    bottom: 0,
                    left: HEAD_LEFT,
                })
                .spacing(GROUP_GAP)
                .align(Align::Center)
                .named(note.app.clone()),
        );
        let icon = self
            .icon_of(&note)
            .unwrap_or_else(|| self.symbol(Symbol::Notifications));
        self.ui.add(line, Node::icon(icon).icon_size(GROUP_ICON));
        self.ui.add(
            line,
            Node::label(note.app.clone())
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        self.quiet_button(line, "Show less", SMALL, SMALL_RADIUS, Target::ShutGroup);
    }

    fn icon_of(&self, note: &ListItem) -> Option<Rc<dyn IconSource>> {
        if note.plate.is_some() {
            return None;
        }
        note.app_icon
            .clone()
            .or_else(|| note_icon(&self.loader, &note.icon))
    }

    /// One notification: `more` others of its app are behind it; `grouped`: under its
    /// app's line, with no icon of its own.
    fn note_row(&mut self, list: NodeId, index: usize, more: usize, grouped: bool) {
        let note = self.notes[index].clone();
        let height = note_height(&note, more, grouped);
        let outer = self.ui.add(
            list,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .radius(TILE_RADIUS),
        );
        let title = if note.summary.is_empty() {
            note.app.clone()
        } else {
            note.summary.clone()
        };
        let top = if grouped { GROUPED_TOP } else { NOTE_TOP };
        // What a screen reader says besides the title: the app, its text, how many more
        // and the time.
        let mut said = note.app.clone();
        if !note.summary.is_empty() && !note.body.is_empty() {
            said = said.suffixed(",").joined(&note.body);
        }
        if more > 0 {
            said = said.suffixed(&format!(", {more} more"));
        }
        if let Some(v) = note.value {
            said = said.suffixed(&format!(", {v}%"));
        }
        if let Some(time) = &note.time {
            said = said.suffixed(&format!(", {time}"));
        }
        let row = self.ui.add(
            outer,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .padding(Insets {
                    top,
                    right: NOTE_RIGHT,
                    bottom: top,
                    left: NOTE_LEFT,
                })
                .spacing(CIRCLE_GAP)
                .align(Align::Start)
                .radius(TILE_RADIUS)
                .pressable(title.clone())
                .description(Text::Client(said)),
        );
        let slot = self.ui.add(
            row,
            Node::stack()
                .width(Size::Fixed(NOTE_ICON))
                .height(Size::Fixed(NOTE_ICON))
                .align(Align::Center),
        );
        if !grouped {
            match self.icon_of(&note) {
                Some(icon) => {
                    self.ui.add(slot, Node::icon(icon).icon_size(NOTE_ICON));
                }
                None => {
                    let symbol = note.plate.unwrap_or(Symbol::Notifications);
                    let glyph = notice_glyph(&self.loader, symbol);
                    self.ui.add(
                        slot,
                        Node::icon(glyph)
                            .icon_size(NOTICE_GLYPH)
                            .level(if note.critical {
                                TextLevel::Danger
                            } else {
                                TextLevel::Primary
                            }),
                    );
                }
            }
        }
        let words = self.ui.add(
            row,
            Node::column().width(Size::Flex(1)).align(Align::Stretch),
        );
        let first = self.ui.add(
            words,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LINE))
                .spacing(GROUP_GAP)
                .align(Align::Center),
        );
        self.ui.add(
            first,
            Node::label(title)
                .text_style(TextStyle::HEADER)
                .width(Size::Flex(1)),
        );
        let time = note.time.clone().map(|t| {
            self.ui
                .add(first, Node::label(t).level(TextLevel::Tertiary))
        });
        if !note.summary.is_empty() && !note.body.is_empty() {
            // One line: its end is cut.
            let line = self
                .ui
                .wrap(&note.body, TextStyle::SMALL, WORDS, 1)
                .into_iter()
                .next()
                .unwrap_or_else(|| note.body.clone());
            self.quiet_line(words, Text::Client(line), TextLevel::Secondary);
        }
        if more > 0 {
            let text = if note.app.is_empty() {
                Text::from(format!("{more} more"))
            } else {
                Text::Client(note.app.prefixed(&format!("{more} more from")))
            };
            self.quiet_line(words, text, TextLevel::Tertiary);
        }
        if let Some(value) = note.value {
            self.ui.add(words, space(TRACK_ABOVE));
            let track = self.ui.add(
                words,
                Node::stack()
                    .width(Size::Fixed(WORDS))
                    .height(Size::Fixed(TRACK))
                    .radius(TRACK_RADIUS)
                    .fill(Paint::Overlay(Overlay::Strong))
                    .named(format!("{value}%")),
            );
            let done = WORDS * i32::from(value.min(100)) / 100;
            if done > 0 {
                self.ui.add(
                    track,
                    Node::row()
                        .width(Size::Fixed(done))
                        .height(Size::Fixed(TRACK))
                        .radius(TRACK_RADIUS)
                        .fill(Paint::Accent)
                        .at(0, 0),
                );
            }
        }
        // The close button in the time's place, 2 up and 3 out as the design has it.
        let close = self.ui.add(
            outer,
            Node::stack()
                .width(Size::Fixed(CLOSE))
                .height(Size::Fixed(CLOSE))
                .align(Align::Center)
                .radius(CLOSE_RADIUS)
                .fill(Paint::Overlay(Overlay::Strong))
                .at(
                    WIDTH - 2 * PADDING - NOTE_RIGHT - CLOSE + 3,
                    top + (LINE - CLOSE) / 2,
                )
                .pressable("Clear notification"),
        );
        let glyph = self.glyph(Shape::Close, 2.0);
        self.ui.add(close, Node::icon(glyph).icon_size(CLOSE_GLYPH));
        self.ui.set_inert(close, true);
        self.ui.fade(close, 0.0, Duration::ZERO, Duration::ZERO);
        self.targets.push((
            row,
            if more > 0 {
                Target::OpenGroup(index)
            } else {
                Target::OpenNote(note.id)
            },
        ));
        self.targets.push((close, Target::Dismiss(note.id)));
        self.clock.rows.push(NoteRow {
            id: note.id,
            outer,
            time,
            close,
            lit: false,
        });
    }

    fn quiet_line(&mut self, words: NodeId, text: Text, level: TextLevel) {
        let row = self.ui.add(
            words,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(LINE))
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(text).level(level).width(Size::Flex(1)));
    }

    /// The month: its name, this week's number, the arrows; the weekdays and six rows.
    fn month(&mut self, root: NodeId) {
        let month = self.shown_month();
        let today = self.today_date();
        let (first, last) = self.days_shown();
        let head = self.ui.add(
            root,
            Node::row()
                .height(Size::Fixed(SMALL_BUTTON))
                .width(Size::Flex(1))
                .padding(Insets {
                    top: 0,
                    right: 0,
                    bottom: 0,
                    left: HEAD_LEFT,
                })
                .align(Align::Center),
        );
        let name = format!("{} {}", month.month_name(), month.year());
        self.ui.add(
            head,
            Node::label(name.clone())
                .text_style(TextStyle::SUBTITLE)
                .width(Size::Flex(1)),
        );
        // This week's number, else the chosen day's or the month's first.
        let week = [today, self.clock.chosen]
            .into_iter()
            .flatten()
            .find(|d| (first..=last).contains(d))
            .unwrap_or(month)
            .iso_week()
            .1;
        self.ui.add(
            head,
            Node::label(format!("Week {week}")).level(TextLevel::Tertiary),
        );
        self.ui.add(head, Node::row().width(Size::Fixed(HEAD_LEFT)));
        for (shape, name, target) in [
            (Shape::Left, "Previous month", Target::PreviousMonth),
            (Shape::Right, "Next month", Target::NextMonth),
        ] {
            let button = self.ui.add(
                head,
                Node::stack()
                    .width(Size::Fixed(SMALL_BUTTON))
                    .height(Size::Fixed(SMALL_BUTTON))
                    .align(Align::Center)
                    .radius(SMALL_RADIUS)
                    .pressable(name),
            );
            let glyph = self.glyph(shape, 2.0);
            self.ui.add(
                button,
                Node::icon(glyph)
                    .icon_size(FOOTER_GLYPH)
                    .level(TextLevel::Secondary),
            );
            self.targets.push((button, target));
        }
        // One tab stop; the arrows move by day and by week (`clock_input`).
        let grid = self.ui.add(
            root,
            Node::column().width(Size::Flex(1)).group().named(name),
        );
        self.clock.grid = Some(grid);
        let days = self.ui.add(grid, Node::row().width(Size::Flex(1)));
        for d in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            let cell = self.ui.add(
                days,
                Node::stack()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(WEEKDAYS))
                    .align(Align::Center),
            );
            self.ui.add(cell, Node::label(d).level(TextLevel::Tertiary));
        }
        let marked: Vec<bool> = (0..42)
            .map(|i| self.on_day(first.plus(i)).next().is_some())
            .collect();
        for week in 0..6 {
            let row = self.ui.add(grid, Node::row().width(Size::Flex(1)));
            for d in 0..7 {
                let i = week * 7 + d;
                let day = first.plus(i);
                self.day_cell(row, day, month, today, marked[i as usize], i as u8);
            }
        }
    }

    fn day_cell(
        &mut self,
        row: NodeId,
        day: Date,
        month: Date,
        today: Option<Date>,
        marked: bool,
        index: u8,
    ) {
        let cell = self.ui.add(
            row,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(WEEK))
                .align(Align::Center),
        );
        let is_today = today == Some(day);
        let chosen = self.clock.chosen == Some(day);
        let mut button = Node::stack()
            .width(Size::Fixed(DAY))
            .height(Size::Fixed(DAY))
            .align(Align::Center)
            .radius(DAY as f32 / 2.0)
            .pressable(day.long())
            .checked(chosen || is_today && self.clock.chosen.is_none());
        button = match (is_today, marked) {
            (true, true) => button.description("Today, with events"),
            (true, false) => button.description("Today"),
            (false, true) => button.description("With events"),
            (false, false) => button,
        };
        if is_today {
            button = button.fill(Paint::Accent);
        }
        if chosen {
            button = button.ring(Paint::Text(TextLevel::Primary), RING);
        }
        let button = self.ui.add(cell, button);
        let other = (day.year(), day.month()) != (month.year(), month.month());
        self.ui.add(
            button,
            Node::label(day.day().to_string())
                .text_style(if is_today {
                    TextStyle::HEADER
                } else {
                    TextStyle::LABEL
                })
                .level(if is_today {
                    TextLevel::OnAccent
                } else if other {
                    TextLevel::Tertiary
                } else {
                    TextLevel::Primary
                }),
        );
        if other && !is_today {
            // The design's 62%: these days are quieter than the month's own.
            self.ui.fade(button, 0.62, Duration::ZERO, Duration::ZERO);
        }
        self.targets.push((button, Target::Day(index)));
        if marked && !is_today {
            // Under the number, 1 past the row's end.
            let holder = self.ui.add(
                cell,
                Node::column()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(WEEK))
                    .align(Align::Center),
            );
            self.ui.add(holder, space(WEEK - MARK));
            self.ui.add(
                holder,
                Node::row()
                    .width(Size::Fixed(MARK))
                    .height(Size::Fixed(MARK))
                    .radius(MARK as f32 / 2.0)
                    .fill(Paint::Accent),
            );
        }
    }

    /// Rows kept for the events, so choosing a day never moves the month: as many as
    /// the fullest day shown has, two at most, one at least.
    fn event_rows(&self) -> usize {
        let (first, _) = self.days_shown();
        let mut most = (0..42)
            .map(|i| self.on_day(first.plus(i)).count())
            .max()
            .unwrap_or(0);
        if let Some(d) = self.clock_day() {
            most = most.max(self.on_day(d).count());
        }
        most.clamp(1, EVENTS)
    }

    /// The chosen day's events (today's while none is chosen).
    fn day(&mut self, root: NodeId, rows: usize) {
        let Some(day) = self.clock_day() else {
            return;
        };
        let name = if self.today_date() == Some(day) {
            "Today".to_owned()
        } else {
            day.long()
        };
        self.heading(root, name.clone(), HEAD_LEFT);
        let events: Vec<DayEvent> = self.on_day(day).cloned().collect();
        let known = self.clock.events.is_some();
        let mut part = Node::column()
            .width(Size::Flex(1))
            .height(Size::Fixed(rows as i32 * EVENT))
            .align(Align::Stretch)
            .named(name);
        if events.len() > rows {
            part = part.scrolls("events");
        }
        let part = self.ui.add(root, part);
        if events.is_empty() {
            let row = self.event_row(part);
            if known {
                self.ui.add(
                    row,
                    Node::label("Nothing planned").level(TextLevel::Secondary),
                );
            }
            return;
        }
        // The time's column: 42, or what the longest needs ("All day", "10:30 PM").
        let times: Vec<String> = events
            .iter()
            .map(|e| match e.minute {
                Some(m) if e.first == day => sash_calendar::date::clock(m),
                _ => "All day".to_owned(),
            })
            .collect();
        let widest = times
            .iter()
            .map(|t| {
                self.ui
                    .text_width(&ClientText::from(t.as_str()), TextStyle::SMALL)
                    .ceil() as i32
            })
            .max()
            .unwrap_or(0)
            .max(EVENT_TIME);
        for (e, time) in events.iter().zip(times) {
            let row = self.event_row(part);
            self.ui.add(
                row,
                Node::label(time)
                    .level(TextLevel::Secondary)
                    .width(Size::Fixed(widest)),
            );
            let words = self.ui.add(row, Node::column().width(Size::Flex(1)));
            let line = |label: Node| label.width(Size::Flex(1)).height(Size::Fixed(LINE - 1));
            self.ui.add(
                words,
                line(Node::label(Text::Client(e.name.clone())).text_style(TextStyle::HEADER)),
            );
            if !e.detail.is_empty() {
                self.ui.add(
                    words,
                    line(Node::label(Text::Client(e.detail.clone())).level(TextLevel::Secondary)),
                );
            }
        }
    }

    fn event_row(&mut self, part: NodeId) -> NodeId {
        self.ui.add(
            part,
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(EVENT))
                .padding(Insets {
                    top: 0,
                    right: NOTE_RIGHT,
                    bottom: 0,
                    left: HEAD_LEFT,
                })
                .spacing(EVENT_GAP)
                .align(Align::Center),
        )
    }

    // ---- What the pointer and the keyboard do ----------------------------------------

    fn note_at(&self, x: f64, y: f64) -> Option<&NoteRow> {
        let hit = self.ui.hit(x, y)?;
        self.clock
            .rows
            .iter()
            .find(|r| self.ui.is_within(hit, r.outer))
    }

    /// The panel's own input: true when the widgets must not see it too.
    pub(super) fn clock_input(&mut self, input: &Input, now: Duration) -> bool {
        self.clock.now = now;
        match input {
            Input::Pointer(Pointer::Motion { x, y }) => {
                self.clock.pointer = Some((*x, *y));
                if let Some((px, py, id)) = self.clock.held
                    && self.clock.pull.is_none()
                    && (x - px).abs() >= DRAG
                    && (x - px).abs() > (y - py).abs()
                {
                    // The press is a drag now: letting go opens nothing.
                    self.ui.pointer(Pointer::Leave, now);
                    self.clock.pull = Some(Pull {
                        id,
                        from: Some((px, py)),
                        by: 0.0,
                        at: now,
                    });
                }
                if let Some(pull) = &mut self.clock.pull
                    && let Some((px, _)) = pull.from
                {
                    pull.by = x - px;
                    let (id, by) = (pull.id, pull.by);
                    if self.motion
                        && let Some(row) = self.clock.rows.iter().find(|r| r.id == id)
                    {
                        self.ui.lift(Some((row.outer, (by as f32, 0.0))));
                    }
                    return true;
                }
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                self.clock.held = self.note_at(*x, *y).map(|r| (*x, *y, r.id));
            }
            Input::Pointer(Pointer::Release { .. }) => {
                self.clock.held = None;
                if let Some(pull) = self.clock.pull.take_if(|p| p.from.is_some()) {
                    self.ui.lift(None);
                    self.let_go(&pull, now);
                    return true;
                }
            }
            Input::Pointer(Pointer::Leave) => {
                self.clock.pointer = None;
                self.clock.held = None;
                if let Some(pull) = self.clock.pull.take_if(|p| p.from.is_some()) {
                    self.ui.lift(None);
                    self.glide_back(&pull, now);
                }
            }
            Input::Pointer(Pointer::ScrollSideways { dx }) => {
                let Some((x, y)) = self.clock.pointer else {
                    return true;
                };
                let Some(id) = self.note_at(x, y).map(|r| r.id) else {
                    return true;
                };
                let mut by = -dx;
                if let Some(p) = &self.clock.pull
                    && p.id == id
                    && now.saturating_sub(p.at) <= SWIPE_ENDS
                {
                    by += p.by;
                }
                let pull = Pull {
                    id,
                    from: None,
                    by,
                    at: now,
                };
                self.let_go(&pull, now);
                self.clock.pull = (by.abs() < SWIPE).then_some(pull);
                return true;
            }
            Input::Key(Key::Delete) => {
                if let Some(f) = self.ui.focused()
                    && let Some(row) = self
                        .clock
                        .rows
                        .iter()
                        .find(|r| self.ui.is_within(f, r.outer))
                {
                    self.asked.push(Request::Dismiss(row.id));
                }
                return true;
            }
            Input::Key(key) => return self.day_key(*key),
            _ => {}
        }
        false
    }

    /// A pulled row let go: cleared when it went far enough, else it glides back.
    fn let_go(&mut self, pull: &Pull, now: Duration) {
        if pull.by.abs() >= SWIPE {
            self.asked.push(Request::Dismiss(pull.id));
        } else {
            self.glide_back(pull, now);
        }
    }

    fn glide_back(&mut self, pull: &Pull, now: Duration) {
        if self.motion
            && let Some(row) = self.clock.rows.iter().find(|r| r.id == pull.id)
        {
            self.ui.slide_by(row.outer, (pull.by as i32, 0), now, BACK);
        }
    }

    /// The arrows among the days: by day and by week, past the ends into the next
    /// month; Page Up and Page Down a month.
    fn day_key(&mut self, key: Key) -> bool {
        let Some(Target::Day(i)) = self.ui.focused().and_then(|f| self.target(f)) else {
            return false;
        };
        let by = match key {
            Key::Left => -1,
            Key::Right => 1,
            Key::Up => -7,
            Key::Down => 7,
            Key::PageUp | Key::PageDown => {
                self.turn_month(if key == Key::PageUp { -1 } else { 1 });
                self.rebuild();
                return true;
            }
            _ => return false,
        };
        let day = self.days_shown().0.plus(i64::from(i) + by);
        let (first, last) = self.days_shown();
        if !(first..=last).contains(&day) {
            self.turn_month(if by < 0 { -1 } else { 1 });
            self.rebuild();
        }
        let index = (day.days() - self.days_shown().0.days()).clamp(0, 41) as u8;
        let node = self.node_of(Target::Day(index));
        self.ui.set_focus(node);
        true
    }

    /// The row pointed at, or with the keyboard, shows its close button for its time.
    pub(super) fn sync_rows(&mut self) {
        let hover = self.ui.hovered();
        let focus = self.ui.focus_visible().then(|| self.ui.focused()).flatten();
        for i in 0..self.clock.rows.len() {
            let r = &self.clock.rows[i];
            let (outer, close, time) = (r.outer, r.close, r.time);
            let within = |n: Option<NodeId>| n.is_some_and(|n| self.ui.is_within(n, outer));
            let lit = within(hover) || within(focus);
            // The row stays lit while its close button is what is pointed at.
            let on_close = lit && hover == Some(close);
            self.ui.set_decor(
                outer,
                sash_ui::Decor {
                    fill: on_close.then_some(Paint::Overlay(Overlay::Hover)),
                    radius: Some(TILE_RADIUS),
                    ring: None,
                },
            );
            if self.clock.rows[i].lit == lit {
                continue;
            }
            self.clock.rows[i].lit = lit;
            let (now, at) = (self.clock.now, Duration::ZERO);
            self.ui.set_inert(close, !lit);
            self.ui.fade(close, if lit { 1.0 } else { 0.0 }, now, at);
            if let Some(time) = time {
                self.ui.fade(time, if lit { 0.0 } else { 1.0 }, now, at);
            }
        }
    }

    /// A day was clicked: its events show; today goes back to today; the second of two
    /// clicks opens Calendar on it.
    pub(super) fn day_clicked(&mut self, index: u8, out: &mut Vec<Request>) {
        let day = self.days_shown().0.plus(i64::from(index));
        let now = self.clock.now;
        let double = self
            .clock
            .clicked
            .is_some_and(|(d, at)| d == day && now.saturating_sub(at) <= DOUBLE_CLICK);
        self.clock.clicked = (!double).then_some((day, now));
        self.clock.chosen = (self.today_date() != Some(day)).then_some(day);
        if double && self.calendar_app {
            out.push(Request::OpenCalendar(Some(day)));
        }
    }

    pub(super) fn open_calendar(&self) -> Request {
        Request::OpenCalendar(self.clock_day())
    }

    /// The arrows beside the month.
    pub(super) fn month_clicked(&mut self, by: i32) {
        self.turn_month(by);
    }

    /// The wheel over the month: a month a notch. Whether it did.
    pub(super) fn month_wheel(&mut self, rows: i32) -> bool {
        let over = self
            .clock
            .pointer
            .zip(self.clock.grid)
            .is_some_and(|((_, y), g)| {
                self.ui.tree().get(g).is_some_and(|n| {
                    let r = n.rect();
                    // Its name's row counts too.
                    (r.y - SMALL_BUTTON..r.bottom()).contains(&(y as i32))
                })
            });
        if over && rows != 0 {
            self.turn_month(rows.signum());
        }
        over && rows != 0
    }
}

/// How high a notification's row is: its lines, and the bar of something under way.
fn note_height(note: &ListItem, more: usize, grouped: bool) -> i32 {
    let body = !note.summary.is_empty() && !note.body.is_empty();
    let lines = 1 + i32::from(body) + i32::from(more > 0);
    let bar = if note.value.is_some() {
        TRACK_ABOVE + TRACK + TRACK_BELOW
    } else {
        0
    };
    let (least, around) = if grouped {
        (GROUPED, GROUPED_TOP)
    } else {
        (NOTE, NOTE_TOP)
    };
    (2 * around + lines * LINE + bar).max(least)
}
