// SPDX-License-Identifier: Apache-2.0

//! What Calendar's page is made of (docs/design.md, "CALENDAR"): labels, buttons, events
//! in their calendar's colours, the old place's dashed outline, and the words for times.

use std::rc::Rc;

use sash_theme::{CalendarColor, Color};
use sash_ui::{
    AccessRole, Canvas, Rect, Symbol, Text, TextStyle,
    canvas::to_device,
    icon::loader::SymbolIcon,
    theme::{Overlay, TextLevel, color},
    tree::{Align, Node, NodeId, Paint, Painter, Size},
};

use super::{CalendarApp, Target, client, insets};
use crate::{
    date::{Date, Wall, clock},
    store::Occurrence,
};

pub const CONTROL: i32 = 34;
pub const RADIUS: f32 = 8.0;
/// Glyphs: in buttons, and before a card's rows.
pub const GLYPH: i32 = 15;
pub const ROW_GLYPH: i32 = 17;
/// A line of an event.
const LINE: i32 = 18;
/// An event's height: up to where its name and time share a line, and where the place
/// shows; the day's width under which only the name shows.
const ONE_LINE: i32 = 40;
const THREE_LINES: i32 = 66;
const NAME_ONLY: i32 = 90;
/// Fifteen minutes and less: smaller text.
const TINY_EVENT: i32 = 18;
const TINY: TextStyle = TextStyle::new(12.0, 600);
const DASH: (i32, i32) = (6, 4);

pub fn hairline() -> Node {
    Node::row()
        .height(Size::Fixed(1))
        .width(Size::Flex(1))
        .fill(Paint::Hairline)
        .radius(0.0)
}

pub fn vline() -> Node {
    Node::row()
        .width(Size::Fixed(1))
        .height(Size::Flex(1))
        .fill(Paint::Hairline)
        .radius(0.0)
}

pub fn gap(size: i32) -> Node {
    Node::row()
        .width(Size::Fixed(size))
        .height(Size::Fixed(size))
}

/// How an event stands on the page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Plain,
    /// Its place before it is moved: an outline.
    Left,
    /// Its place while it is moved, or a new one that is not added yet.
    Held,
    /// Shown beside the day: its calendar's full colour.
    Chosen,
}

/// Dashes along a rectangle's edge, 2 px.
struct Dashes {
    color: Color,
    radius: i32,
}

impl Painter for Dashes {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let px = |v: i32| ((v as f32 * s).round() as i32).max(1);
        let (thick, dash, step, r) = (px(2), px(DASH.0), px(DASH.0 + DASH.1), px(self.radius));
        let ink = color(self.color);
        let run = |length: i32| {
            let end = length - r;
            (r..end.max(r))
                .step_by(step as usize)
                .map(move |at| (at, dash.min(end - at)))
        };
        for (at, len) in run(rect.w) {
            canvas.fill(Rect::new(rect.x + at, rect.y, len, thick), ink);
            canvas.fill(
                Rect::new(rect.x + at, rect.bottom() - thick, len, thick),
                ink,
            );
        }
        for (at, len) in run(rect.h) {
            canvas.fill(Rect::new(rect.x, rect.y + at, thick, len), ink);
            canvas.fill(
                Rect::new(rect.right() - thick, rect.y + at, thick, len),
                ink,
            );
        }
    }
}

/// Fills behind words of a line (what was understood of it).
pub struct Tints {
    pub color: Color,
    /// (from, to) in logical pixels from the left.
    pub spans: Vec<(i32, i32)>,
    /// Their height, in the middle.
    pub height: i32,
}

impl Painter for Tints {
    fn paint(&self, canvas: &mut Canvas, rect: Rect) {
        let s = canvas.scale();
        let height = (self.height as f32 * s).round() as i32;
        for (from, to) in &self.spans {
            let span = to_device(Rect::new(*from, 0, to - from, 1), s);
            let at = Rect::new(
                rect.x + span.x,
                rect.y + (rect.h - height) / 2,
                span.w,
                height,
            );
            canvas.fill_rounded(at, 4.0 * s, color(self.color));
        }
    }
}

/// A length in words: "45 min", "1 hour", "1 h 15", "2 hours", "3 days".
pub fn length(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (1, 0) => "1 hour".into(),
        (h, 0) if h % 24 == 0 && h > 24 => format!("{} days", h / 24),
        (24, 0) => "1 day".into(),
        (h, 0) => format!("{h} hours"),
        (h, m) => format!("{h} h {m}"),
    }
}

fn ago(minutes: i64) -> String {
    match minutes {
        1 => "1 minute".into(),
        m if m < 60 => format!("{m} minutes"),
        m if m < 120 => "1 hour".into(),
        m if m < 2880 => format!("{} hours", m / 60),
        m => format!("{} days", m / 1440),
    }
}

