// SPDX-License-Identifier: Apache-2.0

//! Day and Week: days side by side over the hours, whole days as bars above them, the
//! line for now, and what is being moved or made.

use sash_ui::{
    AccessRole, Node, NodeId, Rect, Size, TextLevel, TextStyle,
    theme::TextLevel as Level,
    tree::{Align, Paint},
};

use super::{
    Area, CalendarApp, HOURS, PANE, STEP, Target, View, What, insets,
    parts::{Look, RADIUS, hairline, vline},
};
use crate::{
    arrange,
    date::{Date, Wall, clock},
    store::{Key, Occurrence},
};

const HOURS_WIDE: i32 = 72;
const HOURS_NARROW: i32 = 60;
const HOUR_WEEK: i32 = 62;
const HOUR_DAY: i32 = 80;
const DAY_NAMES: i32 = 42;
const BAR: i32 = 25;
const BAR_GAP: i32 = 2;
/// Bars above the hours at most; more are behind "N more".
const BARS: usize = 3;
/// An event is this much narrower than its day, from this far in it.
const INSET: (i32, i32) = (2, 8);
/// Between two at once.
const BETWEEN: i32 = 4;
const SMALLEST: i32 = 15;
/// A time chip: its height, and where it ends before the days.
const CHIP: (i32, i32) = (20, 8);

impl CalendarApp {
    /// What is held over the page: a dragged event at its new place, or the event being
    /// made or changed; with the event it is in place of.
    pub(super) fn held(&self) -> Option<(Option<Key>, Occurrence)> {
        if let Some(d) = self.drag.as_ref().filter(|d| d.active) {
            return match &d.grab {
                super::Grab::Move(occ, _) | super::Grab::End(occ) => {
                    let mut moved = occ.clone();
                    (moved.start, moved.end) = (d.start, d.end);
                    Some((Some(occ.key.clone()), moved))
                }
                super::Grab::New(_) => {
                    let draft = crate::store::Draft {
                        calendar: self.store.default_calendar()?.id.clone(),
                        name: "New event".into(),
                        place: String::new(),
                        notes: String::new(),
                        all_day: d.all_day,
                        start: d.start,
                        end: d.end,
                        rule: None,
                    };
                    Some((None, self.store.preview(&draft, None)?))
                }
            };
        }
        // A question about a change shows the change.
        let asked = self.over.iter().rev().find_map(|o| match &o.what {
            What::Which(change) => match change {
                super::Change::Edit(change) => Some((&change.0, &change.1)),
                super::Change::Delete(_) => None,
            },
            _ => None,
        });
        if let Some((was, draft)) = asked {
            let held = self.store.preview(draft, Some(was))?;
            return Some((Some(was.key.clone()), held));
        }
        let e = self.editing.as_ref()?;
        let mut draft = e.draft.clone();
        if draft.name.trim().is_empty() {
            draft.name = "New event".into();
        }
        let held = self.store.preview(&draft, e.was.as_ref())?;
        match &e.was {
            Some(was) if (was.start, was.end) == (held.start, held.end) => None,
            Some(was) => Some((Some(was.key.clone()), held)),
            None => Some((None, held)),
        }
    }

    /// What is on these days, each with how it stands on the page.
    pub(super) fn on_page(&self, from: Date, to: Date) -> Vec<(Occurrence, Look)> {
        let held = self.held();
        let left = held.as_ref().and_then(|h| h.0.as_ref());
        let mut out: Vec<_> = self
            .store
            .occurrences(from, to)
            .into_iter()
            .map(|o| {
                let look = if Some(&o.key) == left {
                    Look::Left
                } else if self.has_pane() && Some(&o.key) == self.selected.as_ref() {
                    Look::Chosen
                } else {
                    Look::Plain
                };
                (o, look)
            })
            .collect();
        if let Some((_, held)) = held
            && held.start.date() <= to
            && held.last_day() >= from
        {
            out.push((held, Look::Held));
        }
        out
    }

    pub(super) fn look_target(&self, occ: &Occurrence, look: Look, day: Date) -> Target {
        if look == Look::Held && occ.key.uid.is_empty() {
            Target::Preview
        } else {
            Target::Event(occ.key.clone(), day)
        }
    }

