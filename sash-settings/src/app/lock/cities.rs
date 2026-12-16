// SPDX-License-Identifier: Apache-2.0

//! The world clock's cities (K2): a page of the editor listing them (Change, Remove,
//! Add a city) and the chooser (a region, then a city, a page at a time). Zones come
//! from tzdata's tables (root-owned), read once.

use sash_shell::lock_presets::{CITIES, DEFAULT_CITIES, Kind, Preset};
use sash_ui::{Align, Insets, Node, NodeId, Paint, Size, Text, TextStyle, theme::TextLevel};

use super::super::{FocusAfter, PageAction, Reaction, SettingsApp, Target, hairline, space};
use super::{Action, KEYS};

/// A choice chip's height (the buttons' 34).
const CHIP: i32 = 34;
/// Cities a page of the chooser (4 a line, 6 lines; PROPOSAL).
const CITY_COLUMNS: usize = 4;
const CITY_LINES: usize = 6;
/// tzdata's lists of zones (root-owned), each read at most this big: zone.tab has a
/// zone per country (Copenhagen, Oslo), zone1970.tab the zones that differ since 1970.
const ZONE_TABLES: [&str; 2] = [
    "/usr/share/zoneinfo/zone.tab",
    "/usr/share/zoneinfo/zone1970.tab",
];
const ZONE_TABLE_MAX: u64 = 256 * 1024;

/// The zones in tzdata's tables (the third column), valid names only, sorted, with
/// UTC; at most 1024.
pub fn read_zones() -> Vec<String> {
    use std::io::Read;
    let mut text = String::new();
    for table in ZONE_TABLES {
        let mut one = String::new();
        if let Ok(file) = std::fs::File::open(table) {
            let _ = file.take(ZONE_TABLE_MAX).read_to_string(&mut one);
        }
        text.push_str(&one);
        text.push('\n');
    }
    zones_from_table(&text)
}

pub fn zones_from_table(text: &str) -> Vec<String> {
    let mut zones: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .filter(|z| sash_ui::zone::valid_name(z))
        .take(1024)
        .map(str::to_owned)
        .collect();
    zones.push("UTC".into());
    zones.sort();
    zones.dedup();
    zones
}

/// "Europe/Copenhagen" -> ("Europe", "Copenhagen"); "UTC" -> ("Other", "UTC").
fn split_zone(zone: &str) -> (&str, &str) {
    zone.split_once('/').unwrap_or(("Other", zone))
}

/// A city as shown: "Buenos Aires" from America/Argentina/Buenos_Aires, "UTC".
pub fn city_name(zone: &str) -> String {
    sash_ui::clock::city_of(zone).unwrap_or_else(|| zone.replace('_', " "))
}

/// A preset's cities as shown (a new clock's three when it has none).
fn cities_of(preset: &Preset) -> Vec<String> {
    if preset.cities.is_empty() {
        DEFAULT_CITIES.iter().map(|&c| c.to_owned()).collect()
    } else {
        preset.cities.clone()
    }
}

impl SettingsApp {
    fn slot_preset(&self, slot: usize) -> Preset {
        self.presets()[slot - 1]
            .clone()
            .unwrap_or_else(Preset::empty)
    }

    /// The cities page: Back to the widgets, a row per city (Change, Remove), then Add
    /// a city while under 3.
    pub(super) fn cities_page(&mut self, column: NodeId, slot: usize) {
        let preset = self.slot_preset(slot);
        self.sub_header(
            column,
            Target::Act(PageAction::Lock(Action::Cities(false))),
            "World clock cities",
        );
        let shown = preset
            .layout()
            .iter()
            .find(|w| w.kind == Kind::WorldClock)
            .map_or(1, |w| w.cols);
        self.section(
            column,
            "Cities",
            Some(
                if shown == 1 {
                    "One cell wide shows the first city".to_owned()
                } else {
                    format!("{shown} cells wide shows the first {shown}")
                }
                .into(),
            ),
        );
        let group = self.group(column);
        let cities = cities_of(&preset);
        for (i, zone) in cities.iter().enumerate() {
            if i > 0 {
                self.ui.add(group, hairline());
            }
            let row = self.ui.add(group, self.row_node());
            let text = self
                .ui
                .add(row, Node::column().spacing(2).width(Size::Flex(1)));
            let name = city_name(zone);
            self.ui
                .add(text, Node::label(name.clone()).text_style(TextStyle::LABEL));
            self.ui.add(
                text,
                Node::label(zone.replace('_', " ").replace('/', " / ")).level(TextLevel::Secondary),
            );
            let change = self.ui.add(
                row,
                Node::button("Change")
                    .small()
                    .named(format!("Change {name}")),
            );
            self.targets.push((change, Target::LockCity(Some(i))));
            let remove = self.ui.add(
                row,
                Node::button("Remove")
                    .small()
                    .named(format!("Remove {name}"))
                    .disabled(cities.len() < 2),
            );
            self.targets.push((remove, Target::LockRemoveCity(slot, i)));
        }
        if cities.len() < CITIES {
            self.ui.add(group, hairline());
            let row = self.ui.add(group, self.row_node());
            self.text_pair(row, "Add a city", None);
            let add = self
                .ui
                .add(row, Node::button("Add").small().named("Add a city"));
            self.targets
                .push((add, Target::LockCity(Some(cities.len()))));
        }
    }

