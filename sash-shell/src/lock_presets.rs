// SPDX-License-Identifier: Apache-2.0

//! Lock screen presets (docs/lock-screen-customization-investigation.md; owner,
//! 2026-12-15; the owner's mockups 46 and 47, 2026-12-16): a preset is the lock
//! screen's picture (the desktop's, a plain colour, pictures from a folder or one of its
//! own) and its blur, the clock's place and whether the date shows, what notifications
//! show, whether the preset also sets the desktop wallpaper, and its widgets in three
//! places. They are sash-wm's settings `lock.preset` (the one in use, 1 to 8) and
//! `lock.preset.1` to `lock.preset.8`; the shell shows the one in use, Settings edits
//! them. sash-wm checks every value with its own reading of the same form (sash-wm never
//! depends on this crate; a sash-wm test proves the two agree).
//!
//! The form: empty (no preset), or fields `name=value` joined by `|`, each at most once,
//! in this order (every field may be left out; its default is in brackets):
//! - `widgets`: the old row of 6 cells (`kind:size:cell` joined by `,`; the world clock
//!   adds `:zone;zone;zone`, its cities). Read and written as before; the lock screen
//!   shows it moved into the places (`migrate`). Not with `places`.
//! - `places`: the widgets in the three places (`kind:place:col:row:cols:rows` joined by
//!   `,`, the world clock adding its cities as above; `place` is `left`, `centre` or
//!   `right`). Not with `widgets`. [none]
//! - `desktop`: `on` or `off`, using the preset also sets the desktop wallpaper. [on]
//! - `picture`: `colour:<name>` (a name of `Swatch`) or `folder`. [none: the preset's
//!   own picture when `wallpaper` is given, else the desktop's, as in the old form; so
//!   Settings' current editor, which sets only `wallpaper`, keeps working]
//! - `blur`: one of `BLUR_STOPS`, px. [0]
//! - `clock`: `top`, `middle` or `bottom-left`. [top]
//! - `date`: `on` or `off`. [on]
//! - `notifications`: `count` or `hidden`. [count]
//! - `wallpaper`: an absolute path; last, it takes the rest of the value. With
//!   `picture=folder` it is the folder, else the preset's own picture.
//!
//! A preset only ever edited through the row's methods (`add`, `shift`, `resize`,
//! `remove`) writes exactly the old form (Settings' current editor); the places' methods
//! (`add_at`, `move_to`, `resize_to`, `remove_at`, `reset`) write `places`.

/// Presets there is room for, and the old row's cells.
pub const PRESETS: usize = 8;
pub const CELLS: u8 = 6;
/// A world clock's cities at most, and the ones a new clock starts with.
pub const CITIES: usize = 3;
pub const DEFAULT_CITIES: [&str; CITIES] = ["Europe/London", "America/New_York", "Asia/Tokyo"];

/// A value's bytes at most (sash-wm's cap).
pub const MAX_BYTES: usize = 2048;
/// A widget's sizes in the old row, in cells.
pub const SIZES: [u8; 3] = [1, 2, 3];
/// The blur's stops in px (mockup 46: Off to 55; 34 sits at 62% of the slider; PROPOSAL).
pub const BLUR_STOPS: [u8; 5] = [0, 13, 21, 34, 55];

/// What a widget shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// The sizes it comes in at `place` ("Pick a size"; mockup 47 shows Weather's:
    /// 1 x 1, 1 x 2, 1 x 3, 2 x 1 and 2 x 2 as rows x columns; every kind takes the same
    /// until a kind needs its own: PROPOSAL). The centre takes one wide widget.
    pub fn sizes(self, place: Place) -> &'static [Span] {
        place.sizes()
    }
}

/// One of the three places (mockup 47): the left and right ones are 3 x 2 cells, the
/// centre one wide widget under the notification cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Left,
    Centre,
    Right,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Left, Place::Centre, Place::Right];

    pub fn key(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Centre => "centre",
            Place::Right => "right",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// Its cells: (columns, rows).
    pub fn grid(self) -> (u8, u8) {
        match self {
            Place::Centre => (2, 1),
            Place::Left | Place::Right => (3, 2),
        }
    }

    /// The sizes a widget may take here.
    pub fn sizes(self) -> &'static [Span] {
        match self {
            Place::Centre => &CENTRE_SIZES,
            Place::Left | Place::Right => &SIDE_SIZES,
        }
    }

    /// The name people see.
    pub fn label(self) -> &'static str {
        match self {
            Place::Left => "Left",
            Place::Centre => "Centre",
            Place::Right => "Right",
        }
    }
}

