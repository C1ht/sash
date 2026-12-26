// SPDX-License-Identifier: Apache-2.0

//! What a key sends to the program: xterm's codes, and the kitty keyboard protocol's
//! (<https://sw.kovidgoyal.net/kitty/keyboard-protocol/>) when a program asks for them.
//!
//! Known limit: sash-ui gives a key's symbol, not the key without Shift, so with Shift the
//! kitty code of a key that is not a letter is that of the shifted sign.

use alacritty_terminal::term::TermMode;
use sash_ui::input::{Modifiers, RawKey, Stroke};

/// X11's key symbols (xkbcommon's numbers).
mod sym {
    pub const BACKSPACE: u32 = 0xFF08;
    pub const TAB: u32 = 0xFF09;
    pub const RETURN: u32 = 0xFF0D;
    pub const ESCAPE: u32 = 0xFF1B;
    pub const BACK_TAB: u32 = 0xFE20;
    pub const KP_ENTER: u32 = 0xFF8D;
    pub const F1: u32 = 0xFFBE;
    pub const F35: u32 = 0xFFE0;
}

/// A key that types nothing: how both protocols write it.
#[derive(Clone, Copy)]
enum Form {
    /// CSI letter, or SS3 letter for a cursor key in that mode.
    Letter(char),
    Cursor(char),
    /// CSI number ~.
    Tilde(u32),
}

fn form(sym: u32) -> Option<Form> {
    Some(match sym {
        0xFF50 | 0xFF95 => Form::Cursor('H'),
        0xFF51 | 0xFF96 => Form::Cursor('D'),
        0xFF52 | 0xFF97 => Form::Cursor('A'),
        0xFF53 | 0xFF98 => Form::Cursor('C'),
        0xFF54 | 0xFF99 => Form::Cursor('B'),
        0xFF57 | 0xFF9C => Form::Cursor('F'),
        0xFF9D => Form::Letter('E'),
        0xFF63 | 0xFF9E => Form::Tilde(2),
        0xFFFF | 0xFF9F => Form::Tilde(3),
        0xFF55 | 0xFF9A => Form::Tilde(5),
        0xFF56 | 0xFF9B => Form::Tilde(6),
        sym::F1..=0xFFC1 => Form::Letter(['P', 'Q', 'R', 'S'][(sym - sym::F1) as usize]),
        // F5 to F20.
        0xFFC2..=0xFFD1 => Form::Tilde(
            [
                15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
            ][(sym - 0xFFC2) as usize],
        ),
        _ => return None,
    })
}

/// The kitty protocol's own numbers for keys that have no character.
fn kitty_number(sym: u32) -> Option<u32> {
    Some(match sym {
        sym::ESCAPE => 27,
        sym::RETURN => 13,
        sym::TAB | sym::BACK_TAB => 9,
        sym::BACKSPACE => 127,
        0xFFE5 => 57358,
        0xFF14 => 57359,
        0xFF7F => 57360,
        0xFF61 => 57361,
        0xFF13 => 57362,
        0xFF67 => 57363,
        // F13 to F35.
        0xFFCA..=sym::F35 => 57376 + sym - 0xFFCA,
        // The keypad: digits, then . / * - + Enter = separator.
        0xFFB0..=0xFFB9 => 57399 + sym - 0xFFB0,
        0xFFAE => 57409,
        0xFFAF => 57410,
        0xFFAA => 57411,
        0xFFAD => 57412,
        0xFFAB => 57413,
        sym::KP_ENTER => 57414,
        0xFFBD => 57415,
        0xFFAC => 57416,
        // The keypad without Num Lock.
        0xFF96 => 57417,
        0xFF98 => 57418,
        0xFF97 => 57419,
        0xFF99 => 57420,
        0xFF9A => 57421,
        0xFF9B => 57422,
        0xFF95 => 57423,
        0xFF9C => 57424,
        0xFF9E => 57425,
        0xFF9F => 57426,
        0xFF9D => 57427,
        _ => return modifier_number(sym),
    })
}

fn modifier_number(sym: u32) -> Option<u32> {
    Some(match sym {
        0xFFE1 => 57441,
        0xFFE3 => 57442,
        0xFFE9 => 57443,
        0xFFEB => 57444,
        0xFFED => 57445,
        0xFFE7 => 57446,
        0xFFE2 => 57447,
        0xFFE4 => 57448,
        0xFFEA => 57449,
        0xFFEC => 57450,
        0xFFEE => 57451,
        0xFFE8 => 57452,
        0xFE03 => 57453,
        _ => return None,
    })
}

