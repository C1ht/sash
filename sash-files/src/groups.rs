// SPDX-License-Identifier: Apache-2.0

//! The groups a folder's files stand in (docs/design.md, "FILES", "Groups"): by day,
//! kind, size or folders and files, as the sorting says; what a search found by where it
//! is; the Trash by when things were deleted. Only the order and where each group starts
//! and ends: the names are untrusted and never logged.

use std::{cmp::Ordering, ffi::OsString, os::unix::ffi::OsStrExt, path::Path};

use sash_text::ClientText;
use sash_ui::{
    Text,
    clock::{self, Local, MONTH_NAMES},
};

use crate::{
    format::day_number,
    io::Item,
    listing::{self, Kind, SortBy},
    pack,
};

/// What a group is.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    /// A month of this year, from 0; a year before it.
    Month(u32),
    Year(i32),
    Folders,
    Files,
    Type(Type),
    /// The place in `SIZES`.
    Size(usize),
    /// In the folder searched itself, or in one inside it.
    Here,
    Inside(OsString),
}

/// Never a folder's name.
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Key::Inside(_) => f.write_str("Inside(..)"),
            key => f.write_str(&key.own().unwrap_or_default()),
        }
    }
}

/// The kinds, in the order their groups stand in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Type {
    Folder,
    Document,
    Pdf,
    Picture,
    Video,
    Music,
    Archive,
    Program,
    Other,
}

/// The least a file has to be in a size's group, the largest first.
const SIZES: [(u64, &str); 5] = [
    (1_000_000_000, "Over 1 GB"),
    (100_000_000, "100 MB to 1 GB"),
    (10_000_000, "10 to 100 MB"),
    (1_000_000, "1 to 10 MB"),
    (0, "Under 1 MB"),
];

/// Items `start` to `end` (not included) of what shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: Key,
    pub start: usize,
    pub end: usize,
}

impl Group {
    pub fn count(&self) -> usize {
        self.end - self.start
    }

    pub fn holds(&self, index: usize) -> bool {
        (self.start..self.end).contains(&index)
    }
}

/// What the groups go by.
#[derive(Clone, Copy)]
pub enum Within<'a> {
    /// The sorting.
    Sorting,
    /// Where each one is, from this folder.
    Place(&'a Path),
    /// When it was deleted.
    Deleted,
}

impl Key {
    /// What its heading says (`Here`: "This folder").
    pub fn title(&self) -> Text {
        match self {
            Key::Inside(name) => ClientText::new(name.as_bytes()).into(),
            key => key.own().unwrap_or_default().into(),
        }
    }

    fn own(&self) -> Option<String> {
        let fixed = match self {
            Key::Today => "Today",
            Key::Yesterday => "Yesterday",
            Key::ThisWeek => "Earlier this week",
            Key::LastWeek => "Last week",
            Key::ThisMonth => "Earlier this month",
            Key::Month(m) => MONTH_NAMES[*m as usize % 12],
            Key::Year(y) => return Some(y.to_string()),
            Key::Folders => "Folders",
            Key::Files => "Files",
            Key::Type(t) => t.name(),
            Key::Size(i) => SIZES[*i].1,
            Key::Here => "This folder",
            Key::Inside(_) => return None,
        };
        Some(fixed.to_owned())
    }

    /// The place of a day's group, the newest first.
    fn age(&self) -> i64 {
        match self {
            Key::Today => 0,
            Key::Yesterday => 1,
            Key::ThisWeek => 2,
            Key::LastWeek => 3,
            Key::ThisMonth => 4,
            Key::Month(m) => 20 - i64::from(*m),
            Key::Year(y) => 100_000 - i64::from(*y),
            _ => 0,
        }
    }
}

