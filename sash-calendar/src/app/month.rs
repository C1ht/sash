// SPDX-License-Identifier: Apache-2.0

//! Month: six weeks of days with a line for each event, trips running across, and what
//! does not fit behind "N more". Year: twelve small months coloured by what is on.

use std::collections::HashMap;

use sash_theme::CalendarColor;
use sash_ui::{
    Node, NodeId, Size, TextLevel, TextStyle,
    theme::TextLevel as Level,
    tree::{Align, Paint},
};

use super::{Area, CalendarApp, PAGE, TOOLBAR, Target, insets, parts::RADIUS};
use crate::{arrange, date::Date};

const NAMES: i32 = 29;
const PAD: i32 = 6;
const NUMBER: i32 = 27;
const LINE: i32 = 22;
const LINE_GAP: i32 = 2;
/// Less high than this the weeks scroll: a number and two lines.
const LEAST: i32 = PAD + NUMBER + 2 * (LINE + LINE_GAP);
/// Between two days' lines.
const BETWEEN: i32 = 6;
/// A day narrower than this shows no times, one narrower than the other no whole
/// weekday names.
const TIMES: i32 = 116;
const WHOLE_NAMES: i32 = 100;

const YEAR_CELL: (i32, i32) = (34, 25);
const YEAR_GAP: i32 = 2;
const YEAR_MONTH: (i32, i32) = (7 * YEAR_CELL.0 + 6 * YEAR_GAP, 233);
const YEAR_ROWS: i32 = 34;

