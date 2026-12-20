// SPDX-License-Identifier: Apache-2.0

//! The library: the pictures and videos in the watched folders (~/Pictures and
//! ~/Videos), found on a worker thread (no indexer process: CLAUDE.md "Gallery"), each
//! with its date (the camera's, else the file's), its size and the camera's details;
//! grouped by day, newest first, and laid out in justified rows (mockup 25).
//!
//! The walk has caps (depth, entries, items), never follows a symbolic link, skips
//! hidden files and folders, and opens only regular files. Names and paths are the
//! user's data: never logged.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use crate::{
    dates::{self, Civil},
    meta::{self, Camera, Format},
};

/// How deep under a watched folder the walk goes.
pub const MAX_DEPTH: usize = 8;
/// Directory entries looked at in one scan, and items kept.
pub const MAX_ENTRIES: usize = 400_000;
pub const MAX_ITEMS: usize = 100_000;

/// The video files listed (played through GStreamer: docs/plan.md "Gallery video").
pub const VIDEO_EXTENSIONS: [&str; 20] = [
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "mpg", "mpeg", "m2v", "vob", "ogv", "3gp", "3g2",
    "ts", "m2ts", "mts", "flv", "wmv", "asf", "divx",
];
const PICTURE_EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Picture(Format),
    Video,
}

/// One picture or video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    /// The watched folder it was found under, and the folder of that it is in (its
    /// first level: "Camera" in ~/Pictures/Camera/2026/a.jpg); None at the top.
    pub root: usize,
    pub sub: Option<OsString>,
    pub kind: Kind,
    /// When it was taken (EXIF), else when the file last changed, local time.
    pub taken: Civil,
    /// Its size as shown (after the EXIF orientation); 0 x 0 for a video.
    pub size: (u32, u32),
    pub bytes: u64,
    pub camera: Camera,
}

impl Item {
    /// The file's name as text (lossy; the user's data, shown as client text).
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Width over height (a video, and a picture whose size is unknown, are 3:2).
    pub fn aspect(&self) -> f32 {
        if self.size.0 == 0 || self.size.1 == 0 {
            return 1.5;
        }
        // Panoramas and slivers are kept in bounds in the rows.
        (self.size.0 as f32 / self.size.1 as f32).clamp(0.4, 3.0)
    }

    pub fn is_video(&self) -> bool {
        self.kind == Kind::Video
    }
}

fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

/// What one file is, read from its first bytes (a picture) or its name (a video).
pub fn item(path: &Path, root: usize, sub: Option<OsString>) -> Option<Item> {
    let ext = extension(path)?;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| Civil::from_unix(d.as_secs() as i64))
        .unwrap_or_default();
    if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        return Some(Item {
            path: path.to_path_buf(),
            root,
            sub,
            kind: Kind::Video,
            taken: modified,
            size: (0, 0),
            bytes: meta.len(),
            camera: Camera::default(),
        });
    }
    if !PICTURE_EXTENSIONS.contains(&ext.as_str()) {
        return None;
    }
    let head = meta::head(path)?;
    let format = Format::sniff(&head)?;
    let camera = meta::camera_in(&head);
    let size = meta::header_size(&head)
        .map(|s| meta::oriented(s, camera.orientation))
        .unwrap_or((0, 0));
    Some(Item {
        path: path.to_path_buf(),
        root,
        sub,
        kind: Kind::Picture(format),
        taken: camera.taken.unwrap_or(modified),
        size,
        bytes: meta.len(),
        camera,
    })
}

/// What a file given by path is (Files, the desktop, the command line): as `item`, else
/// any other regular file as a video, so GStreamer decides whether it plays (and the
/// viewer says calmly when it does not) instead of nothing happening.
pub fn opened(path: &Path) -> Option<Item> {
    if let Some(item) = item(path, 0, None) {
        return Some(item);
    }
    // A link (a file on the desktop that points into ~/Videos): what it points at,
    // shown under the name it was opened by. The library's walk never follows links.
    if let Ok(target) = std::fs::canonicalize(path)
        && target != path
        && let Some(mut item) = item(&target, 0, None)
    {
        item.path = path.to_path_buf();
        return Some(item);
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| Civil::from_unix(d.as_secs() as i64))
        .unwrap_or_default();
    Some(Item {
        path: path.to_path_buf(),
        root: 0,
        sub: None,
        kind: Kind::Video,
        taken: modified,
        size: (0, 0),
        bytes: meta.len(),
        camera: Camera::default(),
    })
}