impl Type {
    fn name(self) -> &'static str {
        match self {
            Type::Folder => "Folders",
            Type::Document => "Documents",
            Type::Pdf => "PDF documents",
            Type::Picture => "Pictures",
            Type::Video => "Videos",
            Type::Music => "Music",
            Type::Archive => "Archives",
            Type::Program => "Programs",
            Type::Other => "Other",
        }
    }

    pub fn of(item: &Item) -> Self {
        match item.entry.kind {
            Kind::Folder => return Type::Folder,
            Kind::Other => return Type::Other,
            Kind::File => {}
        }
        if pack::stem(&item.entry.name).is_some() {
            return Type::Archive;
        }
        let (class, rest) = item.mime.split_once('/').unwrap_or(("", ""));
        let has = |parts: &[&str]| parts.iter().any(|p| rest.contains(p));
        match class {
            "image" => Type::Picture,
            "video" => Type::Video,
            "audio" => Type::Music,
            "text" => Type::Document,
            _ if rest == "pdf" => Type::Pdf,
            _ if has(&[
                "executable",
                "sharedlib",
                "x-desktop",
                "appimage",
                "shellscript",
                "debian.binary-package",
                "x-deb",
                "x-rpm",
                "flatpak",
                "x-msi",
                "java-archive",
                "android.package-archive",
            ]) =>
            {
                Type::Program
            }
            _ if has(&[
                "opendocument",
                "officedocument",
                "msword",
                "ms-word",
                "ms-excel",
                "ms-powerpoint",
                "rtf",
                "epub",
                "postscript",
                "x-tex",
                "json",
                "yaml",
                "toml",
                "xml",
                "javascript",
                "abiword",
                "x-iwork",
                "ebook",
            ]) =>
            {
                Type::Document
            }
            _ if has(&[
                "zip",
                "x-tar",
                "compressed",
                "x-7z",
                "x-xz",
                "x-lz",
                "zstd",
                "rar",
                "x-archive",
                "x-cpio",
                "cd-image",
            ]) =>
            {
                Type::Archive
            }
            _ => Type::Other,
        }
    }
}

/// The group of the day of `t`: what lies ahead counts as today. The week starts on
/// Monday, as the clock panel's does.
pub fn day_of(t: &Local, now: &Local) -> Key {
    let today = day_number(now);
    let day = day_number(t);
    let week = today - i64::from((now.weekday + 6) % 7);
    if day >= today {
        Key::Today
    } else if day == today - 1 {
        Key::Yesterday
    } else if day >= week {
        Key::ThisWeek
    } else if day >= week - 7 {
        Key::LastWeek
    } else if t.year != now.year {
        Key::Year(t.year)
    } else if t.month == now.month {
        Key::ThisMonth
    } else {
        Key::Month(t.month)
    }
}

fn day(secs: i64, now: &Local) -> Key {
    clock::local(secs).map_or(Key::Year(1970), |t| day_of(&t, now))
}

fn size(item: &Item) -> Key {
    if item.entry.kind == Kind::Folder {
        return Key::Folders;
    }
    let least = |(at, _): &(u64, &str)| item.entry.size >= *at;
    Key::Size(SIZES.iter().position(least).unwrap_or(SIZES.len() - 1))
}

/// Which folder in `root` it is in.
fn place(item: &Item, root: &Path) -> Key {
    let parent = item.path.parent().and_then(|p| p.strip_prefix(root).ok());
    match parent.and_then(|p| p.components().next()) {
        Some(first) => Key::Inside(first.as_os_str().to_owned()),
        None => Key::Here,
    }
}

fn by_place(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Inside(a), Key::Inside(b)) => listing::natural(a.as_bytes(), b.as_bytes()),
        (Key::Inside(_), _) => Ordering::Greater,
        (_, Key::Inside(_)) => Ordering::Less,
        _ => Ordering::Equal,
    }
}

/// `items` in the order they show, as places in it: group by group, and inside each by
/// `by`.
pub fn order(
    items: &[Item],
    by: SortBy,
    ascending: bool,
    within: Within<'_>,
    now: i64,
) -> Vec<usize> {
    let mut out: Vec<usize> = (0..items.len()).collect();
    let kinds: Vec<Type> = match by {
        SortBy::Kind => items.iter().map(Type::of).collect(),
        _ => Vec::new(),
    };
    let sorted = |a: usize, b: usize| {
        let (x, y) = (&items[a], &items[b]);
        match by {
            SortBy::Modified => {
                let order = x.date().cmp(&y.date()).then_with(|| {
                    listing::natural(x.entry.name.as_bytes(), y.entry.name.as_bytes())
                });
                if ascending { order } else { order.reverse() }
            }
            // Folders first both ways, and the newest first in every kind.
            SortBy::Kind => {
                let (k, l) = (kinds[a], kinds[b]);
                let folders = (l == Type::Folder).cmp(&(k == Type::Folder));
                let order = if ascending { k.cmp(&l) } else { l.cmp(&k) };
                folders
                    .then(order)
                    .then_with(|| y.date().cmp(&x.date()))
                    .then_with(|| {
                        listing::natural(x.entry.name.as_bytes(), y.entry.name.as_bytes())
                    })
            }
            // What a folder holds is not in its size: by name.
            SortBy::Size if x.entry.kind == Kind::Folder && y.entry.kind == Kind::Folder => {
                listing::natural(x.entry.name.as_bytes(), y.entry.name.as_bytes())
            }
            _ => listing::compare(&x.entry, &y.entry, by, ascending),
        }
    };
    match within {
        Within::Sorting => out.sort_by(|&a, &b| sorted(a, b)),
        Within::Place(root) => {
            let places: Vec<Key> = items.iter().map(|i| place(i, root)).collect();
            out.sort_by(|&a, &b| by_place(&places[a], &places[b]).then_with(|| sorted(a, b)));
        }
        Within::Deleted => {
            let Some(now) = clock::local(now) else {
                return out;
            };
            // The newest first, unless the dates themselves are turned round.
            let turn = if by == SortBy::Modified && ascending {
                -1
            } else {
                1
            };
            let ages: Vec<i64> = items
                .iter()
                .map(|i| turn * day(i.date(), &now).age())
                .collect();
            out.sort_by(|&a, &b| ages[a].cmp(&ages[b]).then_with(|| sorted(a, b)));
        }
    }
    out
}

