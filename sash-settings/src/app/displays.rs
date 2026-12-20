// SPDX-License-Identifier: Apache-2.0

//! The Displays page (mockup 40's Displays view, docs/design.md, "SETTINGS, mockups
//! 40 to 47"): the arrangement drawing of the one display Sash drives (its number, its
//! size in inches from the physical size sash-wm reads, Identify), then that display's
//! resolution and refresh rate as dropdowns, chosen from what sash-wm offers (sash-wm's
//! display_mode.rs, over sash_settings_v1). A new mode is tried by sash-wm, which goes
//! back to the old one by itself after 15 s unless Keep is pressed (undo, not a dialog;
//! the timer runs in sash-wm, so a black screen never needs Settings); while it is on
//! trial, the question takes the drawing's place. Nested, sash-wm shows its window's
//! size only. Scale (Scale S3) is a dropdown of 100% to 200% that sets `monitor.scale`:
//! sash-wm applies it at once and puts it on the same trial as a mode (also nested).
//! Orientation (owner, 2026-12-19) is a dropdown of Landscape, Portrait, Landscape
//! flipped and Portrait flipped that sets `monitor.transform`, on the same trial. The
//! arrangement drawing keeps the panel's own shape (a portrait drawing of a wide panel
//! leaves no room for its label). Variable refresh rate says "Not available" (a
//! milestone of its own: docs/display-workspaces-investigation.md).
//!
//! Several displays (multi-monitor M4; docs/multi-monitor-plan.md section 5, M4.2):
//! every value is read and set per display (`monitor.<connector>.*`; sash-wm's plain
//! alias of the primary is gone). With one display the page is as it was. With more,
//! the card draws every display at its logical size and place (`.position`,
//! `.logical`), scaled to fit, each with its number: a click or Tab selects one (its
//! rows follow below), a drag moves it (snapped flush against a neighbour's side, its
//! edges caught by the neighbour's within 13 px of the drawing), and the arrow keys
//! move the selected one a step that way (34 px of the drawing, then the nearest place
//! flush against a neighbour that lies that way). A move is sent as `.position` at
//! once: sash-wm keeps the arrangement whole (touching, no overlap) and sends every
//! display's place back. The selected display's group starts with "Main display" (a
//! picker of the displays, `monitors.primary`) and ends with its dock side (only the
//! sides no other display touches; the others named in the row's detail) and the mode
//! its new workspaces start in. Nothing of it is on a trial: nothing can go dark, and
//! a move is undone by moving it back.
//!
//! Brightness (owner, 2026-12-20; docs/brightness-investigation.md): a row after
//! Orientation, a slider in 5% steps (5 to 100) with the percentage, and a line saying
//! how it works, from sash-wm's `monitor.<connector>.brightness_via`: the monitor's own
//! brightness (DDC/CI or a laptop's backlight, driven by the shell), the picture dimmed
//! (sash-wm's colour ramp), or none. Opening the page asks the shell to read the
//! monitors again (`monitor.brightness_read`), so a change made with the monitor's own
//! buttons shows. A drag sends every step; the shell writes at most one every 250 ms.
//!
//! Night light (owner, 2026-12-14; sash-wm's night_light.rs): a switch, the schedule
//! (Always on, or Manual: the hours on a sub-page, half hours written as the clock
//! setting writes them) and the warmth as a slider of its three stops. The switch and
//! the schedule are one setting, `night_light` (off, on, scheduled): the schedule
//! chosen while the switch is off is kept by the page until it is switched on. Sunset
//! to sunrise is not offered (it needs a location). sash-wm sends
//! `night_light.available`; "no" (nested, or a display with no colour ramp) is said in
//! the section's note; the choices still apply where it is available.

use sash_ui::{Align, Node, NodeId, Paint, Size, Text, TextLevel, TextStyle, controls};

#[allow(unused_imports)]
use super::*;
use super::{SettingsApp, Target, hairline};

/// The scales sash-wm offers (`monitor.scale`) and how they are shown.
const SCALES: [(&str, &str); 5] = [
    ("1", "100%"),
    ("1.25", "125%"),
    ("1.5", "150%"),
    ("1.75", "175%"),
    ("2", "200%"),
];

/// The orientations sash-wm offers (`monitor.transform`) and how they are shown
/// (PROPOSAL wording: docs/design.md).
const ORIENTATIONS: [(&str, &str); 4] = [
    ("normal", "Landscape"),
    ("90", "Portrait"),
    ("180", "Landscape flipped"),
    ("270", "Portrait flipped"),
];

/// The dock's sides (sash-wm's `dock_position`) as the Desktop and dock page names
/// them.
const DOCK_SIDES: [(&str, &str); 3] = [("bottom", "Bottom"), ("left", "Left"), ("right", "Right")];

/// The primary display's key.
pub(super) const PRIMARY: &str = "monitors.primary";

/// The warmth's three stops, mildest first (sash-wm's values).
const WARMTH: [(&str, &str); 3] = [("4500", "Mild"), ("4000", "Medium"), ("3400", "Strong")];
/// The schedules offered: Sunset to sunrise needs a location (not offered).
const SCHEDULES: [(&str, &str); 2] = [("on", "Always on"), ("scheduled", "Manual")];

/// The arrangement drawing (mockup 40): the card 199 high; a display fits 384 x 108
/// keeping its shape (radius 8, the accent at 14% inside a 2 px accent ring), its
/// number 21/600 over its size 13 secondary, 2 apart; the hint 16 from the left, the
/// Identify button 13 from the right and 10 from the bottom.
const DRAWING: i32 = 199;
const DRAWN: (i32, i32) = (384, 108);
const DRAWN_RADIUS: f32 = 8.0;
const DRAWN_FILL: u8 = 14;
const DRAWN_RING: f32 = 2.0;
/// The arrangement of several displays (PROPOSAL, docs/design.md "Displays, several"):
/// the drawing fits the card's width less 21 on each side and DRAWN's height; each
/// display drawn 2 inside its place (4 between neighbours); the unselected ones the page
/// surface inside a 1 px ring of the tertiary token (owner, 2026-12-20: the pressed
/// overlay and the hairline were barely visible in light mode; the ring is at least 3:1
/// against the card in both appearances), the selected one as the one display is drawn.
/// A drag starts after 4 px; edges are caught within 13 px of the drawing; an arrow key
/// moves 34 px of the drawing.
const AREA_SIDE: i32 = 21;
const UNSELECTED_FILL: Surface = Surface::Page;
const UNSELECTED_RING: TextLevel = TextLevel::Tertiary;
const DRAWN_INSET: i32 = 2;
const DRAG_START: f64 = 4.0;
const SNAP: f64 = 13.0;
const KEY_STEP: f64 = 34.0;
/// A display's number and its facts line show only where they fit (the drawing's
/// pixels): the number from 34 high, the line from 144 x 60.
const NUMBER_ROOM: i32 = 34;
const FACTS_ROOM: (i32, i32) = (144, 60);

/// The Hours row's two dropdowns (PROPOSAL: a time is short; their menus are long
/// lists, 233 wide, with a search box).
const TIME_DROPDOWN: i32 = 110;