    /// A chip: chosen shows the accent ring and a check, not colour alone.
    fn chip(
        &mut self,
        parent: NodeId,
        text: String,
        name: String,
        chosen: bool,
        disabled: bool,
        width: Option<Size>,
    ) -> NodeId {
        let mut chip = Node::row()
            .height(Size::Fixed(CHIP))
            .padding(Insets {
                top: 0,
                right: 10,
                bottom: 0,
                left: 10,
            })
            .spacing(4)
            .align(Align::Center)
            .radius(CHIP as f32 * 0.236)
            .pressable(name)
            .checked(chosen)
            .disabled(disabled);
        if let Some(width) = width {
            chip = chip.width(width);
        }
        chip = if chosen {
            chip.ring(Paint::Accent, 2.0)
        } else {
            chip.ring(Paint::Hairline, 1.0)
        };
        let id = self.ui.add(parent, chip);
        if chosen {
            self.ui.add(
                id,
                Node::icon(self.symbol(sash_ui::icon::Symbol::Check))
                    .icon_size(super::super::GLYPH),
            );
        }
        self.ui.add(id, Node::label(text).width(Size::Flex(1)));
        id
    }

    /// Choosing a city: Back, the regions, the region's cities a page at a time.
    pub(super) fn city_chooser(&mut self, column: NodeId, slot: usize, which: usize) {
        if self.lock.zones.is_none() {
            self.lock.zones = Some(read_zones());
        }
        let zones = self.lock.zones.clone().unwrap_or_default();
        let shown_cities = cities_of(&self.slot_preset(slot));
        let current = shown_cities.get(which).cloned();
        self.sub_header(column, Target::LockCity(None), "Choose a city");
        let mut regions: Vec<&str> = Vec::new();
        for z in &zones {
            let (region, _) = split_zone(z);
            if !regions.contains(&region) {
                regions.push(region);
            }
        }
        let region = self
            .lock
            .city_region
            .clone()
            .or_else(|| current.as_deref().map(|c| split_zone(c).0.to_owned()))
            .filter(|r| regions.contains(&r.as_str()))
            .or_else(|| regions.first().map(|r| (*r).to_owned()))
            .unwrap_or_default();
        self.section(column, "Region", None);
        let chips = self.ui.add(
            column,
            Node::column()
                .spacing(4)
                .width(Size::Flex(1))
                .group()
                .named("Region"),
        );
        for line in regions.chunks(6) {
            let row = self
                .ui
                .add(chips, Node::row().spacing(4).width(Size::Flex(1)));
            for r in line {
                let chosen = *r == region;
                let id = self.chip(
                    row,
                    r.replace('_', " "),
                    format!("Region {}", r.replace('_', " ")),
                    chosen,
                    false,
                    None,
                );
                self.targets
                    .push((id, Target::LockCityRegion((*r).to_owned())));
            }
        }
        let cities: Vec<&String> = zones.iter().filter(|z| split_zone(z).0 == region).collect();
        let per_page = CITY_COLUMNS * CITY_LINES;
        let pages = cities.len().div_ceil(per_page).max(1);
        let page = self.lock.city_page.min(pages - 1);
        self.section(column, "City", Some(Text::from(region.replace('_', " "))));
        let grid = self.ui.add(
            column,
            Node::column()
                .spacing(4)
                .width(Size::Flex(1))
                .group()
                .named("Cities"),
        );
        let shown: Vec<&String> = cities
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .collect();
        for line in shown.chunks(CITY_COLUMNS) {
            let row = self
                .ui
                .add(grid, Node::row().spacing(4).width(Size::Flex(1)));
            for zone in line {
                let place = split_zone(zone).1.replace('_', " ").replace('/', " / ");
                let chosen = current.as_deref() == Some(zone.as_str());
                // A city the clock already shows cannot be chosen twice.
                let taken = !chosen && shown_cities.contains(*zone);
                let id = self.chip(
                    row,
                    place.clone(),
                    place,
                    chosen,
                    taken,
                    Some(Size::Flex(1)),
                );
                self.targets
                    .push((id, Target::LockSetCity(slot, which, (*zone).clone())));
            }
            for _ in line.len()..CITY_COLUMNS {
                self.ui
                    .add(row, Node::row().width(Size::Flex(1)).height(Size::Fixed(1)));
            }
        }
        if pages > 1 {
            self.ui.add(column, space(13));
            let nav = self.ui.add(
                column,
                Node::row()
                    .spacing(13)
                    .align(Align::Center)
                    .width(Size::Flex(1)),
            );
            let previous = self.ui.add(
                nav,
                Node::button("Previous")
                    .disabled(page == 0)
                    .named("Previous cities"),
            );
            self.targets
                .push((previous, Target::LockCityPage(page.saturating_sub(1))));
            let next = self.ui.add(
                nav,
                Node::button("More")
                    .disabled(page + 1 == pages)
                    .named("More cities"),
            );
            self.targets
                .push((next, Target::LockCityPage((page + 1).min(pages - 1))));
            self.gallery_nav = Some((previous, next));
            self.ui.add(
                nav,
                Node::label(format!("Page {} of {}", page + 1, pages)).level(TextLevel::Secondary),
            );
        }
    }

