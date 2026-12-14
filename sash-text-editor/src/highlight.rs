// SPDX-License-Identifier: Apache-2.0

//! Sash's own small highlighters (CLAUDE.md "Text Editor": no crate): Markdown, TOML,
//! INI-like files (systemd units, .desktop files, .conf), JSON and shell scripts; the
//! rest is plain text. A line is highlighted from the state the line before left
//! (inside a fenced block, inside a multi-line string); those states are kept per line
//! and recomputed from the first changed line, only as far as is drawn.

use std::ops::Range;

use crate::buffer::Buffer;

/// The languages (the status bar names them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    Markdown,
    Toml,
    Ini,
    Json,
    Shell,
    #[default]
    Plain,
}

impl Lang {
    pub const fn name(self) -> &'static str {
        match self {
            Lang::Markdown => "Markdown",
            Lang::Toml => "TOML",
            Lang::Ini => "INI",
            Lang::Json => "JSON",
            Lang::Shell => "Shell",
            Lang::Plain => "Plain text",
        }
    }

    /// From a file's name, and its first line for scripts without an extension.
    pub fn detect(name: &str, first_line: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
        match ext {
            "md" | "markdown" | "mdown" | "mkd" => return Lang::Markdown,
            "toml" => return Lang::Toml,
            "json" | "jsonc" | "geojson" => return Lang::Json,
            "ini" | "conf" | "cfg" | "desktop" | "service" | "socket" | "timer" | "target"
            | "mount" | "path" | "slice" | "network" | "netdev" | "link" | "automount" | "swap"
            | "theme" | "editorconfig" | "gitconfig" => return Lang::Ini,
            "sh" | "bash" | "zsh" | "ksh" => return Lang::Shell,
            _ => {}
        }
        if matches!(
            lower.as_str(),
            ".bashrc" | ".profile" | ".bash_profile" | ".zshrc" | "pkgbuild"
        ) {
            return Lang::Shell;
        }
        if lower == "cargo.lock" {
            return Lang::Toml;
        }
        if let Some(rest) = first_line.strip_prefix("#!") {
            let rest = rest.trim();
            let prog = rest
                .split_whitespace()
                .last()
                .filter(|_| rest.starts_with("/usr/bin/env"))
                .or_else(|| rest.split_whitespace().next())
                .unwrap_or("");
            let prog = prog.rsplit('/').next().unwrap_or("");
            if matches!(prog, "sh" | "bash" | "dash" | "zsh" | "ksh") {
                return Lang::Shell;
            }
        }
        Lang::Plain
    }

    /// A fenced block's language name ("```toml").
    fn of_fence(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "toml" => Lang::Toml,
            "json" | "jsonc" => Lang::Json,
            "ini" | "conf" | "systemd" | "desktop" => Lang::Ini,
            "sh" | "bash" | "shell" | "zsh" | "console" => Lang::Shell,
            "md" | "markdown" => Lang::Markdown,
            _ => Lang::Plain,
        }
    }
}

/// What a piece of a line is (its colour and weight: docs/design.md, "TEXT EDITOR").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The accent: Markdown heading and list marks.
    Mark,
    /// The tertiary token: comments, quiet Markdown marks.
    Quiet,
    /// A Markdown heading's text: bold.
    Heading,
    /// Bold text between `**`.
    Bold,
    /// A link's text: the accent, underlined.
    Link,
    /// Inline code: amber on a light fill.
    Code,
    /// TOML and INI section headers: purple, bold.
    Table,
    /// Shell keywords: purple.
    Keyword,
    /// Keys and shell variables: blue.
    Key,
    /// Strings and a done task: green.
    Str,
    /// Numbers, booleans and an open task: amber.
    Num,
}

/// A highlighted piece of a line.
pub type Span = (Range<usize>, Kind);

/// A line's pieces, and whether it lies in a fenced code block (drawn on a fill).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub spans: Vec<Span>,
    pub block: bool,
}