/// "HH:MM" as minutes after midnight.
fn minutes(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// A time as the clock setting writes it: "20:30" or "8:30 PM".
fn time_label(minutes: u32, twenty_four: bool) -> String {
    let (h, m) = (minutes / 60 % 24, minutes % 60);
    if twenty_four {
        return format!("{h:02}:{m:02}");
    }
    let half = if h < 12 { "AM" } else { "PM" };
    let h12 = match h % 12 {
        0 => 12,
        h => h,
    };
    format!("{h12}:{m:02} {half}")
}

/// A mode as sash-wm sends it: "WxH@mHz".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mode {
    pub width: u16,
    pub height: u16,
    pub mhz: u32,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        let (size, mhz) = text.split_once('@')?;
        let (width, height) = size.split_once('x')?;
        Some(Self {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            mhz: mhz.parse().ok()?,
        })
    }

    fn text(&self) -> String {
        format!("{}x{}@{}", self.width, self.height, self.mhz)
    }

    fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }
}

/// "5120 × 1440".
fn resolution((w, h): (u16, u16)) -> String {
    format!("{w} × {h}")
}

/// "60 Hz", "239.76 Hz".
pub(super) fn rate(mhz: u32) -> String {
    if mhz.is_multiple_of(1000) {
        return format!("{} Hz", mhz / 1000);
    }
    let text = format!("{:.2}", mhz as f64 / 1000.0);
    format!("{} Hz", text.trim_end_matches('0').trim_end_matches('.'))
}

/// The diagonal in whole inches from sash-wm's "WxH" millimetres (None: unknown).
fn inches(size_mm: &str) -> Option<u32> {
    let (w, h) = size_mm.split_once('x')?;
    let (w, h): (f64, f64) = (w.parse().ok()?, h.parse().ok()?);
    if w <= 0.0 || h <= 0.0 || w > 10_000.0 || h > 10_000.0 {
        return None;
    }
    Some(((w * w + h * h).sqrt() / 25.4).round() as u32)
}

/// The connector's kind as people know it, from the kernel's short name (unknown:
/// None, and nothing is said).
fn connector(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "DP" => "DisplayPort",
        "HDMI-A" | "HDMI-B" => "HDMI",
        "eDP" | "LVDS" | "DSI" => "Built-in",
        "DVI-I" | "DVI-D" | "DVI-A" => "DVI",
        "VGA" => "VGA",
        "USB" => "USB",
        "Virtual" => "Virtual",
        _ => return None,
    })
}

/// The display drawn at most `DRAWN`, keeping the shape of its resolution.
fn drawn_size(size: Option<(u16, u16)>) -> (i32, i32) {
    let Some((w, h)) = size.filter(|(w, h)| *w > 0 && *h > 0) else {
        return (DRAWN.1 * 16 / 9, DRAWN.1);
    };
    let (w, h) = (f64::from(w), f64::from(h));
    let scale = (f64::from(DRAWN.0) / w).min(f64::from(DRAWN.1) / h);
    ((w * scale).round() as i32, (h * scale).round() as i32)
}

/// A display's key: `monitor.<connector>.<field>`.
pub(super) fn display_key(connector: &str, field: &str) -> String {
    format!("monitor.{connector}.{field}")
}

/// A rectangle of the arrangement (sash-wm's global logical pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    fn right(&self) -> i32 {
        self.x + self.w
    }
    fn bottom(&self) -> i32 {
        self.y + self.h
    }
    fn overlaps(&self, o: &Area) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    /// Sharing an edge of positive length (a corner alone does not count).
    fn touches(&self, o: &Area) -> bool {
        let spans = |a0: i32, a1: i32, b0: i32, b1: i32| a0 < b1 && b0 < a1;
        ((self.right() == o.x || o.right() == self.x)
            && spans(self.y, self.bottom(), o.y, o.bottom()))
            || ((self.bottom() == o.y || o.bottom() == self.y)
                && spans(self.x, self.right(), o.x, o.right()))
    }
}

/// Where a display of `size` goes when moved towards `wanted`: the nearest place flush
/// against one of `others`' sides (sharing an edge, overlapping none), sliding along
/// that side towards `wanted`, its edges caught by the neighbour's (aligned starts,
/// ends or centres) within `snap`. With `towards` (a key's direction), only places
/// moved that way from `from` count. None: no such place (one display alone keeps its
/// place).
pub(super) fn snap_place(
    others: &[Area],
    (w, h): (i32, i32),
    wanted: (i32, i32),
    snap: i32,
    towards: Option<((i32, i32), (i32, i32))>,
) -> Option<(i32, i32)> {
    let catch = |v: i32, marks: [i32; 3]| {
        marks
            .into_iter()
            .filter(|m| (m - v).abs() <= snap)
            .min_by_key(|m| (m - v).abs())
            .unwrap_or(v)
    };
    let mut candidates = Vec::new();
    for p in others {
        let y = catch(
            wanted.1.clamp(p.y - h + 1, p.bottom() - 1),
            [p.y, p.bottom() - h, p.y + (p.h - h) / 2],
        );
        let x = catch(
            wanted.0.clamp(p.x - w + 1, p.right() - 1),
            [p.x, p.right() - w, p.x + (p.w - w) / 2],
        );
        for y in [y, p.y, p.bottom() - h] {
            candidates.push((p.right(), y));
            candidates.push((p.x - w, y));
        }
        for x in [x, p.x, p.right() - w] {
            candidates.push((x, p.bottom()));
            candidates.push((x, p.y - h));
        }
    }
    candidates
        .into_iter()
        .filter(|&(x, y)| {
            let r = Area { x, y, w, h };
            !others.iter().any(|o| o.overlaps(&r)) && others.iter().any(|o| o.touches(&r))
        })
        .filter(|&(x, y)| match towards {
            Some(((dx, dy), from)) => (x - from.0) * dx + (y - from.1) * dy > 0,
            None => true,
        })
        .min_by_key(|&(x, y)| {
            let (dx, dy) = (i64::from(x - wanted.0), i64::from(y - wanted.1));
            dx * dx + dy * dy
        })
}

/// One display of the arrangement, as Settings was told it.
#[derive(Clone, Debug)]
pub(super) struct Placed {
    pub connector: String,
    pub number: String,
    pub area: Area,
}

