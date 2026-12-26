// SPDX-License-Identifier: Apache-2.0

//! Shows the window menu sash-wm asks for (sash_shell_v1 `window_menu`; owner,
//! 2026-12-25): on the window's display, its corner where the pointer is or under the bar,
//! kept on the screen.

use sash_ui::app::WindowMenuState;

use super::*;
use crate::menu::window::WindowAct;

impl Shell {
    pub(super) fn window_menu(
        &mut self,
        identifier: &str,
        display: u32,
        at: (i32, i32),
        state: WindowMenuState,
        ctl: &mut Ctl,
    ) {
        if self.lock.phase != LockPhase::Unlocked {
            return;
        }
        let windows = self.windows.values();
        let Some(win) = windows.into_iter().find(|w| w.identifier == identifier) else {
            return;
        };
        let k = self.dock_of_window(identifier);
        let item = Item::Window(identifier.to_owned());
        let to = self.move_to(k, &item, &[win]);
        let mut menu = Menu::for_window(&self.look(), identifier, state, to);
        menu.set_glass(self.glass() && ctl.has_blur());
        self.close_menu(ctl);
        self.close_popover(ctl);
        self.end_dock_keys(ctl);
        self.menu_dock = k;
        let output = self.outputs.iter().find(|o| o.number == display);
        let (sw, sh) = output
            .filter(|o| !o.primary)
            .and_then(|o| self.output_sizes.get(&o.id))
            .copied()
            .unwrap_or(self.wallpaper_size);
        let (w, h) = menu.size();
        let x = at.0.min(sw as i32 - w as i32).max(0);
        let y = at.1.min(sh as i32 - h as i32).max(0);
        let surface = ctl.create_layer(PanelSpec {
            layer: Layer::Overlay,
            anchor: Edges {
                top: true,
                bottom: false,
                left: true,
                right: false,
            },
            size: (w, h),
            exclusive_zone: -1,
            margin: 0,
            margins: Some([y, 0, 0, x]),
            namespace: "window-menu".into(),
            keyboard: Keyboard::Exclusive,
            output: output.map(|o| o.id),
        });
        ctl.dismiss_grab(surface);
        self.blur(Some(surface), (w, h), look::MENU_RADIUS as u32, ctl);
        self.menu = Some(menu);
        self.menu_surface = Some(surface);
    }

    pub(super) fn window_act(&self, identifier: &str, what: WindowAct, ctl: &mut Ctl) {
        match what {
            WindowAct::Minimize => ctl.minimize(identifier),
            WindowAct::Maximize(on) => ctl.maximize_window(identifier, on),
            WindowAct::OnTop(on) => ctl.keep_window_on_top(identifier, on),
        }
    }

    /// The window went: its menu goes too.
    pub(super) fn window_menu_gone(&mut self, ctl: &mut Ctl) {
        let gone = match self.menu.as_ref().map(|m| &m.owner) {
            Some(Owner::Window(id)) => !self.windows.values().any(|w| w.identifier == *id),
            _ => false,
        };
        if gone {
            self.close_menu(ctl);
        }
    }
}
