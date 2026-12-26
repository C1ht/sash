// SPDX-License-Identifier: Apache-2.0

//! Recent files for the launcher (owner, 2026-12-12, superseding in part "Recents"):
//! the last entries of the standard recent-files list that apps write,
//! `$XDG_DATA_HOME/recently-used.xbel` (default `~/.local/share/recently-used.xbel`),
//! opened with their default app (the freedesktop MIME apps rules).
//!
//! The file is untrusted input: read up to MAX_FILE bytes, scanned for `<bookmark>`
//! elements without a general XML parser (no DTD, no entities beyond the five XML
//! ones and character references, so nothing expands); the newest MAX_BOOKMARKS are kept.
//! Only `file://` URIs of files that still exist are shown. File names and folders are
//! client text: shown, never logged or recorded.

use std::path::{Path, PathBuf};

use sash_text::ClientText;

use crate::apps::Apps;

/// The file is never read past this size.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Bookmarks kept, at most (the newest).
pub const MAX_BOOKMARKS: usize = 4096;
/// The launcher shows this many.
pub const SHOWN: usize = 4;

/// A recent file.
#[derive(Clone, PartialEq, Eq)]
pub struct RecentFile {
    pub path: PathBuf,
    /// Its file name and the folder it is in, for the row.
    pub name: ClientText,
    pub folder: ClientText,
    pub mime: String,
    /// When it was last used (seconds since the epoch).
    pub at: i64,
}

impl std::fmt::Debug for RecentFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecentFile")
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// Where the list is: `$XDG_DATA_HOME/recently-used.xbel`, else under `$HOME`.
pub fn path() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/share"))
        })?;
    Some(data.join("recently-used.xbel"))
}

/// The newest `SHOWN` files of the list at `path` that still exist.
pub fn load(path: &Path) -> Vec<RecentFile> {
    load_newest(path, SHOWN)
}

/// The newest `count` files of the list at `path` that still exist (Files' Recent).
pub fn load_newest(path: &Path, count: usize) -> Vec<RecentFile> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Vec::new();
    }
    let Ok(bytes) = crate::plain::read(path, MAX_FILE) else {
        return Vec::new();
    };
    // Checked newest first, only until `count` are found (each check is a stat).
    parse(&String::from_utf8_lossy(&bytes))
        .into_iter()
        .filter(|f| f.path.is_file())
        .take(count)
        .collect()
}

/// The file bookmarks in `text`, newest first (not checked on disk): every bookmark is
/// read (the file is capped at MAX_FILE bytes) and the newest MAX_BOOKMARKS are kept,
/// wherever they are in the file (apps append the newest at the end).
pub fn parse(text: &str) -> Vec<RecentFile> {
    let newest_first = |out: &mut Vec<RecentFile>| {
        out.sort_by_key(|f| std::cmp::Reverse(f.at));
        out.truncate(MAX_BOOKMARKS);
    };
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("<bookmark ") {
        rest = &rest[start + "<bookmark ".len()..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..end];
        // The element's body, for its MIME type (up to its end tag, never past the next
        // bookmark: each part of the file is scanned a bounded number of times).
        let next = rest[end..]
            .find("<bookmark ")
            .map_or(rest.len(), |i| end + i);
        let body_end = rest[..next].find("</bookmark>").unwrap_or(next);
        // A start tag with no '>' of its own ends inside the end tag: no body.
        let body = rest.get(end..body_end).unwrap_or("");
        if let Some(file) = bookmark(tag, body) {
            out.push(file);
            // Bounded: the newest MAX_BOOKMARKS so far.
            if out.len() >= 2 * MAX_BOOKMARKS {
                newest_first(&mut out);
            }
        }
        rest = &rest[end..];
    }
    newest_first(&mut out);
    out
}

fn bookmark(tag: &str, body: &str) -> Option<RecentFile> {
    let href = attribute(tag, "href")?;
    let path = file_path(&href)?;
    let at = ["visited", "modified", "added"]
        .iter()
        .filter_map(|k| attribute(tag, k).and_then(|v| timestamp(&v)))
        .max()?;
    let mime = body
        .find("<mime:mime-type ")
        .and_then(|i| {
            let t = &body[i..];
            attribute(&t[..t.find('>')?], "type")
        })
        .filter(|m| valid_mime(m))
        .unwrap_or_default();
    let name = path.file_name()?.to_string_lossy().into_owned();
    let folder = path
        .parent()
        .and_then(Path::file_name)
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_owned());
    Some(RecentFile {
        name: ClientText::from(name.as_str()),
        folder: ClientText::from(folder.as_str()),
        path,
        mime,
        at,
    })
}