/// "x,y" and "WxH" as sash-wm sends them.
fn pair(text: &str, sep: char) -> Option<(i32, i32)> {
    let (a, b) = text.split_once(sep)?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

impl SettingsApp {
    /// The connected displays' connectors in arrangement order (`monitors`).
    pub(super) fn connectors(&self) -> Vec<String> {
        self.value("monitors")
            .split(',')
            .filter(|c| !c.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// The display whose rows show: the one selected, else the primary, else the first.
    pub(super) fn shown_display(&self) -> String {
        let list = self.connectors();
        if let Some(s) = &self.own.displays.selected
            && list.contains(s)
        {
            return s.clone();
        }
        let primary = self.value("monitors.primary");
        if list.iter().any(|c| c == primary) {
            return primary.to_owned();
        }
        list.first().cloned().unwrap_or_default()
    }

    /// A value of display `connector`.
    fn display_value(&self, connector: &str, field: &str) -> &str {
        self.value(&display_key(connector, field))
    }

    /// Every display's place and logical size (a size not told yet: its mode's).
    pub(super) fn placed(&self) -> Vec<Placed> {
        let mut x = 0;
        self.connectors()
            .into_iter()
            .map(|c| {
                let (w, h) = pair(self.display_value(&c, "logical"), 'x')
                    .filter(|(w, h)| *w > 0 && *h > 0)
                    .or_else(|| {
                        Mode::parse(self.display_value(&c, "current"))
                            .map(|m| (i32::from(m.width).max(1), i32::from(m.height).max(1)))
                    })
                    .unwrap_or((1920, 1080));
                let (px, py) = pair(self.display_value(&c, "position"), ',').unwrap_or((x, 0));
                x = x.max(px + w);
                let number = self.display_value(&c, "number").to_owned();
                Placed {
                    connector: c,
                    number,
                    area: Area { x: px, y: py, w, h },
                }
            })
            .collect()
    }

    fn modes(&self, connector: &str) -> Vec<Mode> {
        self.display_value(connector, "modes")
            .split(',')
            .filter_map(Mode::parse)
            .collect()
    }

    /// "49 inch", "49 inch, DisplayPort" (the parts known).
    fn display_facts(&self, connector_name: &str, with_connector: bool) -> Vec<String> {
        let mut facts = Vec::new();
        if let Some(i) = inches(self.display_value(connector_name, "size_mm")) {
            facts.push(format!("{i} inch"));
        }
        if with_connector
            && let Some(c) = connector(self.display_value(connector_name, "connector"))
        {
            facts.push(c.to_owned());
        }
        facts
    }

    pub(super) fn displays_page(&mut self, column: NodeId) {
        let several = self.connectors().len() >= 2;
        let shown = self.shown_display();
        let current = Mode::parse(self.display_value(&shown, "current"));
        let on_trial = self.value("monitor.trial") == "on";
        self.ui.add(column, super::space(21));
        if on_trial {
            self.trial_card(column);
        } else if several {
            self.arrangement_several(column, &shown);
        } else {
            self.arrangement(column, &shown, current);
        }
        let facts = self.display_facts(&shown, true);
        let note = (!facts.is_empty()).then(|| Text::from(facts.join(", ")));
        // The section's own spacing follows the card.
        let number = match self.display_value(&shown, "number") {
            "" => "1".to_owned(),
            n => n.to_owned(),
        };
        self.display_section(column, format!("Display {number}"), note);
        let group = self.group(column);
        if several {
            self.main_display_row(group, &shown);
            self.ui.add(group, hairline());
        }
        self.display_rows(group, &shown, current, on_trial, several);
        if self.mode_refused {
            self.ui.add(column, super::space(10));
            self.ui.add(
                column,
                Node::label("That mode did not pass the display's test. Nothing changed.")
                    .level(TextLevel::Secondary),
            );
        }
        self.night_light_section(column);
    }

    /// A section header whose title is made here ("Display 2").
    fn display_section(&mut self, parent: NodeId, title: String, note: Option<Text>) {
        let row = self.ui.add(
            parent,
            Node::row()
                .padding(insets(21, 0, 10, 0))
                .spacing(8)
                .align(Align::Center),
        );
        self.ui
            .add(row, Node::label(title).text_style(TextStyle::HEADER));
        if let Some(note) = note {
            self.ui
                .add(row, Node::label(note).level(TextLevel::Tertiary));
        }
    }

    /// The drawing of the one display, the hint and Identify.
    fn arrangement(&mut self, column: NodeId, shown: &str, current: Option<Mode>) {
        let card = self.ui.add(
            column,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(DRAWING))
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0),
        );
        let (w, h) = drawn_size(current.map(|m| m.size()));
        let display = self.ui.add(
            card,
            Node::column()
                .width(Size::Fixed(w))
                .height(Size::Fixed(h))
                .spacing(2)
                .align(Align::Center)
                .fill(Paint::AccentAt(DRAWN_FILL))
                .ring(Paint::Accent, DRAWN_RING)
                .radius(DRAWN_RADIUS),
        );
        self.ui.add(display, Node::spacer());
        self.ui
            .add(display, Node::label("1").text_style(TextStyle::TITLE));
        let mut facts = self.display_facts(shown, false);
        facts.push("main".into());
        let line = facts.join(", ");
        let line = format!("{}{}", line[..1].to_uppercase(), &line[1..]);
        self.ui
            .add(display, Node::label(line).level(TextLevel::Secondary));
        self.ui.add(display, Node::spacer());
        let over = self.ui.add(
            card,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.ui.add(over, Node::spacer());
        let bottom = self.ui.add(
            over,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(0, 13, 10, 16))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui.add(
            bottom,
            Node::label("Sash drives one display, so there is nothing to drag yet.")
                .level(TextLevel::Muted)
                .width(Size::Flex(1)),
        );
        self.identify_button(bottom);
    }

    /// Identify: every display shows its number for a moment.
    fn identify_button(&mut self, bottom: NodeId) {
        let identify = controls::add_button(
            &mut self.ui,
            bottom,
            "Identify",
            controls::Tone::Plain,
            None,
        );
        self.targets.push((
            identify,
            Target::Act(PageAction::Displays(Action::Identify)),
        ));
    }

    /// Several displays: each drawn at its place and size, scaled to fit; the selected
    /// one in the accent; the hint and Identify below.
    fn arrangement_several(&mut self, column: NodeId, shown: &str) {
        let card = self.ui.add(
            column,
            Node::stack()
                .width(Size::Flex(1))
                .height(Size::Fixed(DRAWING))
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0),
        );
        let mut placed = self.placed();
        // A display being dragged is drawn where it would go.
        if let Some(drag) = self.own.displays.drag.as_ref().filter(|d| d.moved)
            && let Some(p) = placed.iter_mut().find(|p| p.connector == drag.connector)
        {
            p.area.x = drag.to.0;
            p.area.y = drag.to.1;
        }
        let x0 = placed.iter().map(|p| p.area.x).min().unwrap_or(0);
        let y0 = placed.iter().map(|p| p.area.y).min().unwrap_or(0);
        let x1 = placed.iter().map(|p| p.area.right()).max().unwrap_or(1);
        let y1 = placed.iter().map(|p| p.area.bottom()).max().unwrap_or(1);
        let (bw, bh) = (f64::from((x1 - x0).max(1)), f64::from((y1 - y0).max(1)));
        let room = (self.content_width - 2 * AREA_SIDE).max(1);
        let k = (f64::from(room) / bw).min(f64::from(DRAWN.1) / bh);
        // Arrangement px to the drawing's: each edge on its own, so neighbours keep
        // their gap.
        let to = |v: i32, from: i32| (f64::from(v - from) * k).round() as i32;
        let area = self.ui.add(
            card,
            Node::stack()
                .width(Size::Fixed(to(x1, x0)))
                .height(Size::Fixed(to(y1, y0)))
                .align(Align::Start),
        );
        self.own.displays.area = Some(area);
        self.own.displays.frame = (x0, y0, k);
        let primary = self.value("monitors.primary").to_owned();
        for p in &placed {
            let a = p.area;
            let (vx, vy) = (to(a.x, x0) + DRAWN_INSET, to(a.y, y0) + DRAWN_INSET);
            let vw = (to(a.right(), x0) - DRAWN_INSET - vx).max(1);
            let vh = (to(a.bottom(), y0) - DRAWN_INSET - vy).max(1);
            let selected = p.connector == shown;
            let main = p.connector == primary;
            let mut facts = self.display_facts(&p.connector, false);
            if main {
                facts.push("main".into());
            }
            let line = facts.join(", ");
            let line = match line.chars().next() {
                Some(first) => format!("{}{}", first.to_uppercase(), &line[first.len_utf8()..]),
                None => line,
            };
            let name = if line.is_empty() {
                format!("Display {}", p.number)
            } else {
                format!("Display {}, {}", p.number, line.to_lowercase())
            };
            let mut node = Node::column()
                .at(vx, vy)
                .width(Size::Fixed(vw))
                .height(Size::Fixed(vh))
                .spacing(2)
                .align(Align::Center)
                .radius(DRAWN_RADIUS)
                .pressable(name)
                .checked(selected);
            node = if selected {
                node.fill(Paint::AccentAt(DRAWN_FILL))
                    .ring(Paint::Accent, DRAWN_RING)
            } else {
                node.fill(Paint::Surface(UNSELECTED_FILL))
                    .ring(Paint::Text(UNSELECTED_RING), 1.0)
            };
            let id = self.ui.add(area, node);
            self.ui.add(id, Node::spacer());
            if vh >= NUMBER_ROOM {
                self.ui.add(
                    id,
                    Node::label(p.number.clone()).text_style(TextStyle::TITLE),
                );
            }
            if vw >= FACTS_ROOM.0 && vh >= FACTS_ROOM.1 && !line.is_empty() {
                self.ui
                    .add(id, Node::label(line).level(TextLevel::Secondary));
            }
            self.ui.add(id, Node::spacer());
            self.targets.push((
                id,
                Target::Act(PageAction::Displays(Action::Select(p.connector.clone()))),
            ));
        }
        let over = self.ui.add(
            card,
            Node::column().width(Size::Flex(1)).height(Size::Flex(1)),
        );
        self.ui.add(over, Node::spacer());
        let bottom = self.ui.add(
            over,
            Node::row()
                .width(Size::Flex(1))
                .padding(insets(0, 13, 10, 16))
                .spacing(13)
                .align(Align::Center),
        );
        self.ui.add(
            bottom,
            Node::label("Drag a display, or select it and use the arrow keys.")
                .level(TextLevel::Muted)
                .width(Size::Flex(1)),
        );
        self.identify_button(bottom);
    }

    /// "Main display": a picker of the displays (`monitors.primary`).
    fn main_display_row(&mut self, group: NodeId, shown: &str) {
        let primary = self.value("monitors.primary").to_owned();
        let placed = self.placed();
        let label = |p: &Placed| format!("Display {}", p.number);
        let current = placed
            .iter()
            .find(|p| p.connector == primary)
            .map(label)
            .unwrap_or_default();
        let options = placed
            .iter()
            .map(|p| {
                (
                    Target::SetDisplay(PRIMARY.to_owned(), p.connector.clone()),
                    Text::from(label(p)),
                    p.connector == primary,
                )
            })
            .collect();
        let detail = if shown == primary {
            "This one: banners, the tray and the desktop's icons show here"
        } else {
            "Banners, the tray and the desktop's icons show there"
        };
        self.dropdown_row(
            group,
            "display.main",
            "Main display",
            Some(detail),
            current.into(),
            options,
        );
    }

    /// The sides of display `c` another display touches: (bottom, left, right).
    fn shared_sides(&self, c: &str) -> (bool, bool, bool) {
        let placed = self.placed();
        let Some(me) = placed.iter().find(|p| p.connector == c).map(|p| p.area) else {
            return (false, false, false);
        };
        let others: Vec<Area> = placed
            .iter()
            .filter(|p| p.connector != c)
            .map(|p| p.area)
            .collect();
        let touched =
            |test: &dyn Fn(&Area) -> bool| others.iter().any(|o| o.touches(&me) && test(o));
        (
            touched(&|o| o.y == me.bottom()),
            touched(&|o| o.right() == me.x),
            touched(&|o| o.x == me.right()),
        )
    }

    /// The dock's side on display `c`: only the sides no other display touches.
    fn dock_row(&mut self, group: NodeId, c: &str) {
        let (bottom, left, right) = self.shared_sides(c);
        let chosen = self.display_value(c, "dock_position").to_owned();
        let key = display_key(c, "dock_position");
        let shown = DOCK_SIDES
            .iter()
            .find(|(v, _)| *v == chosen)
            .map_or("", |(_, l)| l);
        let options = DOCK_SIDES
            .iter()
            .zip([bottom, left, right])
            .filter(|(_, shared)| !shared)
            .map(|((v, l), _)| {
                (
                    Target::SetDisplay(key.clone(), (*v).into()),
                    Text::from(*l),
                    *v == chosen,
                )
            })
            .collect();
        let detail = match (bottom, left, right) {
            (false, false, false) => "Where the dock sits on this display",
            (false, true, false) => "Not on the left: another display is there",
            (false, false, true) => "Not on the right: another display is there",
            (false, true, true) => "Only at the bottom: other displays are at the sides",
            (true, false, false) => "Not at the bottom: another display is there",
            (true, true, false) => "Only on the right: other displays are next to it",
            (true, false, true) => "Only on the left: other displays are next to it",
            (true, true, true) => "Other displays are on every side; it stays at the bottom",
        };
        self.dropdown_row(
            group,
            "display.dock",
            "Dock position",
            Some(detail),
            shown.into(),
            options,
        );
    }

    /// The mode new workspaces on display `c` start in.
    fn layout_row(&mut self, group: NodeId, c: &str) {
        let chosen = self.display_value(c, "default_mode").to_owned();
        let key = display_key(c, "default_mode");
        let options_list = super::desktop::NEW_WINDOWS.options;
        let shown = options_list
            .iter()
            .find(|(v, _)| *v == chosen)
            .map_or("", |(_, l)| l);
        let options = options_list
            .iter()
            .map(|(v, l)| {
                (
                    Target::SetDisplay(key.clone(), (*v).into()),
                    Text::from(*l),
                    *v == chosen,
                )
            })
            .collect();
        self.dropdown_row(
            group,
            "display.layout",
            "Default layout",
            Some("How new workspaces on this display start"),
            shown.into(),
            options,
        );
    }

    /// The arrangement's own input (App::event calls it before the widgets): a press on
    /// a display selects it and may start a drag; motion moves it (snapped); the
    /// release sends its place; the arrow keys move the focused display. Some: taken,
    /// with what to send.
    pub fn displays_input(&mut self, input: &sash_ui::Input) -> Option<Reaction> {
        use sash_ui::{Input, Key, Pointer};
        if self.page != super::Page::Displays
            || self.sub.is_some()
            || self.overlay_shown
            || self.connectors().len() < 2
            || self.value("monitor.trial") == "on"
        {
            self.own.displays.drag = None;
            return None;
        }
        let mut out = Reaction::default();
        match input {
            Input::Key(key) => {
                let focused = self.ui.focused()?;
                let Some(Target::Act(PageAction::Displays(Action::Select(c)))) = self
                    .targets
                    .iter()
                    .find(|(n, _)| *n == focused)
                    .map(|(_, t)| t.clone())
                else {
                    return None;
                };
                let (dx, dy) = match key {
                    Key::Left => (-1, 0),
                    Key::Right => (1, 0),
                    Key::Up => (0, -1),
                    Key::Down => (0, 1),
                    _ => return None,
                };
                self.own.displays.selected = Some(c.clone());
                self.move_display_by_key(&c, (dx, dy), &mut out);
                self.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Displays(
                    Action::Select(c),
                ))));
                self.rebuild();
                Some(out)
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                let c = self.display_at(*x, *y)?;
                let was = self.placed().iter().find(|p| p.connector == c)?.area;
                self.own.displays.selected = Some(c.clone());
                self.own.displays.drag = Some(DisplayDrag {
                    connector: c.clone(),
                    from: (*x, *y),
                    was: (was.x, was.y),
                    to: (was.x, was.y),
                    moved: false,
                });
                self.rebuild();
                // A click selects without the focus ring; the keyboard moves it next.
                self.focus_display_quietly(&c);
                Some(out)
            }
            Input::Pointer(Pointer::Motion { x, y }) => {
                let drag = self.own.displays.drag.clone()?;
                let (_, _, k) = self.own.displays.frame;
                let (dx, dy) = (x - drag.from.0, y - drag.from.1);
                if !drag.moved && dx.hypot(dy) < DRAG_START {
                    return Some(out);
                }
                let wanted = (
                    drag.was.0 + (dx / k).round() as i32,
                    drag.was.1 + (dy / k).round() as i32,
                );
                let to = self
                    .place_for(&drag.connector, wanted, None)
                    .unwrap_or(drag.was);
                let changed = !drag.moved || to != drag.to;
                if let Some(d) = &mut self.own.displays.drag {
                    d.moved = true;
                    d.to = to;
                }
                if changed {
                    self.rebuild();
                    self.focus_display_quietly(&drag.connector);
                }
                Some(out)
            }
            Input::Pointer(Pointer::Release { .. }) => {
                let drag = self.own.displays.drag.take()?;
                if drag.moved && drag.to != drag.was {
                    self.send_position(&drag.connector, drag.to, &mut out);
                }
                self.rebuild();
                self.focus_display_quietly(&drag.connector);
                Some(out)
            }
            Input::Pointer(Pointer::Leave) => {
                self.own.displays.drag.take()?;
                self.rebuild();
                Some(out)
            }
            _ => None,
        }
    }

    /// The display drawn under (x, y) (window coordinates), if any.
    fn display_at(&self, x: f64, y: f64) -> Option<String> {
        let area = self.own.displays.area?;
        let r = self.ui.tree().get(area)?.rect();
        let (x0, y0, k) = self.own.displays.frame;
        let to = |v: i32, from: i32| f64::from(v - from) * k;
        self.placed().into_iter().find_map(|p| {
            let a = p.area;
            let (l, t) = (f64::from(r.x) + to(a.x, x0), f64::from(r.y) + to(a.y, y0));
            let (rr, b) = (
                f64::from(r.x) + to(a.right(), x0),
                f64::from(r.y) + to(a.bottom(), y0),
            );
            (x >= l && x < rr && y >= t && y < b).then_some(p.connector)
        })
    }

    /// Where display `c` goes when moved towards `wanted` (snap_place against the
    /// others; the catch and the step are in the drawing's pixels).
    fn place_for(
        &self,
        c: &str,
        wanted: (i32, i32),
        towards: Option<((i32, i32), (i32, i32))>,
    ) -> Option<(i32, i32)> {
        let placed = self.placed();
        let me = placed.iter().find(|p| p.connector == c)?.area;
        let others: Vec<Area> = placed
            .iter()
            .filter(|p| p.connector != c)
            .map(|p| p.area)
            .collect();
        let (_, _, k) = self.own.displays.frame;
        let snap = (SNAP / k.max(f64::EPSILON)).round() as i32;
        snap_place(&others, (me.w, me.h), wanted, snap, towards)
    }

    /// An arrow key on display `c`: a step that way, then the nearest place flush
    /// against a neighbour that lies that way; nothing when there is none.
    fn move_display_by_key(&mut self, c: &str, (dx, dy): (i32, i32), out: &mut Reaction) {
        let Some(me) = self.placed().into_iter().find(|p| p.connector == c) else {
            return;
        };
        let (_, _, k) = self.own.displays.frame;
        let step = (KEY_STEP / k.max(f64::EPSILON)).round().max(1.0) as i32;
        let from = (me.area.x, me.area.y);
        let wanted = (from.0 + dx * step, from.1 + dy * step);
        if let Some(to) = self.place_for(c, wanted, Some(((dx, dy), from)))
            && to != from
        {
            self.send_position(c, to, out);
        }
    }

    /// Sends display `c`'s new place; shown there at once (sash-wm's answer may move
    /// the others to keep the arrangement whole).
    fn send_position(&mut self, c: &str, (x, y): (i32, i32), out: &mut Reaction) {
        let key = display_key(c, "position");
        let value = format!("{x},{y}");
        self.values.insert(key.clone(), value.clone());
        out.display.push((key, value));
    }

    /// The keyboard (quietly: no ring after a click) on display `c`'s drawing.
    fn focus_display_quietly(&mut self, c: &str) {
        let t = Target::Act(PageAction::Displays(Action::Select(c.to_owned())));
        let node = self.targets.iter().find(|(_, x)| *x == t).map(|(n, _)| *n);
        self.ui.focus_quietly(node);
    }

    /// While a new mode is on trial, its question in the drawing's place.
    fn trial_card(&mut self, column: NodeId) {
        let card = self.ui.add(
            column,
            Node::column()
                .width(Size::Flex(1))
                .height(Size::Fixed(DRAWING))
                .spacing(13)
                .align(Align::Center)
                .fill(Paint::Surface(Surface::Raised))
                .radius(CARD_RADIUS)
                .ring(Paint::Hairline, 1.0),
        );
        self.ui.add(card, Node::spacer());
        self.ui.add(
            card,
            Node::label("Keep these display settings?").text_style(TextStyle::TITLE),
        );
        self.ui.add(
            card,
            Node::label("Otherwise they go back by themselves in 15 seconds.")
                .level(TextLevel::Secondary),
        );
        let buttons = self.ui.add(card, Node::row().spacing(10));
        let back = controls::add_button(
            &mut self.ui,
            buttons,
            "Go back",
            controls::Tone::Plain,
            None,
        );
        self.ui
            .set_name(back, "Go back to the previous display settings");
        self.targets
            .push((back, Target::Set("monitor.trial", "revert".into())));
        let keep =
            controls::add_button(&mut self.ui, buttons, "Keep", controls::Tone::Accent, None);
        self.ui.set_name(keep, "Keep the new display settings");
        self.targets
            .push((keep, Target::Set("monitor.trial", "keep".into())));
        self.ui.add(card, Node::spacer());
    }

    /// Resolution and refresh rate (or the window's size, nested), the scale, then the
    /// rows that are not available yet.
    fn display_rows(
        &mut self,
        group: NodeId,
        c: &str,
        current: Option<Mode>,
        on_trial: bool,
        several: bool,
    ) {
        let modes = self.modes(c);
        let try_key = display_key(c, "try");
        if modes.is_empty() {
            // Nested: the window's size, set by the desktop around it.
            let row = self.ui.add(group, self.row_node());
            self.text_pair(
                row,
                "Size",
                Some("Sash runs in a window here; the desktop around it sets its size"),
            );
            let size = current.map_or_else(String::new, |m| resolution(m.size()));
            self.ui
                .add(row, Node::label(size).level(TextLevel::Secondary));
        } else {
            let recommended = Mode::parse(self.display_value(c, "recommended"));
            let automatic = self.display_value(c, "mode") == "automatic" && !on_trial;
            // Resolutions, largest first, each once.
            let mut sizes: Vec<(u16, u16)> = Vec::new();
            for m in &modes {
                if !sizes.contains(&m.size()) {
                    sizes.push(m.size());
                }
            }
            let mut options = vec![(
                Target::SetDisplay(try_key.clone(), "automatic".into()),
                Text::from("Automatic"),
                automatic,
            )];
            for size in sizes {
                // The recommended rate at the recommended size, else the fastest.
                let best = recommended
                    .filter(|r| r.size() == size)
                    .or_else(|| {
                        modes
                            .iter()
                            .filter(|m| m.size() == size)
                            .max_by_key(|m| m.mhz)
                            .copied()
                    })
                    .expect("a mode of this size");
                let on = !automatic && current.is_some_and(|c| c.size() == size);
                options.push((
                    Target::SetDisplay(try_key.clone(), best.text()),
                    resolution(size).into(),
                    on,
                ));
            }
            let shown = match (automatic, current) {
                (true, Some(c)) => format!("Automatic, {}", resolution(c.size())),
                (_, Some(c)) => resolution(c.size()),
                _ => String::new(),
            };
            // A long dropdown (233; "Automatic, 5120 × 1440" fits), with its search box
            // from 9 choices.
            let row = self.ui.add(group, self.row_node());
            self.text_pair(
                row,
                "Resolution",
                Some("Automatic is the sharpest this display can show"),
            );
            let items = options
                .iter()
                .map(|(_, label, on)| controls::MenuItem::new(label.clone()).chosen(*on))
                .collect();
            let targets = options.into_iter().map(|(t, _, _)| t).collect();
            let long = super::overlay::MENU_LONG;
            self.dropdown_in(
                row,
                "display.resolution",
                "Resolution",
                "Resolution".into(),
                shown.into(),
                None,
                items,
                targets,
                Some((long, long)),
            );
            self.ui.add(group, hairline());
            let rates: Vec<(Target, Text, bool)> = modes
                .iter()
                .filter(|m| current.is_some_and(|c| c.size() == m.size()))
                .map(|m| {
                    (
                        Target::SetDisplay(try_key.clone(), m.text()),
                        rate(m.mhz).into(),
                        Some(*m) == current,
                    )
                })
                .collect();
            let shown = current.map_or_else(String::new, |c| rate(c.mhz));
            self.dropdown_row(
                group,
                "display.rate",
                "Refresh rate",
                None,
                shown.into(),
                rates,
            );
        }
        self.ui.add(group, hairline());
        let scale = match self.display_value(c, "scale") {
            "" => "1",
            v => v,
        }
        .to_owned();
        let scale = scale.as_str();
        let scale_key = display_key(c, "scale");
        let shown = SCALES
            .iter()
            .find(|(v, _)| *v == scale)
            .map_or("", |(_, l)| l);
        let options = SCALES
            .iter()
            .map(|(v, l)| {
                (
                    Target::SetDisplay(scale_key.clone(), (*v).into()),
                    Text::from(*l),
                    *v == scale,
                )
            })
            .collect();
        self.dropdown_row(
            group,
            "display.scale",
            "Scale",
            Some("Size of text and controls"),
            shown.into(),
            options,
        );
        self.ui.add(group, hairline());
        let transform = match self.display_value(c, "transform") {
            "" => "normal",
            v => v,
        }
        .to_owned();
        let transform = transform.as_str();
        let transform_key = display_key(c, "transform");
        let shown = ORIENTATIONS
            .iter()
            .find(|(v, _)| *v == transform)
            .map_or("", |(_, l)| l);
        let options = ORIENTATIONS
            .iter()
            .map(|(v, l)| {
                (
                    Target::SetDisplay(transform_key.clone(), (*v).into()),
                    Text::from(*l),
                    *v == transform,
                )
            })
            .collect();
        self.dropdown_row(
            group,
            "display.orientation",
            "Orientation",
            None,
            shown.into(),
            options,
        );
        self.ui.add(group, hairline());
        self.brightness_row(group, c);
        if several {
            self.ui.add(group, hairline());
            self.dock_row(group, c);
            self.ui.add(group, hairline());
            self.layout_row(group, c);
        }
        self.ui.add(group, hairline());
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Variable refresh rate",
            Some("Smoother motion in games and video"),
        );
        self.ui
            .add(row, Node::label("Not available").level(TextLevel::Muted));
    }

    /// Brightness: the slider and its percentage, and how it works (PROPOSAL,
    /// docs/design.md "Displays, brightness").
    fn brightness_row(&mut self, group: NodeId, c: &str) {
        let via = self.display_value(c, "brightness_via").to_owned();
        let value = self
            .display_value(c, "brightness")
            .parse::<u8>()
            .ok()
            .filter(|p| (BRIGHTNESS_FLOOR..=100).contains(p));
        let line = match via.as_str() {
            "ddc" | "backlight" => "Changes the display's own brightness",
            "software" => "Dims the picture; the display's own brightness is not changed",
            _ => "This display does not accept brightness changes",
        };
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Brightness", Some(line));
        self.own.displays.brightness = None;
        if !matches!(via.as_str(), "ddc" | "backlight" | "software") {
            self.ui
                .add(row, Node::label("Not available").level(TextLevel::Muted));
            return;
        }
        let Some(percent) = value else {
            self.ui.add(
                row,
                Node::label("Reading\u{2026}").level(TextLevel::Secondary),
            );
            return;
        };
        let word = self.ui.add(
            row,
            Node::label(format!("{percent}%"))
                .level(TextLevel::Secondary)
                .width(Size::Fixed(BRIGHTNESS_WORD))
                .align(sash_ui::Align::End),
        );
        let slider = self.ui.add(
            row,
            Node::slider(u16::from(percent / BRIGHTNESS_STEP), BRIGHTNESS_STOPS)
                .width(Size::Fixed(SLIDER_WIDTH))
                .named("Brightness"),
        );
        self.targets.push((
            slider,
            Target::Act(PageAction::Displays(Action::Brightness(c.to_owned()))),
        ));
        self.own.displays.brightness = Some((slider, word));
    }

    /// The schedule shown: the setting while night light is on, else the one the page
    /// keeps for when it is switched on.
    fn schedule(&self) -> &'static str {
        match self.value("night_light") {
            "on" => "on",
            "scheduled" => "scheduled",
            _ => self.own.displays.schedule.unwrap_or("scheduled"),
        }
    }

    /// Night light: the switch, the schedule, the hours (Manual) and the warmth.
    fn night_light_section(&mut self, column: NodeId) {
        let available = self.value("night_light.available") != "no";
        self.section(
            column,
            "Night light",
            (!available).then(|| Text::from("This display cannot be warmed; the choices are kept")),
        );
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.text_pair(row, "Warmer colours in the evening", None);
        let on = matches!(self.value("night_light"), "on" | "scheduled");
        let id = self.ui.add(row, Node::toggle(on).named("Night light"));
        self.targets
            .push((id, Target::Act(PageAction::Displays(Action::Switch))));
        self.ui.add(group, hairline());
        let schedule = self.schedule();
        let current = SCHEDULES
            .iter()
            .find(|(v, _)| *v == schedule)
            .map_or("", |(_, l)| l);
        let options = SCHEDULES
            .iter()
            .map(|(v, l)| {
                (
                    Target::Act(PageAction::Displays(Action::Schedule(v))),
                    Text::from(*l),
                    *v == schedule,
                )
            })
            .collect();
        self.dropdown_row(
            group,
            "night_light.schedule",
            "Schedule",
            None,
            current.into(),
            options,
        );
        if schedule == "scheduled" {
            self.ui.add(group, hairline());
            let twenty_four = self.value("clock.24_hour") != "off";
            let at =
                |app: &Self, key: &str| minutes(app.value(key)).map(|m| time_label(m, twenty_four));
            let hours = match (at(self, "night_light.from"), at(self, "night_light.to")) {
                (Some(from), Some(to)) => format!("{from} to {to}"),
                _ => String::new(),
            };
            self.sub_row(
                group,
                "Hours",
                None,
                Some(hours.into()),
                Target::Sub(Some(NIGHT_LIGHT_VIEW)),
            );
        }
        self.ui.add(group, hairline());
        let warmth = self.value("night_light.warmth").to_owned();
        let stop = WARMTH.iter().position(|(v, _)| *v == warmth).unwrap_or(1);
        let row = self.ui.add(group, self.row_node());
        // The title and the stop's word (changed in place as the slider moves).
        self.outline(row, "Warmth");
        let text = self
            .ui
            .add(row, Node::column().spacing(2).width(Size::Flex(1)));
        self.ui
            .add(text, Node::label("Warmth").text_style(TextStyle::LABEL));
        let word = self.ui.add(
            text,
            Node::label(WARMTH[stop].1).level(TextLevel::Secondary),
        );
        self.own.displays.warmth_word = Some(word);
        let slider = self.ui.add(
            row,
            Node::slider(stop as u16, WARMTH.len() as u16)
                .width(Size::Fixed(SLIDER_WIDTH))
                .named("Warmth"),
        );
        self.targets
            .push((slider, Target::Act(PageAction::Displays(Action::Warmth))));
        self.own.displays.warmth = Some(slider);
    }

    /// The hours of a Manual schedule (a sub-page, mockup 47): From and To, half hours.
    fn night_light_hours(&mut self, column: NodeId) {
        self.sub_header(column, Target::Sub(None), "Night light hours");
        let group = self.group(column);
        let twenty_four = self.value("clock.24_hour") != "off";
        for (i, (key, title, detail)) in [
            ("night_light.from", "From", "When it starts"),
            ("night_light.to", "To", "When it ends"),
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let chosen = minutes(self.value(key));
            let options: Vec<(Target, Text, bool)> = (0..48u32)
                .map(|n| n * 30)
                .map(|m| {
                    (
                        Target::Set(key, format!("{:02}:{:02}", m / 60, m % 60)),
                        Text::from(time_label(m, twenty_four)),
                        chosen == Some(m),
                    )
                })
                .collect();
            let shown = chosen.map_or_else(String::new, |m| time_label(m, twenty_four));
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, title, Some(detail));
            let items: Vec<controls::MenuItem> = options
                .iter()
                .map(|(_, label, on)| controls::MenuItem::new(label.clone()).chosen(*on))
                .collect();
            let targets = options.into_iter().map(|(t, _, _)| t).collect();
            self.dropdown_in(
                row,
                key,
                title,
                title.into(),
                shown.into(),
                None,
                items,
                targets,
                Some((TIME_DROPDOWN, super::overlay::MENU_LONG)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unselected display in the arrangement: its ring (the tertiary token over the
    /// page fill it is drawn on) against the raised card is at least the non-text 3:1
    /// in both appearances (owner, 2026-12-20). Prints the ratios for the report.
    #[test]
    fn unselected_displays_stand_out_from_the_card() {
        for mode in [sash_theme::Mode::Dark, sash_theme::Mode::Light] {
            let tokens = sash_theme::Theme::of(mode);
            let fill = match UNSELECTED_FILL {
                Surface::Page => tokens.page,
                Surface::Raised => tokens.raised,
                Surface::Chrome => tokens.chrome,
            };
            let ring = sash_theme::over(sash_ui::Theme::of(mode).text_token(UNSELECTED_RING), fill);
            let card = tokens.raised;
            let edge = sash_theme::contrast(ring, card);
            let inner = sash_theme::contrast(ring, fill);
            let body = sash_theme::contrast(fill, card);
            println!(
                "{mode:?}: ring {} on card {}: {edge:.2}:1; ring on fill {}: {inner:.2}:1; fill on card: {body:.2}:1",
                ring.hex_string(),
                card.hex_string(),
                fill.hex_string()
            );
            assert!(edge >= sash_theme::NON_TEXT_CONTRAST, "{mode:?}: {edge:.2}");
        }
    }

    #[test]
    fn times_follow_the_clock_setting() {
        assert_eq!(time_label(0, true), "00:00");
        assert_eq!(time_label(20 * 60 + 30, true), "20:30");
        assert_eq!(time_label(0, false), "12:00 AM");
        assert_eq!(time_label(12 * 60, false), "12:00 PM");
        assert_eq!(time_label(20 * 60 + 30, false), "8:30 PM");
        assert_eq!(minutes("07:30"), Some(450));
        assert_eq!(minutes("25:00"), None);
    }

    #[test]
    fn rates_read_well() {
        assert_eq!(rate(60_000), "60 Hz");
        assert_eq!(rate(239_761), "239.76 Hz");
        assert_eq!(rate(59_977), "59.98 Hz");
        assert_eq!(rate(119_900), "119.9 Hz");
        assert_eq!(
            Mode::parse("5120x1440@239761").unwrap().text(),
            "5120x1440@239761"
        );
        assert_eq!(Mode::parse("garbage"), None);
    }

    /// The panel as people know it: whole inches from millimetres, the connector's
    /// kind in words, and the drawing's shape.
    #[test]
    fn the_panel_reads_well() {
        assert_eq!(inches("1190x340"), Some(49));
        assert_eq!(inches("597x336"), Some(27));
        assert_eq!(inches("344x194"), Some(16));
        for bad in ["", "0x0", "x", "12", "-5x3", "99999x1"] {
            assert_eq!(inches(bad), None, "{bad}");
        }
        assert_eq!(connector("DP"), Some("DisplayPort"));
        assert_eq!(connector("HDMI-A"), Some("HDMI"));
        assert_eq!(connector("eDP"), Some("Built-in"));
        assert_eq!(connector("Unknown"), None);
        assert_eq!(drawn_size(Some((5120, 1440))), (384, 108));
        assert_eq!(drawn_size(Some((2560, 1440))), (192, 108));
        assert_eq!(drawn_size(Some((1080, 1920))), (61, 108));
        assert_eq!(drawn_size(None), (192, 108));
    }
}

/// Brightness: 5% steps from 0 (shown as the floor) to 100, never under 5
/// (sash-wm's brightness.rs), the percentage's width (PROPOSAL).
const BRIGHTNESS_STEP: u8 = 5;
const BRIGHTNESS_STOPS: u16 = 21;
const BRIGHTNESS_FLOOR: u8 = 5;
const BRIGHTNESS_WORD: i32 = 34;

/// Settings > Displays opened: the shell reads the monitors again (their own buttons
/// may have changed them).
fn entered(_app: &mut SettingsApp, _from: Page, out: &mut Reaction) {
    out.settings.push(("monitor.brightness_read", "1".into()));
}

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Displays,
    "Displays",
    Symbol::Desktop,
    "Arrangement, resolution and night light.",
    build,
)
.terms("monitors resolution refresh rate hz scale screen night light warm blue identify brightness")
.enter(entered)
.rows(&[
    find("Resolution", "size monitor screen"),
    find("Refresh rate", "hz monitor screen"),
    find("Scale", "zoom dpi hidpi bigger"),
    find("Orientation", "rotate portrait landscape"),
    find("Brightness", "dim bright backlight monitor ddc"),
    find("Variable refresh rate", "vrr freesync gsync adaptive"),
    find("Night light", "warm blue evening"),
    find("Warmth", "night light warm"),
]);

/// What this page's own controls do (`Target::Act(PageAction::Displays(..))`).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    /// Night light's switch.
    Switch,
    /// A schedule chosen (sash-wm's value).
    Schedule(&'static str),
    /// The warmth slider moved.
    Warmth,
    /// The display's number on the screen for a moment (the shell draws it).
    Identify,
    /// A display of the arrangement selected (its connector): its rows show.
    Select(String),
    /// A display's brightness slider moved (its connector).
    Brightness(String),
}

/// Acts on one of the page's own controls; true: the page is built again.
pub(super) fn act(app: &mut SettingsApp, action: Action, out: &mut Reaction) -> bool {
    match action {
        Action::Switch => {
            if matches!(app.value("night_light"), "on" | "scheduled") {
                app.own.displays.schedule = Some(app.schedule());
                app.set("night_light", "off".into(), out);
            } else {
                let schedule = app.schedule();
                app.set("night_light", schedule.into(), out);
            }
            true
        }
        Action::Schedule(schedule) => {
            app.own.displays.schedule = Some(schedule);
            if matches!(app.value("night_light"), "on" | "scheduled") {
                app.set("night_light", schedule.into(), out);
            }
            app.open = None;
            true
        }
        Action::Warmth => {
            let stop = app
                .own
                .displays
                .warmth
                .and_then(|n| app.ui.slider_value(n))
                .map_or(1, usize::from)
                .min(WARMTH.len() - 1);
            let value = WARMTH[stop].0;
            if app.value("night_light.warmth") == value {
                return false;
            }
            app.set("night_light.warmth", value.into(), out);
            // In place: the word under the title follows; a drag goes on.
            if let Some(word) = app.own.displays.warmth_word {
                app.ui.set_text(word, WARMTH[stop].1);
            }
            false
        }
        Action::Brightness(c) => {
            let Some((slider, word)) = app.own.displays.brightness else {
                return false;
            };
            let stop = app.ui.slider_value(slider).unwrap_or(BRIGHTNESS_STOPS - 1);
            let percent =
                (stop.min(BRIGHTNESS_STOPS - 1) as u8 * BRIGHTNESS_STEP).max(BRIGHTNESS_FLOOR);
            let key = display_key(&c, "brightness");
            if app.values.get(&key).map(String::as_str) == Some(percent.to_string().as_str()) {
                return false;
            }
            // In place: a drag goes on; the shell paces what reaches the monitor.
            app.values.insert(key.clone(), percent.to_string());
            out.display.push((key, percent.to_string()));
            app.ui.set_text(word, format!("{percent}%"));
            false
        }
        Action::Identify => {
            out.settings.push(("monitor.identify", "now".into()));
            false
        }
        Action::Select(c) => {
            app.own.displays.selected = Some(c.clone());
            app.focus_after = Some(FocusAfter::Target(Target::Act(PageAction::Displays(
                Action::Select(c),
            ))));
            true
        }
    }
}

/// The page's own state (`SettingsApp::own.displays`).
#[derive(Default)]
pub(super) struct State {
    /// The schedule chosen while night light is off (None: Manual).
    pub schedule: Option<&'static str>,
    /// The warmth slider and its word, while the page shows.
    pub warmth: Option<NodeId>,
    pub warmth_word: Option<NodeId>,
    /// The brightness slider and its percentage, while the page shows.
    pub brightness: Option<(NodeId, NodeId)>,
    /// The display whose rows show (its connector; None: the primary).
    pub selected: Option<String>,
    /// A display being dragged in the arrangement.
    pub drag: Option<DisplayDrag>,
    /// The arrangement's drawing while it shows, and how it maps the arrangement: its
    /// left and top (arrangement px) and the drawing's pixels per arrangement pixel.
    pub area: Option<NodeId>,
    pub frame: (i32, i32, f64),
}

/// A drag in the arrangement: the display, where the press was (window px), its place
/// before and where it would go now (arrangement px), and whether it moved yet.
#[derive(Clone, Debug)]
pub(super) struct DisplayDrag {
    pub connector: String,
    pub from: (f64, f64),
    pub was: (i32, i32),
    pub to: (i32, i32),
    pub moved: bool,
}

/// The night light hours: the page's sub-page.
pub(super) const NIGHT_LIGHT_VIEW: u16 = 0;

/// The page, or the night light hours in its place.
fn build(app: &mut SettingsApp, column: NodeId) {
    if app.sub == Some(NIGHT_LIGHT_VIEW) {
        app.night_light_hours(column);
    } else {
        app.displays_page(column);
    }
}
