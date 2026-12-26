// SPDX-License-Identifier: Apache-2.0

//! Input as sash-ui's widgets see it: logical pixel positions, the keys that navigate
//! and activate, and typed text (the launcher's search field; never logged).

/// The keys widgets use. Shift+Tab arrives as `BackTab`; the Menu key and Shift+F10
/// arrive as `Menu` (a widget's context menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    BackTab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    /// F2 (rename in Files).
    F2,
    /// F3 (the next match in the Text Editor; with Shift the previous).
    F3,
    /// F6 (the Text Editor: the keyboard focus to the next area, PROPOSAL).
    F6,
    Menu,
    PageUp,
    PageDown,
}

/// The modifier keys held (Files: Ctrl and Shift with a click select more; Alt with an
/// arrow goes back or forward).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// The primary pointer button, the secondary button's press (a context menu) and the
/// middle button's press (the dock: a new window); other buttons are ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Motion {
        x: f64,
        y: f64,
    },
    Leave,
    Press {
        x: f64,
        y: f64,
    },
    Release {
        x: f64,
        y: f64,
    },
    /// The secondary (right) button went down: a context menu.
    Menu {
        x: f64,
        y: f64,
    },
    /// The middle button went down. Widgets ignore it; apps act on it themselves (the
    /// dock opens a new window of the app under it).
    Middle {
        x: f64,
        y: f64,
    },
    /// The wheel or a touchpad: logical pixels, positive down.
    Scroll {
        dy: f64,
    },
    /// A sideways wheel or touchpad motion: logical pixels, positive right.
    ScrollSideways {
        dx: f64,
    },
}

/// What one notch of a mouse wheel scrolls at the normal scroll speed, in logical pixels
/// (docs/design.md, "Scrolling").
pub const WHEEL_NOTCH: f64 = 55.0;

/// How far a scroll event goes, in logical pixels. A wheel counts its notches (120ths,
/// or whole steps from an older compositor), so a notch goes as far as in other apps; a
/// touchpad has none and gives its own distance. sash-wm has already scaled all three by
/// the scroll speed setting.
pub fn scroll_travel(absolute: f64, value120: i32, steps: i32) -> f64 {
    if value120 != 0 {
        f64::from(value120) / 120.0 * WHEEL_NOTCH
    } else if steps != 0 {
        f64::from(steps) * WHEEL_NOTCH
    } else {
        absolute
    }
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
    Press,
    Repeat,
    Release,
}

/// A key as it is (`App::raw_keys`): every key of the keyboard, for a terminal. It is what
/// the user types, so it has no Debug output of its content.
#[derive(Clone, PartialEq)]
pub struct RawKey {
    /// The key's symbol (X11's numbers, as xkbcommon gives them).
    pub sym: u32,
    /// The character that symbol stands for, if any (Ctrl and Alt do not change it).
    pub character: Option<char>,
    /// What it types (dead keys and compose done); a control character with Ctrl.
    pub text: String,
    pub modifiers: Modifiers,
    pub stroke: Stroke,
    /// What the same key is to a widget: for the app's own menus and questions.
    pub input: Option<Input>,
}

impl std::fmt::Debug for RawKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RawKey({:?})", self.stroke)
    }
}

#[derive(Clone, PartialEq)]
pub enum Input {
    Pointer(Pointer),
    Key(Key),
    /// Typed text (printable characters only). It is what the user types, so it has
    /// no Debug output of its content.
    Text(String),
    /// The modifier keys changed (sent on every change, before the key they modify).
    Modifiers(Modifiers),
    /// A letter or digit pressed with Ctrl held (lower case): a shortcut, never typed
    /// text.
    Shortcut(char),
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::Pointer(p) => write!(f, "Pointer({p:?})"),
            Input::Key(k) => write!(f, "Key({k:?})"),
            Input::Text(t) => write!(f, "Text({} bytes)", t.len()),
            Input::Modifiers(m) => write!(f, "Modifiers({m:?})"),
            Input::Shortcut(c) => write!(f, "Shortcut({c:?})"),
        }
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::{WHEEL_NOTCH, scroll_travel};

    #[test]
    fn a_notch_goes_as_far_as_the_scroll_speed_says() {
        // What sash-wm sends for one notch (15 px, 120) at 50, 100 and 300 percent.
        for (percent, value120) in [(50, 60), (100, 120), (300, 360)] {
            let f = f64::from(percent) / 100.0;
            assert_eq!(scroll_travel(15.0 * f, value120, 0), WHEEL_NOTCH * f);
        }
        assert_eq!(
            scroll_travel(15.0, 0, 1),
            WHEEL_NOTCH,
            "an older compositor"
        );
        assert_eq!(scroll_travel(-7.5, 0, 0), -7.5, "a touchpad");
    }
}
