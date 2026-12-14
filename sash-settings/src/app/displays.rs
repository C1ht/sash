// SPDX-License-Identifier: Apache-2.0

//! The Displays page for one monitor (docs/settings-investigation.md, S3): the
//! resolution and the refresh rate, chosen from what sash-wm offers (sash-wm's
//! display_mode.rs, over sash_settings_v1). A new mode is tried by sash-wm, which goes
//! back to the old one by itself after 15 s unless Keep is pressed (undo, not a
//! dialog; the timer runs in sash-wm, so a black screen never needs Settings).
//! Nested, sash-wm shows its window's size only. Scale and arrangement come later.
//!
//! Night light (owner, 2026-12-14; sash-wm's night_light.rs): off, always on or
//! scheduled, the schedule's two times (half hours, shown as the clock setting writes
//! them) and the warmth. sash-wm sends `night_light.available`; "no" (nested, or a
//! display with no colour ramp) is said under the choices, which still apply where it
//! is available.

use sash_ui::{Node, NodeId, Size, Text, TextLevel};

use super::{Choice, SettingsApp, Target, hairline};

const NIGHT_LIGHT: Choice = Choice {
    key: "night_light",
    title: "Night light",
    detail: "Warmer colours, easier on the eyes at night",
    options: &[
        ("off", "Off"),
        ("on", "Always on"),
        ("scheduled", "Scheduled"),
    ],
};
const WARMTH: Choice = Choice {
    key: "night_light.warmth",
    title: "Warmth",
    detail: "How warm the colours become",
    options: &[("4500", "Mild"), ("4000", "Medium"), ("3400", "Strong")],
};
/// The schedule's times: half hours, a slot per button ("12:30 PM" with its padding),
/// TIME_LINES lines a page (pages cannot scroll), the page with the chosen time first.
const TIME_SLOT: i32 = 84;
const TIME_LINES: usize = 2;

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

/// The resolution choices: a slot per button ("5120 × 1440" with its padding) and
/// lines a page (pages cannot scroll; what fits the window's least height with the
/// trial notice showing).
const SIZE_SLOT: i32 = 110;
const SIZE_LINES: usize = 2;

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

impl SettingsApp {
    fn modes(&self) -> Vec<Mode> {
        self.value("monitor.modes")
            .split(',')
            .filter_map(Mode::parse)
            .collect()
    }

    pub(super) fn displays_page(&mut self, column: NodeId) {
        let modes = self.modes();
        let current = Mode::parse(self.value("monitor.current"));
        let recommended = Mode::parse(self.value("monitor.recommended"));
        let on_trial = self.value("monitor.trial") == "on";
        if on_trial {
            self.section(column, "New display settings", None);
            let group = self.group(column);
            let row = self.ui.add(group, self.row_node());
            self.text_pair(
                row,
                "Keep these display settings?",
                Some("Otherwise they go back by themselves in 15 seconds."),
            );
            let buttons = self.ui.add(row, Node::row().spacing(8));
            let back = self.ui.add(
                buttons,
                Node::button("Go back").named("Go back to the previous display settings"),
            );
            self.targets
                .push((back, Target::Set("monitor.trial", "revert".into())));
            let keep = self.ui.add(
                buttons,
                Node::button("Keep")
                    .accent()
                    .named("Keep the new display settings"),
            );
            self.targets
                .push((keep, Target::Set("monitor.trial", "keep".into())));
        }
        self.section(
            column,
            "Display",
            Some("Scale and more than one display come in a later version.".into()),
        );
        let group = self.group(column);
        if modes.is_empty() {
            // Nested: the window's size, set by the desktop around it.
            let row = self.ui.add(group, self.row_node());
            self.text_pair(
                row,
                "Size",
                Some("Sash runs in a window here; its size is set by the desktop around it."),
            );
            let size = current.map_or_else(String::new, |m| resolution(m.size()));
            self.ui
                .add(row, Node::label(size).level(TextLevel::Secondary));
        } else {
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
            // Pages of whole lines that fit the width (pages cannot scroll).
            let per_line = ((self.content_width - 2 * 16 + 8) / (SIZE_SLOT + 8)).max(1) as usize;
            let per_page = per_line * SIZE_LINES;
            let pages = options.len().div_ceil(per_page);
            let page = self.sizes_page.min(pages - 1);
            let shown_options: Vec<_> = options
                .into_iter()
                .skip(page * per_page)
                .take(per_page)
                .collect();
            let shown = match (automatic, current) {
                (true, Some(c)) => format!("Automatic, {}", resolution(c.size())),
                (_, Some(c)) => resolution(c.size()),
                _ => String::new(),
            };
            let list = self.picker_with(
                group,
                "display.resolution",
                "Resolution",
                None,
                shown.into(),
                shown_options,
                per_line,
            );
            if let Some(list) = list
                && pages > 1
            {
                let nav = self
                    .ui
                    .add(list, Node::row().spacing(13).align(sash_ui::Align::Center));
                let previous = self.ui.add(
                    nav,
                    Node::button("Previous")
                        .disabled(page == 0)
                        .named("Previous sizes"),
                );
                self.targets
                    .push((previous, Target::SizesPage(page.saturating_sub(1))));
                let next = self.ui.add(
                    nav,
                    Node::button("More")
                        .disabled(page + 1 == pages)
                        .named("More sizes"),
                );
                self.targets
                    .push((next, Target::SizesPage((page + 1).min(pages - 1))));
                self.gallery_nav = Some((previous, next));
                self.ui.add(
                    nav,
                    Node::label(format!("Page {} of {}", page + 1, pages))
                        .level(TextLevel::Secondary),
                );
            }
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
            self.picker_with(
                group,
                "display.rate",
                "Refresh rate",
                None,
                shown.into(),
                rates,
                5,
            );
        }
        if self.mode_refused {
            self.ui.add(column, super::space(10));
            self.ui.add(
                column,
                Node::label("That mode did not pass the display's test. Nothing changed.")
                    .level(TextLevel::Secondary),
            );
        }
        self.night_light_row(column);
    }