    pub(super) fn build_hours(&mut self, page: NodeId) {
        let is_day = self.view == View::Day;
        let pane = self.has_pane() && self.selected.is_some();
        let page = if pane {
            let row = self.ui.add(page, super::fill(Node::row()));
            let left = self.ui.add(row, super::fill(Node::column()));
            self.ui.add(row, vline());
            let right = self.ui.add(
                row,
                Node::column()
                    .width(Size::Fixed(PANE))
                    .height(Size::Flex(1))
                    .padding(insets(26, 26, 26, 26))
                    .scrolls("calendar.pane"),
            );
            self.build_pane(right);
            left
        } else {
            page
        };
        let width = self.page_width() - if pane { PANE + 1 } else { 0 };
        let days = if is_day { vec![self.day] } else { self.week() };
        let narrow = width < 760;
        let year = self.day.year();
        if is_day {
            let rest = if self.page_width() < 500 {
                format!("{} {}", self.day.day(), &self.day.month_name()[..3])
            } else if year == self.today().year() {
                format!("{} {}", self.day.day(), self.day.month_name())
            } else {
                self.day.full()
            };
            self.build_heading(page, self.day.day_name().into(), Some(rest));
        } else {
            let (_, week) = self.day.iso_week();
            let rest = if narrow {
                year.to_string()
            } else {
                format!("{year}, week {week}")
            };
            self.build_heading(page, self.day.month_name().into(), Some(rest));
        }

        let hours = if narrow { HOURS_NARROW } else { HOURS_WIDE };
        let across = (width - hours).max(days.len() as i32);
        let column = |i: usize| hours + across * i as i32 / days.len() as i32;
        if !is_day {
            self.build_day_names(page, &days, &column);
        }
        let all = self.on_page(days[0], days[days.len() - 1]);
        self.build_bars(page, &days, &all, hours, across);
        self.ui.add(page, hairline());

        let hour = if is_day { HOUR_DAY } else { HOUR_WEEK };
        let scroll = self
            .ui
            .add(page, super::fill(Node::column()).scrolls(HOURS));
        let board = self.ui.add(
            scroll,
            Node::stack()
                .width(Size::Fixed(width))
                .height(Size::Fixed(24 * hour + 1))
                .align(Align::Start)
                .group()
                .named("Hours"),
        );
        self.build_hour_lines(board, hours, across, hour, &days);
        let ground = self.ui.add(
            board,
            Node::stack()
                .at(hours, 0)
                .width(Size::Fixed(across))
                .height(Size::Fixed(24 * hour))
                .align(Align::Start),
        );
        for (i, day) in days.iter().enumerate() {
            let left = column(i) - hours;
            self.build_day(
                ground,
                *day,
                &all,
                (left, column(i + 1) - hours - left),
                hour,
            );
        }
        self.build_now(board, hours, across, hour, &days);
        self.areas.push(Area::Hours {
            node: ground,
            days,
            hour,
        });
    }

