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

impl SettingsApp {
    fn modes(&self) -> Vec<Mode> {
        self.value("monitor.modes")
            .split(',')
            .filter_map(Mode::parse)
            .collect()
    }

    /// "49 inch", "49 inch, DisplayPort" (the parts known).
    fn display_facts(&self, with_connector: bool) -> Vec<String> {
        let mut facts = Vec::new();
        if let Some(i) = inches(self.value("monitor.size_mm")) {
            facts.push(format!("{i} inch"));
        }
        if with_connector && let Some(c) = connector(self.value("monitor.connector")) {
            facts.push(c.to_owned());
        }
        facts
    }

    pub(super) fn displays_page(&mut self, column: NodeId) {
        let current = Mode::parse(self.value("monitor.current"));
        let on_trial = self.value("monitor.trial") == "on";
        self.ui.add(column, super::space(21));
        if on_trial {
            self.trial_card(column);
        } else {
            self.arrangement(column, current);
        }
        let facts = self.display_facts(true);
        let note = (!facts.is_empty()).then(|| Text::from(facts.join(", ")));
        // The section's own spacing follows the card.
        self.section(column, "Display 1", note);
        let group = self.group(column);
        self.display_rows(group, current, on_trial);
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

    /// The drawing of the one display, the hint and Identify.
    fn arrangement(&mut self, column: NodeId, current: Option<Mode>) {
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
        let mut facts = self.display_facts(false);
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
    fn display_rows(&mut self, group: NodeId, current: Option<Mode>, on_trial: bool) {
        let modes = self.modes();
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
            let recommended = Mode::parse(self.value("monitor.recommended"));
            let automatic = self.value("monitor.mode") == "automatic" && !on_trial;
            // Resolutions, largest first, each once.
            let mut sizes: Vec<(u16, u16)> = Vec::new();
            for m in &modes {
                if !sizes.contains(&m.size()) {
                    sizes.push(m.size());
                }
            }
            let mut options = vec![(
                Target::Set("monitor.try", "automatic".into()),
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
                    Target::Set("monitor.try", best.text()),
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
                        Target::Set("monitor.try", m.text()),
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
        let scale = match self.value("monitor.scale") {
            "" => "1",
            v => v,
        };
        let shown = SCALES
            .iter()
            .find(|(v, _)| *v == scale)
            .map_or("", |(_, l)| l);
        let options = SCALES
            .iter()
            .map(|(v, l)| {
                (
                    Target::Set("monitor.scale", (*v).into()),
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
        let transform = match self.value("monitor.transform") {
            "" => "normal",
            v => v,
        };
        let shown = ORIENTATIONS
            .iter()
            .find(|(v, _)| *v == transform)
            .map_or("", |(_, l)| l);
        let options = ORIENTATIONS
            .iter()
            .map(|(v, l)| {
                (
                    Target::Set("monitor.transform", (*v).into()),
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
        let row = self.ui.add(group, self.row_node());
        self.text_pair(
            row,
            "Variable refresh rate",
            Some("Smoother motion in games and video"),
        );
        self.ui
            .add(row, Node::label("Not available").level(TextLevel::Muted));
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

/// The page in the sidebar and in search.
pub(super) const PAGE: PageInfo = PageInfo::new(
    Page::Displays,
    "Displays",
    Symbol::Desktop,
    "Arrangement, resolution and night light.",
    build,
)
.terms("monitors resolution refresh rate hz scale screen night light warm blue identify")
.rows(&[
    find("Resolution", "size monitor screen"),
    find("Refresh rate", "hz monitor screen"),
    find("Scale", "zoom dpi hidpi bigger"),
    find("Orientation", "rotate portrait landscape"),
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
        Action::Identify => {
            out.settings.push(("monitor.identify", "now".into()));
            false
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
