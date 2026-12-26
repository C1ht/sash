// SPDX-License-Identifier: Apache-2.0

//! The window menu (owner, 2026-12-25; design 89; docs/design.md, "WINDOW BAR"): the same for
//! every app, by a right click on its bar or mod+W.

use sash_ui::app::WindowMenuState;

use super::{
    dock::{Look, Submenu},
    *,
};

/// What a press on its rows does to the window it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAct {
    Minimize,
    Maximize(bool),
    OnTop(bool),
}

impl Menu {
    /// `move_to`: where it can go (`Shell::move_to`).
    pub fn for_window(
        look: &Look,
        identifier: &str,
        state: WindowMenuState,
        move_to: Submenu,
    ) -> Self {
        let owner = Owner::Window(identifier.to_owned());
        let width = look::MENU_WIDTH;
        let mut menu = Self::panel(look.theme, look.loader, owner, "Window menu", width);
        let act = |what| Action::Window(identifier.to_owned(), what);
        let glyph = Some(Symbol::ChevronDown);
        menu.item(glyph, "Minimise", act(WindowAct::Minimize));
        let (glyph, name) = if state.maximized {
            (Symbol::Restore, "Restore")
        } else {
            (Symbol::Maximize, "Maximise")
        };
        let maximize = act(WindowAct::Maximize(!state.maximized));
        let row = menu.item(Some(glyph), name, maximize);
        menu.side_note(row, "Super+Up");
        menu.ui.set_disabled(row, !state.can_maximize);
        menu.line();
        let on_top = act(WindowAct::OnTop(!state.on_top));
        let row = menu.check_item(state.on_top, "Keep on top", on_top);
        menu.ui.set_disabled(row, !state.can_keep_on_top);
        menu.submenu_row(Symbol::Forward, "Move to workspace", move_to);
        menu.line();
        let close = Action::Close(vec![identifier.to_owned()]);
        let row = menu.item(Some(Symbol::Close), "Close", close);
        menu.side_note(row, "Super+C");
        menu.start();
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(state: WindowMenuState, move_to: Submenu) -> Menu {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let apps = Apps::from_entries(Vec::new());
        let look = Look {
            theme: Theme::dark(),
            loader: &loader,
            apps: &apps,
        };
        Menu::for_window(&look, "w1", state, move_to)
    }

    #[test]
    fn it_says_what_the_window_can_do() {
        let to = vec![vec![(
            None,
            "Workspace 2".to_owned(),
            Action::MoveToWorkspace(vec!["w1".to_owned()], 1),
        )]];
        // A floating window that is kept on top.
        let state = WindowMenuState {
            maximized: false,
            can_maximize: true,
            on_top: true,
            can_keep_on_top: true,
        };
        let floating = menu(state, to);
        let act = |what| Action::Window("w1".to_owned(), what);
        assert_eq!(
            floating.actions(),
            [
                act(WindowAct::Minimize),
                act(WindowAct::Maximize(true)),
                act(WindowAct::OnTop(false)),
                Action::Submenu,
                Action::Close(vec!["w1".to_owned()]),
            ]
        );
        assert!(floating.ui.issues().is_empty(), "every row has a name");
        let row = floating.node_of(&act(WindowAct::OnTop(false))).unwrap();
        assert_eq!(floating.ui.is_on(row), Some(true));
        // A tile: kept on top means nothing, and with one workspace there is nowhere to go.
        let tile = menu(WindowMenuState::default(), vec![Vec::new()]);
        assert!(!tile.actions().contains(&Action::Submenu));
        for what in [WindowAct::Maximize(true), WindowAct::OnTop(true)] {
            let row = tile.node_of(&act(what)).unwrap();
            assert!(tile.ui.tree().is_disabled(row), "{what:?}");
        }
    }
}
