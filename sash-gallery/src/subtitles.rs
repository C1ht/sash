// SPDX-License-Identifier: Apache-2.0

//! Subtitles (owner, 2026-12-20): cues from files next to a video (SubRip `.srt`,
//! WebVTT `.vtt`, and SubStation `.ass` and `.ssa` as plain text) and from the video's
//! own subtitle streams, and which cues show at a moment. Gallery draws them itself
//! (sash-text over the frame), so nothing here knows about GStreamer.
//!
//! Sidecar files are local files only, never fetched: those in the video's folder whose
//! names start with the video's stem ("clip.srt", "clip.en.srt"). They are read with
//! caps (`MAX_FILE` bytes, `MAX_CUES` cues, `MAX_CUE` bytes a cue, `MAX_LINES` lines a
//! cue), decoded as UTF-8, UTF-16 with a byte order mark, else Latin-1, and parsed by
//! hand; a hostile file gives fewer cues, never a panic. Styling and positions are left
//! out: the text shows plain. Cue text is the user's data (client text): never logged.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

/// A subtitle file is read up to this size; a larger one is not used (PROPOSAL).
pub const MAX_FILE: u64 = 4 * 1024 * 1024;
/// Cues kept from one file at most (the rest are left out).
pub const MAX_CUES: usize = 20_000;
/// A cue's text at most, in bytes (cut at a character boundary).
pub const MAX_CUE: usize = 1024;
/// Lines of a cue shown at most.
pub const MAX_LINES: usize = 4;
/// Subtitle files next to a video used at most.
pub const MAX_SIDECARS: usize = 16;
/// Entries of the video's folder looked at for subtitle files at most.
const MAX_LISTED: usize = 4096;
/// Cues of a stream kept while it plays (the newest; older ones are behind).
pub const MAX_LIVE: usize = 256;
/// Cues shown at once at most (overlapping ones).
pub const MAX_SHOWN: usize = 3;

/// One timed piece of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// The formats read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Srt,
    Vtt,
    Ass,
}

impl Format {
    pub fn of(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "srt" => Some(Format::Srt),
            "vtt" => Some(Format::Vtt),
            "ass" | "ssa" => Some(Format::Ass),
            _ => None,
        }
    }

    /// "SRT", "WebVTT", "SubStation" (the picker's detail).
    pub fn describe(self) -> &'static str {
        match self {
            Format::Srt => "SRT",
            Format::Vtt => "WebVTT",
            Format::Ass => "SubStation",
        }
    }
}

/// A subtitle file next to a video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sidecar {
    pub path: PathBuf,
    pub format: Format,
    /// What its name adds to the video's stem ("en", "English", "forced"), if anything.
    pub tag: Option<String>,
}

/// The subtitle files next to `video`, by name.
pub fn sidecars(video: &Path) -> Vec<Sidecar> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.take(MAX_LISTED).flatten() {
        let path = entry.path();
        let Some(format) = Format::of(&path) else {
            continue;
        };
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let tag = if name == stem {
            None
        } else if let Some(rest) = name.strip_prefix(stem).and_then(|r| r.strip_prefix('.')) {
            Some(rest.to_owned())
        } else {
            continue;
        };
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        found.push(Sidecar { path, format, tag });
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.truncate(MAX_SIDECARS);
    found
}

