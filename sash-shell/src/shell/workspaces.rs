// SPDX-License-Identifier: Apache-2.0

//! The shell's side of workspaces (owner, 2026-12-16; steps W2 and W3): what sash-wm
//! says about them (sash_shell_v1 version 16) reaches the dock (its capsule and the
//! hollow dot), the menus (Move to workspace N) and the workspace switcher's panel
//! (crate::workspace_switcher), which reports where its cards go; while it is held,
//! pointing at a card selects it and a click switches there.

use sash_ui::{
    Input,
    app::{Ctl, SurfaceId},
    input::Pointer,
};

use super::Shell;
use crate::workspace_switcher::{self, Card, Panel};

pub(super) struct WorkspaceSurface {
    pub surface: SurfaceId,
    pub panel: Panel,
    /// Configured at the panel's size (the cards can be reported).
    configured: bool,
    /// Where the pointer was first seen: only a real motion from there selects.
    pointer_from: Option<(f64, f64)>,
    pointed: Option<usize>,
}

impl Shell {
    /// sash_shell_v1.workspaces.
    pub(super) fn workspaces_told(&mut self, count: usize, active: usize) {
        self.workspaces = Some((count, active));
        self.docks[0].dock.set_workspaces(count, active);
    }

    /// sash_shell_v1.window_workspace (before the window is known: kept until it is).
    pub(super) fn window_workspace_told(&mut self, identifier: String, workspace: usize) {
        match self
            .windows
            .values_mut()
            .find(|w| w.identifier == identifier)
        {
            Some(w) => w.workspace = workspace,
            None => {
                // Bounded like early_states: sash-wm sends each window once.
                if self.early_workspaces.len() < super::EARLY_WINDOWS
                    || self.early_workspaces.contains_key(&identifier)
                {
                    self.early_workspaces.insert(identifier, workspace);
                }
            }
        }
    }

    /// The cards: each workspace's apps by name (a window of no known app by its
    /// title), the most recently focused first, each app once.
    fn workspace_cards(&self, count: usize) -> Vec<Card> {
        let mut cards = vec![Card::default(); count];
        let mut wins: Vec<&crate::dock::Win> = self.windows.values().collect();
        wins.sort_by_key(|w| std::cmp::Reverse(w.focused_at));
        let mut seen: Vec<Vec<Option<usize>>> = vec![Vec::new(); count];
        for w in wins {
            let Some(card) = cards.get_mut(w.workspace) else {
                continue;
            };
            let app = self.apps.for_app_id(&w.app_id);
            if app.is_some() && seen[w.workspace].contains(&app) {
                continue;
            }
            seen[w.workspace].push(app);
            let name = match app {
                Some(i) => self.apps.entries[i].name.clone(),
                None if w.title.is_empty() => sash_text::ClientText::from("Window"),
                None => w.title.clone(),
            };
            card.apps.push(name);
        }
        cards
    }

    /// sash_shell_v1.workspace_switcher_show: the panel (made, or made again).
    pub(super) fn show_workspace_switcher(
        &mut self,
        selected: usize,
        screen: (i32, i32),
        held: bool,
        ctl: &mut Ctl,
    ) {
        let (count, active) = self.workspaces.unwrap_or((1, 0));
        let cards = self.workspace_cards(count.max(1));
        // The screen in use: less the dock's zone when it stands at a side.
        let width = if self.wallpaper_size.0 > 0 {
            let dock = match self.dock().side {
                crate::dock::Side::Bottom => 0,
                _ => self.dock().zone(),
            };
            self.wallpaper_size.0 as i32 - dock
        } else {
            screen.0
        };
        let panel = Panel::new(
            self.theme,
            self.glass(),
            cards,
            active,
            selected,
            held,
            screen,
            width,
        );
        let size = panel.size();
        match &mut self.workspace_switcher {
            Some(s) => {
                let resized = s.panel.size() != size;
                s.panel = panel;
                s.pointed = None;
                let surface = s.surface;
                if resized {
                    s.configured = false;
                    ctl.resize(surface, size, 0);
                } else {
                    self.workspace_switcher_flush(surface, ctl);
                }
            }
            None => {
                let surface = ctl.create_layer(workspace_switcher::spec(size));
                self.workspace_switcher = Some(WorkspaceSurface {
                    surface,
                    panel,
                    configured: false,
                    pointer_from: None,
                    pointed: None,
                });
            }
        }
    }

    /// sash_shell_v1.workspace_switcher_select.
    pub(super) fn workspace_switcher_selected(&mut self, selected: usize, ctl: &mut Ctl) {
        let Some(s) = &mut self.workspace_switcher else {
            return;
        };
        let before = s.panel.size();
        s.panel.select(selected);
        let size = s.panel.size();
        let surface = s.surface;
        if size != before {
            s.configured = false;
            ctl.resize(surface, size, 0);
        } else {
            self.workspace_switcher_flush(surface, ctl);
        }
    }

    /// sash_shell_v1.workspace_switcher_hide.
    pub(super) fn hide_workspace_switcher(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.workspace_switcher.take() {
            self.blurred.remove(&s.surface);
            ctl.destroy(s.surface);
        }
    }

    pub(super) fn workspace_switcher_surface(&self) -> Option<SurfaceId> {
        self.workspace_switcher.as_ref().map(|s| s.surface)
    }

    pub(super) fn workspace_switcher_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        let Some(s) = &mut self.workspace_switcher else {
            return;
        };
        if size != s.panel.size() {
            return;
        }
        s.configured = true;
        sash_ui::View::configure(&mut s.panel.ui, size);
        let surface = s.surface;
        self.workspace_switcher_flush(surface, ctl);
    }

    /// The panel drawn again, the cards and the glass reported.
    fn workspace_switcher_flush(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        let Some(s) = &mut self.workspace_switcher else {
            return;
        };
        if !s.configured {
            return;
        }
        ctl.damage_all(surface);
        ctl.set_workspace_previews(surface, s.panel.previews());
        let size = s.panel.size();
        self.blur(Some(surface), size, crate::switcher::RADIUS as u32, ctl);
    }

    pub(super) fn workspace_switcher_input(&mut self, input: Input, ctl: &mut Ctl) {
        let Some(s) = &mut self.workspace_switcher else {
            return;
        };
        // A glimpse (after mod+1 to mod+9) takes no input.
        if !s.panel.held {
            return;
        }
        match input {
            Input::Pointer(Pointer::Motion { x, y }) => {
                let Some(from) = s.pointer_from else {
                    s.pointer_from = Some((x, y));
                    return;
                };
                if from == (x, y) {
                    return;
                }
                let at = s.panel.item_at(x, y);
                if at.is_some() && at != s.pointed {
                    s.pointed = at;
                    if let Some(i) = at {
                        ctl.workspace_switcher_point(i);
                    }
                }
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                if let Some(i) = s.panel.item_at(x, y) {
                    ctl.workspace_switcher_choose(i);
                }
            }
            Input::Pointer(Pointer::Leave) => {
                s.pointed = None;
            }
            _ => {}
        }
    }
}
