// SPDX-License-Identifier: Apache-2.0

//! Between what programs print and the engine: the engine (alacritty_terminal 0.26.0) has
//! places where hostile output takes memory without end or panics, and codes the Terminal
//! does not want. `Codes` holds back what is longer than anything honest; `Guarded` hands
//! every other request on to the engine and caps the ones that need it.

use std::collections::VecDeque;

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::Column,
    term::{TermMode, cell::Flags},
    vte::ansi::{
        Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
        KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, PrivateMode, Rgb,
        ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode, cursor_icon::CursorIcon,
    },
};
use unicode_width::UnicodeWidthChar;

/// An operating system command (a title, a colour, what to copy) longer than this is
/// dropped whole (PROPOSAL); the parser itself has no limit.
pub const LONGEST: usize = 64 * 1024;
/// A title is cut to this many bytes, as every other program's title in Sash.
pub const TITLE: usize = sash_text::MAX_TEXT_BYTES;
/// Titles and keyboard modes a program may put aside (PROPOSAL).
pub const PUT_ASIDE: usize = 16;
/// Accents on one character (PROPOSAL); the engine has no limit.
pub const ACCENTS: usize = 9;

/// A link's address longer than this is dropped, and the oldest addresses when all of them
/// take more than `LINKS` (PROPOSAL): their text stays, it leads nowhere then.
pub const LINK: usize = crate::link::LONGEST;
pub const LINKS: usize = 4 * 1024 * 1024;

const ESC: u8 = 0x1B;

/// The links programs made (OSC 8). The engine keeps one in every cell, for as long as it
/// is in the history, so it gets only a number; the addresses are here.
#[derive(Default)]
pub struct Links {
    /// The first one's number.
    first: u32,
    all: VecDeque<Box<str>>,
    bytes: usize,
}

impl Links {
    /// What it costs beside its text.
    const EACH: usize = 32;

    fn keep(&mut self, address: &str) -> u32 {
        if self.all.back().is_none_or(|l| **l != *address) {
            self.bytes += address.len() + Self::EACH;
            self.all.push_back(address.into());
            while self.bytes > LINKS
                && let Some(old) = self.all.pop_front()
            {
                self.bytes -= old.len() + Self::EACH;
                self.first = self.first.wrapping_add(1);
            }
        }
        self.first.wrapping_add(self.all.len() as u32 - 1)
    }

    pub fn get(&self, n: u32) -> Option<&str> {
        self.all
            .get(n.wrapping_sub(self.first) as usize)
            .map(|l| &**l)
    }
}

#[derive(Default)]
enum At {
    #[default]
    Text,
    /// Right after an ESC.
    Escape,
    /// In an operating system command: its bytes, None once it is too long.
    Command(Option<Vec<u8>>),
}

/// The stream with its long commands taken out. Everything else goes on as it came, also
/// when it is cut anywhere between two reads.
#[derive(Default)]
pub struct Codes {
    at: At,
    /// The first bytes of a character whose rest has not been read. (vte 0.15.0 loses what
    /// follows a character that is cut between two reads.)
    begun: Vec<u8>,
}

impl Codes {
    /// Gives `out` what may go on of `bytes`, never a part of a character.
    pub fn pass(&mut self, bytes: &[u8], out: &mut impl FnMut(&[u8])) {
        let joined;
        let mut all = bytes;
        if !self.begun.is_empty() {
            self.begun.extend_from_slice(bytes);
            joined = std::mem::take(&mut self.begun);
            all = &joined;
        }
        let (whole, begun) = all.split_at(all.len() - begun_at_end(all));
        self.begun.extend_from_slice(begun);
        self.pass_whole(whole, out);
    }

    fn pass_whole(&mut self, mut bytes: &[u8], out: &mut impl FnMut(&[u8])) {
        while !bytes.is_empty() {
            match &mut self.at {
                At::Text => {
                    let Some(at) = bytes.iter().position(|b| *b == ESC) else {
                        return out(bytes);
                    };
                    out(&bytes[..=at]);
                    bytes = &bytes[at + 1..];
                    self.at = At::Escape;
                }
                At::Escape => match bytes[0] {
                    b']' => {
                        bytes = &bytes[1..];
                        self.at = At::Command(Some(vec![b']']));
                    }
                    ESC => {
                        out(&bytes[..1]);
                        bytes = &bytes[1..];
                    }
                    _ => self.at = At::Text,
                },
                At::Command(kept) => {
                    // What ends it: BEL, CAN, SUB, or the ESC of the string terminator.
                    let ends = |b: &u8| matches!(b, 0x07 | 0x18 | 0x1A | 0x1B);
                    let end = bytes.iter().position(ends);
                    let body = &bytes[..end.unwrap_or(bytes.len())];
                    if let Some(k) = kept {
                        if k.len() + body.len() > LONGEST {
                            *kept = None;
                        } else {
                            k.extend_from_slice(body);
                        }
                    }
                    let Some(end) = end else {
                        return;
                    };
                    match kept.take() {
                        Some(k) => {
                            out(&k);
                            out(&bytes[end..=end]);
                        }
                        None => {
                            // The parser still waits after the ESC: cancelled.
                            out(&[0x18]);
                            if bytes[end] == ESC {
                                out(&[ESC]);
                            }
                        }
                    }
                    self.at = if bytes[end] == ESC {
                        At::Escape
                    } else {
                        At::Text
                    };
                    bytes = &bytes[end + 1..];
                }
            }
        }
    }
}