/// What one line leaves to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Normal,
    /// Inside a Markdown fence of this language.
    Fence(Lang, FenceMark),
    /// Inside a TOML multi-line string (`"""` or `'''`).
    TomlString(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceMark {
    Backticks,
    Tildes,
}

/// A line is highlighted at most this many bytes in (a very long line stays plain
/// beyond it).
const MAX_HIGHLIGHT: usize = 4096;

/// The highlighter of one document.
#[derive(Clone, Debug, Default)]
pub struct Highlighter {
    pub lang: Lang,
    /// The state at the start of each line, known for the first `states.len()` lines.
    states: Vec<State>,
}

impl Highlighter {
    pub fn new(lang: Lang) -> Self {
        Self {
            lang,
            states: Vec::new(),
        }
    }

    /// Lines from `line` on changed.
    pub fn invalidate(&mut self, line: usize) {
        self.states.truncate(line + 1);
    }

    /// The pieces of line `i`.
    pub fn line(&mut self, buf: &Buffer, i: usize) -> Line {
        if self.lang == Lang::Plain {
            return Line::default();
        }
        if self.states.is_empty() {
            self.states.push(State::Normal);
        }
        while self.states.len() <= i {
            let n = self.states.len() - 1;
            let (_, next) = self.run(buf.line(n), self.states[n]);
            self.states.push(next);
        }
        self.run(buf.line(i), self.states[i]).0
    }

    fn run(&self, text: &str, state: State) -> (Line, State) {
        let mut cut = text.len().min(MAX_HIGHLIGHT);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let text = &text[..cut];
        match self.lang {
            Lang::Markdown => markdown(text, state),
            lang => code(lang, text, state, 0),
        }
    }
}

/// One line of a code language (also inside a Markdown fence, offset by `base`).
fn code(lang: Lang, text: &str, state: State, base: usize) -> (Line, State) {
    let mut spans = Vec::new();
    let next = match lang {
        Lang::Toml | Lang::Ini => key_value(lang, text, state, &mut spans),
        Lang::Json => {
            json(text, &mut spans);
            State::Normal
        }
        Lang::Shell => {
            shell(text, &mut spans);
            State::Normal
        }
        Lang::Markdown | Lang::Plain => State::Normal,
    };
    if base > 0 {
        for (r, _) in &mut spans {
            *r = r.start + base..r.end + base;
        }
    }
    (
        Line {
            spans,
            block: false,
        },
        next,
    )
}

fn markdown(text: &str, state: State) -> (Line, State) {
    let trimmed = text.trim_start();
    let lead = text.len() - trimmed.len();
    let fence = if trimmed.starts_with("```") {
        Some(FenceMark::Backticks)
    } else if trimmed.starts_with("~~~") {
        Some(FenceMark::Tildes)
    } else {
        None
    };
    if let State::Fence(lang, mark) = state {
        if fence == Some(mark) && trimmed.trim_end().chars().all(|c| c == '`' || c == '~') {
            let line = Line {
                spans: vec![(lead..text.len(), Kind::Quiet)],
                block: true,
            };
            return (line, State::Normal);
        }
        let (mut line, _) = code(lang, text, State::Normal, 0);
        line.block = true;
        return (line, state);
    }
    if let Some(mark) = fence {
        let name = trimmed.trim_start_matches(['`', '~']);
        let line = Line {
            spans: vec![(lead..text.len(), Kind::Quiet)],
            block: true,
        };
        return (line, State::Fence(Lang::of_fence(name), mark));
    }
    let mut spans = Vec::new();
    // A heading: up to six #, a space, the text in bold.
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ')
        || hashes == trimmed.len() && (1..=6).contains(&hashes)
    {
        spans.push((lead..lead + hashes, Kind::Mark));
        if lead + hashes < text.len() {
            spans.push((lead + hashes..text.len(), Kind::Heading));
        }
        return (
            Line {
                spans,
                block: false,
            },
            State::Normal,
        );
    }
    let mut at = lead;
    // A quote mark.
    if trimmed.starts_with('>') {
        spans.push((at..at + 1, Kind::Quiet));
        at += 1;
    }
    // A list mark ("-", "*", "+", "1." or "1)") and a task box.
    let rest = &text[at..];
    let rest_trim = rest.trim_start();
    let at2 = at + rest.len() - rest_trim.len();
    let digits = rest_trim.bytes().take_while(u8::is_ascii_digit).count();
    let mark_len = if rest_trim.starts_with("- ")
        || rest_trim.starts_with("* ")
        || rest_trim.starts_with("+ ")
    {
        1
    } else if digits > 0
        && digits < 10
        && matches!(rest_trim.as_bytes().get(digits), Some(b'.' | b')'))
        && rest_trim.as_bytes().get(digits + 1) == Some(&b' ')
    {
        digits + 1
    } else {
        0
    };
    if mark_len > 0 {
        spans.push((at2..at2 + mark_len, Kind::Mark));
        at = at2 + mark_len + 1;
        let after = &text[at.min(text.len())..];
        if after.starts_with("[ ]") {
            spans.push((at..at + 3, Kind::Num));
            at += 3;
        } else if after.starts_with("[x]") || after.starts_with("[X]") {
            spans.push((at..at + 3, Kind::Str));
            at += 3;
        }
    }
    inline(text, at.min(text.len()), &mut spans);
    (
        Line {
            spans,
            block: false,
        },
        State::Normal,
    )
}

/// Inline code, bold and links from byte `from`.
fn inline(text: &str, from: usize, spans: &mut Vec<Span>) {
    let b = text.as_bytes();
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'`' => {
                let ticks = b[i..].iter().take_while(|c| **c == b'`').count();
                let close = "`".repeat(ticks);
                if let Some(end) = text[i + ticks..].find(&close) {
                    let end = i + ticks + end + ticks;
                    spans.push((i..end, Kind::Code));
                    i = end;
                    continue;
                }
                i += ticks;
            }
            b'*' | b'_' if b.get(i + 1) == Some(&b[i]) => {
                let pair = &text[i..i + 2];
                if let Some(end) = text[i + 2..].find(pair).filter(|e| *e > 0) {
                    let inner = i + 2..i + 2 + end;
                    spans.push((i..i + 2, Kind::Quiet));
                    spans.push((inner.clone(), Kind::Bold));
                    spans.push((inner.end..inner.end + 2, Kind::Quiet));
                    i = inner.end + 2;
                    continue;
                }
                i += 2;
            }
            b'[' => {
                if let Some(close) = text[i + 1..].find("](") {
                    let text_end = i + 1 + close;
                    if let Some(paren) = text[text_end + 2..].find(')') {
                        let end = text_end + 2 + paren + 1;
                        spans.push((i..i + 1, Kind::Quiet));
                        spans.push((i + 1..text_end, Kind::Link));
                        spans.push((text_end..end, Kind::Quiet));
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// TOML and INI: comments, [headers], key = value.
fn key_value(lang: Lang, text: &str, state: State, spans: &mut Vec<Span>) -> State {
    let mut from = 0;
    if let State::TomlString(q) = state {
        let close = if q == b'"' { "\"\"\"" } else { "'''" };
        match text.find(close) {
            Some(e) => {
                spans.push((0..e + 3, Kind::Str));
                from = e + 3;
            }
            None => {
                spans.push((0..text.len(), Kind::Str));
                return state;
            }
        }
    }
    let rest = &text[from..];
    let trimmed = rest.trim_start();
    let lead = from + rest.len() - trimmed.len();
    if from == 0 {
        if trimmed.starts_with('#') || (lang == Lang::Ini && trimmed.starts_with(';')) {
            spans.push((lead..text.len(), Kind::Quiet));
            return State::Normal;
        }
        if trimmed.starts_with('[') {
            let end = trimmed.find(']').map_or(text.len(), |e| lead + e + 1);
            let end = if trimmed.starts_with("[[") {
                trimmed.find("]]").map_or(end, |e| lead + e + 2)
            } else {
                end
            };
            spans.push((lead..end, Kind::Table));
            comment_after(lang, text, end, spans);
            return State::Normal;
        }
        let sep = if lang == Lang::Ini {
            text.find('=')
        } else {
            key_end(text)
        };
        if let Some(eq) = sep {
            let key = text[..eq].trim_end();
            if !key.trim().is_empty() {
                spans.push((lead..key.len().max(lead), Kind::Key));
            }
            return value(lang, text, eq + 1, spans);
        }
        return State::Normal;
    }
    value(lang, text, from, spans)
}

/// Where a TOML key ends: the first `=` outside quotes.
fn key_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '=') => return Some(i),
            (None, '#') => return None,
            _ => {}
        }
    }
    None
}

/// A value: strings, numbers, booleans, and a comment after it (TOML).
fn value(lang: Lang, text: &str, from: usize, spans: &mut Vec<Span>) -> State {
    let b = text.as_bytes();
    let mut i = from;
    if lang == Lang::Ini {
        // INI values are text: numbers and booleans alone are coloured.
        let v = text[from..].trim();
        if !v.is_empty() {
            let start = from + text[from..].find(v).unwrap_or(0);
            if is_number(v) || matches!(v, "true" | "false" | "yes" | "no" | "on" | "off") {
                spans.push((start..start + v.len(), Kind::Num));
            } else if (v.starts_with('"') && v.ends_with('"') && v.len() > 1)
                || (v.starts_with('\'') && v.ends_with('\'') && v.len() > 1)
            {
                spans.push((start..start + v.len(), Kind::Str));
            }
        }
        return State::Normal;
    }
    while i < b.len() {
        match b[i] {
            b'#' => {
                spans.push((i..b.len(), Kind::Quiet));
                return State::Normal;
            }
            q @ (b'"' | b'\'') => {
                let triple = [q; 3];
                if b[i..].starts_with(&triple) {
                    match text[i + 3..].find(std::str::from_utf8(&triple).unwrap_or("\"\"\"")) {
                        Some(e) => {
                            let end = i + 3 + e + 3;
                            spans.push((i..end, Kind::Str));
                            i = end;
                        }
                        None => {
                            spans.push((i..b.len(), Kind::Str));
                            return State::TomlString(q);
                        }
                    }
                    continue;
                }
                let end = string_end(b, i);
                spans.push((i..end, Kind::Str));
                i = end;
            }
            c if c.is_ascii_alphanumeric() || c == b'-' || c == b'+' => {
                let end = i + b[i..]
                    .iter()
                    .take_while(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.' | b'_' | b':')
                    })
                    .count();
                let word = &text[i..end];
                if is_number(word)
                    || matches!(word, "true" | "false" | "inf" | "nan")
                    || is_date(word)
                {
                    spans.push((i..end, Kind::Num));
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    State::Normal
}

fn comment_after(lang: Lang, text: &str, from: usize, spans: &mut Vec<Span>) {
    if lang == Lang::Toml
        && let Some(c) = text[from..].find('#')
    {
        spans.push((from + c..text.len(), Kind::Quiet));
    }
}

/// The end of a string starting with its quote at `i` (past the closing quote, or the
/// line's end); a backslash escapes in double quotes.
fn string_end(b: &[u8], i: usize) -> usize {
    let q = b[i];
    let mut j = i + 1;
    while j < b.len() {
        if b[j] == b'\\' && q == b'"' {
            j += 2;
            continue;
        }
        if b[j] == q {
            return j + 1;
        }
        j += 1;
    }
    b.len()
}

fn is_number(w: &str) -> bool {
    let w = w.strip_prefix(['-', '+']).unwrap_or(w);
    let w = w.replace('_', "");
    !w.is_empty()
        && (w.parse::<f64>().is_ok()
            || (w.starts_with("0x") && u64::from_str_radix(&w[2..], 16).is_ok())
            || (w.starts_with("0o") && u64::from_str_radix(&w[2..], 8).is_ok())
            || (w.starts_with("0b") && u64::from_str_radix(&w[2..], 2).is_ok()))
        && w.bytes()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == b'.')
}

/// A TOML date or time (1979-05-27, 07:32:00).
fn is_date(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() >= 8
        && b[0].is_ascii_digit()
        && (b.get(4) == Some(&b'-') || b.get(2) == Some(&b':'))
        && w.bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'-' | b':' | b'.' | b'T' | b'Z' | b'+'))
}

fn json(text: &str, spans: &mut Vec<Span>) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let end = string_end(b, i);
                let after = text[end..].trim_start();
                let kind = if after.starts_with(':') {
                    Kind::Key
                } else {
                    Kind::Str
                };
                spans.push((i..end, kind));
                i = end;
            }
            c if c == b'-' || c.is_ascii_alphanumeric() => {
                let end = i + b[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.'))
                    .count();
                let word = &text[i..end];
                if is_number(word) || matches!(word, "true" | "false" | "null") {
                    spans.push((i..end, Kind::Num));
                }
                i = end.max(i + 1);
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                spans.push((i..b.len(), Kind::Quiet));
                return;
            }
            _ => i += 1,
        }
    }
}