/// The groups of `shown` (`order`'s places in `items`); none is empty.
pub fn groups(
    items: &[Item],
    shown: &[usize],
    by: SortBy,
    within: Within<'_>,
    now: i64,
) -> Vec<Group> {
    let now = clock::local(now);
    let date = |item: &Item| now.as_ref().map_or(Key::Today, |n| day(item.date(), n));
    let key = |index: usize| {
        let item = &items[shown[index]];
        match (within, by) {
            (Within::Place(root), _) => place(item, root),
            (Within::Deleted, _) | (_, SortBy::Modified) => date(item),
            (_, SortBy::Name) if item.entry.kind == Kind::Folder => Key::Folders,
            (_, SortBy::Name) => Key::Files,
            (_, SortBy::Kind) => Key::Type(Type::of(item)),
            (_, SortBy::Size) => size(item),
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    while start < shown.len() {
        let own = key(start);
        // They stand together: where the next one starts is found by halves.
        let (mut low, mut high) = (start + 1, shown.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if key(middle) == own {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        out.push(Group {
            key: own,
            start,
            end: low,
        });
        start = low;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::Entry;

    fn item(path: &str, kind: Kind, size: u64, modified: i64, mime: &str) -> Item {
        let path = Path::new(path);
        Item {
            entry: Entry {
                name: path.file_name().unwrap().to_owned(),
                kind,
                size,
                modified,
                mode: 0o644,
                uid: 0,
                link: false,
            },
            path: path.to_owned(),
            mime: mime.to_owned(),
            count: None,
            deleted: None,
        }
    }

    fn at(year: i32, month: u32, day: u32) -> Local {
        Local {
            hour: 12,
            minute: 0,
            second: 0,
            weekday: clock::weekday(year, month, day),
            day,
            month,
            year,
        }
    }

    fn titles(items: &[Item], shown: &[usize], by: SortBy, within: Within<'_>) -> Vec<String> {
        groups(items, shown, by, within, NOW)
            .iter()
            .map(|g| format!("{:?} {}", g.key, g.count()))
            .collect()
    }

    /// Noon in UTC, so the day is the same in most places.
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn days_as_the_board_says() {
        // Months count from 0. A Thursday, the 5th of November.
        let now = at(2026, 10, 5);
        assert_eq!(now.weekday, 4);
        for (day, key) in [
            (at(2026, 10, 9), Key::Today),
            (at(2026, 10, 5), Key::Today),
            (at(2026, 10, 4), Key::Yesterday),
            (at(2026, 10, 3), Key::ThisWeek),
            (at(2026, 10, 2), Key::ThisWeek),
            // Sunday belongs to the week before.
            (at(2026, 10, 1), Key::LastWeek),
            (at(2026, 9, 26), Key::LastWeek),
            (at(2026, 9, 25), Key::Month(9)),
            (at(2026, 0, 1), Key::Month(0)),
            (at(2025, 11, 31), Key::Year(2025)),
        ] {
            assert_eq!(day_of(&day, &now), key);
        }
        let late = at(2026, 10, 25);
        assert_eq!(day_of(&at(2026, 10, 15), &late), Key::ThisMonth);
        // A Monday: Sunday is still yesterday.
        let monday = at(2026, 10, 2);
        assert_eq!(day_of(&at(2026, 10, 1), &monday), Key::Yesterday);
        // The first days of a year: last week was in the old one.
        let new = at(2027, 0, 2);
        assert_eq!(day_of(&at(2026, 11, 31), &new), Key::ThisWeek);
        assert_eq!(day_of(&at(2026, 11, 26), &new), Key::LastWeek);
        assert_eq!(day_of(&at(2026, 11, 12), &new), Key::Year(2026));
        // After midnight today is yesterday.
        assert_eq!(day_of(&at(2026, 10, 5), &at(2026, 10, 6)), Key::Yesterday);
    }

    #[test]
    fn every_sorting_has_its_groups() {
        let day = 86_400;
        let items = [
            item("/x/b.txt", Kind::File, 10, NOW, "text/plain"),
            item(
                "/x/film.mkv",
                Kind::File,
                2_000_000_000,
                NOW - day,
                "video/x-matroska",
            ),
            item("/x/Folder", Kind::Folder, 4096, NOW - 400 * day, "inode"),
            item(
                "/x/a.zip",
                Kind::File,
                5_000_000,
                NOW - day,
                "application/zip",
            ),
            item(
                "/x/paper.pdf",
                Kind::File,
                20_000_000,
                NOW,
                "application/pdf",
            ),
            item(
                "/x/new.txt",
                Kind::File,
                200_000_000,
                NOW + day,
                "text/plain",
            ),
        ];
        let see = |by, up| {
            let shown = order(&items, by, up, Within::Sorting, NOW);
            titles(&items, &shown, by, Within::Sorting)
        };
        assert_eq!(see(SortBy::Name, true), ["Folders 1", "Files 5"]);
        let year = clock::local(NOW - 400 * day).unwrap().year;
        assert_eq!(
            see(SortBy::Modified, false),
            ["Today 3", "Yesterday 2", &format!("{year} 1")]
        );
        assert_eq!(
            see(SortBy::Modified, true),
            [&format!("{year} 1"), "Yesterday 2", "Today 3"]
        );
        assert_eq!(
            see(SortBy::Size, false),
            [
                "Folders 1",
                "Over 1 GB 1",
                "100 MB to 1 GB 1",
                "10 to 100 MB 1",
                "1 to 10 MB 1",
                "Under 1 MB 1"
            ]
        );
        assert_eq!(
            see(SortBy::Kind, true),
            [
                "Folders 1",
                "Documents 2",
                "PDF documents 1",
                "Videos 1",
                "Archives 1"
            ]
        );
        // Turned round the folders stay first, and the newest first in a kind.
        assert_eq!(see(SortBy::Kind, false)[..2], ["Folders 1", "Archives 1"]);
        let shown = order(&items, SortBy::Kind, false, Within::Sorting, NOW);
        assert_eq!(shown, [2, 3, 1, 4, 5, 0]);
        assert_eq!(see(SortBy::Name, true).len(), 2);
        assert!(groups(&items, &[], SortBy::Name, Within::Sorting, NOW).is_empty());
    }

    #[test]
    fn a_search_goes_by_place_and_the_trash_by_day() {
        let mut items = [
            item("/h/b/deep/x.txt", Kind::File, 1, 5, "text/plain"),
            item("/h/x2.txt", Kind::File, 1, 4, "text/plain"),
            item("/h/a/x.txt", Kind::File, 1, 9, "text/plain"),
            item("/h/x1", Kind::Folder, 1, 1, "inode"),
            item("/h/b/x.txt", Kind::File, 1, 7, "text/plain"),
        ];
        let root = Within::Place(Path::new("/h"));
        let shown = order(&items, SortBy::Name, true, root, NOW);
        assert_eq!(shown, [3, 1, 2, 0, 4]);
        let found = groups(&items, &shown, SortBy::Name, root, NOW);
        let keys: Vec<&Key> = found.iter().map(|g| &g.key).collect();
        assert_eq!(
            keys,
            [
                &Key::Here,
                &Key::Inside("a".into()),
                &Key::Inside("b".into())
            ]
        );
        assert!(!format!("{found:?}").contains('"'));
        for (i, item) in items.iter_mut().enumerate() {
            item.deleted = Some(NOW - 86_400 * (i as i64 % 2));
        }
        let shown = order(&items, SortBy::Name, true, Within::Deleted, NOW);
        assert_eq!(
            titles(&items, &shown, SortBy::Name, Within::Deleted),
            ["Today 3", "Yesterday 2"]
        );
        let shown = order(&items, SortBy::Modified, true, Within::Deleted, NOW);
        assert_eq!(
            titles(&items, &shown, SortBy::Modified, Within::Deleted),
            ["Yesterday 2", "Today 3"]
        );
    }

    #[test]
    fn kinds() {
        let of = |name: &str, mime: &str| Type::of(&item(name, Kind::File, 1, 1, mime));
        assert_eq!(
            of("/a.tar.xz", "application/x-xz-compressed-tar"),
            Type::Archive
        );
        assert_eq!(
            of("/a.odt", "application/vnd.oasis.opendocument.text"),
            Type::Document
        );
        assert_eq!(
            of("/a.deb", "application/vnd.debian.binary-package"),
            Type::Program
        );
        assert_eq!(of("/a.flac", "audio/flac"), Type::Music);
        assert_eq!(of("/a", "application/octet-stream"), Type::Other);
    }
}