/// Everything under `roots` (each to `MAX_DEPTH`), newest first. `stop` is asked now
/// and then; true ends the walk early (the window closed).
pub fn scan(roots: &[PathBuf], stop: &dyn Fn() -> bool) -> Vec<Item> {
    let mut out = Vec::new();
    let mut entries = 0usize;
    for (r, root) in roots.iter().enumerate() {
        // The watched folder itself may be a link (a home on another disk); nothing
        // under it is followed.
        let mut stack: Vec<(PathBuf, usize, Option<OsString>)> = vec![(root.clone(), 0, None)];
        while let Some((dir, depth, sub)) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                entries += 1;
                if entries > MAX_ENTRIES || out.len() >= MAX_ITEMS || stop() {
                    sort(&mut out);
                    return out;
                }
                let name = entry.file_name();
                if is_hidden(&name) {
                    continue;
                }
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    if depth < MAX_DEPTH {
                        let sub = sub.clone().or_else(|| Some(name.clone()));
                        stack.push((path, depth + 1, sub));
                    }
                } else if kind.is_file()
                    && let Some(it) = item(&path, r, sub.clone())
                {
                    out.push(it);
                }
            }
        }
    }
    sort(&mut out);
    out
}

/// Only the files in `dir` itself (a picture opened from Files: its neighbours).
pub fn scan_folder(dir: &Path) -> Vec<Item> {
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in read.flatten().take(MAX_ENTRIES) {
        if is_hidden(&entry.file_name()) || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if let Some(it) = item(&entry.path(), 0, None) {
            out.push(it);
            if out.len() >= MAX_ITEMS {
                break;
            }
        }
    }
    sort(&mut out);
    out
}

/// Newest first; the same time by name, so the order is stable.
pub fn sort(items: &mut [Item]) {
    items.sort_by(|a, b| b.taken.cmp(&a.taken).then_with(|| a.path.cmp(&b.path)));
}

/// What the library shows: everything, the favourites, a watched folder, or one of
/// its folders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shelf {
    #[default]
    Timeline,
    Favourites,
    Root(usize),
    Sub(usize, OsString),
}

impl Shelf {
    pub fn holds(&self, item: &Item, favourite: bool) -> bool {
        match self {
            Shelf::Timeline => true,
            Shelf::Favourites => favourite,
            Shelf::Root(r) => item.root == *r,
            Shelf::Sub(r, s) => item.root == *r && item.sub.as_ref() == Some(s),
        }
    }
}

/// Whether `item` matches a search: its name, its folder, its month or its year
/// ("Search by date, folder or file name").
pub fn matches(item: &Item, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let name = item.name().to_lowercase();
    let folder = item
        .sub
        .as_ref()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let date = format!(
        "{} {}",
        item.taken.day_and_month().to_lowercase(),
        item.taken.year
    );
    q.split_whitespace()
        .all(|word| name.contains(word) || folder.contains(word) || date.contains(word))
}

/// A day of the timeline: the items' indices (into the list it was made from).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub date: Civil,
    pub items: Vec<usize>,
}

/// Groups `items` (newest first) by day.
pub fn days(items: &[&Item]) -> Vec<Day> {
    let mut out: Vec<Day> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let date = it.taken.date();
        match out.last_mut() {
            Some(d) if d.date == date => d.items.push(i),
            _ => out.push(Day {
                date,
                items: vec![i],
            }),
        }
    }
    out
}

/// "8 photos, 1 video".
pub fn count_text(photos: usize, videos: usize) -> String {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{} {many}", thousands(n))
        }
    };
    match (photos, videos) {
        (p, 0) => plural(p, "photo", "photos"),
        (0, v) => plural(v, "video", "videos"),
        (p, v) => format!(
            "{}, {}",
            plural(p, "photo", "photos"),
            plural(v, "video", "videos")
        ),
    }
}

/// "2,481".
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A row of thumbnails: which (indices into the day's list), its height and each
/// one's width.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub items: Vec<usize>,
    pub height: i32,
    pub widths: Vec<i32>,
}

/// Lays out pictures of the given aspects (width over height) in rows of `width`
/// with `gap` between them: each row is filled at about `target` high and then
/// scaled to the width exactly; the last row keeps `target` (it is not stretched).
/// No row is higher than 1.5 x `target` (a lone panorama).
pub fn justify(aspects: &[f32], width: i32, target: i32, gap: i32) -> Vec<Row> {
    let mut rows = Vec::new();
    let width = width.max(1);
    let mut start = 0;
    while start < aspects.len() {
        let mut end = start;
        let mut sum = 0.0f32;
        // Take pictures until the row at the target height is wide enough.
        while end < aspects.len() {
            sum += aspects[end];
            end += 1;
            let gaps = gap * (end - start - 1) as i32;
            if sum * target as f32 + gaps as f32 >= width as f32 {
                break;
            }
        }
        let n = end - start;
        let gaps = gap * (n as i32 - 1);
        let full = sum * target as f32 + gaps as f32 >= width as f32;
        let height = if full {
            ((width - gaps) as f32 / sum).round() as i32
        } else {
            target
        };
        let height = height.clamp(1, target * 3 / 2);
        // Widths that add up to the row exactly (the last takes the rounding).
        let mut widths: Vec<i32> = aspects[start..end]
            .iter()
            .map(|a| ((a * height as f32).round() as i32).max(1))
            .collect();
        if full {
            let used: i32 = widths.iter().sum::<i32>() + gaps;
            if let Some(last) = widths.last_mut() {
                *last = (*last + width - used).max(1);
            }
        }
        rows.push(Row {
            items: (start..end).collect(),
            height,
            widths,
        });
        start = end;
    }
    rows
}

