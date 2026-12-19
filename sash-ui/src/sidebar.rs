// SPDX-License-Identifier: Apache-2.0

//! A collapsible sidebar's state (docs/plan.md, "Collapsible sidebars (owner,
//! 2026-12-19)"), shared by every app with one.
//!
//! - Docked: beside the page, as the app draws it.
//! - Hidden: gone; the page takes the width. Either the user hid it (its toggle
//!   button or Ctrl+B) or the window is too narrow for the sidebar and the page at
//!   its minimum side by side.
//! - Over: in a narrow window the toggle shows it over the page (the app draws it
//!   above the page, on the popover surface); choosing a page or Escape closes it.
//!
//! A window that grows wide enough again docks it, unless the user hid it by hand.

/// How the sidebar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarMode {
    Docked,
    Hidden,
    Over,
}

/// The toggle's shortcut, for menus and docs (every app with a sidebar: Ctrl+B).
pub const SHORTCUT: &str = "Ctrl+B";

/// One window's sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sidebar {
    /// The user hid it while it could dock (kept until they show it again).
    hidden_by_hand: bool,
    /// The window is too narrow for the sidebar beside the page.
    narrow: bool,
    /// Shown over the page in a narrow window.
    over: bool,
}

impl Sidebar {
    /// Docked, as long as the window is wide enough.
    pub fn new() -> Self {
        Self::default()
    }

    /// A sidebar the user hid by hand before (a remembered choice).
    pub fn hidden_by_hand_from(hidden: bool) -> Self {
        Self {
            hidden_by_hand: hidden,
            ..Self::default()
        }
    }

    /// Whether `sidebar` (its width with its edge line) and a page of at least
    /// `page_min` fit side by side in `width`.
    pub fn fits(width: i32, sidebar: i32, page_min: i32) -> bool {
        width - sidebar >= page_min
    }

    pub fn mode(&self) -> SidebarMode {
        if self.narrow {
            if self.over {
                SidebarMode::Over
            } else {
                SidebarMode::Hidden
            }
        } else if self.hidden_by_hand {
            SidebarMode::Hidden
        } else {
            SidebarMode::Docked
        }
    }

    /// Shown, docked or over the page.
    pub fn shown(&self) -> bool {
        self.mode() != SidebarMode::Hidden
    }

    pub fn docked(&self) -> bool {
        self.mode() == SidebarMode::Docked
    }

    /// Whether the user hid it by hand (to remember it).
    pub fn hidden_by_hand(&self) -> bool {
        self.hidden_by_hand
    }

    /// Whether the window is too narrow for it to dock.
    pub fn narrow(&self) -> bool {
        self.narrow
    }

    /// The window's size changed: `fits` is whether the sidebar and the page fit side
    /// by side (`Sidebar::fits`). Whether the mode changed.
    pub fn set_fits(&mut self, fits: bool) -> bool {
        let before = self.mode();
        self.narrow = !fits;
        if fits {
            self.over = false;
        }
        self.mode() != before
    }

    /// The toggle button or Ctrl+B: in a wide window it hides or shows the sidebar
    /// (the user's own choice); in a narrow one it shows it over the page or closes it.
    pub fn toggle(&mut self) {
        if self.narrow {
            self.over = !self.over;
        } else {
            self.hidden_by_hand = !self.hidden_by_hand;
            self.over = false;
        }
    }

    /// Closes the sidebar shown over the page (a page was chosen, or Escape); whether
    /// it was open.
    pub fn close_over(&mut self) -> bool {
        std::mem::take(&mut self.over) && self.narrow
    }

    /// The toggle button's accessible name.
    pub fn button_name(&self) -> &'static str {
        if self.shown() {
            "Hide sidebar"
        } else {
            "Show sidebar"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docks_by_default_and_the_toggle_hides_by_hand() {
        let mut s = Sidebar::new();
        assert_eq!(s.mode(), SidebarMode::Docked);
        assert_eq!(s.button_name(), "Hide sidebar");
        s.toggle();
        assert_eq!(s.mode(), SidebarMode::Hidden);
        assert!(s.hidden_by_hand());
        assert_eq!(s.button_name(), "Show sidebar");
        s.toggle();
        assert_eq!(s.mode(), SidebarMode::Docked);
    }

    #[test]
    fn narrow_hides_and_wide_again_docks() {
        let mut s = Sidebar::new();
        assert!(s.set_fits(false));
        assert_eq!(s.mode(), SidebarMode::Hidden);
        assert!(!s.hidden_by_hand());
        assert!(!s.set_fits(false), "no change");
        assert!(s.set_fits(true));
        assert_eq!(s.mode(), SidebarMode::Docked);
    }

    #[test]
    fn hidden_by_hand_survives_a_resize() {
        let mut s = Sidebar::new();
        s.toggle();
        s.set_fits(false);
        s.set_fits(true);
        assert_eq!(s.mode(), SidebarMode::Hidden);
    }

    #[test]
    fn narrow_toggle_shows_it_over_the_page() {
        let mut s = Sidebar::new();
        s.set_fits(false);
        s.toggle();
        assert_eq!(s.mode(), SidebarMode::Over);
        assert!(s.shown());
        assert!(!s.hidden_by_hand(), "the user's choice is untouched");
        assert!(s.close_over());
        assert_eq!(s.mode(), SidebarMode::Hidden);
        assert!(!s.close_over(), "already closed");
        s.toggle();
        s.toggle();
        assert_eq!(s.mode(), SidebarMode::Hidden);
    }

    #[test]
    fn growing_ends_over_and_docks() {
        let mut s = Sidebar::new();
        s.set_fits(false);
        s.toggle();
        assert!(s.set_fits(true));
        assert_eq!(s.mode(), SidebarMode::Docked);
        s.set_fits(false);
        assert_eq!(s.mode(), SidebarMode::Hidden, "over does not come back");
    }

    #[test]
    fn remembered_choice_and_fits() {
        assert_eq!(
            Sidebar::hidden_by_hand_from(true).mode(),
            SidebarMode::Hidden
        );
        assert!(Sidebar::fits(600, 234, 366));
        assert!(!Sidebar::fits(599, 234, 366));
    }
}