/// A widget's size in whole cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub cols: u8,
    pub rows: u8,
}

impl Span {
    pub const fn new(cols: u8, rows: u8) -> Self {
        Self { cols, rows }
    }

    /// As the mockup labels it: rows x columns ("1x2" is one row, two cells wide).
    pub fn label(self) -> String {
        format!("{}x{}", self.rows, self.cols)
    }
}

/// The side places' sizes (mockup 47, "Pick a size": 1x1, 1x2, 1x3, 2x1, 2x2; a whole
/// 2x3 place is not offered).
pub const SIDE_SIZES: [Span; 5] = [
    Span::new(1, 1),
    Span::new(2, 1),
    Span::new(3, 1),
    Span::new(1, 2),
    Span::new(2, 2),
];
/// The centre's one size: one row, two cells wide (the media card's 377 x 156).
pub const CENTRE_SIZES: [Span; 1] = [Span::new(2, 1)];

/// A widget in one of the places; cells counted from the place's top-left (row 0 is the
/// upper row; the lower row lines up with the centre's widget).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Placed {
    pub kind: Kind,
    pub place: Place,
    pub col: u8,
    pub row: u8,
    pub cols: u8,
    pub rows: u8,
}

impl Placed {
    pub fn span(&self) -> Span {
        Span::new(self.cols, self.rows)
    }

    /// Whether it lies inside its place in an allowed size.
    pub fn fits_place(&self) -> bool {
        let (cols, rows) = self.place.grid();
        self.place.sizes().contains(&self.span())
            && u16::from(self.col) + u16::from(self.cols) <= u16::from(cols)
            && u16::from(self.row) + u16::from(self.rows) <= u16::from(rows)
    }

    /// Whether it covers cell (`col`, `row`) of its place.
    pub fn covers(&self, col: u8, row: u8) -> bool {
        (self.col..self.col + self.cols).contains(&col)
            && (self.row..self.row + self.rows).contains(&row)
    }

    pub fn overlaps(&self, o: &Placed) -> bool {
        self.place == o.place
            && self.col < o.col + o.cols
            && o.col < self.col + self.cols
            && self.row < o.row + o.rows
            && o.row < self.row + self.rows
    }
}

/// Why a layout or an edit is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// No widget with that index.
    NoSuchWidget,
    /// Outside its place, or a size the place does not take.
    OutsidePlace,
    /// It would cover another widget.
    Overlaps,
    /// That kind is there already (one of each).
    OnlyOne,
}

/// Every widget inside its place, in an allowed size, overlapping no other.
pub fn validate(layout: &[Placed]) -> Result<(), LayoutError> {
    for (i, w) in layout.iter().enumerate() {
        if !w.fits_place() {
            return Err(LayoutError::OutsidePlace);
        }
        if layout[..i].iter().any(|o| o.overlaps(w)) {
            return Err(LayoutError::Overlaps);
        }
    }
    Ok(())
}

/// The old row moved into the places (owner, 2026-12-16: one row of 6 cells became three
/// places). A 2-cell widget on the row's middle cells (2 and 3: the media card's place)
/// goes to the centre; the others go to the side their middle lies on, on the lower row
/// at the column nearest the centre that is free, else further out, else the upper row,
/// else the other side; a widget with no room left is dropped (it cannot happen: the row
/// has 6 cells, the sides 12). Left to right, so the result is always the same.
pub fn migrate(row: &[Widget]) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::new();
    let mut row = row.to_vec();
    row.sort_by_key(|w| w.cell);
    for w in row {
        let size = w.size.clamp(1, 3);
        if size == 2 && w.cell == 2 && !out.iter().any(|p| p.place == Place::Centre) {
            out.push(Placed {
                kind: w.kind,
                place: Place::Centre,
                col: 0,
                row: 0,
                cols: 2,
                rows: 1,
            });
            continue;
        }
        let left_first = u16::from(w.cell) * 2 + u16::from(size) < u16::from(CELLS);
        let sides = if left_first {
            [Place::Left, Place::Right]
        } else {
            [Place::Right, Place::Left]
        };
        let found = sides.into_iter().find_map(|place| {
            // Columns nearest the centre first: the left place's right end, the right
            // place's left end.
            let starts: Vec<u8> = (0..=3 - size).collect();
            let starts: Vec<u8> = if place == Place::Left {
                starts.into_iter().rev().collect()
            } else {
                starts
            };
            [1u8, 0].into_iter().find_map(|r| {
                starts.iter().find_map(|&c| {
                    let p = Placed {
                        kind: w.kind,
                        place,
                        col: c,
                        row: r,
                        cols: size,
                        rows: 1,
                    };
                    (!out.iter().any(|o| o.overlaps(&p))).then_some(p)
                })
            })
        });
        if let Some(p) = found {
            out.push(p);
        }
    }
    out
}