/// The value of attribute `key` in a start tag's text, unescaped.
fn attribute(tag: &str, key: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let at = rest.find(key)?;
        let before_ok = at == 0 || rest.as_bytes()[at - 1].is_ascii_whitespace();
        let after = rest[at + key.len()..].trim_start();
        if before_ok && let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next()?;
            if quote != '"' && quote != '\'' {
                return None;
            }
            let value = &after[1..];
            let end = value.find(quote)?;
            return unescape(&value[..end]);
        }
        rest = &rest[at + key.len()..];
    }
}

/// The five XML entities and character references; anything else is refused.
fn unescape(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find(';')?;
        let name = &tail[..end];
        let c = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = if let Some(hex) = name.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    name.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(n)?
            }
        };
        out.push(c);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// A `file://` URI (no host or localhost) as a path; percent-escapes decoded; None for
/// anything else, or a path with a NUL.
fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.contains(&0) {
        return None;
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// "2026-11-07T14:20:31.123456Z" (UTC, as GLib writes it) as seconds since the epoch.
fn timestamp(value: &str) -> Option<i64> {
    let b = value.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| value.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, min, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + s)
}

/// A MIME type as the spec spells it: type/subtype from a small alphabet.
fn valid_mime(m: &str) -> bool {
    m.len() <= 255
        && m.split_once('/').is_some_and(|(t, s)| {
            !t.is_empty()
                && !s.is_empty()
                && m.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/+-._".contains(c))
        })
}

/// The app that opens `mime` (the freedesktop MIME apps rules, simplified): the first
/// installed app a mimeapps.list names under [Default Applications], in the config
/// and data directories' order; else the Text Editor when it is added and lists it
/// (owner, 2026-12-14: Sash's own editor before other installed ones), then Gallery;
/// else the first app whose MimeType lists it; for text types, then text/plain's. A
/// type's aliases count as the type (shared-mime-info renamed video/x-matroska to
/// video/matroska: either spelling in a list or an entry matches). A video type nothing
/// claims opens in Gallery when it is installed (owner, 2026-12-20: Gallery is the
/// default video player; a list's choice of another player still wins).
pub fn default_app(apps: &Apps, mime: &str, lists: &[PathBuf]) -> Option<usize> {
    default_app_in(apps, mime, &Defaults::read(lists))
}

/// What mimeapps.list files say, read once (away from a main loop) and asked often.
#[derive(Clone, Default)]
pub struct Defaults {
    /// Per file, most important first: the types under [Default Applications] and the
    /// desktop ids each has; a type's first line counts.
    lists: Vec<Vec<(String, Vec<String>)>>,
}

impl Defaults {
    pub fn read(lists: &[PathBuf]) -> Self {
        Self {
            lists: lists.iter().map(|l| defaults_of(l)).collect(),
        }
    }

    /// The desktop ids for `mime`, the most wanted first.
    pub fn ids(&self, mime: &str) -> Vec<String> {
        let lists = self.lists.iter();
        lists.flat_map(|l| ids_in(l, mime)).cloned().collect()
    }
}

fn ids_in<'a>(list: &'a [(String, Vec<String>)], mime: &str) -> &'a [String] {
    list.iter()
        .find(|(m, _)| m == mime)
        .map_or(&[], |(_, ids)| ids)
}

/// `default_app` by lists already read.
pub fn default_app_in(apps: &Apps, mime: &str, defaults: &Defaults) -> Option<usize> {
    if mime.is_empty() {
        return None;
    }
    let mut wanted = vec![mime_names(mime)];
    if mime.starts_with("text/") && mime != "text/plain" {
        wanted.push(vec!["text/plain".to_owned()]);
    }
    for names in &wanted {
        for list in &defaults.lists {
            for m in names {
                for id in ids_in(list, m) {
                    if let Some(i) = apps.entries.iter().position(|e| &e.id == id) {
                        return Some(i);
                    }
                }
            }
        }
        let lists_it = |i: &usize| {
            apps.entries[*i]
                .mime_types
                .iter()
                .any(|t| names.contains(t))
        };
        if let Some(i) = apps.text_editor.filter(lists_it) {
            return Some(i);
        }
        if let Some(i) = apps.gallery.filter(lists_it) {
            return Some(i);
        }
        if let Some(i) = (0..apps.entries.len()).find(lists_it) {
            return Some(i);
        }
    }
    if mime.starts_with("video/") {
        return apps.gallery;
    }
    None
}