/// How long ago something was: "just now", "a minute ago", "3 hours ago".
pub fn since_words(minutes: i64) -> String {
    match minutes {
        ..=0 => "just now".into(),
        1 => "a minute ago".into(),
        m => format!("{} ago", ago(m)),
    }
}

/// "Today", "Tomorrow", "Yesterday", else "Sunday 8 November" (with the year when it is
/// another).
pub fn day_words(day: Date, today: Date) -> String {
    match day.days() - today.days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ if day.year() == today.year() => day.long(),
        _ => format!("{} {}", day.long(), day.year()),
    }
}

/// When it is: "Today, 14:30 to 16:00", "Thursday 5 November to Friday 6 November".
pub fn when_words(start: Wall, end: Wall, all_day: bool, today: Date) -> String {
    let first = start.date();
    if all_day {
        let last = Wall(end.0 - 1).date();
        return if last <= first {
            format!("{}, all day", day_words(first, today))
        } else {
            format!("{} to {}", day_words(first, today), day_words(last, today))
        };
    }
    if end <= start {
        return format!("{}, {}", day_words(first, today), start.time());
    }
    if end.date() == first || end == first.plus(1).at(0) {
        return format!(
            "{}, {} to {}",
            day_words(first, today),
            start.time(),
            end.time()
        );
    }
    format!(
        "{}, {} to {}, {}",
        day_words(first, today),
        start.time(),
        day_words(end.date(), today),
        end.time()
    )
}

/// "Started 2 minutes ago", "In 3 hours", "Ended 1 day ago"; None for whole days.
pub fn from_now(occ: &Occurrence, now: Wall) -> Option<String> {
    if occ.all_day {
        return None;
    }
    let (to_start, to_end) = (occ.start.since(now), occ.end.since(now));
    Some(if to_start > 0 {
        format!("In {}", ago(to_start))
    } else if to_start == 0 {
        "Starts now".into()
    } else if to_end > 0 {
        format!("Started {} ago", ago(-to_start))
    } else if to_end == 0 {
        "Ends now".into()
    } else {
        format!("Ended {} ago", ago(-to_end))
    })
}

/// "14:30 to 16:00" as it stands on an event.
pub fn times(occ: &Occurrence) -> String {
    if occ.end <= occ.start {
        occ.start.time()
    } else {
        format!("{} to {}", occ.start.time(), clock(occ.end.minute()))
    }
}

impl CalendarApp {
    pub(super) fn symbol(&self, symbol: Symbol) -> Rc<SymbolIcon> {
        SymbolIcon::new(self.loader.clone(), symbol)
    }

    pub(super) fn text(
        &mut self,
        parent: NodeId,
        text: impl Into<Text>,
        style: TextStyle,
        level: TextLevel,
    ) -> NodeId {
        self.ui
            .add(parent, Node::label(text).text_style(style).level(level))
    }

    /// A 34 x 34 button of white 8% with a glyph.
    pub(super) fn square(
        &mut self,
        parent: NodeId,
        target: Target,
        symbol: Symbol,
        name: &'static str,
    ) -> NodeId {
        let icon = self.symbol(symbol);
        let id = self.add(
            parent,
            target,
            Node::stack()
                .width(Size::Fixed(CONTROL))
                .height(Size::Fixed(CONTROL))
                .align(Align::Center)
                .fill(Paint::Overlay(Overlay::Pressed))
                .radius(RADIUS)
                .pressable(name),
        );
        self.ui.add(id, Node::icon(icon).icon_size(GLYPH));
        id
    }

