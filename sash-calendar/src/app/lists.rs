// SPDX-License-Identifier: Apache-2.0

//! Schedule, what a search found, Your calendars and the first start.

use std::rc::Rc;

use sash_ui::{
    AccessRole, Node, NodeId, Size, Symbol, TextLevel, TextStyle,
    controls::Tone,
    theme::TextLevel as Level,
    tree::{Align, Insets, Paint},
};

use super::{
    CalendarApp, FOUND, HERE, PAGE, Sync, Target, client, insets,
    parts::{CONTROL, RADIUS, gap, hairline, since_words, times},
};
use crate::{
    date::Date,
    store::{Calendar, Occurrence, Source},
};

const ROW: i32 = 60;
const DATE: i32 = 140;
const TIME: i32 = 150;
const PLACE: i32 = 210;
const CALENDAR: i32 = 90;
/// The page's width under which a row leaves out the place and the calendar, and under
/// which its date and time are one above the other.
const NARROW: i32 = 900;
const TIGHT: i32 = 620;
/// Your calendars' widest, and a row's least height.
const LIST: i32 = 820;
const CALENDAR_ROW: i32 = 66;

fn scroller() -> Node {
    super::fill(Node::column()).scrolls(PAGE)
}

impl CalendarApp {
    pub(super) fn build_schedule(&mut self, page: NodeId) {
        let month = self.day.month_start();
        self.build_heading(
            page,
            month.month_name().into(),
            Some(month.year().to_string()),
        );
        let scroll = self.ui.add(page, scroller().padding(insets(0, 21, 21, 21)));
        let last = month.plus(i64::from(month.days_in_month()) - 1);
        let all = self.store.occurrences(month, last);
        let today = self.today();
        let mut any = false;
        for i in 0..i64::from(month.days_in_month()) {
            let day = month.plus(i);
            let on: Vec<&Occurrence> = all
                .iter()
                .filter(|o| (o.start.date()..=o.last_day()).contains(&day))
                .collect();
            if on.is_empty() && day != today {
                continue;
            }
            any = true;
            let section = self.ui.add(scroll, Node::column().width(Size::Flex(1)));
            if self.today_at.is_none() && day >= today && month == today.month_start() {
                self.today_at = Some(section);
            }
            self.ui.add(section, hairline());
            let head = self.add(
                section,
                Target::Day(day),
                Node::row()
                    .height(Size::Fixed(CONTROL))
                    .padding(insets(0, 8, 0, 8))
                    .spacing(8)
                    .align(Align::Center)
                    .radius(RADIUS)
                    .pressable(format!("Open {}", day.long())),
            );
            let level = if day == today {
                TextLevel::Accent
            } else {
                TextLevel::Primary
            };
            self.text(head, day.day().to_string(), TextStyle::SUBTITLE, level);
            let name = if day == today {
                format!("{}, today", day.day_name())
            } else {
                day.day_name().to_owned()
            };
            self.text(head, name, TextStyle::SMALL, TextLevel::Secondary);
            if on.is_empty() {
                let row = self.ui.add(
                    section,
                    Node::row()
                        .height(Size::Fixed(CONTROL))
                        .padding(insets(0, 0, 8, 8)),
                );
                self.text(
                    row,
                    "Nothing more is planned",
                    TextStyle::SMALL,
                    TextLevel::Muted,
                );
            }
            for occ in on {
                self.event_row(section, occ, day, None);
            }
            self.ui.add(section, gap(8));
        }
        if !any {
            self.empty(scroll, "Nothing this month");
        }
    }

    fn empty(&mut self, parent: NodeId, text: &'static str) {
        let row = self
            .ui
            .add(parent, Node::row().padding(insets(13, 0, 0, 0)));
        self.text(row, text, TextStyle::BODY, TextLevel::Secondary);
    }