    /// The Displays page's way into the night light view: what is chosen, and Change.
    fn night_light_row(&mut self, column: NodeId) {
        self.section(column, "Night light", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        let twenty_four = self.value("clock.24_hour") != "off";
        let warmth = WARMTH
            .options
            .iter()
            .find(|(v, _)| *v == self.value("night_light.warmth"))
            .map_or("", |(_, l)| l);
        let summary = match self.value("night_light") {
            "on" => format!("Always on, {}", warmth.to_lowercase()),
            "scheduled" => {
                let at = |key| minutes(self.value(key)).map(|m| time_label(m, twenty_four));
                match (at("night_light.from"), at("night_light.to")) {
                    (Some(from), Some(to)) => {
                        format!("{from} to {to}, {}", warmth.to_lowercase())
                    }
                    _ => "Scheduled".into(),
                }
            }
            _ => "Off".into(),
        };
        self.text_pair(
            row,
            "Night light",
            Some("Warmer colours, easier on the eyes at night"),
        );
        let value = self
            .ui
            .add(row, Node::row().spacing(13).align(sash_ui::Align::Center));
        self.ui
            .add(value, Node::label(summary).level(TextLevel::Secondary));
        let change = self
            .ui
            .add(value, Node::button("Change").named("Change night light"));
        self.targets.push((change, Target::NightLight(true)));
    }

    /// The night light view, in place of the Displays page (the page does not scroll,
    /// so its four pickers have a view of their own): Back, then the mode, the
    /// schedule's two times (paged) and the warmth.
    pub(super) fn build_night_light(&mut self, column: NodeId) {
        let top = self.ui.add(
            column,
            Node::row()
                .spacing(13)
                .align(sash_ui::Align::Center)
                .width(Size::Flex(1)),
        );
        let back = self.ui.add(
            top,
            Node::button("Back").with_icon(sash_ui::icon::SymbolIcon::new(
                self.loader.clone(),
                sash_ui::icon::Symbol::ChevronLeft,
            )),
        );
        self.targets.push((back, Target::NightLight(false)));
        self.ui.add(
            top,
            Node::label("Night light").text_style(sash_ui::TextStyle::TITLE),
        );
        self.ui.add(column, super::space(2));
        let available = self.value("night_light.available") == "yes";
        self.ui.add(
            column,
            Node::label(if available {
                "Warmer colours, easier on the eyes at night."
            } else {
                "This display cannot be warmed: it needs the colour ramp a monitor has \
                 when Sash runs on it directly. The choices are kept."
            })
            .level(TextLevel::Secondary),
        );
        self.ui.add(column, super::space(21));
        let group = self.group(column);
        self.choice(group, &NIGHT_LIGHT);
        let twenty_four = self.value("clock.24_hour") != "off";
        for (key, title, detail) in [
            ("night_light.from", "From", "When it starts, if scheduled"),
            ("night_light.to", "To", "When it ends, if scheduled"),
        ] {
            self.ui.add(group, hairline());
            self.time_picker(group, key, title, detail, twenty_four);
        }
        self.ui.add(group, hairline());
        self.choice(group, &WARMTH);
    }

    /// A time of the schedule: half hours in pages of TIME_LINES lines.
    fn time_picker(
        &mut self,
        group: NodeId,
        key: &'static str,
        title: &'static str,
        detail: &'static str,
        twenty_four: bool,
    ) {
        let chosen = minutes(self.value(key));
        let per_line = ((self.content_width - 2 * 16 + 8) / (TIME_SLOT + 8)).max(1) as usize;
        let per_page = per_line * TIME_LINES;
        let pages = 48usize.div_ceil(per_page);
        let page = self
            .times_page
            .unwrap_or_else(|| chosen.map_or(0, |m| (m / 30) as usize / per_page))
            .min(pages - 1);
        let options = (0..48u32)
            .map(|n| n * 30)
            .skip(page * per_page)
            .take(per_page)
            .map(|m| {
                let text = format!("{:02}:{:02}", m / 60, m % 60);
                (
                    Target::Set(key, text),
                    Text::from(time_label(m, twenty_four)),
                    chosen == Some(m),
                )
            })
            .collect();
        let shown = chosen.map_or_else(String::new, |m| time_label(m, twenty_four));
        let list = self.picker_with(
            group,
            key,
            title,
            Some(detail),
            shown.into(),
            options,
            per_line,
        );
        if let Some(list) = list
            && pages > 1
        {
            let nav = self
                .ui
                .add(list, Node::row().spacing(13).align(sash_ui::Align::Center));
            let previous = self.ui.add(
                nav,
                Node::button("Earlier")
                    .disabled(page == 0)
                    .named("Earlier times"),
            );
            self.targets
                .push((previous, Target::TimesPage(page.saturating_sub(1))));
            let next = self.ui.add(
                nav,
                Node::button("Later")
                    .disabled(page + 1 == pages)
                    .named("Later times"),
            );
            self.targets
                .push((next, Target::TimesPage((page + 1).min(pages - 1))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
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
}