/// The watched folders: ~/Pictures and ~/Videos (XDG user folders are not read:
/// docs/plan.md "Gallery").
pub fn watched(home: &Path) -> Vec<PathBuf> {
    vec![home.join("Pictures"), home.join("Videos")]
}

/// "~/Pictures/Camera": the folder a file is in, with the home shown as ~.
pub fn folder_text(path: &Path, home: Option<&Path>) -> String {
    let Some(dir) = path.parent() else {
        return String::new();
    };
    if let Some(home) = home
        && let Ok(rest) = dir.strip_prefix(home)
    {
        if rest.as_os_str().is_empty() {
            return "~".into();
        }
        return format!("~/{}", rest.to_string_lossy());
    }
    dir.to_string_lossy().into_owned()
}

/// The heading of a day of the timeline seen on `today`.
pub fn heading(day: &Day, today: Civil) -> (String, String) {
    dates::heading(day.date, today)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn justified_rows_fill_the_width() {
        let aspects = [1.5, 0.67, 1.5, 1.78, 1.5, 1.5, 1.5, 1.5, 1.33];
        let rows = justify(&aspects, 1157, 150, 5);
        let all: Vec<usize> = rows.iter().flat_map(|r| r.items.clone()).collect();
        assert_eq!(
            all,
            (0..aspects.len()).collect::<Vec<_>>(),
            "each once, in order"
        );
        for r in &rows[..rows.len() - 1] {
            let w: i32 = r.widths.iter().sum::<i32>() + 5 * (r.items.len() as i32 - 1);
            assert_eq!(w, 1157, "a full row is the width exactly");
            assert!((100..=225).contains(&r.height), "{}", r.height);
        }
        let last = rows.last().unwrap();
        let w: i32 = last.widths.iter().sum::<i32>() + 5 * (last.items.len() as i32 - 1);
        assert!(w <= 1157);
        // A lone panorama is not taller than half again the target.
        let rows = justify(&[3.0], 200, 150, 5);
        assert!(rows[0].height <= 225);
        assert!(justify(&[], 100, 150, 5).is_empty());
    }

    #[test]
    fn counts_and_thousands() {
        assert_eq!(count_text(8, 1), "8 photos, 1 video");
        assert_eq!(count_text(5, 0), "5 photos");
        assert_eq!(count_text(1, 0), "1 photo");
        assert_eq!(count_text(0, 2), "2 videos");
        assert_eq!(thousands(2481), "2,481");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000_000), "1,000,000");
    }

    #[test]
    fn folders_as_shown() {
        let home = Path::new("/home/a");
        assert_eq!(
            folder_text(Path::new("/home/a/Pictures/Camera/x.jpg"), Some(home)),
            "~/Pictures/Camera"
        );
        assert_eq!(folder_text(Path::new("/srv/x.jpg"), Some(home)), "/srv");
    }

    #[test]
    fn a_file_opened_from_elsewhere_is_shown() {
        let dir = std::env::temp_dir().join(format!("sash-gallery-opened-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A known video extension, an unknown one (shown as a video the viewer says
        // it cannot play) and a link to a video under the name it was opened by.
        let mkv = dir.join("clip.MKV");
        std::fs::write(&mkv, b"x").unwrap();
        assert_eq!(opened(&mkv).map(|i| i.kind), Some(Kind::Video));
        let odd = dir.join("clip.unknownext");
        std::fs::write(&odd, b"x").unwrap();
        assert_eq!(opened(&odd).map(|i| i.kind), Some(Kind::Video));
        let link = dir.join("link-name");
        std::os::unix::fs::symlink(&mkv, &link).unwrap();
        let item = opened(&link).expect("through the link");
        assert_eq!(item.path, link);
        assert_eq!(item.kind, Kind::Video);
        // A folder or nothing at all: not opened.
        assert!(opened(&dir).is_none());
        assert!(opened(&dir.join("missing.mp4")).is_none());
        for ext in VIDEO_EXTENSIONS {
            assert_eq!(ext, ext.to_ascii_lowercase());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
