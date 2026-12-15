// SPDX-License-Identifier: Apache-2.0

//! Lock screen presets (docs/lock-screen-customization-investigation.md; owner,
//! 2026-12-15): a preset is the lock screen's wallpaper, whether it also sets the
//! desktop wallpaper, and its widgets in one row of 6 cells. They are sash-wm's settings
//! `lock.preset` (the one in use, 1 to 8) and `lock.preset.1` to `lock.preset.8`; the
//! shell shows the one in use, Settings edits them. sash-wm checks every value with its
//! own reading of the same form (sash-wm never depends on this crate; a sash-wm test
//! proves the two agree).
//!
//! The form: empty (no preset), or fields `name=value` joined by `|`, in this order:
//! `widgets` (`kind:size:cell` joined by `,`; the world clock adds `:zone;zone;zone`,
//! its cities), `desktop` (`on` or `off`), `wallpaper`
//! (an absolute picture path; last, it takes the rest of the value). The clock's style
//! will be a field before `wallpaper`.

/// Presets there is room for, and the row's cells.
pub const PRESETS: usize = 8;
pub const CELLS: u8 = 6;
/// A world clock's cities at most, and the ones a new clock starts with.
pub const CITIES: usize = 3;
pub const DEFAULT_CITIES: [&str; CITIES] = ["Europe/London", "America/New_York", "Asia/Tokyo"];

/// A value's bytes at most (sash-wm's cap).
pub const MAX_BYTES: usize = 2048;
/// A widget's sizes in cells.
pub const SIZES: [u8; 3] = [1, 2, 3];

/// What a widget shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Music,
    Calendar,
    WorldClock,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Music, Kind::Calendar, Kind::WorldClock];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Music => "music",
            Kind::Calendar => "calendar",
            Kind::WorldClock => "clock",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// At most one in a preset: there is one player to show, one today, and a world
    /// clock holds up to 3 cities.
    pub fn single(self) -> bool {
        true
    }

    /// The name people see (Settings' picker).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Music => "Music",
            Kind::Calendar => "Calendar",
            Kind::WorldClock => "World clock",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widget {
    pub kind: Kind,
    /// Cells wide (SIZES).
    pub size: u8,
    /// The first cell (0 to CELLS - 1).
    pub cell: u8,
}