    /// An event in a list: its date (a search's), time, name, place and calendar.
    fn event_row(&mut self, parent: NodeId, occ: &Occurrence, day: Date, date: Option<String>) {
        let width = self.page_width();
        let (narrow, tight) = (width < NARROW, width < TIGHT);
        let search = date.is_some();
        let spoken = self.spoken(occ);
        let line = self.theme.tokens.event(occ.color, false).line;
        let color = self.color_line(occ.color);
        let id = self.add(
            parent,
            Target::Event(occ.key.clone(), day),
            Node::row()
                .width(Size::Flex(1))
                .height(Size::Fixed(if search || tight { ROW } else { 44 }))
                .padding(insets(0, 8, 0, 8))
                .spacing(13)
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(spoken),
        );
        if !search {
            self.ui.add(
                id,
                Node::stack()
                    .width(Size::Fixed(5))
                    .height(Size::Fixed(21))
                    .fill(Paint::Token(color))
                    .radius(2.5),
            );
        }
        let time = if occ.all_day || (occ.is_bar() && occ.start.date() < day) {
            "All day".to_owned()
        } else if occ.start.date() < day {
            format!("Until {}", occ.end.time())
        } else {
            times(occ)
        };
        // Words in the first column, one above the other where there is no room.
        let first = |app: &mut Self, parent, text: String, size: i32, strong: bool| {
            app.ui.add(
                parent,
                Node::label(text)
                    .text_style(if strong {
                        TextStyle::LABEL
                    } else {
                        TextStyle::SMALL
                    })
                    .level(if strong {
                        TextLevel::Primary
                    } else {
                        TextLevel::Secondary
                    })
                    .width(Size::Fixed(size)),
            );
        };
        match date {
            Some(date) if tight => {
                let column = self.ui.add(id, Node::column().spacing(2));
                first(self, column, date, 110, true);
                first(self, column, time, 110, false);
            }
            Some(date) => {
                first(self, id, date, DATE - 13, true);
                first(self, id, time, TIME - 13, false);
            }
            None if tight => first(self, id, time, 110, false),
            None => first(self, id, time, TIME - 13, false),
        }
        let names = self
            .ui
            .add(id, Node::row().width(Size::Flex(1)).align(Align::Center));
        self.matched(names, self.name_of(occ).to_owned(), search);
        if !narrow {
            self.ui.add(
                id,
                Node::label(client(&occ.event.place))
                    .level(TextLevel::Secondary)
                    .width(Size::Fixed(PLACE)),
            );
            let calendar = self
                .store
                .calendar(&occ.key.calendar)
                .map(|c| c.name.clone())
                .unwrap_or_default();
            self.ui.add(
                id,
                Node::label(client(&calendar))
                    .text_style(TextStyle::LABEL)
                    .level(Level::Fixed(line))
                    .width(Size::Fixed(CALENDAR)),
            );
        }
    }

    /// A name with the words searched for on the accent at 30%.
    fn matched(&mut self, parent: NodeId, name: String, search: bool) {
        let style = TextStyle::CLOCK;
        let query = self.search.trim().to_lowercase();
        // Where the text in small letters keeps its length, byte for byte.
        let lower = name.to_lowercase();
        let found = (search && !query.is_empty() && lower.len() == name.len())
            .then(|| lower.find(&query))
            .flatten()
            .map(|at| (at, at + query.len()))
            .filter(|(a, b)| name.is_char_boundary(*a) && name.is_char_boundary(*b));
        let Some((a, b)) = found else {
            self.ui.add(
                parent,
                Node::label(client(&name))
                    .text_style(style)
                    .width(Size::Flex(1)),
            );
            return;
        };
        if a > 0 {
            // A space at a label's end has no width of its own.
            self.ui
                .add(parent, Node::label(client(&name[..a])).text_style(style));
        }
        let hit = self
            .ui
            .add(parent, Node::row().fill(Paint::AccentAt(30)).radius(3.0));
        self.ui
            .add(hit, Node::label(client(&name[a..b])).text_style(style));
        self.ui.add(
            parent,
            Node::label(client(&name[b..]))
                .text_style(style)
                .width(Size::Flex(1)),
        );
    }