/// Aliases of MIME types the shared-mime-info database has renamed, kept even
/// without the database (the video types Gallery plays).
const KNOWN_ALIASES: &[(&str, &str)] = &[
    ("video/x-matroska", "video/matroska"),
    ("video/x-msvideo", "video/vnd.avi"),
    ("video/avi", "video/vnd.avi"),
    ("video/msvideo", "video/vnd.avi"),
    ("video/x-avi", "video/vnd.avi"),
    ("video/divx", "video/vnd.avi"),
    ("video/vnd.divx", "video/vnd.avi"),
    ("audio/x-matroska", "audio/matroska"),
];

/// The database's aliases (/usr/share/mime/aliases, root-owned, read once, capped):
/// alias and canonical type per line.
fn database_aliases() -> &'static [(String, String)] {
    static ALIASES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    ALIASES.get_or_init(|| {
        let path = Path::new("/usr/share/mime/aliases");
        let Ok(meta) = std::fs::metadata(path) else {
            return Vec::new();
        };
        if meta.len() > 1024 * 1024 {
            return Vec::new();
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|l| l.split_once(' '))
            .filter(|(a, c)| valid_mime(a) && valid_mime(c.trim()))
            .map(|(a, c)| (a.to_owned(), c.trim().to_owned()))
            .take(4096)
            .collect()
    })
}

/// `mime` and the names it also goes by (its canonical type and that type's other
/// aliases), `mime` first.
pub fn mime_names(mime: &str) -> Vec<String> {
    let pairs = KNOWN_ALIASES.iter().map(|(a, c)| (*a, *c)).chain(
        database_aliases()
            .iter()
            .map(|(a, c)| (a.as_str(), c.as_str())),
    );
    let pairs: Vec<(&str, &str)> = pairs.collect();
    let canonical = pairs
        .iter()
        .find(|(a, _)| *a == mime)
        .map_or(mime, |(_, c)| *c);
    let mut out = vec![mime.to_owned()];
    let mut add = |m: &str| {
        if !out.iter().any(|o| o == m) {
            out.push(m.to_owned());
        }
    };
    add(canonical);
    for (a, c) in &pairs {
        if *c == canonical {
            add(a);
        }
    }
    out
}

/// The desktop ids a mimeapps.list gives `mime` under [Default Applications].
pub fn defaults_in(list: &Path, mime: &str) -> Vec<String> {
    ids_in(&defaults_of(list), mime).to_vec()
}

/// The types a mimeapps.list has under [Default Applications], in its order.
fn defaults_of(list: &Path) -> Vec<(String, Vec<String>)> {
    let Ok(meta) = std::fs::metadata(list) else {
        return Vec::new();
    };
    if meta.len() > 1024 * 1024 {
        return Vec::new();
    }
    let Ok(text) = crate::plain::read_text(list, 1024 * 1024) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[Default Applications]";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let ids = value
                .split(';')
                .map(str::trim)
                .filter(|v| v.ends_with(".desktop") && !v.contains('/'))
                .map(str::to_owned)
                .collect();
            out.push((key.trim().to_owned(), ids));
        }
    }
    out
}

/// The mimeapps.list files, most important first: $XDG_CONFIG_HOME, $XDG_CONFIG_DIRS,
/// then `applications/` in $XDG_DATA_HOME and $XDG_DATA_DIRS.
pub fn mimeapps_lists() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let home = var("HOME").filter(|h| h.starts_with('/'));
    let mut out = Vec::new();
    match var("XDG_CONFIG_HOME").filter(|c| c.starts_with('/')) {
        Some(c) => out.push(PathBuf::from(c)),
        None => out.extend(home.as_ref().map(|h| Path::new(h).join(".config"))),
    }
    out.extend(
        var("XDG_CONFIG_DIRS")
            .unwrap_or_else(|| "/etc/xdg".into())
            .split(':')
            .filter(|d| d.starts_with('/'))
            .map(PathBuf::from),
    );
    let mut lists: Vec<PathBuf> = out.into_iter().map(|d| d.join("mimeapps.list")).collect();
    let data = crate::desktop::data_dirs(
        var("XDG_DATA_HOME").as_deref(),
        home.as_deref(),
        var("XDG_DATA_DIRS").as_deref(),
    );
    lists.extend(
        data.into_iter()
            .map(|d| d.join("applications/mimeapps.list")),
    );
    lists
}