    /// A button without a fill: a glyph in a square.
    pub(super) fn bare_square(
        &mut self,
        parent: NodeId,
        target: Target,
        symbol: Symbol,
        name: impl Into<Text>,
        size: i32,
    ) -> NodeId {
        let icon = self.symbol(symbol);
        let id = self.add(
            parent,
            target,
            Node::stack()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size))
                .align(Align::Center)
                .radius(RADIUS)
                .pressable(name),
        );
        self.ui.add(
            id,
            Node::icon(icon)
                .icon_size(GLYPH)
                .level(TextLevel::Secondary),
        );
        id
    }

    pub(super) fn button(
        &mut self,
        parent: NodeId,
        target: Target,
        label: impl Into<Text>,
        tone: sash_ui::controls::Tone,
    ) -> NodeId {
        let id = sash_ui::controls::add_button(&mut self.ui, parent, label, tone, None);
        self.targets.push((id, target));
        id
    }

    /// A tick box of 17 in a calendar's colour, with its tick or as an outline.
    pub(super) fn tick_box(&mut self, parent: NodeId, c: CalendarColor, on: bool) {
        let mut node = Node::stack()
            .width(Size::Fixed(17))
            .height(Size::Fixed(17))
            .align(Align::Center)
            .radius(5.0);
        node = if on {
            node.fill(Paint::Token(c.color()))
        } else {
            node.ring(Paint::Token(self.color_line(c)), 2.0)
        };
        let id = self.ui.add(parent, node);
        if on {
            let tick = self.symbol(Symbol::Check);
            let ink = self.theme.tokens.calendar().on_color;
            self.ui.add(
                id,
                Node::icon(tick).icon_size(12).level(TextLevel::Fixed(ink)),
            );
        }
    }

    /// A calendar's colour as a line or text: in light a darker one keeps it readable.
    pub(super) fn color_line(&self, c: CalendarColor) -> Color {
        match self.theme.tokens.mode {
            sash_theme::Mode::Dark => c.color(),
            sash_theme::Mode::Light => self.theme.tokens.event(c, false).line,
        }
    }

    pub(super) fn swatch(&mut self, parent: NodeId, c: CalendarColor, size: i32, radius: f32) {
        self.ui.add(
            parent,
            Node::stack()
                .width(Size::Fixed(size))
                .height(Size::Fixed(size))
                .fill(Paint::Token(c.color()))
                .radius(radius),
        );
    }

    /// An event's name for those who cannot see where it stands.
    pub(super) fn spoken(&self, occ: &Occurrence) -> Text {
        let calendar = self
            .store
            .calendar(&occ.key.calendar)
            .map_or("", |c| c.name.as_str());
        client(&format!(
            "{}, {}, {}",
            self.name_of(occ),
            when_words(occ.start, occ.end, occ.all_day, self.today()),
            calendar
        ))
    }

    pub(super) fn name_of<'a>(&self, occ: &'a Occurrence) -> &'a str {
        if occ.event.name.trim().is_empty() {
            "No name"
        } else {
            &occ.event.name
        }
    }

    /// A box on the page at `rect` that is an event, with what fits in it.
    pub(super) fn event_box(
        &mut self,
        parent: NodeId,
        target: Target,
        occ: &Occurrence,
        rect: Rect,
        look: Look,
        narrow: bool,
    ) -> NodeId {
        let past = occ.end <= self.now() && look == Look::Plain;
        let colors = self.theme.tokens.event(occ.color, past);
        let (mut name_ink, mut detail_ink) = (colors.name, colors.detail);
        let tiny = rect.h < TINY_EVENT;
        let pad = if tiny || rect.h < LINE + 12 {
            ((rect.h - LINE) / 2).max(0)
        } else if rect.h < ONE_LINE {
            (rect.h - LINE) / 2
        } else {
            // Two lines fit in 40 with less above them.
            ((rect.h - 2 * LINE) / 2).min(6)
        };
        let side = if narrow { 6 } else { 10 };
        let mut node = Node::column()
            .at(rect.x, rect.y)
            .width(Size::Fixed(rect.w))
            .height(Size::Fixed(rect.h))
            .padding(insets(pad, side, 0, side))
            .radius(if tiny { 4.0 } else { RADIUS });
        node = match look {
            Look::Plain | Look::Held => node.fill(Paint::Token(colors.fill)),
            Look::Chosen => {
                let ink = self.theme.tokens.calendar().on_color;
                (name_ink, detail_ink) = (ink, ink);
                node.fill(Paint::Token(occ.color.color()))
            }
            Look::Left => node.painter(Rc::new(Dashes {
                color: self.color_line(occ.color),
                radius: RADIUS as i32,
            })),
        };
        let id = if matches!(look, Look::Left | Look::Held) {
            let id = self.ui.add(parent, node);
            self.targets.push((id, target));
            id
        } else {
            let spoken = self.spoken(occ);
            self.add(parent, target, node.pressable(spoken))
        };
        let name = client(self.name_of(occ));
        let line = |ui: &mut sash_ui::Ui, parent, text: Text, style, ink| {
            ui.add(
                parent,
                Node::label(text)
                    .text_style(style)
                    .level(TextLevel::Fixed(ink))
                    .height(Size::Fixed(if tiny { rect.h } else { LINE })),
            );
        };
        if narrow || tiny {
            let style = if tiny { TINY } else { TextStyle::HEADER };
            line(&mut self.ui, id, name, style, name_ink);
        } else if rect.h < ONE_LINE {
            let row = self.ui.add(id, Node::row().spacing(6).width(Size::Flex(1)));
            line(&mut self.ui, row, name, TextStyle::HEADER, name_ink);
            let time = occ.start.time();
            line(&mut self.ui, row, time.into(), TextStyle::SMALL, detail_ink);
        } else {
            line(&mut self.ui, id, name, TextStyle::HEADER, name_ink);
            line(
                &mut self.ui,
                id,
                times(occ).into(),
                TextStyle::SMALL,
                detail_ink,
            );
            if rect.h >= THREE_LINES && !occ.event.place.trim().is_empty() {
                line(
                    &mut self.ui,
                    id,
                    client(&occ.event.place),
                    TextStyle::SMALL,
                    detail_ink,
                );
            }
        }
        id
    }

    /// Whether only the name fits a day this wide.
    pub(super) fn names_only(width: i32) -> bool {
        width < NAME_ONLY
    }

    /// An event as one line: a bar in its calendar's full colour for whole days, else
    /// tinted with its time at the right.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn event_line(
        &mut self,
        parent: NodeId,
        target: Target,
        occ: &Occurrence,
        at: Option<(i32, i32)>,
        size: (Size, i32),
        look: Look,
        with_time: bool,
    ) -> NodeId {
        let bar = occ.is_bar();
        let past = occ.end <= self.now() && look == Look::Plain;
        let colors = self.theme.tokens.event(occ.color, past);
        let mut node = Node::row()
            .width(size.0)
            .height(Size::Fixed(size.1))
            .spacing(6)
            .align(Align::Center)
            .padding(insets(
                0,
                if bar { 10 } else { 7 },
                0,
                if bar { 10 } else { 7 },
            ))
            .radius(if bar { 6.0 } else { 5.0 });
        if let Some((x, y)) = at {
            node = node.at(x, y);
        }
        let on_color = self.theme.tokens.calendar().on_color;
        let (name_ink, detail_ink) = if bar && look != Look::Left {
            (on_color, on_color)
        } else {
            (colors.name, colors.detail)
        };
        node = match look {
            Look::Left => node.painter(Rc::new(Dashes {
                color: self.color_line(occ.color),
                radius: 5,
            })),
            _ if bar => node.fill(Paint::Token(occ.color.color())),
            _ => node.fill(Paint::Token(colors.fill)),
        };
        let id = if matches!(look, Look::Left | Look::Held) {
            let id = self.ui.add(parent, node);
            self.targets.push((id, target));
            id
        } else {
            let spoken = self.spoken(occ);
            self.add(parent, target, node.pressable(spoken))
        };
        self.ui.add(
            id,
            Node::label(client(self.name_of(occ)))
                .text_style(if bar {
                    TextStyle::HEADER
                } else {
                    TextStyle::LABEL
                })
                .level(TextLevel::Fixed(name_ink))
                .width(Size::Flex(1)),
        );
        if !bar && with_time {
            self.ui.add(
                id,
                Node::label(occ.start.time())
                    .text_style(TextStyle::SMALL)
                    .level(TextLevel::Fixed(detail_ink)),
            );
        }
        id
    }

    /// A page's title.
    pub(super) fn title(&mut self, parent: NodeId, text: impl Into<Text>) -> NodeId {
        let style = self.title_style();
        self.ui.add(
            parent,
            Node::label(text)
                .text_style(style)
                .access_role(AccessRole::Heading(1)),
        )
    }

    /// The headings' 34, or 21 where the page is too narrow for them.
    pub(super) fn title_style(&self) -> TextStyle {
        if self.page_width() < 500 {
            TextStyle::TITLE
        } else {
            TextStyle::DISPLAY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_times() {
        let d = |m, day| Date::new(2026, m, day).unwrap();
        let today = d(11, 7);
        let words = |s: Wall, e: Wall, all| when_words(s, e, all, today);
        assert_eq!(
            words(today.at(870), today.at(960), false),
            "Today, 14:30 to 16:00"
        );
        assert_eq!(
            words(d(11, 8).at(1050), d(11, 9).at(0), false),
            "Tomorrow, 17:30 to 00:00"
        );
        assert_eq!(
            words(d(11, 10).at(1320), d(11, 11).at(60), false),
            "Tuesday 10 November, 22:00 to Wednesday 11 November, 01:00"
        );
        assert_eq!(
            words(d(11, 5).at(0), d(11, 7).at(0), true),
            "Thursday 5 November to Yesterday"
        );
        assert_eq!(
            words(d(12, 24).at(0), d(12, 25).at(0), true),
            "Thursday 24 December, all day"
        );
        for (m, text) in [
            (45, "45 min"),
            (60, "1 hour"),
            (75, "1 h 15"),
            (120, "2 hours"),
            (1440, "1 day"),
            (4320, "3 days"),
        ] {
            assert_eq!(length(m), text);
        }
    }
}