    pub(super) fn build_search(&mut self, page: NodeId) {
        let scroll = self
            .ui
            .add(page, scroller().padding(insets(21, 21, 21, 21)));
        let query = self.search.trim().to_owned();
        if query.is_empty() {
            self.title(scroll, "Search");
            return self.empty(
                scroll,
                "Names, places and notes, in the calendars that are shown",
            );
        }
        let now = self.now();
        let (later, earlier) = self.store.search(&query, now, FOUND);
        let n = later.len() + earlier.len();
        let count = match n {
            0 => "Nothing with".to_owned(),
            1 => "1 event with".to_owned(),
            n if later.len() == FOUND || earlier.len() == FOUND => {
                format!("{n} or more events with")
            }
            n => format!("{n} events with"),
        };
        self.title(scroll, client(&format!("{count} “{query}”")));
        let year = self.today().year();
        for (name, found) in [("Later", later), ("Earlier", earlier)] {
            if found.is_empty() {
                continue;
            }
            let head = self.ui.add(
                scroll,
                Node::row()
                    .width(Size::Flex(1))
                    .padding(insets(21, 0, 8, 0)),
            );
            self.ui.add(
                head,
                Node::label(name)
                    .text_style(TextStyle::TITLE)
                    .access_role(AccessRole::Heading(2)),
            );
            for occ in found {
                self.ui.add(scroll, hairline());
                let day = occ.start.date();
                self.event_row(scroll, &occ, day, Some(day.short(year)));
            }
        }
    }

    pub(super) fn build_calendars(&mut self, page: NodeId) {
        let scroll = self
            .ui
            .add(page, scroller().padding(insets(26, 34, 26, 34)));
        let width = (self.page_width() - 68).clamp(1, LIST);
        let list = self
            .ui
            .add(scroll, Node::column().width(Size::Fixed(width)));
        self.title(list, "Your calendars");
        self.ui.add(list, gap(21));
        let default = self.store.default_calendar().map(|c| c.id.clone());
        for (title, ids) in self.groups() {
            self.build_calendar_group(list, title, &ids, default.as_ref());
            self.ui.add(list, gap(21));
        }
        self.button(list, Target::AddCalendar, "Add a calendar", Tone::Plain);
    }

