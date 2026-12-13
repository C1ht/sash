// SPDX-License-Identifier: Apache-2.0

//! The Displays page for one monitor (docs/settings-investigation.md, S3): the
//! resolution and the refresh rate, chosen from what sash-wm offers (sash-wm's
//! display_mode.rs, over sash_settings_v1). A new mode is tried by sash-wm, which goes
//! back to the old one by itself after 15 s unless Keep is pressed (undo, not a
//! dialog; the timer runs in sash-wm, so a black screen never needs Settings).
//! Nested, sash-wm shows its window's size only. Scale and arrangement come later.

use sash_ui::{Node, NodeId, Size, Text, TextLevel};

use super::{SettingsApp, Target, hairline};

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
        self.section(column, "Display", None);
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
        self.section(column, "Not available yet", None);
        let group = self.group(column);
        let row = self.ui.add(group, self.row_node());
        self.ui.add(
            row,
            Node::label("Scale, night light and more than one display come in a later version.")
                .level(TextLevel::Secondary)
                .width(Size::Flex(1)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
