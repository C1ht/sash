// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the window switcher (crate::switcher): sash-wm's switcher
//! events show, move and hide the panel; the panel reports where the previews go;
//! pointing at a window selects it and a click switches to it.

use sash_ui::{
    Input,
    app::{Ctl, SurfaceId, SwitcherWindow},
    input::Pointer,
};

use super::Shell;
use crate::switcher::{self, Entry, Panel};

pub(super) struct SwitcherSurface {
    pub surface: SurfaceId,
    pub panel: Panel,
    /// Configured at the panel's size (the previews can be reported).
    configured: bool,
    /// Where the pointer was first seen: only a real motion from there selects (a
    /// pointer resting where the panel appears selects nothing).
    pointer_from: Option<(f64, f64)>,
    pointed: Option<usize>,
}

impl Shell {
    /// sash_shell_v1.switcher_show: the panel for these windows (made, or made again
    /// when the list changed).
    pub(super) fn show_switcher(
        &mut self,
        windows: Vec<SwitcherWindow>,
        selected: usize,
        ctl: &mut Ctl,
    ) {
        let entries: Vec<Entry> = windows
            .iter()
            .map(|w| {
                let known = self.windows.values().find(|v| v.identifier == w.identifier);
                let app = known.and_then(|v| self.apps.for_app_id(&v.app_id));
                Entry {
                    title: known.map(|v| v.title.clone()).unwrap_or_default(),
                    icon: self.dock().icon_for(&self.apps, app),
                    size: (w.width, w.height),
                }
            })
            .collect();
        // The screen in use: less the dock's zone when it stands at a side.
        let screen = if self.wallpaper_size.0 > 0 {
            let dock = match self.dock().side {
                crate::dock::Side::Bottom => 0,
                _ => self.dock().zone(),
            };
            self.wallpaper_size.0 as i32 - dock
        } else {
            i32::MAX / 4
        };
        let panel = Panel::new(self.theme, self.glass(), entries, selected, screen);
        let size = panel.size();
        match &mut self.switcher {
            Some(s) => {
                let resized = s.panel.size() != size;
                s.panel = panel;
                s.pointed = None;
                let surface = s.surface;
                if resized {
                    // The previews wait for the configure at the new size (the
                    // surface is centred: its origin moves too).
                    s.configured = false;
                    ctl.resize(surface, size, 0);
                } else {
                    self.switcher_flush(surface, ctl);
                }
            }
            None => {
                let surface = ctl.create_layer(switcher::spec(size));
                self.switcher = Some(SwitcherSurface {
                    surface,
                    panel,
                    configured: false,
                    pointer_from: None,
                    pointed: None,
                });
            }
        }
    }

    /// sash_shell_v1.switcher_select.
    pub(super) fn switcher_selected(&mut self, selected: usize, ctl: &mut Ctl) {
        let Some(s) = &mut self.switcher else {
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
            self.switcher_flush(surface, ctl);
        }
    }

    /// sash_shell_v1.switcher_hide.
    pub(super) fn hide_switcher(&mut self, ctl: &mut Ctl) {
        if let Some(s) = self.switcher.take() {
            self.blurred.remove(&s.surface);
            ctl.destroy(s.surface);
        }
    }

    pub(super) fn switcher_surface(&self) -> Option<SurfaceId> {
        self.switcher.as_ref().map(|s| s.surface)
    }

    pub(super) fn switcher_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        let Some(s) = &mut self.switcher else {
            return;
        };
        // An old configure (before a resize) is not the panel's size yet.
        if size != s.panel.size() {
            return;
        }
        s.configured = true;
        sash_ui::View::configure(&mut s.panel.ui, size);
        let surface = s.surface;
        self.switcher_flush(surface, ctl);
    }

    /// The panel drawn again, the previews and the glass reported.
    fn switcher_flush(&mut self, surface: SurfaceId, ctl: &mut Ctl) {
        let Some(s) = &mut self.switcher else {
            return;
        };
        if !s.configured {
            return;
        }
        ctl.damage_all(surface);
        ctl.set_switcher_previews(surface, s.panel.previews());
        let size = s.panel.size();
        self.blur(Some(surface), size, switcher::RADIUS as u32, ctl);
    }

    pub(super) fn switcher_input(&mut self, input: Input, ctl: &mut Ctl) {
        let Some(s) = &mut self.switcher else {
            return;
        };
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
                        ctl.switcher_point(i);
                    }
                }
            }
            Input::Pointer(Pointer::Press { x, y }) => {
                if let Some(i) = s.panel.item_at(x, y) {
                    ctl.switcher_choose(i);
                }
            }
            Input::Pointer(Pointer::Leave) => {
                s.pointed = None;
            }
            _ => {}
        }
    }
}