/// A widget of the old row.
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

/// The plain colours (mockup 46: "Dark, or any colour you pick"; PROPOSAL: six deep
/// tones, docs/design.md "LOCK SCREEN", each keeping the lock screen's white text
/// readable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Swatch {
    #[default]
    Dark,
    Graphite,
    Teal,
    Blue,
    Plum,
    Ember,
}

impl Swatch {
    pub const ALL: [Swatch; 6] = [
        Swatch::Dark,
        Swatch::Graphite,
        Swatch::Teal,
        Swatch::Blue,
        Swatch::Plum,
        Swatch::Ember,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Swatch::Dark => "dark",
            Swatch::Graphite => "graphite",
            Swatch::Teal => "teal",
            Swatch::Blue => "blue",
            Swatch::Plum => "plum",
            Swatch::Ember => "ember",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Swatch::Dark => "Dark",
            Swatch::Graphite => "Graphite",
            Swatch::Teal => "Teal",
            Swatch::Blue => "Blue",
            Swatch::Plum => "Plum",
            Swatch::Ember => "Ember",
        }
    }

    /// Its token (sash-theme).
    pub fn color(self) -> sash_theme::Color {
        use sash_theme as t;
        match self {
            Swatch::Dark => t::LOCK_COLOUR_DARK,
            Swatch::Graphite => t::LOCK_COLOUR_GRAPHITE,
            Swatch::Teal => t::LOCK_COLOUR_TEAL,
            Swatch::Blue => t::LOCK_COLOUR_BLUE,
            Swatch::Plum => t::LOCK_COLOUR_PLUM,
            Swatch::Ember => t::LOCK_COLOUR_EMBER,
        }
    }
}

/// Where the lock screen's picture comes from (mockup 46, "Use").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Source {
    /// "Same as wallpaper": the desktop's.
    #[default]
    Desktop,
    /// "A plain colour".
    Colour(Swatch),
    /// "Pictures from a folder": `Preset::folder`, a new one each time it locks.
    Folder,
    /// One picture of its own: `Preset::wallpaper`.
    Own,
}

/// Where the clock sits (mockup 46).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClockPlace {
    #[default]
    Top,
    Middle,
    BottomLeft,
}

impl ClockPlace {
    pub const ALL: [ClockPlace; 3] = [ClockPlace::Top, ClockPlace::Middle, ClockPlace::BottomLeft];

    pub fn key(self) -> &'static str {
        match self {
            ClockPlace::Top => "top",
            ClockPlace::Middle => "middle",
            ClockPlace::BottomLeft => "bottom-left",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            ClockPlace::Top => "Top",
            ClockPlace::Middle => "Middle",
            ClockPlace::BottomLeft => "Bottom left",
        }
    }
}

/// What notifications show while locked. The mockup's third choice, "Show in full"
/// (who it is from and what it says), is left out: the lock screen never shows what a
/// notification says (CLAUDE.md, "Session lock and lock screen").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Notices {
    /// "Count only: just how many are waiting" (per app its name, icon and a count).
    #[default]
    Count,
    /// "Hide: nothing until you unlock".
    Hidden,
}

impl Notices {
    pub const ALL: [Notices; 2] = [Notices::Count, Notices::Hidden];

    pub fn key(self) -> &'static str {
        match self {
            Notices::Count => "count",
            Notices::Hidden => "hidden",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|n| n.key() == key)
    }

    /// The choice and its line (mockup 46).
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Notices::Count => ("Count only", "Just how many are waiting"),
            Notices::Hidden => ("Hide", "Nothing until you unlock"),
        }
    }
}

/// How the lock screen looks apart from its widgets: what the lock screen itself needs
/// to lay out (the picture is the shell's business).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Look {
    pub clock: ClockPlace,
    /// The date above the time.
    pub date: bool,
    pub notices: Notices,
}

impl Look {
    /// Today's lock screen: the clock at the top with the date, counts.
    pub const fn standard() -> Self {
        Self {
            clock: ClockPlace::Top,
            date: true,
            notices: Notices::Count,
        }
    }
}

