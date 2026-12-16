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