impl CalendarApp {
    pub(super) fn build_month(&mut self, page: NodeId) {
        let month = self.day.month_start();
        self.build_heading(
            page,
            month.month_name().into(),
            Some(month.year().to_string()),
        );
        let width = self.page_width();
        let column = |i: i64| (i64::from(width) * i / 7) as i32;
        let names = self.ui.add(
            page,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(NAMES))
                .align(Align::Start),
        );
        for (i, name) in crate::repeat::DAYS.iter().enumerate() {
            let name = if width / 7 < WHOLE_NAMES {
                &name[..3]
            } else {
                name
            };
            let cell = self.ui.add(
                names,
                Node::row()
                    .at(column(i as i64), 0)
                    .width(Size::Fixed(width / 7))
                    .height(Size::Fixed(NAMES))
                    .padding(insets(0, 0, 0, 12))
                    .align(Align::Center),
            );
            self.text(cell, name, TextStyle::LABEL, TextLevel::Secondary);
        }
        let head = if width < 500 { 55 } else { 76 };
        let room = self.size.1 - TOOLBAR - 1 - head - NAMES;
        let height = (room / 6).max(LEAST);
        let scroll = self.ui.add(
            page,
            super::fill(Node::column())
                .scrolls(PAGE)
                .group()
                .named("Days"),
        );
        let first = month.monday();
        for week in 0..6 {
            // The last row takes what the division left.
            let height = if week == 5 && height * 6 < room {
                room - 5 * height
            } else {
                height
            };
            self.build_week(scroll, first.plus(7 * week), month, height, &column);
        }
    }

    fn build_week(
        &mut self,
        parent: NodeId,
        first: Date,
        month: Date,
        height: i32,
        column: &dyn Fn(i64) -> i32,
    ) {
        let today = self.today();
        let last = first.plus(6);
        let row = self.ui.add(
            parent,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(height))
                .align(Align::Start),
        );
        self.ui.add(
            row,
            super::parts::hairline()
                .at(0, 0)
                .width(Size::Fixed(column(7))),
        );

        // Whole days first, each in a lane; the rest in the lines left, by time.
        let all = self.on_page(first, last);
        let days = |o: &crate::store::Occurrence| {
            let to = if o.is_bar() {
                o.last_day()
            } else {
                o.start.date()
            };
            (o.start.date().max(first), to.min(last))
        };
        let mut taken: [Vec<bool>; 7] = Default::default();
        let mut placed = Vec::new();
        for (occ, look) in all.iter().filter(|(o, _)| o.is_bar()) {
            placed.push((occ, *look, days(occ), 0));
        }
        let spans: Vec<_> = placed
            .iter()
            .map(|p| (p.2.0.days(), p.2.1.days()))
            .collect();
        let mut take = |day: usize, line: usize| {
            let lines = &mut taken[day];
            if lines.len() <= line {
                lines.resize(line + 1, false);
            }
            lines[line] = true;
        };
        for (p, lane) in placed.iter_mut().zip(arrange::lanes(&spans)) {
            p.3 = lane;
            for d in p.2.0.days()..=p.2.1.days() {
                take((d - first.days()) as usize, lane);
            }
        }
        for (occ, look) in all.iter().filter(|(o, _)| !o.is_bar()) {
            let (day, _) = days(occ);
            // It began before this week: it is drawn where it began.
            if occ.start.date() < first {
                continue;
            }
            let i = (day.days() - first.days()) as usize;
            let line = taken[i].iter().position(|t| !t).unwrap_or(taken[i].len());
            if taken[i].len() <= line {
                taken[i].push(true);
            } else {
                taken[i][line] = true;
            }
            placed.push((occ, *look, (day, day), line));
        }
        let lines = ((height - PAD - NUMBER) / (LINE + LINE_GAP)).max(1) as usize;
        let index = |d: Date| (d.days() - first.days()) as usize;
        let over: Vec<bool> = taken.iter().map(|t| t.len() > lines).collect();
        let shows = |(from, to): (Date, Date), line: usize| {
            line + 1 < lines || (line < lines && !(index(from)..=index(to)).any(|i| over[i]))
        };

        for i in 0..7 {
            let day = first.plus(i);
            let label = if day.day() == 1 {
                format!("1 {}", &day.month_name()[..3])
            } else {
                day.day().to_string()
            };
            let is_today = day == today;
            let mut node = Node::row()
                .at(column(i) + PAD, PAD - 1)
                .height(Size::Fixed(NUMBER - 2))
                .padding(insets(0, 7, 0, 7))
                .align(Align::Center)
                .radius((NUMBER - 2) as f32 / 2.0)
                .pressable(format!("Open {}", day.long()));
            if is_today {
                node = node.fill(Paint::Accent);
                if day.day() < 10 && day.day() != 1 {
                    node = node
                        .width(Size::Fixed(NUMBER - 2))
                        .padding(insets(0, 0, 0, 9));
                }
            }
            let number = self.add(row, Target::Day(day), node);
            let level = if is_today {
                TextLevel::OnAccent
            } else if day.month_start() == month {
                TextLevel::Primary
            } else {
                TextLevel::Muted
            };
            self.text(number, label, TextStyle::HEADER, level);
            for (occ, look, span, line) in placed.iter().filter(|p| p.2.0 == day) {
                if !shows(*span, *line) {
                    continue;
                }
                let left = column(i) + PAD;
                let right = column(index(span.1) as i64 + 1) - BETWEEN + PAD / 2;
                let y = PAD + NUMBER + *line as i32 * (LINE + LINE_GAP);
                let target = self.look_target(occ, *look, day);
                let size = (Size::Fixed((right - left).max(1)), LINE);
                let times = right - left >= TIMES;
                self.event_line(row, target, occ, Some((left, y)), size, *look, times);
            }
            let hidden = placed
                .iter()
                .filter(|p| (p.2.0..=p.2.1).contains(&day) && !shows(p.2, p.3))
                .count();
            if hidden > 0 {
                let y = PAD + NUMBER + (lines as i32 - 1) * (LINE + LINE_GAP);
                self.more(row, day, hidden, (column(i) + PAD, y), LINE);
            }
        }
        self.areas.push(Area::Days {
            node: row,
            days: (0..7).map(|i| first.plus(i)).collect(),
        });
    }

    pub(super) fn build_year(&mut self, page: NodeId) {
        let year = self.day.year();
        self.build_heading(page, year.to_string(), None);
        let scroll = self.ui.add(
            page,
            super::fill(Node::column())
                .padding(insets(13, 34, 21, 21))
                .spacing(YEAR_ROWS)
                .scrolls(PAGE)
                .group()
                .named("Months"),
        );
        let (Some(first), Some(last)) = (Date::new(year, 1, 1), Date::new(year, 12, 31)) else {
            return;
        };
        // The first event of a day gives it its colour, whole days before the rest.
        let mut colors: HashMap<Date, CalendarColor> = HashMap::new();
        let all = self.store.occurrences(first, last);
        for occ in all
            .iter()
            .filter(|o| o.is_bar())
            .chain(all.iter().filter(|o| !o.is_bar()))
        {
            let mut day = occ.start.date().max(first);
            while day <= occ.last_day().min(last) {
                colors.entry(day).or_insert(occ.color);
                day = day.plus(1);
            }
        }
        let room = self.page_width() - 55;
        let columns = ((room + YEAR_ROWS) / (YEAR_MONTH.0 + YEAR_ROWS)).clamp(1, 4);
        let today = self.today();
        for from in (0..12).step_by(columns as usize) {
            let row = self.ui.add(scroll, Node::row().width(Size::Flex(1)));
            for m in from..from + columns {
                if m > from {
                    self.ui.add(row, Node::spacer().height(Size::Fixed(1)));
                }
                self.small_month(row, first.plus_months(m), today, &colors);
            }
        }
    }

    fn small_month(
        &mut self,
        parent: NodeId,
        month: Date,
        today: Date,
        colors: &HashMap<Date, CalendarColor>,
    ) {
        let id = self.add(
            parent,
            Target::Month(month),
            Node::stack()
                .width(Size::Fixed(YEAR_MONTH.0))
                .height(Size::Fixed(YEAR_MONTH.1))
                .align(Align::Start)
                .radius(RADIUS)
                .pressable(format!("Open {} {}", month.month_name(), month.year())),
        );
        let level = if month == today.month_start() {
            TextLevel::Accent
        } else {
            TextLevel::Primary
        };
        self.ui.add(
            id,
            Node::label(month.month_name())
                .text_style(TextStyle::SUBTITLE)
                .level(level)
                .at(10, 0),
        );
        let first = month.monday();
        for i in 0..i64::from(month.days_in_month()) {
            let day = month.plus(i);
            let at = (day.days() - first.days()) as i32;
            let mut cell = Node::stack()
                .at(
                    at % 7 * (YEAR_CELL.0 + YEAR_GAP),
                    31 + at / 7 * (YEAR_CELL.1 + YEAR_GAP),
                )
                .width(Size::Fixed(YEAR_CELL.0))
                .height(Size::Fixed(YEAR_CELL.1))
                .align(Align::Center)
                .radius(6.0);
            let mut level = TextLevel::Primary;
            if day == today {
                cell = cell.fill(Paint::Accent);
                level = TextLevel::OnAccent;
            } else if let Some(c) = colors.get(&day) {
                let event = self.theme.tokens.event(*c, false);
                cell = cell.fill(Paint::Token(event.fill));
                level = Level::Fixed(event.name);
            }
            let cell = self.ui.add(id, cell);
            self.text(cell, day.day().to_string(), TextStyle::SMALL, level);
        }
    }
}