/// Two presets are the same when they show the same (`picture` for the source: the
/// desktop's and its own follow the path).
#[derive(Clone, Debug, Eq)]
pub struct Preset {
    /// The old row, left to right by cell (kept for presets written in the old form;
    /// `layout` moves it into the places).
    pub widgets: Vec<Widget>,
    /// The widgets in the places (None: the old row's, moved; `layout`).
    pub placed: Option<Vec<Placed>>,
    /// Using the preset also sets the desktop wallpaper.
    pub desktop: bool,
    /// Where the picture comes from.
    pub source: Source,
    /// The lock screen's own picture. With Source::Desktop or Own a path makes it Own
    /// and none the desktop's (`picture`); kept under a colour; a folder takes its place
    /// in the value.
    pub wallpaper: String,
    /// The folder of pictures (Source::Folder).
    pub folder: String,
    /// The picture's blur, px (BLUR_STOPS).
    pub blur: u8,
    pub clock: ClockPlace,
    pub date: bool,
    pub notices: Notices,
    /// The world clock's cities (time zone names, at most CITIES; a widget shows as
    /// many as it has cells).
    pub cities: Vec<String>,
}

impl PartialEq for Preset {
    fn eq(&self, o: &Self) -> bool {
        self.widgets == o.widgets
            && self.placed == o.placed
            && self.desktop == o.desktop
            && self.picture() == o.picture()
            && self.wallpaper == o.wallpaper
            && self.folder == o.folder
            && self.blur == o.blur
            && self.clock == o.clock
            && self.date == o.date
            && self.notices == o.notices
            && self.cities == o.cities
    }
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            widgets: Vec::new(),
            placed: None,
            desktop: true,
            source: Source::Desktop,
            wallpaper: String::new(),
            folder: String::new(),
            blur: 0,
            clock: ClockPlace::Top,
            date: true,
            notices: Notices::Count,
            cities: Vec::new(),
        }
    }
}

/// Field order (sash-wm checks the same).
const FIELDS: [&str; 9] = [
    "widgets",
    "places",
    "desktop",
    "picture",
    "blur",
    "clock",
    "date",
    "notifications",
    "wallpaper",
];

impl Preset {
    /// A new preset (owner: it starts empty): no widgets, the desktop's picture.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Mockup 47's "Start over: back to Music only": the music widget in the centre and
    /// nothing else (the picture, clock and the rest stay).
    pub fn reset(&mut self) {
        self.widgets.clear();
        self.cities.clear();
        self.placed = Some(vec![Placed {
            kind: Kind::Music,
            place: Place::Centre,
            col: 0,
            row: 0,
            cols: 2,
            rows: 1,
        }]);
    }

    /// The look (clock, date, notifications).
    pub fn look(&self) -> Look {
        Look {
            clock: self.clock,
            date: self.date,
            notices: self.notices,
        }
    }

    /// The widgets in the places: the ones placed, else the old row's moved.
    pub fn layout(&self) -> Vec<Placed> {
        match &self.placed {
            Some(placed) => placed.clone(),
            None => migrate(&self.widgets),
        }
    }

    /// Where the picture comes from: `source`, except that the desktop's and the
    /// preset's own follow `wallpaper` (a path: its own; none: the desktop's), as the
    /// value writes them. To go back to the desktop's, clear `wallpaper`.
    pub fn picture(&self) -> Source {
        match self.source {
            Source::Desktop | Source::Own if self.wallpaper.is_empty() => Source::Desktop,
            Source::Desktop | Source::Own => Source::Own,
            other => other,
        }
    }

    /// The source's own path: the folder or the picture (empty for the others).
    pub fn picture_path(&self) -> &str {
        match self.picture() {
            Source::Folder => &self.folder,
            Source::Own => &self.wallpaper,
            Source::Desktop | Source::Colour(_) => "",
        }
    }