/// How many bytes at the end of `bytes` are a character's first ones, its last missing.
fn begun_at_end(bytes: &[u8]) -> usize {
    for (n, b) in (1..4).zip(bytes.iter().rev()) {
        let long = match b {
            0x80..=0xBF => continue,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 0,
        };
        return if long > n { n } else { 0 };
    }
    0
}

/// How much is put aside in the engine.
#[derive(Default)]
pub struct Aside {
    titles: usize,
    /// Of the ordinary and the full-screen screen.
    keyboards: [usize; 2],
}

pub struct Guarded<'a, L: EventListener> {
    pub term: &'a mut Term<L>,
    pub aside: &'a mut Aside,
    pub links: &'a mut Links,
}

impl<L: EventListener> Guarded<'_, L> {
    fn keyboards(&mut self) -> &mut usize {
        let screen = usize::from(self.term.mode().contains(TermMode::ALT_SCREEN));
        &mut self.aside.keyboards[screen]
    }

    /// Whether the character a combining `c` lands on has all the accents it may have.
    fn is_laden(&self) -> bool {
        let grid = self.term.grid();
        let cursor = &grid.cursor;
        let mut column = cursor.point.column;
        if !cursor.input_needs_wrap {
            column = Column(column.saturating_sub(1));
        }
        let row = &grid[cursor.point.line];
        if column.0 >= grid.columns() {
            return true;
        }
        if row[column].flags.contains(Flags::WIDE_CHAR_SPACER) {
            column = Column(column.saturating_sub(1));
        }
        row[column].zerowidth().is_some_and(|z| z.len() >= ACCENTS)
    }
}

/// `text` cut to at most `most` bytes, between characters.
fn cut(mut text: String, most: usize) -> String {
    if text.len() > most {
        let mut at = most;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.truncate(at);
        text.shrink_to_fit();
    }
    text
}

macro_rules! forward {
    ($($name:ident($($arg:ident: $ty:ty),*);)*) => {
        $(#[inline]
        fn $name(&mut self, $($arg: $ty),*) {
            // The trait's, not a method of Term's own with the same name.
            Handler::$name(self.term, $($arg),*);
        })*
    };
}