/// Whether the key only changes what others do.
pub fn is_modifier(sym: u32) -> bool {
    modifier_number(sym).is_some() || matches!(sym, 0xFFE5 | 0xFF7F | 0xFF14 | 0xFE01..=0xFE13)
}

fn number(m: Modifiers) -> u32 {
    1 + u32::from(m.shift) + 2 * u32::from(m.alt) + 4 * u32::from(m.ctrl)
}

/// The control code of Ctrl and a character.
fn control(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' | 'A'..='Z' => c as u8 & 0x1F,
        ' ' | '@' | '2' => 0,
        '[' | '3' | '{' => 0x1B,
        '\\' | '4' | '|' => 0x1C,
        ']' | '5' | '}' => 0x1D,
        '^' | '6' | '~' => 0x1E,
        '_' | '7' | '/' | '-' => 0x1F,
        '?' | '8' => 0x7F,
        _ => return None,
    })
}

/// What `key` sends in `mode`; None when nothing.
pub fn encode(key: &RawKey, mode: TermMode) -> Option<Vec<u8>> {
    let kitty = mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL);
    if kitty {
        return encode_kitty(key, mode);
    }
    if key.stroke == Stroke::Release {
        return None;
    }
    plain(key, mode)
}

/// xterm's.
fn plain(key: &RawKey, mode: TermMode) -> Option<Vec<u8>> {
    let m = key.modifiers;
    let alt = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        if m.alt {
            out.push(0x1B);
        }
        out.extend(bytes);
        Some(out)
    };
    match key.sym {
        sym::RETURN => return alt(b"\r"),
        sym::KP_ENTER if mode.contains(TermMode::APP_KEYPAD) => return alt(b"\x1bOM"),
        sym::KP_ENTER => return alt(b"\r"),
        sym::BACKSPACE => return alt(if m.ctrl { b"\x08" } else { b"\x7f" }),
        sym::ESCAPE => return alt(b"\x1b"),
        sym::BACK_TAB => return Some(b"\x1b[Z".to_vec()),
        sym::TAB if m.shift => return Some(b"\x1b[Z".to_vec()),
        sym::TAB => return alt(b"\t"),
        _ => {}
    }
    if let Some(form) = form(key.sym) {
        let n = number(m);
        let application = mode.contains(TermMode::APP_CURSOR);
        let text = match form {
            Form::Letter(c) if n == 1 && c != 'E' => format!("\x1bO{c}"),
            Form::Cursor(c) if n == 1 && application => format!("\x1bO{c}"),
            Form::Letter(c) | Form::Cursor(c) if n == 1 => format!("\x1b[{c}"),
            Form::Letter(c) | Form::Cursor(c) => format!("\x1b[1;{n}{c}"),
            Form::Tilde(k) if n == 1 => format!("\x1b[{k}~"),
            Form::Tilde(k) => format!("\x1b[{k};{n}~"),
        };
        return Some(text.into_bytes());
    }
    if m.ctrl
        && let Some(code) = key.character.and_then(control)
    {
        return alt(&[code]);
    }
    if key.text.is_empty() {
        return None;
    }
    alt(key.text.as_bytes())
}

