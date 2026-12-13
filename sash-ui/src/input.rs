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
    Menu,
}

/// The primary pointer button, and the secondary button's press (a context menu);
/// other buttons are ignored.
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
    /// The wheel or a touchpad: logical pixels, positive down.
    Scroll {
        dy: f64,
    },
}

#[derive(Clone, PartialEq)]
pub enum Input {
    Pointer(Pointer),
    Key(Key),
    /// Typed text (printable characters only). It is what the user types, so it has
    /// no Debug output of its content.
    Text(String),
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::Pointer(p) => write!(f, "Pointer({p:?})"),
            Input::Key(k) => write!(f, "Key({k:?})"),
            Input::Text(t) => write!(f, "Text({} bytes)", t.len()),
        }
    }
}
