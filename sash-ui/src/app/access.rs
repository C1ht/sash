// SPDX-License-Identifier: Apache-2.0

//! The runtime's side of screen readers (owner, 2026-12-20, "Accessibility"; a11y.rs):
//! a bridge per exposed window or layer surface, its popups as subtrees, AccessKit's
//! messages from a calloop channel, and trees sent after a surface was drawn (what a
//! screen reader would see changed).

use std::collections::{HashMap, HashSet};

use smithay_client_toolkit::reexports::calloop::channel;

use super::{App, Command, Event, Inner, Role, SurfaceId};
use crate::{
    a11y::{self, Bridge, Message, Part},
    input::Input,
};

/// Bridges and what they need, only in a process that called `a11y::enable`.
pub(super) struct Access {
    sender: channel::Sender<Message>,
    bridges: HashMap<SurfaceId, Bridge>,
    /// Each popup's parent surface.
    popup_parents: HashMap<SurfaceId, SurfaceId>,
    /// Roots whose tree may have changed since it was last sent.
    dirty: HashSet<SurfaceId>,
}

impl Access {
    pub(super) fn new(sender: channel::Sender<Message>) -> Self {
        Self {
            sender,
            bridges: HashMap::new(),
            popup_parents: HashMap::new(),
            dirty: HashSet::new(),
        }
    }

    /// `surface` is being drawn: what it shows may have changed.
    pub(super) fn drawn(&mut self, surface: SurfaceId) {
        let root = self.root_of(surface);
        self.dirty.insert(root);
    }

    fn root_of(&self, surface: SurfaceId) -> SurfaceId {
        self.popup_parents.get(&surface).copied().unwrap_or(surface)
    }
}

impl<A: App> Inner<A> {
    /// A popup was made on `parent`.
    pub(super) fn access_popup(&mut self, popup: SurfaceId, parent: SurfaceId) {
        if let Some(access) = &mut self.access {
            access.popup_parents.insert(popup, parent);
        }
    }

    /// `surface` is drawn (or its keyboard focus changed): its tree may have changed.
    pub(super) fn access_dirty(&mut self, surface: SurfaceId) {
        if let Some(access) = &mut self.access {
            let root = access.root_of(surface);
            access.dirty.insert(root);
        }
    }

    /// The keyboard entered (`focused`) or left `surface`.
    pub(super) fn access_keyboard(&mut self, surface: SurfaceId, focused: bool) {
        let Some(access) = &mut self.access else {
            return;
        };
        let root = access.root_of(surface);
        for (id, bridge) in &mut access.bridges {
            if *id == root {
                bridge.window_focus(focused);
            } else if focused {
                bridge.window_focus(false);
            }
        }
        access.dirty.insert(root);
    }

    /// A message from AccessKit's thread.
    pub(super) fn access_message(&mut self, message: Message) {
        let Some(access) = &mut self.access else {
            return;
        };
        match message {
            Message::Activated(root) => {
                access.dirty.insert(root);
            }
            Message::Deactivated(root) => {
                if let Some(bridge) = access.bridges.get_mut(&root) {
                    bridge.deactivated();
                }
            }
            Message::Action(root, request) => {
                let popups = self.popups_of(root);
                let plan = {
                    let Some(own) = self.app.accessible(root) else {
                        return;
                    };
                    let extra: Vec<_> = popups
                        .iter()
                        .filter_map(|p| self.app.accessible(*p))
                        .collect();
                    let mut parts = vec![Part {
                        ui: own.ui,
                        name: None,
                    }];
                    parts.extend(extra.iter().map(|p| Part {
                        ui: p.ui,
                        name: Some(&p.name),
                    }));
                    a11y::plan(&request, &own.name, &parts)
                };
                let Some(plan) = plan else { return };
                let surface = if plan.part == 0 {
                    root
                } else {
                    popups[plan.part - 1]
                };
                if plan.focus || plan.scroll {
                    if let Some(ui) = self.app.accessible_mut(surface) {
                        a11y::apply(ui, &plan);
                    }
                    self.run(Command::Damage(surface, None));
                }
                for key in plan.keys {
                    let now = self.now();
                    self.tell(Event::Input {
                        surface,
                        input: Input::Key(key),
                        now,
                    });
                }
                self.access_dirty(root);
            }
        }
    }