    /// Reads a setting's value; None for an empty value or one that does not read.
    pub fn parse(value: &str) -> Option<Self> {
        if value.is_empty() || value.len() > MAX_BYTES || value.chars().any(char::is_control) {
            return None;
        }
        let (head, tail) = match value.find("wallpaper=") {
            Some(0) => ("", Some(&value["wallpaper=".len()..])),
            Some(i) if value[..i].ends_with('|') => {
                (&value[..i - 1], Some(&value[i + "wallpaper=".len()..]))
            }
            Some(_) => return None,
            None => (value, None),
        };
        if tail.is_some_and(|t| !t.starts_with('/')) {
            return None;
        }
        let mut preset = Preset::default();
        let mut source = None;
        let mut order = 0;
        let mut row = false;
        for field in head.split('|').filter(|f| !f.is_empty()) {
            let (name, v) = field.split_once('=')?;
            let at = FIELDS.iter().position(|f| *f == name)? + 1;
            if at <= order || name == "wallpaper" {
                return None;
            }
            order = at;
            match name {
                "widgets" => {
                    row = true;
                    for w in v.split(',').filter(|w| !w.is_empty()) {
                        let mut parts = w.split(':');
                        let kind = Kind::parse(parts.next()?)?;
                        let size: u8 = parts.next()?.parse().ok()?;
                        let cell: u8 = parts.next()?.parse().ok()?;
                        preset.read_cities(kind, parts.next())?;
                        if parts.next().is_some() {
                            return None;
                        }
                        preset.widgets.push(Widget { kind, size, cell });
                    }
                }
                "places" => {
                    if row {
                        return None;
                    }
                    let mut placed = Vec::new();
                    for w in v.split(',').filter(|w| !w.is_empty()) {
                        let mut parts = w.split(':');
                        let kind = Kind::parse(parts.next()?)?;
                        let place = Place::parse(parts.next()?)?;
                        let mut n = || parts.next()?.parse::<u8>().ok();
                        let (col, row, cols, rows) = (n()?, n()?, n()?, n()?);
                        preset.read_cities(kind, parts.next())?;
                        if parts.next().is_some() {
                            return None;
                        }
                        placed.push(Placed {
                            kind,
                            place,
                            col,
                            row,
                            cols,
                            rows,
                        });
                    }
                    validate(&placed).ok()?;
                    preset.placed = Some(placed);
                }
                "desktop" => {
                    preset.desktop = match v {
                        "on" => true,
                        "off" => false,
                        _ => return None,
                    }
                }
                "picture" => {
                    source = Some(match v {
                        "folder" => Source::Folder,
                        _ => Source::Colour(Swatch::parse(v.strip_prefix("colour:")?)?),
                    })
                }
                "blur" => {
                    let b: u8 = v.parse().ok()?;
                    if !BLUR_STOPS.contains(&b) || v != b.to_string() {
                        return None;
                    }
                    preset.blur = b;
                }
                "clock" => preset.clock = ClockPlace::parse(v)?,
                "date" => {
                    preset.date = match v {
                        "on" => true,
                        "off" => false,
                        _ => return None,
                    }
                }
                "notifications" => preset.notices = Notices::parse(v)?,
                _ => return None,
            }
        }
        let tail = tail.unwrap_or("");
        preset.source = source.unwrap_or(if tail.is_empty() {
            Source::Desktop
        } else {
            Source::Own
        });
        match preset.source {
            Source::Folder => {
                if tail.is_empty() {
                    return None;
                }
                preset.folder = tail.to_owned();
            }
            Source::Own if tail.is_empty() => return None,
            _ => preset.wallpaper = tail.to_owned(),
        }
        preset.widgets.sort_by_key(|w| w.cell);
        preset.fits().then_some(preset)
    }

    /// A widget's cities (`zones`, the world clock only).
    fn read_cities(&mut self, kind: Kind, zones: Option<&str>) -> Option<()> {
        match (kind, zones) {
            (Kind::WorldClock, Some(zones)) => {
                self.cities = zones.split(';').map(str::to_owned).collect();
                (self.cities.len() <= CITIES
                    && self.cities.iter().all(|z| sash_ui::zone::valid_name(z)))
                .then_some(())
            }
            (_, None) => Some(()),
            _ => None,
        }
    }

    fn widget_value(&self, kind: Kind, head: String) -> String {
        if kind == Kind::WorldClock && !self.cities.is_empty() {
            format!("{head}:{}", self.cities.join(";"))
        } else {
            head
        }
    }