    fn build_day_names(&mut self, page: NodeId, days: &[Date], column: &dyn Fn(usize) -> i32) {
        let today = self.today();
        let row = self.ui.add(
            page,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(DAY_NAMES))
                .align(Align::Start)
                .group()
                .named("Days"),
        );
        for (i, day) in days.iter().enumerate() {
            let width = column(i + 1) - column(i);
            let cell = self.add(
                row,
                Target::Day(*day),
                Node::row()
                    .at(column(i), 2)
                    .height(Size::Fixed(DAY_NAMES - 4))
                    .width(Size::Fixed((width - 6).min(120)))
                    .padding(insets(0, 6, 0, 6))
                    .spacing(8)
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(format!("Open {}", day.long())),
            );
            self.text(
                cell,
                &day.day_name()[..3],
                TextStyle::BODY,
                TextLevel::Secondary,
            );
            let number = day.day().to_string();
            if *day == today {
                let circle = self.ui.add(
                    cell,
                    Node::stack()
                        .width(Size::Fixed(29))
                        .height(Size::Fixed(29))
                        .align(Align::Center)
                        .fill(Paint::Accent)
                        .radius(14.5),
                );
                self.text(circle, number, TextStyle::SUBTITLE, TextLevel::OnAccent);
            } else {
                self.text(cell, number, TextStyle::SUBTITLE, TextLevel::Primary);
            }
        }
    }

    /// Whole days and longer, as bars above the hours.
    fn build_bars(
        &mut self,
        page: NodeId,
        days: &[Date],
        all: &[(Occurrence, Look)],
        hours: i32,
        across: i32,
    ) {
        let (first, last) = (days[0], days[days.len() - 1]);
        let bars: Vec<_> = all
            .iter()
            .filter(|(o, _)| o.is_bar())
            .map(|(o, l)| (o, *l, o.start.date().max(first), o.last_day().min(last)))
            .collect();
        if bars.is_empty() {
            return;
        }
        let spans: Vec<_> = bars.iter().map(|b| (b.2.days(), b.3.days())).collect();
        let lanes = arrange::lanes(&spans);
        let count = lanes.iter().max().map_or(0, |m| m + 1);
        let shown = count.min(BARS);
        let row = self.ui.add(
            page,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(shown as i32 * (BAR + BAR_GAP) + 8))
                .align(Align::Start)
                .group()
                .named("All day"),
        );
        let n = days.len() as i32;
        let x = |day: Date| across * (day.days() - first.days()) as i32 / n;
        let ground = self.ui.add(
            row,
            Node::stack()
                .at(hours, 0)
                .width(Size::Fixed(across))
                .height(Size::Fixed(shown as i32 * (BAR + BAR_GAP) + 8))
                .align(Align::Start),
        );
        let full = |lane: usize| count > BARS && lane + 1 >= BARS;
        for ((occ, look, from, to), lane) in bars.iter().zip(&lanes) {
            if full(*lane) {
                continue;
            }
            let (left, right) = (x(*from) + INSET.0, x(to.plus(1)) - INSET.1 + INSET.0);
            let target = self.look_target(occ, *look, *from);
            let at = Some((left, *lane as i32 * (BAR + BAR_GAP)));
            let size = (Size::Fixed((right - left).max(SMALLEST)), BAR);
            self.event_line(ground, target, occ, at, size, *look, false);
        }
        if count > BARS {
            for day in days {
                let hidden = bars
                    .iter()
                    .zip(&lanes)
                    .filter(|(b, lane)| full(**lane) && (b.2..=b.3).contains(day))
                    .count();
                if hidden > 0 {
                    let at = (x(*day) + INSET.0, (BARS as i32 - 1) * (BAR + BAR_GAP));
                    self.more(ground, *day, hidden, at, BAR);
                }
            }
        }
        self.areas.push(Area::Days {
            node: ground,
            days: days.to_vec(),
        });
    }

    fn build_hour_lines(
        &mut self,
        board: NodeId,
        hours: i32,
        across: i32,
        hour: i32,
        days: &[Date],
    ) {
        // A chip stands where these are: their hour is not written.
        let chips: Vec<i32> = self
            .chips(days)
            .iter()
            .map(|c| c.0 as i32 * hour / 60)
            .collect();
        for h in 0..24 {
            let y = h * hour;
            self.ui.add(
                board,
                Node::row()
                    .at(hours, y)
                    .width(Size::Fixed(across))
                    .height(Size::Fixed(1))
                    .fill(Paint::Hairline)
                    .radius(0.0),
            );
            if h > 0 && chips.iter().all(|c| (c - y).abs() >= 18) {
                let label = clock(i64::from(h) * 60);
                let holder = self.ui.add(
                    board,
                    Node::row()
                        .at(0, y - 9)
                        .width(Size::Fixed(hours - 13))
                        .height(Size::Fixed(18))
                        .align(Align::Center),
                );
                self.ui.add(
                    holder,
                    Node::label(label)
                        .level(Level::Muted)
                        .text_end()
                        .width(Size::Flex(1)),
                );
            }
        }
    }

    /// The times on chips at the left: (minute, whether it is what is held).
    fn chips(&self, days: &[Date]) -> Vec<(i64, bool)> {
        let mut out = Vec::new();
        let now = self.now();
        if days.contains(&now.date()) {
            out.push((now.minute(), false));
        }
        if let Some(d) = self.drag.as_ref().filter(|d| d.active && !d.all_day) {
            let at = match d.grab {
                super::Grab::End(_) => d.end,
                _ => d.start,
            };
            out.push((at.minute(), true));
        }
        out
    }

    fn build_day(
        &mut self,
        ground: NodeId,
        day: Date,
        all: &[(Occurrence, Look)],
        (left, width): (i32, i32),
        hour: i32,
    ) {
        let on = |o: &Occurrence| {
            let from = (o.start.0 - day.at(0).0).div_euclid(60).max(0);
            let to = (o.end.0 - day.at(0).0).div_euclid(60).min(1440);
            (o.start.date() <= day && o.last_day() >= day).then_some((from, to.max(from + STEP)))
        };
        let timed = all.iter().filter(|(o, _)| !o.is_bar());
        // What is held lies over the others, as wide as the day.
        let still: Vec<_> = timed
            .clone()
            .filter(|(_, l)| *l != Look::Held)
            .filter_map(|(o, l)| Some((o, *l, on(o)?)))
            .collect();
        let spans: Vec<_> = still.iter().map(|s| s.2).collect();
        let places = arrange::across(&spans);
        let room = (width - INSET.1).max(1);
        let y = |minute: i64| (minute * i64::from(hour) / 60) as i32;
        let rect = |(from, to): (i64, i64), a: i32, b: i32, gap: i32| {
            let x = left + INSET.0 + room * a / 1000;
            let w = room * (b - a) / 1000 - gap;
            Rect::new(
                x,
                y(from) + 1,
                w.max(1),
                (y(to) - y(from) - 3).max(SMALLEST),
            )
        };
        for ((occ, look, span), place) in still.iter().zip(&places) {
            let gap = if place.neighbour { BETWEEN } else { 0 };
            let at = rect(*span, place.from, place.to, gap);
            let target = self.look_target(occ, *look, day);
            self.event_box(ground, target, occ, at, *look, Self::names_only(at.w));
        }
        for (occ, look) in timed.filter(|(_, l)| *l == Look::Held) {
            if let Some(span) = on(occ) {
                let at = rect(span, 0, 1000, 0);
                let target = self.look_target(occ, *look, day);
                self.event_box(ground, target, occ, at, *look, Self::names_only(at.w));
            }
        }
    }

    /// The line for now, brighter over today, and the times on chips at the left.
    fn build_now(&mut self, board: NodeId, hours: i32, across: i32, hour: i32, days: &[Date]) {
        let colors = self.theme.tokens.calendar();
        let now = self.now();
        if let Some(i) = days.iter().position(|d| *d == now.date()) {
            let y = (now.minute() * i64::from(hour) / 60) as i32;
            let n = days.len() as i32;
            let (from, to) = (across * i as i32 / n, across * (i as i32 + 1) / n);
            for (x, w, h, ink) in [
                (hours, across, 1, colors.now.at(35)),
                (hours + from, to - from, 2, colors.now),
            ] {
                self.ui.add(
                    board,
                    Node::row()
                        .at(x, y)
                        .width(Size::Fixed(w))
                        .height(Size::Fixed(h))
                        .fill(Paint::Token(ink))
                        .radius(1.0),
                );
            }
        }
        for (minute, held) in self.chips(days) {
            let y = (minute * i64::from(hour) / 60) as i32;
            let (fill, ink) = if held {
                (colors.chip, colors.on_chip)
            } else {
                (colors.now, colors.on_now)
            };
            let time = Wall(minute * 60).time();
            let holder = self.ui.add(
                board,
                Node::row()
                    .at(0, (y - CHIP.0 / 2).max(0))
                    .width(Size::Fixed(hours - CHIP.1))
                    .height(Size::Fixed(CHIP.0)),
            );
            self.ui.add(holder, Node::spacer().height(Size::Fixed(1)));
            let chip = self.ui.add(
                holder,
                Node::row()
                    .height(Size::Fixed(CHIP.0))
                    .padding(insets(0, 5, 0, 5))
                    .align(Align::Center)
                    .fill(Paint::Token(fill))
                    .radius(5.0)
                    .access_role(AccessRole::ListItem),
            );
            self.text(chip, time, TextStyle::HEADER, Level::Fixed(ink));
        }
    }

    /// "3 more": the rest of a day that does not fit.
    pub(super) fn more(
        &mut self,
        parent: NodeId,
        day: Date,
        n: usize,
        at: (i32, i32),
        height: i32,
    ) {
        let id = self.add(
            parent,
            Target::More(day),
            Node::row()
                .at(at.0, at.1)
                .height(Size::Fixed(height))
                .padding(insets(0, 7, 0, 7))
                .align(Align::Center)
                .radius(5.0)
                .pressable(format!("{n} more on {}", day.long())),
        );
        self.text(
            id,
            format!("{n} more"),
            TextStyle::HEADER,
            TextLevel::Secondary,
        );
    }

    /// The day view's event beside the day.
    fn build_pane(&mut self, pane: NodeId) {
        let occ = self
            .selected
            .clone()
            .and_then(|k| self.store.occurrence(&k));
        if let Some(occ) = occ {
            self.build_details(pane, &occ, true);
        }
    }
}