    /// The popups on `root` the app exposes, oldest first.
    fn popups_of(&self, root: SurfaceId) -> Vec<SurfaceId> {
        let Some(access) = &self.access else {
            return Vec::new();
        };
        let mut popups: Vec<SurfaceId> = access
            .popup_parents
            .iter()
            .filter(|(popup, parent)| {
                **parent == root
                    && self.surfaces.contains_key(popup)
                    && self.app.accessible(**popup).is_some()
            })
            .map(|(popup, _)| *popup)
            .collect();
        popups.sort_unstable();
        popups
    }

    /// Tells sash-wm whether a password field of this app has the keyboard (the screen
    /// reader then hears no typed characters; sash_settings_v1 version 2): the app said
    /// so (`Ctl::set_secure_input`), or the keyboard's surface, as the app exposes it,
    /// has a masked text field focused.
    pub(super) fn secure_update(&mut self) {
        let found = self
            .keyboard_on
            .and_then(|s| self.app.accessible(s))
            .is_some_and(|a| a.ui.masked_field_focused());
        let secure = self.secure_asked || found;
        if secure == self.secure_sent {
            return;
        }
        if let Some(settings) = &self.settings
            && smithay_client_toolkit::reexports::client::Proxy::version(settings) >= 2
        {
            settings.set_secure_input(u32::from(secure));
        }
        self.secure_sent = secure;
    }

    /// Sends the trees of the roots drawn since the last call (nothing is built while no
    /// screen reader listens: AccessKit calls back only when active).
    pub(super) fn access_update(&mut self) {
        let Some(access) = &mut self.access else {
            return;
        };
        // Surfaces gone take their bridge and popup entry with them.
        let surfaces = &self.surfaces;
        access.bridges.retain(|id, _| surfaces.contains_key(id));
        access
            .popup_parents
            .retain(|popup, parent| surfaces.contains_key(popup) && surfaces.contains_key(parent));
        if access.dirty.is_empty() {
            return;
        }
        let dirty: Vec<SurfaceId> = access.dirty.drain().collect();
        for root in dirty {
            let is_root = self
                .surfaces
                .get(&root)
                .is_some_and(|s| !matches!(s.layer, Role::Popup(_)));
            let exposed = is_root && self.app.accessible(root).is_some();
            let Some(access) = &mut self.access else {
                return;
            };
            if !exposed {
                access.bridges.remove(&root);
                continue;
            }
            if !access.bridges.contains_key(&root) {
                let sender = access.sender.clone();
                let mut bridge = Bridge::new(root, move |m| {
                    let _ = sender.send(m);
                });
                // The keyboard may have entered before the first drawing.
                if self.keyboard_on.map(|k| access.root_of(k)) == Some(root) {
                    bridge.window_focus(true);
                }
                access.bridges.insert(root, bridge);
            }
            let popups = self.popups_of(root);
            let focus_part = self
                .keyboard_on
                .and_then(|k| popups.iter().position(|p| *p == k))
                .map_or(0, |i| i + 1);
            let Some(own) = self.app.accessible(root) else {
                continue;
            };
            let mut parts = vec![Part {
                ui: own.ui,
                name: None,
            }];
            let names: Vec<_> = popups
                .iter()
                .filter_map(|p| self.app.accessible(*p))
                .collect();
            for p in &names {
                parts.push(Part {
                    ui: p.ui,
                    name: Some(&p.name),
                });
            }
            if let Some(bridge) = self.access.as_mut().and_then(|a| a.bridges.get_mut(&root)) {
                bridge.update(&own.name, own.dialog, &parts, focus_part);
            }
        }
    }
}