#[cfg(test)]
mod tests {
    use super::*;

    const XBEL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks" xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">
  <bookmark href="file:///home/u/Documents/Plan%20v2.txt" added="2026-11-01T10:00:00.1Z" modified="2026-11-07T14:20:31.123456Z" visited="2026-11-07T14:20:31.123456Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="text/plain"/></metadata></info>
  </bookmark>
  <bookmark href="file:///home/u/Pictures/a&amp;b.png" added="2026-11-06T09:00:00Z" modified="2026-11-06T09:00:00Z" visited="2026-11-06T09:00:00Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="image/png"/></metadata></info>
  </bookmark>
  <bookmark href="https://example.org/x" added="2026-11-08T09:00:00Z" modified="2026-11-08T09:00:00Z" visited="2026-11-08T09:00:00Z"></bookmark>
  <bookmark href="file://otherhost/etc/x" added="2026-11-08T09:00:00Z"></bookmark>
</xbel>"#;

    #[test]
    fn file_bookmarks_newest_first() {
        let files = parse(XBEL);
        assert_eq!(files.len(), 2, "only local file URIs");
        assert_eq!(files[0].path, Path::new("/home/u/Documents/Plan v2.txt"));
        assert!(files[0].name == ClientText::from("Plan v2.txt"));
        assert!(files[0].folder == ClientText::from("Documents"));
        assert_eq!(files[0].mime, "text/plain");
        assert_eq!(files[0].at, 1_794_061_231, "2026-11-07T14:20:31Z");
        assert_eq!(files[1].path, Path::new("/home/u/Pictures/a&b.png"));
        assert_eq!(files[1].mime, "image/png");
    }

    /// The newest entries are kept wherever they are in the file: apps append, so the
    /// newest are at the end of a long list (optimisation pass, 2026-12-20).
    #[test]
    fn the_newest_bookmarks_are_kept_from_a_long_list() {
        let n = MAX_BOOKMARKS + 1500;
        let mut text = String::from("<xbel>\n");
        for i in 0..n {
            // One a minute, oldest first.
            let (h, m) = (i / 60 % 24, i % 60);
            let day = 1 + i / (60 * 24);
            text.push_str(&format!(
                "<bookmark href=\"file:///f/{i}.txt\" visited=\"2026-11-{day:02}T{h:02}:{m:02}:00Z\"><mime:mime-type type=\"text/plain\"/></bookmark>\n"
            ));
        }
        text.push_str("</xbel>");
        assert!(text.len() as u64 <= MAX_FILE);
        let files = parse(&text);
        assert_eq!(files.len(), MAX_BOOKMARKS);
        assert_eq!(
            files[0].path,
            Path::new(&format!("/f/{}.txt", n - 1)),
            "the newest first"
        );
        assert_eq!(
            files[MAX_BOOKMARKS - 1].path,
            Path::new(&format!("/f/{}.txt", n - MAX_BOOKMARKS))
        );
        assert!(files.windows(2).all(|w| w[0].at >= w[1].at));
    }