impl Widget {
    pub fn cells(&self) -> std::ops::Range<u8> {
        self.cell..self.cell + self.size
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Preset {
    /// Left to right by cell.
    pub widgets: Vec<Widget>,
    /// Using the preset also sets the desktop wallpaper.
    pub desktop: bool,
    /// The lock screen's picture; empty: the desktop's.
    pub wallpaper: String,
    /// The world clock's cities (time zone names, at most CITIES; a widget shows as
    /// many as it has cells).
    pub cities: Vec<String>,
}

impl Preset {
    /// A new preset (owner: it starts empty): no widgets, the desktop's picture.
    pub fn empty() -> Self {
        Self {
            widgets: Vec::new(),
            desktop: true,
            wallpaper: String::new(),
            cities: Vec::new(),
        }
    }

    /// Removes widget `i` (a world clock takes its cities with it).
    pub fn remove(&mut self, i: usize) -> bool {
        if i >= self.widgets.len() {
            return false;
        }
        if self.widgets.remove(i).kind == Kind::WorldClock {
            self.cities.clear();
        }
        true
    }

    /// Reads a setting's value; None for an empty value or one that does not read.
    pub fn parse(value: &str) -> Option<Self> {
        if value.is_empty() || value.len() > MAX_BYTES || value.chars().any(char::is_control) {
            return None;
        }
        let (head, wallpaper) = match value.find("wallpaper=") {
            Some(0) => ("", &value["wallpaper=".len()..]),
            Some(i) if value[..i].ends_with('|') => {
                (&value[..i - 1], &value[i + "wallpaper=".len()..])
            }
            Some(_) => return None,
            None => (value, ""),
        };
        let mut preset = Preset {
            wallpaper: wallpaper.to_owned(),
            desktop: true,
            ..Default::default()
        };
        for field in head.split('|').filter(|f| !f.is_empty()) {
            let (name, v) = field.split_once('=')?;
            match name {
                "widgets" => {
                    for w in v.split(',').filter(|w| !w.is_empty()) {
                        let mut parts = w.split(':');
                        let kind = Kind::parse(parts.next()?)?;
                        let size: u8 = parts.next()?.parse().ok()?;
                        let cell: u8 = parts.next()?.parse().ok()?;
                        match (kind, parts.next()) {
                            (Kind::WorldClock, Some(zones)) => {
                                preset.cities = zones.split(';').map(str::to_owned).collect();
                                if preset.cities.len() > CITIES
                                    || !preset.cities.iter().all(|z| sash_ui::zone::valid_name(z))
                                {
                                    return None;
                                }
                            }
                            (_, None) => {}
                            _ => return None,
                        }
                        if parts.next().is_some() {
                            return None;
                        }
                        preset.widgets.push(Widget { kind, size, cell });
                    }
                }
                "desktop" => preset.desktop = v == "on",
                _ => return None,
            }
        }
        preset.widgets.sort_by_key(|w| w.cell);
        preset.fits().then_some(preset)
    }

    /// The setting's value.
    pub fn value(&self) -> String {
        let widgets: Vec<String> = self
            .widgets
            .iter()
            .map(|w| match w.kind {
                Kind::WorldClock if !self.cities.is_empty() => format!(
                    "{}:{}:{}:{}",
                    w.kind.key(),
                    w.size,
                    w.cell,
                    self.cities.join(";")
                ),
                _ => format!("{}:{}:{}", w.kind.key(), w.size, w.cell),
            })
            .collect();
        let mut out = format!(
            "widgets={}|desktop={}",
            widgets.join(","),
            if self.desktop { "on" } else { "off" }
        );
        if !self.wallpaper.is_empty() {
            out.push_str("|wallpaper=");
            out.push_str(&self.wallpaper);
        }
        out
    }

    /// Every widget has a size from SIZES, lies inside the row and overlaps no other.
    pub fn fits(&self) -> bool {
        let mut taken = [false; CELLS as usize];
        for w in &self.widgets {
            if !SIZES.contains(&w.size) || w.cell.checked_add(w.size).is_none_or(|e| e > CELLS) {
                return false;
            }
            for c in w.cells() {
                if std::mem::replace(&mut taken[c as usize], true) {
                    return false;
                }
            }
        }
        true
    }

    /// The first cell where a widget of `size` fits, if any.
    pub fn room_for(&self, size: u8) -> Option<u8> {
        (0..=CELLS.checked_sub(size)?).find(|&c| {
            !self
                .widgets
                .iter()
                .any(|w| w.cell < c + size && c < w.cell + w.size)
        })
    }

    /// Whether a widget of `kind` can still be added (in some size).
    pub fn can_add(&self, kind: Kind) -> bool {
        !(kind.single() && self.widgets.iter().any(|w| w.kind == kind))
            && SIZES.iter().any(|&s| self.room_for(s).is_some())
    }

    /// Adds a widget at the first room for it; false when it does not fit (or is one
    /// that may be there only once).
    pub fn add(&mut self, kind: Kind, size: u8) -> bool {
        if kind.single() && self.widgets.iter().any(|w| w.kind == kind) {
            return false;
        }
        let Some(cell) = self.room_for(size) else {
            return false;
        };
        if kind == Kind::WorldClock && self.cities.is_empty() {
            self.cities = DEFAULT_CITIES.iter().map(|&z| z.to_owned()).collect();
        }
        self.widgets.push(Widget { kind, size, cell });
        self.widgets.sort_by_key(|w| w.cell);
        true
    }

    /// Moves widget `i` a cell left (-1) or right (1) when the cell is free.
    pub fn shift(&mut self, i: usize, by: i8) -> bool {
        let Some(w) = self.widgets.get(i).copied() else {
            return false;
        };
        let Some(cell) = w.cell.checked_add_signed(by) else {
            return false;
        };
        let mut moved = self.clone();
        moved.widgets[i].cell = cell;
        if !moved.fits() {
            return false;
        }
        moved.widgets.sort_by_key(|w| w.cell);
        *self = moved;
        true
    }

    /// Changes widget `i`'s size when it still fits where it is.
    pub fn resize(&mut self, i: usize, size: u8) -> bool {
        let mut changed = self.clone();
        let Some(w) = changed.widgets.get_mut(i) else {
            return false;
        };
        w.size = size;
        if !changed.fits() {
            return false;
        }
        *self = changed;
        true
    }
}

/// The preset in use: `lock.preset` (1 to 8) and its slot, read from `get`.
pub fn in_use(get: impl Fn(&str) -> Option<String>) -> Option<Preset> {
    let n: usize = get("lock.preset")?.parse().ok()?;
    if !(1..=PRESETS).contains(&n) {
        return None;
    }
    Preset::parse(&get(&format!("lock.preset.{n}"))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        for value in [
            "widgets=music:2:2|desktop=on",
            "widgets=|desktop=off",
            "widgets=music:1:0,music:3:3|desktop=on|wallpaper=/a/b|c.png",
            "widgets=calendar:1:0,clock:3:1:Europe/London;Asia/Kolkata|desktop=off",
        ] {
            let p = Preset::parse(value).expect(value);
            assert_eq!(p.value(), value);
        }
        assert_eq!(Preset::parse(""), None);
        assert_eq!(Preset::parse("widgets=music:2:5"), None);
        assert_eq!(Preset::parse("widgets=music:2:0,music:1:1"), None);
        assert_eq!(Preset::parse("clock=bold"), None);
        assert_eq!(Preset::parse("widgets=music:1:0:Europe/London"), None);
        assert_eq!(Preset::parse("widgets=clock:1:0:../etc/x"), None);
        assert_eq!(Preset::parse("widgets=clock:1:0:a;b;c;d"), None);
    }

    #[test]
    fn adding_moving_and_resizing_keep_the_row() {
        let mut p = Preset::empty();
        assert!(p.add(Kind::Music, 2));
        assert!(!p.add(Kind::Music, 1), "one music widget");
        assert!(!p.can_add(Kind::Music));
        // More widgets come with K2; the row's rules hold for any kind.
        p.widgets.push(Widget {
            kind: Kind::Music,
            size: 3,
            cell: 2,
        });
        p.widgets.push(Widget {
            kind: Kind::Music,
            size: 1,
            cell: 5,
        });
        assert!(p.fits());
        assert_eq!(p.room_for(1), None, "six cells taken");
        assert_eq!(
            p.widgets
                .iter()
                .map(|w| (w.cell, w.size))
                .collect::<Vec<_>>(),
            [(0, 2), (2, 3), (5, 1)]
        );
        assert!(!p.shift(0, 1), "the next one is there");
        p.widgets.remove(1);
        assert!(p.shift(0, 1));
        assert!(p.shift(0, 1));
        assert!(!p.shift(0, -3));
        assert!(p.resize(0, 3));
        assert!(!p.resize(0, 4), "no 4 x 1");
        assert!(!p.resize(1, 2), "no such widget's room");
        assert!(p.fits());
    }
}
