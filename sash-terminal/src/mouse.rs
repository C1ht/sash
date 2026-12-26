// SPDX-License-Identifier: Apache-2.0

//! The mouse as programs are told of it (xterm's reports: X10's bytes, UTF-8's and SGR's).

use alacritty_terminal::term::TermMode;
use sash_ui::input::Modifiers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Press(Button),
    Release(Button),
    /// With the button held, if any.
    Move(Option<Button>),
    WheelUp,
    WheelDown,
}

/// The report of `act` at a cell (from 0), None when the program did not ask for it.
pub fn report(
    act: Act,
    mods: Modifiers,
    column: usize,
    line: usize,
    mode: TermMode,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let number = |b: Button| match b {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
    };
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let mut code: u32 = match act {
        Act::Press(b) => number(b),
        // Only SGR says which button went up.
        Act::Release(b) if sgr => number(b),
        Act::Release(_) => 3,
        Act::Move(held) => {
            let asked = match held {
                Some(_) => TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
                None => TermMode::MOUSE_MOTION,
            };
            if !mode.intersects(asked) {
                return None;
            }
            32 + held.map_or(3, number)
        }
        Act::WheelUp => 64,
        Act::WheelDown => 65,
    };
    code += u32::from(mods.shift) * 4 + u32::from(mods.alt) * 8 + u32::from(mods.ctrl) * 16;
    let (x, y) = (column as u32 + 1, line as u32 + 1);
    if sgr {
        let end = if matches!(act, Act::Release(_)) {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    let mut out = b"\x1b[M".to_vec();
    let most = if mode.contains(TermMode::UTF8_MOUSE) {
        2015
    } else {
        223
    };
    if x > most || y > most {
        // There is no way to say it.
        return None;
    }
    for v in [code, x, y] {
        let v = v + 32;
        match char::from_u32(v) {
            Some(c) if mode.contains(TermMode::UTF8_MOUSE) => {
                out.extend(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            _ => out.push(v as u8),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        ctrl: false,
        shift: false,
        alt: false,
    };

    #[test]
    fn reports_are_xterms() {
        let click = TermMode::MOUSE_REPORT_CLICK;
        let sgr = click | TermMode::SGR_MOUSE;
        let ctrl = Modifiers { ctrl: true, ..NONE };
        let text = |a, m, x, y, mode| {
            report(a, m, x, y, mode).map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        let left = Button::Left;
        assert_eq!(text(Act::Press(left), NONE, 0, 0, TermMode::NONE), None);
        assert_eq!(
            text(Act::Press(left), NONE, 0, 0, click).unwrap(),
            "\x1b[M !!"
        );
        assert_eq!(
            text(Act::Release(left), NONE, 1, 2, click).unwrap(),
            "\x1b[M#\"#"
        );
        assert_eq!(
            text(Act::Press(Button::Right), ctrl, 9, 4, sgr).unwrap(),
            "\x1b[<18;10;5M"
        );
        assert_eq!(
            text(Act::Release(Button::Middle), NONE, 9, 4, sgr).unwrap(),
            "\x1b[<1;10;5m"
        );
        assert_eq!(
            text(Act::WheelDown, NONE, 0, 0, sgr).unwrap(),
            "\x1b[<65;1;1M"
        );
        // Moving is told only to those who asked.
        assert_eq!(text(Act::Move(Some(left)), NONE, 0, 0, sgr), None);
        let drag = sgr | TermMode::MOUSE_DRAG;
        assert_eq!(
            text(Act::Move(Some(left)), NONE, 0, 0, drag).unwrap(),
            "\x1b[<32;1;1M"
        );
        assert_eq!(text(Act::Move(None), NONE, 0, 0, drag), None);
        let all = sgr | TermMode::MOUSE_MOTION;
        assert_eq!(
            text(Act::Move(None), NONE, 0, 0, all).unwrap(),
            "\x1b[<35;1;1M"
        );
        // Too far to the right for the old way.
        assert_eq!(report(Act::Press(left), NONE, 300, 0, click), None);
        let utf8 = click | TermMode::UTF8_MOUSE;
        assert_eq!(
            text(Act::Press(left), NONE, 300, 0, utf8).unwrap(),
            "\x1b[M \u{14d}!"
        );
    }
}