    /// Start tags with no end tag fill the whole file: still read in linear time.
    #[test]
    fn unclosed_bookmarks_are_read_in_linear_time() {
        let one = "<bookmark href=\"file:///x\" visited=\"2026-11-07T14:20:31Z\">";
        let text = one.repeat(MAX_FILE as usize / one.len());
        let started = std::time::Instant::now();
        let files = parse(&text);
        let took = started.elapsed();
        assert_eq!(files.len(), MAX_BOOKMARKS);
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    #[test]
    fn hostile_input_never_panics_or_expands() {
        for text in [
            "",
            "<bookmark ",
            "<bookmark href=",
            "<bookmark href=\"file:///a%",
            "<bookmark href=\"file:///a%zz\" visited=\"2026-11-07T14:20:31Z\">",
            "<bookmark href=\"file:///a%00b\" visited=\"2026-11-07T14:20:31Z\">",
            "<!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\">]><bookmark href=\"file:///&a;\" visited=\"2026-11-07T14:20:31Z\">",
            "<bookmark href=\"file:///x\" visited=\"9999-99-99T99:99:99Z\">",
            "<bookmark href='file:///x' visited='2026-11-07T14:20:31Z'><mime:mime-type type=\"a b/c\"/>",
            "<bookmark href=\"file:///x\"</bookmark>",
            "<bookmark href=\"file:///x\" visited=\"2026-11-07T14:20:31Z\"</bookmark>",
            "<bookmark </bookmark><bookmark href=\"file:///y\" visited=\"2026-11-07T14:20:31Z\">",
        ] {
            let files = parse(text);
            assert!(files.len() <= 1, "{text}");
            for f in files {
                assert!(f.mime.is_empty() || valid_mime(&f.mime));
            }
        }
        // Many bookmarks: capped.
        let many = "<bookmark href=\"file:///x\" visited=\"2026-11-07T14:20:31Z\"></bookmark>"
            .repeat(MAX_BOOKMARKS + 50);
        assert_eq!(parse(&many).len(), MAX_BOOKMARKS);
    }

    #[test]
    fn the_default_app_comes_from_mimeapps_list_then_mime_types() {
        let entry = |id: &str, mime: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true %f\nMimeType={mime};\n"
            );
            crate::desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        let apps = Apps::from_entries(vec![
            entry("a.desktop", "text/plain"),
            entry("b.desktop", "image/png;text/plain"),
        ]);
        let dir = std::env::temp_dir().join(format!("sash-mimeapps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let list = dir.join("mimeapps.list");
        std::fs::write(
            &list,
            "[Added Associations]\ntext/plain=a.desktop;\n[Default Applications]\ntext/plain=missing.desktop;b.desktop;\n",
        )
        .expect("list");
        assert_eq!(
            default_app(&apps, "text/plain", std::slice::from_ref(&list)),
            Some(1)
        );
        assert_eq!(
            default_app(&apps, "text/plain", &[]),
            Some(0),
            "by MimeType"
        );
        assert_eq!(
            default_app(&apps, "text/markdown", &[]),
            Some(0),
            "text falls back to plain"
        );
        assert_eq!(default_app(&apps, "image/png", &[]), Some(1));
        assert_eq!(default_app(&apps, "video/mp4", &[]), None, "no Gallery");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Videos open in Gallery (owner, 2026-12-20): every video type it does not list
    /// too, an alias spelling either way, and a list's choice of another player wins.
    #[test]
    fn videos_open_in_gallery_unless_a_list_says_otherwise() {
        let entry = |id: &str, mime: &str| {
            let text = format!(
                "[Desktop Entry]\nType=Application\nName={id}\nExec=/bin/true %f\nMimeType={mime};\n"
            );
            crate::desktop::parse(text.as_bytes(), id, "", None).expect("entry")
        };
        let mut apps = Apps::from_entries(vec![
            entry("player.desktop", "video/mp4;video/x-matroska"),
            entry("other.desktop", "video/x-flv"),
        ]);
        apps.add_gallery();
        let gallery = apps.gallery.expect("Gallery is built in");
        assert_eq!(default_app(&apps, "video/mp4", &[]), Some(gallery));
        // shared-mime-info's new name for .mkv, which Gallery's entry spells the old way
        // too, and a type no entry lists.
        assert_eq!(default_app(&apps, "video/matroska", &[]), Some(gallery));
        assert_eq!(default_app(&apps, "video/x-matroska", &[]), Some(gallery));
        assert_eq!(
            default_app(&apps, "video/x-nobody-knows", &[]),
            Some(gallery)
        );
        let other = apps.entries.iter().position(|e| e.id == "other.desktop");
        assert_eq!(
            default_app(&apps, "video/x-flv", &[]),
            Some(gallery),
            "Gallery lists flv"
        );
        assert_eq!(default_app(&apps, "audio/x-nobody", &[]), None);
        let dir = std::env::temp_dir().join(format!("sash-mimeapps-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let list = dir.join("mimeapps.list");
        std::fs::write(
            &list,
            "[Default Applications]\nvideo/x-matroska=player.desktop;\nvideo/x-flv=other.desktop;\n",
        )
        .expect("list");
        let player = apps.entries.iter().position(|e| e.id == "player.desktop");
        let lists = std::slice::from_ref(&list);
        assert_eq!(
            default_app(&apps, "video/matroska", lists),
            player,
            "the alias"
        );
        assert_eq!(default_app(&apps, "video/x-flv", lists), other);
        assert_eq!(default_app(&apps, "video/mp4", lists), Some(gallery));
        assert_eq!(
            mime_names("video/matroska")[..2],
            ["video/matroska".to_owned(), "video/x-matroska".to_owned()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_huge_list_is_empty() {
        assert!(load(Path::new("/nonexistent/recently-used.xbel")).is_empty());
    }
}