const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "function", "return", "local", "export", "readonly", "select", "time",
];

fn shell(text: &str, spans: &mut Vec<Span>) {
    let b = text.as_bytes();
    let mut i = 0;
    let mut word_start = true;
    while i < b.len() {
        let c = b[i];
        match c {
            b'#' if word_start => {
                spans.push((i..b.len(), Kind::Quiet));
                return;
            }
            b'"' | b'\'' => {
                let end = string_end(b, i);
                spans.push((i..end, Kind::Str));
                // Variables inside double quotes stay in the string's colour.
                i = end;
                word_start = false;
            }
            b'$' => {
                let end = if b.get(i + 1) == Some(&b'{') {
                    text[i..].find('}').map_or(b.len(), |e| i + e + 1)
                } else {
                    i + 1
                        + b[i + 1..]
                            .iter()
                            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                            .count()
                            .max(usize::from(
                                b.get(i + 1).is_some_and(|c| b"@*#?$!0-".contains(c)),
                            ))
                };
                if end > i + 1 {
                    spans.push((i..end, Kind::Key));
                }
                i = end.max(i + 1);
                word_start = false;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let end = i + b[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                    .count();
                let word = &text[i..end];
                let boundary = b
                    .get(end)
                    .is_none_or(|c| !matches!(c, b'=' | b'/' | b'-' | b'.'));
                if word_start && boundary && SHELL_KEYWORDS.contains(&word) {
                    spans.push((i..end, Kind::Keyword));
                }
                i = end;
                word_start = false;
            }
            c => {
                word_start = c.is_ascii_whitespace()
                    || matches!(c, b';' | b'|' | b'&' | b'(' | b')' | b'{' | b'}');
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: Lang, text: &str) -> Vec<(String, Kind)> {
        let buf = Buffer::from_text(text);
        let mut h = Highlighter::new(lang);
        let mut out = Vec::new();
        for i in 0..buf.line_count() {
            for (r, k) in h.line(&buf, i).spans {
                out.push((buf.line(i)[r].to_owned(), k));
            }
        }
        out
    }

    fn has(v: &[(String, Kind)], text: &str, kind: Kind) -> bool {
        v.iter().any(|(t, k)| t == text && *k == kind)
    }

    #[test]
    fn languages_from_names() {
        assert_eq!(Lang::detect("notes.md", ""), Lang::Markdown);
        assert_eq!(Lang::detect("Cargo.toml", ""), Lang::Toml);
        assert_eq!(Lang::detect("sshd.service", ""), Lang::Ini);
        assert_eq!(Lang::detect("x.json", ""), Lang::Json);
        assert_eq!(Lang::detect("run", "#!/usr/bin/env bash"), Lang::Shell);
        assert_eq!(Lang::detect("run", "#!/bin/sh -e"), Lang::Shell);
        assert_eq!(Lang::detect("run", "#!/usr/bin/python3"), Lang::Plain);
        assert_eq!(Lang::detect("README", ""), Lang::Plain);
    }

    #[test]
    fn markdown_marks_bold_code_links_tasks_and_fences() {
        let v = kinds(
            Lang::Markdown,
            "# Title\n- [x] done\n- [ ] open **now** with `code`\n1. see [the docs](https://x)\n```toml\nkey = \"v\"\n```\nafter",
        );
        assert!(has(&v, "#", Kind::Mark));
        assert!(has(&v, " Title", Kind::Heading));
        assert!(has(&v, "-", Kind::Mark));
        assert!(has(&v, "[x]", Kind::Str));
        assert!(has(&v, "[ ]", Kind::Num));
        assert!(has(&v, "now", Kind::Bold));
        assert!(has(&v, "**", Kind::Quiet));
        assert!(has(&v, "`code`", Kind::Code));
        assert!(has(&v, "1.", Kind::Mark));
        assert!(has(&v, "the docs", Kind::Link));
        assert!(has(&v, "](https://x)", Kind::Quiet));
        assert!(has(&v, "```toml", Kind::Quiet));
        assert!(has(&v, "key", Kind::Key));
        assert!(has(&v, "\"v\"", Kind::Str));
        let buf = Buffer::from_text("```\ncode\n```\nafter");
        let mut h = Highlighter::new(Lang::Markdown);
        let blocks: Vec<bool> = (0..4).map(|i| h.line(&buf, i).block).collect();
        assert_eq!(blocks, [true, true, true, false]);
    }

    #[test]
    fn toml_and_ini() {
        let v = kinds(
            Lang::Toml,
            "# c\n[package]\nname = \"sash\" # why\nn = 1_000\nok = true\nwhen = 1979-05-27\ns = \"\"\"\nmore\n\"\"\"\nx = 2",
        );
        assert!(has(&v, "# c", Kind::Quiet));
        assert!(has(&v, "[package]", Kind::Table));
        assert!(has(&v, "name", Kind::Key));
        assert!(has(&v, "\"sash\"", Kind::Str));
        assert!(has(&v, "# why", Kind::Quiet));
        assert!(has(&v, "1_000", Kind::Num));
        assert!(has(&v, "true", Kind::Num));
        assert!(has(&v, "1979-05-27", Kind::Num));
        assert!(has(&v, "more", Kind::Str));
        assert!(has(&v, "2", Kind::Num), "after the multi-line string");
        let v = kinds(
            Lang::Ini,
            "; c\n[Unit]\nDescription=A thing # not a comment\nRestart=on\n",
        );
        assert!(has(&v, "; c", Kind::Quiet));
        assert!(has(&v, "[Unit]", Kind::Table));
        assert!(has(&v, "Description", Kind::Key));
        assert!(has(&v, "on", Kind::Num));
        assert!(!v.iter().any(|(t, _)| t.contains("not a comment")));
    }

    #[test]
    fn json_and_shell() {
        let v = kinds(Lang::Json, "{\"a\": \"b\", \"n\": -1.5e3, \"t\": null}");
        assert!(has(&v, "\"a\"", Kind::Key));
        assert!(has(&v, "\"b\"", Kind::Str));
        assert!(has(&v, "-1.5e3", Kind::Num));
        assert!(has(&v, "null", Kind::Num));
        let v = kinds(
            Lang::Shell,
            "# c\nif [ -n \"$X\" ]; then echo $HOME ${A:-b} 'q' # end\nfi\nfile=done.txt",
        );
        assert!(has(&v, "# c", Kind::Quiet));
        assert!(has(&v, "if", Kind::Keyword));
        assert!(has(&v, "then", Kind::Keyword));
        assert!(has(&v, "\"$X\"", Kind::Str));
        assert!(has(&v, "$HOME", Kind::Key));
        assert!(has(&v, "${A:-b}", Kind::Key));
        assert!(has(&v, "'q'", Kind::Str));
        assert!(has(&v, "# end", Kind::Quiet));
        assert!(has(&v, "fi", Kind::Keyword));
        assert!(!has(&v, "done", Kind::Keyword), "part of a word");
    }

    /// Any text in any language: spans stay inside the line, on character boundaries,
    /// in order, never overlapping; a long line is highlighted only so far.
    #[test]
    fn spans_are_always_valid() {
        use proptest::prelude::*;
        let langs = [
            Lang::Markdown,
            Lang::Toml,
            Lang::Ini,
            Lang::Json,
            Lang::Shell,
        ];
        proptest!(ProptestConfig::with_cases(512), |(text in "[\\PC\n\"'`#*_\\[\\]()=$:{}-]{0,120}", l in 0..5usize)| {
            let buf = Buffer::from_text(&text);
            let mut h = Highlighter::new(langs[l]);
            for i in 0..buf.line_count() {
                let line = buf.line(i);
                let mut last = 0;
                for (r, _) in h.line(&buf, i).spans {
                    prop_assert!(r.start <= r.end && r.end <= line.len());
                    prop_assert!(line.is_char_boundary(r.start) && line.is_char_boundary(r.end));
                    prop_assert!(r.start >= last, "{:?}", r);
                    last = r.end;
                }
            }
        });
        let long = format!("key = \"{}\"", "x".repeat(100_000));
        let buf = Buffer::from_text(&long);
        let mut h = Highlighter::new(Lang::Toml);
        let line = h.line(&buf, 0);
        assert!(line.spans.iter().all(|(r, _)| r.end <= MAX_HIGHLIGHT));
    }
}