    /// The setting's value.
    pub fn value(&self) -> String {
        let mut fields = Vec::new();
        match &self.placed {
            Some(placed) => {
                let list: Vec<String> = placed
                    .iter()
                    .map(|w| {
                        self.widget_value(
                            w.kind,
                            format!(
                                "{}:{}:{}:{}:{}:{}",
                                w.kind.key(),
                                w.place.key(),
                                w.col,
                                w.row,
                                w.cols,
                                w.rows
                            ),
                        )
                    })
                    .collect();
                fields.push(format!("places={}", list.join(",")));
            }
            None => {
                let list: Vec<String> = self
                    .widgets
                    .iter()
                    .map(|w| {
                        self.widget_value(w.kind, format!("{}:{}:{}", w.kind.key(), w.size, w.cell))
                    })
                    .collect();
                fields.push(format!("widgets={}", list.join(",")));
            }
        }
        fields.push(format!(
            "desktop={}",
            if self.desktop { "on" } else { "off" }
        ));
        let tail = match self.source {
            Source::Folder => self.folder.as_str(),
            _ => self.wallpaper.as_str(),
        };
        match self.source {
            Source::Desktop | Source::Own => {}
            Source::Folder => fields.push("picture=folder".into()),
            Source::Colour(s) => fields.push(format!("picture=colour:{}", s.key())),
        }
        if self.blur != 0 {
            fields.push(format!("blur={}", self.blur));
        }
        if self.clock != ClockPlace::Top {
            fields.push(format!("clock={}", self.clock.key()));
        }
        if !self.date {
            fields.push("date=off".into());
        }
        if self.notices != Notices::Count {
            fields.push(format!("notifications={}", self.notices.key()));
        }
        if !tail.is_empty() {
            fields.push(format!("wallpaper={tail}"));
        }
        fields.join("|")
    }