fn encode_kitty(key: &RawKey, mode: TermMode) -> Option<Vec<u8>> {
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    let m = key.modifiers;
    let release = key.stroke == Stroke::Release;
    if release && !events {
        return None;
    }
    if is_modifier(key.sym) && !all {
        return None;
    }
    let types = !key.text.is_empty() && !key.text.chars().any(char::is_control);
    let editing = matches!(
        key.sym,
        sym::RETURN | sym::TAB | sym::BACK_TAB | sym::BACKSPACE
    );
    if !all {
        // These three stay what they are, so a shell left in this mode can still be used.
        if editing && !(m.ctrl || m.alt || m.shift) {
            return if release { None } else { plain(key, mode) };
        }
        if types && !m.ctrl && !m.alt && !release {
            return Some(key.text.clone().into_bytes());
        }
        if !mode.contains(TermMode::DISAMBIGUATE_ESC_CODES) && !release {
            return plain(key, mode);
        }
    }

    // Modifiers, with the event unless it is a press.
    let event = match key.stroke {
        Stroke::Press => 1,
        Stroke::Repeat => 2,
        Stroke::Release => 3,
    };
    let event = if events { event } else { 1 };
    let mut mods = String::new();
    if number(m) > 1 || event > 1 {
        mods = number(m).to_string();
        if event > 1 {
            mods += &format!(":{event}");
        }
    }

    // The keypad has numbers of its own; the rest keep their old shape.
    let keypad = (0xFF80..=0xFFBD).contains(&key.sym) && key.sym < sym::F1;
    if !keypad && let Some(form) = form(key.sym) {
        // F3's old code is also the answer to "where is the cursor".
        let form = match form {
            Form::Letter('R') => Form::Tilde(13),
            f => f,
        };
        if !matches!(form, Form::Tilde(k) if k >= 25) {
            let text = match (form, mods.is_empty()) {
                (Form::Letter(c) | Form::Cursor(c), true) => format!("\x1b[{c}"),
                (Form::Letter(c) | Form::Cursor(c), false) => format!("\x1b[1;{mods}{c}"),
                (Form::Tilde(k), true) => format!("\x1b[{k}~"),
                (Form::Tilde(k), false) => format!("\x1b[{k};{mods}~"),
            };
            return Some(text.into_bytes());
        }
    }
    let typed = key.character.filter(|c| !c.is_control());
    let lower = typed.map(|c| c.to_lowercase().next().unwrap_or(c));
    let mut code = match (kitty_number(key.sym), lower) {
        (Some(n), _) => n.to_string(),
        (None, Some(c)) => (c as u32).to_string(),
        (None, None) if types && !release => return Some(key.text.clone().into_bytes()),
        (None, None) => return None,
    };
    if mode.contains(TermMode::REPORT_ALTERNATE_KEYS)
        && m.shift
        && let (Some(c), Some(l)) = (typed, lower)
        && c != l
    {
        code += &format!(":{}", c as u32);
    }
    let mut text = String::new();
    if all && types && !release && mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) {
        let codes: Vec<_> = key.text.chars().map(|c| (c as u32).to_string()).collect();
        text = format!(";{}", codes.join(":"));
    }
    if !text.is_empty() || !mods.is_empty() {
        code += &format!(";{mods}");
    }
    Some(format!("\x1b[{code}{text}u").into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(text: &str) -> Modifiers {
        Modifiers {
            ctrl: text.contains('c'),
            shift: text.contains('s'),
            alt: text.contains('a'),
        }
    }

    fn key(sym: u32, m: &str) -> RawKey {
        let character = char::from_u32(sym).filter(|c| *c < '\u{fd00}' && !c.is_control());
        RawKey {
            sym,
            character,
            text: character.map(String::from).unwrap_or_default(),
            modifiers: mods(m),
            stroke: Stroke::Press,
            input: None,
        }
    }

    fn sent(key: &RawKey, mode: TermMode) -> String {
        String::from_utf8(encode(key, mode).unwrap_or_default()).unwrap()
    }

    #[test]
    fn the_codes_are_xterms() {
        let none = TermMode::NONE;
        let all: [(u32, &str, &str); 34] = [
            ('a' as u32, "", "a"),
            ('A' as u32, "s", "A"),
            ('a' as u32, "a", "\x1ba"),
            ('c' as u32, "c", "\x03"),
            ('C' as u32, "cs", "\x03"),
            (' ' as u32, "c", "\0"),
            ('/' as u32, "c", "\x1f"),
            ('x' as u32, "ca", "\x1b\x18"),
            ('ø' as u32, "", "ø"),
            (0xFF0D, "", "\r"),
            (0xFF0D, "a", "\x1b\r"),
            (0xFF8D, "", "\r"),
            (0xFF08, "", "\x7f"),
            (0xFF08, "c", "\x08"),
            (0xFF08, "a", "\x1b\x7f"),
            (0xFF09, "", "\t"),
            (0xFE20, "s", "\x1b[Z"),
            (0xFF1B, "", "\x1b"),
            (0xFF52, "", "\x1b[A"),
            (0xFF53, "c", "\x1b[1;5C"),
            (0xFF50, "", "\x1b[H"),
            (0xFF57, "s", "\x1b[1;2F"),
            (0xFF63, "", "\x1b[2~"),
            (0xFFFF, "c", "\x1b[3;5~"),
            (0xFF55, "", "\x1b[5~"),
            (0xFF56, "a", "\x1b[6;3~"),
            (0xFFBE, "", "\x1bOP"),
            (0xFFC1, "s", "\x1b[1;2S"),
            (0xFFC2, "", "\x1b[15~"),
            (0xFFC9, "", "\x1b[24~"),
            (0xFFCA, "", "\x1b[25~"),
            (0xFF97, "", "\x1b[A"),
            (0xFFE1, "", ""),
            (0xFFE5, "", ""),
        ];
        for (sym, m, want) in all {
            assert_eq!(sent(&key(sym, m), none), want, "{sym:#x} {m}");
        }
        let app = TermMode::APP_CURSOR | TermMode::APP_KEYPAD;
        assert_eq!(sent(&key(0xFF52, ""), app), "\x1bOA");
        assert_eq!(sent(&key(0xFF52, "s"), app), "\x1b[1;2A");
        assert_eq!(sent(&key(0xFF8D, ""), app), "\x1bOM");
        let mut up = key('a' as u32, "");
        up.stroke = Stroke::Release;
        assert_eq!(encode(&up, none), None);
    }

    #[test]
    fn the_kitty_codes_are_the_protocols() {
        let one = TermMode::DISAMBIGUATE_ESC_CODES;
        let events = one | TermMode::REPORT_EVENT_TYPES;
        let all = events | TermMode::REPORT_ALL_KEYS_AS_ESC;
        let text = all | TermMode::REPORT_ASSOCIATED_TEXT | TermMode::REPORT_ALTERNATE_KEYS;
        let cases: [(u32, &str, TermMode, &str); 24] = [
            ('a' as u32, "", one, "a"),
            ('A' as u32, "s", one, "A"),
            ('c' as u32, "c", one, "\x1b[99;5u"),
            ('C' as u32, "cs", one, "\x1b[99;6u"),
            ('a' as u32, "a", one, "\x1b[97;3u"),
            (0xFF1B, "", one, "\x1b[27u"),
            (0xFF0D, "", one, "\r"),
            (0xFF0D, "s", one, "\x1b[13;2u"),
            (0xFF08, "c", one, "\x1b[127;5u"),
            (0xFE20, "s", one, "\x1b[9;2u"),
            (0xFF52, "", one | TermMode::APP_CURSOR, "\x1b[A"),
            (0xFF52, "c", one, "\x1b[1;5A"),
            (0xFFBE, "", one, "\x1b[P"),
            (0xFFC0, "", one, "\x1b[13~"),
            (0xFFC2, "s", one, "\x1b[15;2~"),
            (0xFFCA, "", one, "\x1b[57376u"),
            (0xFF97, "", one, "\x1b[57419u"),
            (0xFFE1, "s", one, ""),
            (0xFFE1, "s", all, "\x1b[57441;2u"),
            ('a' as u32, "", all, "\x1b[97u"),
            (0xFF0D, "", all, "\x1b[13u"),
            ('a' as u32, "", text, "\x1b[97;;97u"),
            ('A' as u32, "s", text, "\x1b[97:65;2;65u"),
            ('c' as u32, "c", TermMode::REPORT_EVENT_TYPES, "\x03"),
        ];
        for (sym, m, mode, want) in cases {
            assert_eq!(sent(&key(sym, m), mode), want, "{sym:#x} {m} {mode:?}");
        }
        let mut k = key('a' as u32, "");
        k.stroke = Stroke::Repeat;
        assert_eq!(sent(&k, events), "a");
        assert_eq!(sent(&k, all), "\x1b[97;1:2u");
        k.stroke = Stroke::Release;
        assert_eq!(encode(&k, one), None);
        assert_eq!(sent(&k, events), "\x1b[97;1:3u");
        let mut enter = key(0xFF0D, "");
        enter.stroke = Stroke::Release;
        assert_eq!(encode(&enter, events), None);
        assert_eq!(sent(&enter, all), "\x1b[13;1:3u");
        let mut up = key(0xFF52, "");
        up.stroke = Stroke::Release;
        assert_eq!(sent(&up, events), "\x1b[1;1:3A");
    }

    proptest::proptest! {
        #[test]
        fn no_key_panics(sym: u32, text in ".{0,3}", bits: u32, c: bool, s: bool, a: bool) {
            for stroke in [Stroke::Press, Stroke::Repeat, Stroke::Release] {
                let k = RawKey {
                    sym,
                    character: char::from_u32(sym),
                    text: text.clone(),
                    modifiers: Modifiers { ctrl: c, shift: s, alt: a },
                    stroke,
                    input: None,
                };
                let _ = encode(&k, TermMode::from_bits_truncate(bits));
            }
        }
    }
}