    /// The cities' targets.
    pub(super) fn city_target(&mut self, target: Target, out: &mut Reaction) -> bool {
        let edit =
            |s: &mut Self, slot: usize, out: &mut Reaction, f: &dyn Fn(&mut Preset) -> bool| {
                let mut p = s.slot_preset(slot);
                if p.cities.is_empty() {
                    p.cities = DEFAULT_CITIES.iter().map(|&c| c.to_owned()).collect();
                }
                if f(&mut p) {
                    let value = p.value();
                    if Preset::parse(&value).is_some() {
                        s.set(KEYS[slot - 1], value, out);
                    }
                }
            };
        match target {
            Target::LockCity(which) => {
                self.focus_after = which
                    .is_none()
                    .then_some(FocusAfter::Target(Target::LockCity(self.lock.city)));
                self.lock.city = which;
                self.lock.city_region = None;
                self.lock.city_page = 0;
            }
            Target::LockCityRegion(region) => {
                self.lock.city_region = Some(region);
                self.lock.city_page = 0;
            }
            Target::LockCityPage(page) => {
                self.focus_after = Some(if page < self.lock.city_page {
                    FocusAfter::Previous
                } else {
                    FocusAfter::Next
                });
                self.lock.city_page = page;
            }
            Target::LockSetCity(slot, which, zone) => {
                edit(self, slot, out, &|p| {
                    if p.cities.contains(&zone) {
                        return false;
                    }
                    if which < p.cities.len() {
                        p.cities[which] = zone.clone();
                    } else if p.cities.len() < CITIES {
                        p.cities.push(zone.clone());
                    } else {
                        return false;
                    }
                    true
                });
                self.lock.city = None;
            }
            Target::LockRemoveCity(slot, i) => edit(self, slot, out, &|p| {
                p.cities.len() > 1 && i < p.cities.len() && {
                    p.cities.remove(i);
                    true
                }
            }),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tzdata's table: comments skipped, the third column, bad names dropped, UTC added,
    /// sorted; the system's own when it is there.
    #[test]
    fn the_zone_table() {
        let table = "# comment\nAD\t+4230+00131\tEurope/Andorra\nAR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\nXX\t+0\t../etc/passwd\nshort line\n";
        assert_eq!(
            zones_from_table(table),
            ["America/Argentina/Buenos_Aires", "Europe/Andorra", "UTC"]
        );
        assert_eq!(city_name("America/Argentina/Buenos_Aires"), "Buenos Aires");
        assert_eq!(split_zone("UTC"), ("Other", "UTC"));
        if std::path::Path::new(ZONE_TABLES[0]).exists() {
            let zones = read_zones();
            assert!(zones.len() > 200, "{}", zones.len());
            for z in [
                "Europe/Copenhagen",
                "Europe/Berlin",
                "America/Argentina/Salta",
            ] {
                assert!(zones.iter().any(|x| x == z), "{z}");
            }
        }
    }
}