    /// The old row: every widget has a size from SIZES, lies inside the row and
    /// overlaps no other; and the places are valid.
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
        self.placed.as_deref().is_none_or(|p| validate(p).is_ok())
    }

    /// The old row: the first cell where a widget of `size` fits, if any.
    pub fn room_for(&self, size: u8) -> Option<u8> {
        (0..=CELLS.checked_sub(size)?).find(|&c| {
            !self
                .widgets
                .iter()
                .any(|w| w.cell < c + size && c < w.cell + w.size)
        })
    }

    /// The old row: whether a widget of `kind` can still be added (in some size).
    pub fn can_add(&self, kind: Kind) -> bool {
        !(kind.single() && self.widgets.iter().any(|w| w.kind == kind))
            && SIZES.iter().any(|&s| self.room_for(s).is_some())
    }

    /// The old row: adds a widget at the first room for it; false when it does not fit
    /// (or is one that may be there only once). The places follow the row again.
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
        self.placed = None;
        true
    }

    /// The old row: removes widget `i` (a world clock takes its cities with it).
    pub fn remove(&mut self, i: usize) -> bool {
        if i >= self.widgets.len() {
            return false;
        }
        if self.widgets.remove(i).kind == Kind::WorldClock {
            self.cities.clear();
        }
        self.placed = None;
        true
    }

    /// The old row: moves widget `i` a cell left (-1) or right (1) when the cell is free.
    pub fn shift(&mut self, i: usize, by: i8) -> bool {
        let Some(w) = self.widgets.get(i).copied() else {
            return false;
        };
        let Some(cell) = w.cell.checked_add_signed(by) else {
            return false;
        };
        let mut moved = self.clone();
        moved.widgets[i].cell = cell;
        moved.placed = None;
        if !moved.fits() {
            return false;
        }
        moved.widgets.sort_by_key(|w| w.cell);
        *self = moved;
        true
    }

    /// The old row: changes widget `i`'s size when it still fits where it is.
    pub fn resize(&mut self, i: usize, size: u8) -> bool {
        let mut changed = self.clone();
        let Some(w) = changed.widgets.get_mut(i) else {
            return false;
        };
        w.size = size;
        changed.placed = None;
        if !changed.fits() {
            return false;
        }
        *self = changed;
        true
    }

    // The places (mockup 47's editor). Each edit takes the layout as shown (the old row
    // moved, the first time), changes it only when the result is valid, and from then on
    // the preset is written with `places`.

    fn edit(
        &mut self,
        f: impl FnOnce(&mut Vec<Placed>) -> Result<(), LayoutError>,
    ) -> Result<(), LayoutError> {
        let mut layout = self.layout();
        f(&mut layout)?;
        validate(&layout)?;
        self.placed = Some(layout);
        self.widgets.clear();
        Ok(())
    }

    /// Whether cell (`col`, `row`) of `place` is free.
    pub fn is_free(&self, place: Place, col: u8, row: u8) -> bool {
        let (cols, rows) = place.grid();
        col < cols
            && row < rows
            && !self
                .layout()
                .iter()
                .any(|w| w.place == place && w.covers(col, row))
    }

    /// The free cells of `place` (the plus spots), top row first, left to right.
    pub fn free_cells(&self, place: Place) -> Vec<(u8, u8)> {
        let (cols, rows) = place.grid();
        (0..rows)
            .flat_map(|r| (0..cols).map(move |c| (c, r)))
            .filter(|&(c, r)| self.is_free(place, c, r))
            .collect()
    }

    /// The sizes of `kind` that fit with their top-left on the free cell (`col`, `row`)
    /// of `place` ("pick a size and it lands on the spot you clicked").
    pub fn sizes_at(&self, kind: Kind, place: Place, col: u8, row: u8) -> Vec<Span> {
        if !self.is_free(place, col, row) {
            return Vec::new();
        }
        let layout = self.layout();
        kind.sizes(place)
            .iter()
            .copied()
            .filter(|s| {
                let p = Placed {
                    kind,
                    place,
                    col,
                    row,
                    cols: s.cols,
                    rows: s.rows,
                };
                p.fits_place() && !layout.iter().any(|o| o.overlaps(&p))
            })
            .collect()
    }

    /// Whether a widget of `kind` may still be added somewhere (one of each kind).
    pub fn can_place(&self, kind: Kind) -> bool {
        let layout = self.layout();
        !(kind.single() && layout.iter().any(|w| w.kind == kind))
            && Place::ALL
                .into_iter()
                .any(|p| !self.free_cells(p).is_empty())
    }

    /// Adds a widget of `kind` and `span` with its top-left on the free cell (`col`,
    /// `row`) of `place`; its index in `layout()`.
    pub fn add_at(
        &mut self,
        kind: Kind,
        place: Place,
        col: u8,
        row: u8,
        span: Span,
    ) -> Result<usize, LayoutError> {
        let mut at = 0;
        self.edit(|layout| {
            if kind.single() && layout.iter().any(|w| w.kind == kind) {
                return Err(LayoutError::OnlyOne);
            }
            let p = Placed {
                kind,
                place,
                col,
                row,
                cols: span.cols,
                rows: span.rows,
            };
            if !p.fits_place() {
                return Err(LayoutError::OutsidePlace);
            }
            if layout.iter().any(|o| o.overlaps(&p)) {
                return Err(LayoutError::Overlaps);
            }
            layout.push(p);
            at = layout.len() - 1;
            Ok(())
        })?;
        if kind == Kind::WorldClock && self.cities.is_empty() {
            self.cities = DEFAULT_CITIES.iter().map(|&z| z.to_owned()).collect();
        }
        Ok(at)
    }

    /// Moves widget `i` (of `layout()`) so its top-left is cell (`col`, `row`) of
    /// `place`, keeping its size (a size the new place does not take is refused).
    pub fn move_to(&mut self, i: usize, place: Place, col: u8, row: u8) -> Result<(), LayoutError> {
        self.edit(|layout| {
            let w = layout.get_mut(i).ok_or(LayoutError::NoSuchWidget)?;
            w.place = place;
            w.col = col;
            w.row = row;
            Ok(())
        })
    }

    /// Gives widget `i` the cells from (`col`, `row`) spanning `span` in its place
    /// (dragging an edge or a corner: the result snapped to whole cells).
    pub fn resize_to(&mut self, i: usize, col: u8, row: u8, span: Span) -> Result<(), LayoutError> {
        self.edit(|layout| {
            let w = layout.get_mut(i).ok_or(LayoutError::NoSuchWidget)?;
            w.col = col;
            w.row = row;
            w.cols = span.cols;
            w.rows = span.rows;
            Ok(())
        })
    }

    /// Removes widget `i` of `layout()` (the bin; a world clock takes its cities).
    pub fn remove_at(&mut self, i: usize) -> Result<(), LayoutError> {
        let mut kind = None;
        self.edit(|layout| {
            if i >= layout.len() {
                return Err(LayoutError::NoSuchWidget);
            }
            kind = Some(layout.remove(i).kind);
            Ok(())
        })?;
        if kind == Some(Kind::WorldClock) {
            self.cities.clear();
        }
        Ok(())
    }
}

/// The places' geometry in logical px (mockup 47, at 5120 x 1440; docs/design.md, "LOCK
/// SCREEN"): the band of the three places, its origin at the left place's top-left
/// corner, the lower row's bottom at the band's bottom. The lock screen lays the places
/// out with these values; Settings' editor maps the pointer with them.
pub mod geometry {
    use super::{Place, Placed, Span};