/// Reads and parses a subtitle file (a regular file of at most `MAX_FILE` bytes); None
/// when it cannot be read or is too large.
pub fn load(path: &Path) -> Option<Vec<Cue>> {
    let format = Format::of(path)?;
    let file = crate::picture::open_regular(path)?;
    if file.metadata().ok()?.len() > MAX_FILE {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    Some(parse(format, &decode(&bytes)))
}

/// Text from a file's bytes: UTF-8 (a byte order mark dropped), UTF-16 with its byte
/// order mark, else Latin-1 (every byte a character).
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let utf16 = |rest: &[u8], big: bool| {
        let units = rest.as_chunks::<2>().0.iter().map(|&c| {
            if big {
                u16::from_be_bytes(c)
            } else {
                u16::from_le_bytes(c)
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, true);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Parses `text` as `format`; cues sorted by start, at most `MAX_CUES`.
pub fn parse(format: Format, text: &str) -> Vec<Cue> {
    let mut cues = match format {
        Format::Srt | Format::Vtt => parse_blocks(text, format == Format::Vtt),
        Format::Ass => parse_ass(text),
    };
    cues.sort_by_key(|c| (c.start, c.end));
    cues
}

/// "01:02:03,456", "02:03.456", "1:02:03.45" (hours optional, a comma or a dot, any
/// number of fraction digits, read to milliseconds).
pub fn time(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (clock, fraction) = match text.find([',', '.']) {
        Some(i) => (&text[..i], &text[i + 1..]),
        None => (text, ""),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let number = |s: &str, max: u64| -> Option<u64> {
        if s.is_empty() || s.len() > 6 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u64>().ok().filter(|v| *v <= max)
    };
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (number(h, 999)?, number(m, 59)?, number(s, 59)?),
        [m, s] => (0, number(m, 59)?, number(s, 59)?),
        _ => return None,
    };
    if !fraction.bytes().all(|b| b.is_ascii_digit()) || fraction.len() > 9 {
        return None;
    }
    let mut ms = 0u64;
    for (i, b) in fraction.bytes().take(3).enumerate() {
        ms += u64::from(b - b'0') * [100, 10, 1][i];
    }
    Some(Duration::from_millis(((h * 60 + m) * 60 + s) * 1000 + ms))
}

/// Cuts a cue's text to `MAX_LINES` lines and `MAX_CUE` bytes; blank lines and control
/// characters are left out.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    for line in text
        .lines()
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|l| !l.is_empty())
        .take(MAX_LINES)
    {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    if out.len() > MAX_CUE {
        let mut cut = MAX_CUE;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}

/// Takes out `<...>` tags (SubRip's and WebVTT's styling, voices, timestamps) and `{...}`
/// blocks (SubStation overrides some SubRip files carry), and reads the entities.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                // A tag ends at '>'; a lone '<' (no '>' on the line) stays.
                let rest: String = chars.clone().take(256).take_while(|&c| c != '\n').collect();
                if let Some(end) = rest.find('>') {
                    for _ in 0..rest[..=end].chars().count() {
                        chars.next();
                    }
                } else {
                    out.push('<');
                }
            }
            '{' => {
                let rest: String = chars.clone().take(256).take_while(|&c| c != '\n').collect();
                if let Some(end) = rest.find('}') {
                    for _ in 0..rest[..=end].chars().count() {
                        chars.next();
                    }
                } else {
                    out.push('{');
                }
            }
            '&' => {
                let rest: String = chars.clone().take(8).collect();
                let known = [
                    ("amp;", "&"),
                    ("lt;", "<"),
                    ("gt;", ">"),
                    ("quot;", "\""),
                    ("apos;", "'"),
                    ("nbsp;", "\u{a0}"),
                    ("lrm;", ""),
                    ("rlm;", ""),
                ];
                match known.iter().find(|(name, _)| rest.starts_with(name)) {
                    Some((name, value)) => {
                        for _ in 0..name.len() {
                            chars.next();
                        }
                        out.push_str(value);
                    }
                    None => out.push('&'),
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// SubRip and WebVTT: blocks apart by blank lines, each with a timing line
/// ("start --> end", WebVTT settings after it) and the text under it.
fn parse_blocks(text: &str, vtt: bool) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if cues.len() >= MAX_CUES {
            break;
        }
        let Some((from, rest)) = line.split_once("-->") else {
            // WebVTT's NOTE, STYLE and REGION blocks and the header: skipped to the
            // next blank line.
            if vtt
                && (line.starts_with("NOTE")
                    || line.starts_with("STYLE")
                    || line.starts_with("REGION"))
            {
                while lines.next().is_some_and(|l| !l.trim().is_empty()) {}
            }
            continue;
        };
        let to = rest.split_whitespace().next().unwrap_or("");
        let mut body = String::new();
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() || next.contains("-->") {
                break;
            }
            if body.len() <= 4 * MAX_CUE {
                body.push_str(next);
                body.push('\n');
            }
            lines.next();
        }
        let (Some(start), Some(end)) = (time(from), time(to)) else {
            continue;
        };
        if end <= start {
            continue;
        }
        let text = tidy(&plain(&body));
        if !text.is_empty() {
            cues.push(Cue { start, end, text });
        }
    }
    cues
}

/// SubStation (ASS and SSA): the `[Events]` section's `Dialogue:` lines, their fields
/// named by its `Format:` line; the override blocks are taken out, `\N` breaks a line,
/// and drawings (`\p1` and up) are left out.
fn parse_ass(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut fields: Vec<String> = Vec::new();
    for line in text.lines() {
        if cues.len() >= MAX_CUES {
            break;
        }
        let line = line.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Format:") {
            fields = rest
                .split(',')
                .take(32)
                .map(|f| f.trim().to_ascii_lowercase())
                .collect();
            continue;
        }
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        if fields.is_empty() {
            continue;
        }
        let values: Vec<&str> = rest.splitn(fields.len(), ',').collect();
        if values.len() != fields.len() {
            continue;
        }
        let get = |name: &str| {
            fields
                .iter()
                .position(|f| f == name)
                .and_then(|i| values.get(i))
                .copied()
        };
        let (Some(start), Some(end), Some(body)) = (
            get("start").and_then(time),
            get("end").and_then(time),
            get("text"),
        ) else {
            continue;
        };
        let body = cut(body, 4 * MAX_CUE);
        if end <= start || is_drawing(body) {
            continue;
        }
        let body = body
            .replace("\\N", "\n")
            .replace("\\n", "\n")
            .replace("\\h", " ");
        let text = tidy(&plain(&body));
        if !text.is_empty() {
            cues.push(Cue { start, end, text });
        }
    }
    cues
}

/// `text` cut to at most `max` bytes at a character boundary.
fn cut(text: &str, max: usize) -> &str {
    let mut at = text.len().min(max);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}

/// Whether a SubStation line draws a shape (`{\p1}` and up) instead of text.
fn is_drawing(body: &str) -> bool {
    let mut rest = body;
    while let Some(i) = rest.find("\\p") {
        let after = &rest[i + 2..];
        if after.starts_with(|c: char| c.is_ascii_digit() && c != '0') {
            return true;
        }
        rest = after;
    }
    false
}

/// The cues showing at `at` in `cues` (sorted by start), oldest first, at most
/// `MAX_SHOWN`.
pub fn active(cues: &[Cue], at: Duration) -> Vec<&Cue> {
    let started = cues.partition_point(|c| c.start <= at);
    let mut out: Vec<&Cue> = cues[..started]
        .iter()
        .rev()
        .take(64)
        .filter(|c| c.end > at)
        .take(MAX_SHOWN)
        .collect();
    out.reverse();
    out
}

/// The text shown at `at`: the active cues' lines, at most `MAX_LINES`.
pub fn shown(cues: &[Cue], at: Duration) -> Option<String> {
    let text: Vec<&str> = active(cues, at)
        .iter()
        .flat_map(|c| c.text.lines())
        .collect();
    if text.is_empty() {
        return None;
    }
    let skip = text.len().saturating_sub(MAX_LINES);
    Some(text[skip..].join("\n"))
}

/// A cue from a video's own stream (text as GStreamer gives it: plain UTF-8 or Pango
/// markup, read the same way as a file's).
pub fn stream_cue(start: Duration, length: Option<Duration>, bytes: &[u8]) -> Option<Cue> {
    let raw = String::from_utf8_lossy(&bytes[..bytes.len().min(4 * MAX_CUE)]);
    let text = tidy(&plain(&raw.replace("\\N", "\n")));
    if text.is_empty() {
        return None;
    }
    // A cue with no length shows for a few seconds (PROPOSAL).
    let end = start
        + length
            .filter(|l| !l.is_zero())
            .unwrap_or(Duration::from_secs(4));
    Some(Cue { start, end, text })
}

/// Keeps a stream's cues sorted and at most `MAX_LIVE` (the oldest go).
pub fn keep(cues: &mut Vec<Cue>, cue: Cue) {
    if cues.contains(&cue) {
        return;
    }
    let at = cues.partition_point(|c| (c.start, c.end) <= (cue.start, cue.end));
    cues.insert(at, cue);
    if cues.len() > MAX_LIVE {
        cues.remove(0);
    }
}

/// An English name for an ISO 639 language code ("en", "eng", "da", "dan"); else the
/// code as given, upper case. None for none, "und" or "mis" (PROPOSAL: a short table).
pub fn language_name(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_lowercase();
    if code.is_empty() || matches!(code.as_str(), "und" | "mis" | "zxx" | "mul") {
        return None;
    }
    let base = code.split(['-', '_']).next().unwrap_or("");
    const NAMES: &[(&str, &str, &str)] = &[
        ("ar", "ara", "Arabic"),
        ("cs", "ces", "Czech"),
        ("da", "dan", "Danish"),
        ("de", "deu", "German"),
        ("el", "ell", "Greek"),
        ("en", "eng", "English"),
        ("es", "spa", "Spanish"),
        ("fi", "fin", "Finnish"),
        ("fr", "fra", "French"),
        ("he", "heb", "Hebrew"),
        ("hi", "hin", "Hindi"),
        ("hu", "hun", "Hungarian"),
        ("is", "isl", "Icelandic"),
        ("it", "ita", "Italian"),
        ("ja", "jpn", "Japanese"),
        ("ko", "kor", "Korean"),
        ("nb", "nob", "Norwegian"),
        ("nl", "nld", "Dutch"),
        ("no", "nor", "Norwegian"),
        ("pl", "pol", "Polish"),
        ("pt", "por", "Portuguese"),
        ("ru", "rus", "Russian"),
        ("sv", "swe", "Swedish"),
        ("th", "tha", "Thai"),
        ("tr", "tur", "Turkish"),
        ("uk", "ukr", "Ukrainian"),
        ("zh", "zho", "Chinese"),
    ];
    let alias = match base {
        "ger" => "deu",
        "fre" => "fra",
        "dut" => "nld",
        "chi" => "zho",
        "cze" => "ces",
        "gre" => "ell",
        "ice" => "isl",
        b => b,
    };
    NAMES
        .iter()
        .find(|(two, three, _)| *two == alias || *three == alias)
        .map(|(_, _, name)| (*name).to_owned())
        .or_else(|| {
            (base.len() <= 8 && base.bytes().all(|b| b.is_ascii_alphabetic()))
                .then(|| base.to_ascii_uppercase())
        })
}

#[cfg(test)]
mod tests;