impl<L: EventListener> Handler for Guarded<'_, L> {
    #[inline]
    fn input(&mut self, c: char) {
        if !c.is_ascii() && c.width() == Some(0) && self.is_laden() {
            return;
        }
        Handler::input(self.term, c);
    }

    fn set_title(&mut self, title: Option<String>) {
        Handler::set_title(self.term, title.map(|t| cut(t, TITLE)));
    }

    fn push_title(&mut self) {
        if self.aside.titles < PUT_ASIDE {
            self.aside.titles += 1;
            Handler::push_title(self.term);
        }
    }

    fn pop_title(&mut self) {
        self.aside.titles = self.aside.titles.saturating_sub(1);
        Handler::pop_title(self.term);
    }

    /// (The engine panics when its own limit is passed.)
    fn push_keyboard_mode(&mut self, mode: KeyboardModes) {
        let put = self.keyboards();
        if *put < PUT_ASIDE {
            *put += 1;
            Handler::push_keyboard_mode(self.term, mode);
        } else {
            Handler::set_keyboard_mode(self.term, mode, KeyboardModesApplyBehavior::Replace);
        }
    }

    fn pop_keyboard_modes(&mut self, count: u16) {
        let put = self.keyboards();
        *put = put.saturating_sub(count.into());
        Handler::pop_keyboard_modes(self.term, count);
    }

    fn reset_state(&mut self) {
        *self.aside = Aside::default();
        Handler::reset_state(self.term);
    }

    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        let link = link.filter(|l| !l.uri.is_empty() && l.uri.len() <= LINK);
        let link = link.map(|l| Hyperlink {
            id: Some(self.links.keep(&l.uri).to_string()),
            uri: String::new(),
        });
        Handler::set_hyperlink(self.term, link);
    }

    /// Attention in the dock comes with step 3.
    fn bell(&mut self) {}

    forward! {
        set_cursor_style(a: Option<CursorStyle>);
        set_cursor_shape(a: CursorShape);
        goto(a: i32, b: usize);
        goto_line(a: i32);
        goto_col(a: usize);
        insert_blank(a: usize);
        move_up(a: usize);
        move_down(a: usize);
        identify_terminal(a: Option<char>);
        device_status(a: usize);
        move_forward(a: usize);
        move_backward(a: usize);
        move_down_and_cr(a: usize);
        move_up_and_cr(a: usize);
        put_tab(a: u16);
        backspace();
        carriage_return();
        linefeed();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(a: usize);
        scroll_down(a: usize);
        insert_blank_lines(a: usize);
        delete_lines(a: usize);
        erase_chars(a: usize);
        delete_chars(a: usize);
        move_backward_tabs(a: u16);
        move_forward_tabs(a: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(a: LineClearMode);
        clear_screen(a: ClearMode);
        clear_tabs(a: TabulationClearMode);
        set_tabs(a: u16);
        reverse_index();
        terminal_attribute(a: Attr);
        set_mode(a: Mode);
        unset_mode(a: Mode);
        report_mode(a: Mode);
        set_private_mode(a: PrivateMode);
        unset_private_mode(a: PrivateMode);
        report_private_mode(a: PrivateMode);
        set_scrolling_region(a: usize, b: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(a: CharsetIndex);
        configure_charset(a: CharsetIndex, b: StandardCharset);
        set_color(a: usize, b: Rgb);
        dynamic_color_sequence(a: String, b: usize, c: &str);
        reset_color(a: usize);
        clipboard_store(a: u8, b: &[u8]);
        clipboard_load(a: u8, b: &str);
        decaln();
        text_area_size_pixels();
        text_area_size_chars();
        set_mouse_cursor_icon(a: CursorIcon);
        report_keyboard_mode();
        set_keyboard_mode(a: KeyboardModes, b: KeyboardModesApplyBehavior);
        set_modify_other_keys(a: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(a: ScpCharPath, b: ScpUpdateMode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(parts: &[&[u8]]) -> Vec<u8> {
        let (mut codes, mut out) = (Codes::default(), Vec::new());
        for p in parts {
            codes.pass(p, &mut |b| out.extend_from_slice(b));
        }
        out
    }

    #[test]
    fn what_is_honest_goes_on_as_it_came() {
        let all = b"a\x1b[1mb\x1b]2;title\x07c\x1b]8;;x\x1b\\d\x1b\x1b]0;t\x1b\\\x1bPq\x1b\\e";
        assert_eq!(passed(&[all]), all);
        for at in 0..all.len() {
            assert_eq!(passed(&[&all[..at], &all[at..]]), all, "cut at {at}");
        }
    }

    #[test]
    fn a_character_goes_on_whole() {
        let mut codes = Codes::default();
        let mut parts = Vec::new();
        for b in "aé漢😀b".as_bytes() {
            codes.pass(&[*b], &mut |p| parts.push(p.to_vec()));
        }
        assert_eq!(
            parts,
            ["a", "é", "漢", "😀", "b"].map(|s| s.as_bytes().to_vec())
        );
        // What is no character does not wait for ever.
        assert_eq!(passed(&[b"\xE6\xBC", b"x"]), b"\xE6\xBCx");
        assert_eq!(passed(&[b"\xFF"]), b"\xFF");
    }

    #[test]
    fn a_command_too_long_is_dropped_whole() {
        let long = [b"a\x1b]52;c;".as_slice(), &vec![b'x'; LONGEST], b"\x07b"].concat();
        assert_eq!(passed(&[&long]), b"a\x1b\x18b");
        let long = [b"a\x1b]2;".as_slice(), &vec![b'x'; LONGEST], b"\x1b\\b"].concat();
        assert_eq!(passed(&[&long]), b"a\x1b\x18\x1b\\b");
    }

    #[test]
    fn links_are_kept_up_to_a_limit() {
        let mut links = Links::default();
        assert_eq!(
            (links.keep("a"), links.keep("a"), links.keep("b")),
            (0, 0, 1)
        );
        assert_eq!(
            (links.get(0), links.get(1), links.get(2)),
            (Some("a"), Some("b"), None)
        );
        let mut last = 0;
        for n in 0..10_000 {
            last = links.keep(&format!("{n}{}", "x".repeat(LINK)));
            assert!(links.bytes <= LINKS);
        }
        assert!(links.get(last).is_some_and(|l| l.starts_with("9999")));
        assert_eq!(links.get(0), None, "the oldest are gone");
    }

    #[test]
    fn a_title_is_cut_between_characters() {
        assert_eq!(cut("abc".into(), 8), "abc");
        assert_eq!(cut("æøå".into(), 3), "æ");
    }
}