    /// A cell, and the space between cells.
    pub const CELL: (i32, i32) = (182, 156);
    pub const GAP: i32 = 13;
    /// Between the places.
    pub const PLACE_GAP: i32 = 55;

    /// `n` cells and the gaps between them.
    pub const fn span(n: u8) -> i32 {
        let n = n as i32;
        if n == 0 {
            0
        } else {
            n * CELL.0 + (n - 1) * GAP
        }
    }

    pub const fn span_high(n: u8) -> i32 {
        let n = n as i32;
        if n == 0 {
            0
        } else {
            n * CELL.1 + (n - 1) * GAP
        }
    }

    /// A side place's size (3 x 2 cells: 572 x 325), the centre's (377 x 156).
    pub const SIDE: (i32, i32) = (span(3), span_high(2));
    pub const CENTRE: (i32, i32) = (span(2), span_high(1));
    /// The band: left, centre and right with the gaps between (1631 x 325).
    pub const BAND: (i32, i32) = (2 * SIDE.0 + CENTRE.0 + 2 * PLACE_GAP, SIDE.1);

    /// A rectangle (x, y, w, h).
    pub type Rect = (i32, i32, i32, i32);

    /// `place`'s rectangle in the band.
    pub fn place(place: Place) -> Rect {
        match place {
            Place::Left => (0, 0, SIDE.0, SIDE.1),
            Place::Centre => (SIDE.0 + PLACE_GAP, BAND.1 - CENTRE.1, CENTRE.0, CENTRE.1),
            Place::Right => (SIDE.0 + CENTRE.0 + 2 * PLACE_GAP, 0, SIDE.0, SIDE.1),
        }
    }

    /// Cell (`col`, `row`) of `place` in the band.
    pub fn cell(place: Place, col: u8, row: u8) -> Rect {
        area(place, col, row, Span::new(1, 1))
    }

    /// The cells from (`col`, `row`) spanning `span` in the band.
    pub fn area(place: Place, col: u8, row: u8, span: Span) -> Rect {
        let (px, py, ..) = self::place(place);
        (
            px + i32::from(col) * (CELL.0 + GAP),
            py + i32::from(row) * (CELL.1 + GAP),
            self::span(span.cols),
            span_high(span.rows),
        )
    }

    /// A widget's rectangle in the band.
    pub fn widget(w: &Placed) -> Rect {
        area(w.place, w.col, w.row, w.span())
    }

    /// The cell under (`x`, `y`) in the band, if any (a gap is no cell).
    pub fn cell_at(x: i32, y: i32) -> Option<(Place, u8, u8)> {
        Place::ALL.into_iter().find_map(|p| {
            let (cols, rows) = p.grid();
            (0..rows)
                .flat_map(|r| (0..cols).map(move |c| (c, r)))
                .find(|&(c, r)| {
                    let (cx, cy, cw, ch) = cell(p, c, r);
                    x >= cx && x < cx + cw && y >= cy && y < cy + ch
                })
                .map(|(c, r)| (p, c, r))
        })
    }

    /// A dragged rectangle (band px) snapped to whole cells of `place`: the cells whose
    /// centres it covers, at least one; (col, row, span), inside the place.
    pub fn snap(place: Place, rect: Rect) -> (u8, u8, Span) {
        let (px, py, ..) = self::place(place);
        let (cols, rows) = place.grid();
        let step = (CELL.0 + GAP, CELL.1 + GAP);
        let first = |start: i32, origin: i32, step: i32, cell: i32, n: u8| -> u8 {
            // The first cell whose centre lies at or after `start`.
            let k = ((start - origin - cell / 2) as f32 / step as f32).ceil() as i32;
            k.clamp(0, i32::from(n) - 1) as u8
        };
        let last = |end: i32, origin: i32, step: i32, cell: i32, n: u8| -> u8 {
            let k = ((end - origin - cell / 2) as f32 / step as f32).floor() as i32;
            k.clamp(0, i32::from(n) - 1) as u8
        };
        let (x, y, w, h) = rect;
        let c0 = first(x, px, step.0, CELL.0, cols);
        let c1 = last(x + w, px, step.0, CELL.0, cols).max(c0);
        let r0 = first(y, py, step.1, CELL.1, rows);
        let r1 = last(y + h, py, step.1, CELL.1, rows).max(r0);
        (c0, r0, Span::new(c1 - c0 + 1, r1 - r0 + 1))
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
mod tests;