    /// A group of Your calendars: its heading, how it stands with it, and its calendars.
    fn build_calendar_group(
        &mut self,
        list: NodeId,
        title: &'static str,
        ids: &[Rc<str>],
        default: Option<&Rc<str>>,
    ) {
        let here = title == HERE;
        let head = self.ui.add(
            list,
            Node::row()
                .width(Size::Flex(1))
                .spacing(13)
                .align(Align::Center),
        );
        let words = self.ui.add(head, Node::column().width(Size::Flex(1)));
        self.ui.add(
            words,
            Node::label(title)
                .text_style(TextStyle::TITLE)
                .access_role(AccessRole::Heading(2)),
        );
        let line = if here {
            "Not sent anywhere".to_owned()
        } else {
            self.sync_words(ids)
        };
        self.ui.add(
            words,
            Node::label(line)
                .text_style(TextStyle::SMALL)
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
        if !here {
            self.button(head, Target::SyncNow, "Sync now", Tone::Plain);
        }
        self.ui.add(list, gap(13));
        let rows: Vec<_> = self
            .store
            .calendars
            .iter()
            .filter(|c| ids.contains(&c.id))
            .map(|c| {
                let line = if c.unreadable {
                    "Its file cannot be read. It is left as it is".to_owned()
                } else if Some(&c.id) == default {
                    "New events go here".to_owned()
                } else {
                    match &c.source {
                        Source::Link(_) => self.link_words(c),
                        Source::Holidays => "Worked out here, read only".to_owned(),
                        Source::Here if !c.shown => "Not shown".to_owned(),
                        Source::Here => String::new(),
                    }
                };
                (
                    c.id.clone(),
                    c.name.clone(),
                    c.color,
                    line,
                    c.len(),
                    c.unreadable,
                    c.source == Source::Holidays,
                )
            })
            .collect();
        for (id, name, color, line, events, unreadable, holidays) in rows {
            self.ui.add(list, hairline());
            let row = self.ui.add(
                list,
                Node::row()
                    .width(Size::Flex(1))
                    .height(Size::Fixed(CALENDAR_ROW))
                    .spacing(13)
                    .align(Align::Center),
            );
            self.swatch(row, color, 34, RADIUS);
            let words = self
                .ui
                .add(row, Node::column().width(Size::Flex(1)).spacing(2));
            self.ui.add(
                words,
                Node::label(client(&name))
                    .text_style(TextStyle::CLOCK)
                    .width(Size::Flex(1)),
            );
            if !line.is_empty() {
                self.ui.add(
                    words,
                    Node::label(line)
                        .level(TextLevel::Secondary)
                        .width(Size::Flex(1)),
                );
            }
            if !unreadable {
                let count = match events {
                    _ if holidays => format!("{} a year", self.holidays_now()),
                    0 => "No events".to_owned(),
                    1 => "1 event".to_owned(),
                    n => format!("{n} events"),
                };
                self.text(row, count, TextStyle::SMALL, TextLevel::Secondary);
                let change = client(&format!("Change {name}"));
                self.bare_square(row, Target::EditCalendar(id), Symbol::More, change, CONTROL);
            }
        }
    }

    fn holidays_now(&self) -> usize {
        crate::holidays::of_year(self.today().year()).len()
    }

    /// How the links stand together: "Up to date, 4 minutes ago" by the oldest copy.
    fn sync_words(&self, ids: &[Rc<str>]) -> String {
        let now = |s: &Sync| *s == Sync::Now;
        let all = || ids.iter().filter_map(|i| self.syncs.get(i));
        if all().any(now) {
            return "Syncing…".into();
        }
        match all().count() {
            0 => {}
            1 if ids.len() == 1 => return "Not up to date".into(),
            1 => return "1 calendar is not up to date".into(),
            n => return format!("{n} calendars are not up to date"),
        }
        let oldest = ids
            .iter()
            .map(|i| self.store.calendar(i)?.link()?.synced)
            .min()
            .flatten();
        match oldest {
            Some(at) => format!("Up to date, {}", since_words((self.utc() - at) / 60)),
            None => "Not synced yet".into(),
        }
    }

    /// How a link stands: what is wrong with it and how old its copy is, else that it
    /// is read only.
    pub(super) fn link_words(&self, c: &Calendar) -> String {
        let synced = c.link().and_then(|l| l.synced);
        match self.syncs.get(&c.id) {
            Some(Sync::Now) => "Syncing…".into(),
            Some(Sync::Failed(why)) => match synced {
                Some(at) => {
                    let ago = since_words((self.utc() - at) / 60);
                    format!("{}. Synced {ago}", why.words())
                }
                None => why.words().into(),
            },
            None if synced.is_none() => "Not synced yet".into(),
            None if !c.shown => "Follows a link, read only, not shown".into(),
            None => "Follows a link, read only".into(),
        }
    }

    pub(super) fn build_first_start(&mut self, page: NodeId) {
        // As high as its content where the window is lower than it: then it scrolls.
        let scroll = self.ui.add(
            page,
            scroller().align(Align::Center).padding(Insets::all(21)),
        );
        let above = ((self.size.1 - super::TOOLBAR - 1 - 80 - 42 - 280) / 2).max(0);
        self.ui.add(scroll, gap(1).height(Size::Fixed(above)));
        let icon = sash_ui::icon::app_icons::AppIcon::Calendar;
        self.ui.add(scroll, Node::icon(icon.source()).icon_size(89));
        self.ui.add(scroll, gap(26));
        self.title(scroll, "Your week, in one place");
        self.ui.add(scroll, gap(5));
        let text = "Bring in the calendars you already have, or start with an empty one that \
                    stays on this computer.";
        let width = (self.page_width() - 42).min(460);
        let lines = self.ui.wrap(
            &sash_ui::Text::from(text).shaped(),
            TextStyle::BODY,
            width,
            4,
        );
        for line in lines {
            self.ui.add(
                scroll,
                Node::label(line)
                    .text_style(TextStyle::BODY)
                    .level(TextLevel::Secondary)
                    .height(Size::Fixed(26)),
            );
        }
        self.ui.add(scroll, gap(21));
        let row = self.ui.add(scroll, Node::row().spacing(8));
        self.button(row, Target::AddCalendar, "Add a calendar", Tone::Accent);
        self.button(row, Target::StartEmpty, "Start empty", Tone::Plain);
    }
}
