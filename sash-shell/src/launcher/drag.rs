// SPDX-License-Identifier: Apache-2.0

//! Moving the launcher's apps with the pointer (design 78): among the pinned ones they
//! make room as it goes; let go over the middle of an app or a folder it goes into a
//! folder; out of an open folder's card it leaves the folder; out of the panel it
//! becomes the compositor's drag to the desktop, with nothing moved here.

use super::*;
use sash_ui::{Paint, theme::Overlay, tree::Decor};

/// How far from an icon's middle letting go means "into a folder" (PROPOSAL: the icon
/// itself, a little smaller).
const ONTO: f64 = 34.0;
/// The moved app's own cell while it is held.
const LEFT_BEHIND: f32 = 0.28;

pub(super) struct Drag {
    pub(super) what: Target,
    /// The app (None: a folder).
    app: Option<usize>,
    /// From the icon's corner to the pointer, and the pointer.
    grab: (f64, f64),
    at: (f64, f64),
    /// The pinned item it would go into a folder with.
    onto: Option<usize>,
    /// The list as it was when the drag began.
    before: Option<Arrangement>,
    picture: Rc<dyn IconSource>,
    node: Option<NodeId>,
}

impl Drag {
    /// The app list was read again: what is held is `what` in it now.
    pub(super) fn follow_app(&mut self, what: Target, new: impl Fn(usize) -> Option<usize>) {
        self.what = what;
        self.app = self.app.and_then(new);
        // Known again when the pointer moves.
        self.onto = None;
    }
}

impl Launcher {
    /// Pointer input before the widgets see it; None: used here.
    pub(super) fn pointer(&mut self, pointer: Pointer, apps: &Apps) -> Option<Pointer> {
        match pointer {
            Pointer::Press { x, y } => {
                let on = self.ui.hit(x, y).and_then(|n| self.target(n));
                if self.renaming.is_some() && on != Some(Target::FolderName) {
                    self.keep_name(apps);
                }
                let card = self.folder.is_some() || self.about.is_some();
                if card && !self.on_card(x, y) && self.on_content(y) {
                    if self.about.take().is_some() {
                        self.rebuild(apps);
                    }
                    self.close_folder(apps);
                    return None;
                }
                self.press = on.filter(|t| self.movable(*t, apps)).map(|t| ((x, y), t));
            }
            Pointer::Motion { x, y } => {
                if self.drag.is_some() {
                    self.drag_to((x, y), apps);
                    return None;
                }
                if let Some(((px, py), what)) = self.press
                    && (x - px).hypot(y - py) >= crate::desktop_items::DRAG_START
                {
                    self.press = None;
                    self.start_drag((px, py), what, apps);
                    self.drag_to((x, y), apps);
                    // No activation when it is let go.
                    return Some(Pointer::Leave);
                }
            }
            Pointer::Release { x, y } => {
                self.press = None;
                if self.drag.is_some() {
                    self.drop_at((x, y), apps);
                    return Some(Pointer::Motion { x, y });
                }
            }
            Pointer::Leave => {
                self.press = None;
                self.cancel_drag(apps);
            }
            Pointer::Menu { .. } => {
                self.press = None;
                if self.drag.is_some() {
                    self.cancel_drag(apps);
                    return None;
                }
            }
            Pointer::Middle { .. } | Pointer::Scroll { .. } | Pointer::ScrollSideways { .. } => {}
        }
        Some(pointer)
    }

    fn on_card(&self, x: f64, y: f64) -> bool {
        self.card
            .and_then(|c| self.ui.drawn_rect(c))
            .is_some_and(|r| r.contains(x as i32, y as i32))
    }

    /// Between the search line and the footer.
    fn on_content(&self, y: f64) -> bool {
        let (_, h) = self.size();
        y > f64::from(SEARCH) && y < f64::from(h as i32 - FOOTER)
    }

    /// Pinned apps and folders move; other apps only to the desktop.
    fn movable(&self, target: Target, _apps: &Apps) -> bool {
        match target {
            Target::Item(_) | Target::Inside(_) => true,
            Target::App(_) => self.drag_out,
            Target::Hit(i) => {
                self.drag_out && matches!(self.results.hits().nth(i), Some(Hit::App(_)))
            }
            _ => false,
        }
    }

    fn start_drag(&mut self, from: (f64, f64), what: Target, apps: &Apps) {
        let mut folder = None;
        let app = match what {
            Target::App(i) | Target::Inside(i) => Some(i),
            Target::Hit(i) => match self.results.hits().nth(i) {
                Some(Hit::App(i)) => Some(*i),
                _ => None,
            },
            Target::Item(at) => match self.items(apps).into_iter().find(|(a, _)| *a == at) {
                Some((_, Cell::App(i))) => Some(i),
                Some((_, Cell::Folder(_, inside))) => {
                    folder = Some(inside);
                    None
                }
                None => return,
            },
            _ => return,
        };
        let picture: Rc<dyn IconSource> = match (app, folder) {
            (Some(i), _) => self.icon(apps, i),
            (None, Some(inside)) => Rc::new(held::Plate {
                fill: self.ui.paint(Paint::Overlay(Overlay::Strong)),
                apps: inside.iter().take(4).map(|i| self.icon(apps, *i)).collect(),
            }),
            _ => return,
        };
        // Held where it was pressed: on the icon of a cell, else its middle.
        let cell = self
            .node_of(what)
            .and_then(|n| self.ui.drawn_rect(n))
            .filter(|r| r.w == CELL.0);
        let grab = cell.map_or((0.5, 0.5), |r| {
            let icon = (r.x + (CELL.0 - ICON) / 2, r.y + 13);
            (
                (from.0 - f64::from(icon.0)) / f64::from(ICON),
                (from.1 - f64::from(icon.1)) / f64::from(ICON),
            )
        });
        let hold = |g: f64| g.clamp(0.0, 1.0) * f64::from(ICON);
        self.drag = Some(Drag {
            what,
            app,
            grab: (hold(grab.0), hold(grab.1)),
            at: from,
            onto: None,
            before: self.arrangement.clone(),
            picture: held::Held::new(picture),
            node: None,
        });
        self.rebuild(apps);
    }

    /// Adds the held icon and dims its cell (part of every rebuild).
    pub(super) fn draw_held(&mut self, _apps: &Apps) {
        let Some(drag) = &self.drag else {
            return;
        };
        let (what, onto, picture) = (drag.what, drag.onto, drag.picture.clone());
        if let Some(cell) = self.node_of(what) {
            self.ui.fade(cell, LEFT_BEHIND, self.now, Duration::ZERO);
        }
        if let Some(cell) = onto.and_then(|at| self.node_of(Target::Item(at))) {
            self.light(cell, true);
        }
        let node = self.ui.add(
            self.over,
            Node::icon(picture).icon_size(held::SIDE).at(0, 0),
        );
        self.ui.set_inert(node, true);
        if let Some(drag) = &mut self.drag {
            drag.node = Some(node);
        }
        self.follow();
    }

    fn light(&mut self, cell: NodeId, on: bool) {
        self.ui.set_decor(
            cell,
            Decor {
                fill: on.then_some(Paint::Overlay(Overlay::Strong)),
                radius: Some(13.0),
                ring: None,
            },
        );
    }

    /// The held icon where the pointer holds it.
    fn follow(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        let Some(node) = drag.node else {
            return;
        };
        let place = |at: f64, grab: f64| (at - grab) as f32 - held::INSET as f32;
        let offset = (place(drag.at.0, drag.grab.0), place(drag.at.1, drag.grab.1));
        self.ui.lift(Some((node, offset)));
    }

    fn outside(&self, (x, y): (f64, f64)) -> bool {
        let (w, h) = self.size();
        x < 0.0 || y < 0.0 || x >= f64::from(w) || y >= f64::from(h)
    }

    fn drag_to(&mut self, at: (f64, f64), apps: &Apps) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        drag.at = at;
        let (what, app, onto) = (drag.what, drag.app, drag.onto);
        if self.outside(at) {
            if let Some(app) = app.filter(|_| self.drag_out) {
                // The desktop's from here; nothing moves in the launcher.
                self.cancel_drag(apps);
                self.pending.push(Request::Drag(app));
                return;
            }
            self.follow();
            return;
        }
        if let Target::Item(from) = what {
            let (new_onto, to) = self.place_under(at, from, app.is_some(), apps);
            if let Some(to) = to {
                self.arranged(apps).move_item(from, to);
                if let Some(drag) = &mut self.drag {
                    (drag.what, drag.onto) = (Target::Item(to), None);
                }
                self.glide(apps, |l, apps| l.rebuild(apps));
                return;
            }
            if new_onto != onto {
                for (cell, on) in [(onto, false), (new_onto, true)] {
                    if let Some(n) = cell.and_then(|a| self.node_of(Target::Item(a))) {
                        self.light(n, on);
                    }
                }
                if let Some(drag) = &mut self.drag {
                    drag.onto = new_onto;
                }
            }
        }
        self.follow();
    }

    /// What is under the pointer for pinned item `from`: the item whose middle it is
    /// over (an app goes into a folder there), else the place it would move to.
    fn place_under(
        &self,
        (x, y): (f64, f64),
        from: usize,
        app: bool,
        apps: &Apps,
    ) -> (Option<usize>, Option<usize>) {
        let shown: Vec<usize> = self.items(apps).iter().map(|(a, _)| *a).collect();
        for (&at, &node) in shown.iter().zip(&self.cells) {
            let Some(r) = self.ui.tree().get(node).map(|n| n.rect()) else {
                continue;
            };
            if !r.contains(x as i32, y as i32) {
                continue;
            }
            if at == from {
                return (None, None);
            }
            let middle = (
                f64::from(r.x) + f64::from(r.w) / 2.0,
                f64::from(r.y) + 13.0 + f64::from(ICON) / 2.0,
            );
            if app && (x - middle.0).hypot(y - middle.1) <= ONTO {
                return (Some(at), None);
            }
            // Before or after it, in the list without the held one.
            let without = if from < at { at - 1 } else { at };
            let to = if x < middle.0 { without } else { without + 1 };
            return (None, (to != from).then_some(to));
        }
        (None, None)
    }

    fn drop_at(&mut self, at: (f64, f64), apps: &Apps) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.ui.lift(None);
        match (drag.what, drag.app) {
            (Target::Item(from), _) => {
                let moved = match drag.onto {
                    Some(onto) => self.arranged(apps).drop_on(from, onto).is_some(),
                    None => self.arrangement != drag.before,
                };
                if moved {
                    self.changed(apps);
                } else {
                    self.rebuild(apps);
                }
            }
            (Target::Inside(i), _) => self.drop_inside(at, i, apps),
            _ => self.rebuild(apps),
        }
    }

    /// An app of the open folder let go: at another's place, or out of the card.
    fn drop_inside(&mut self, (x, y): (f64, f64), app: usize, apps: &Apps) {
        let entry = apps.entries.get(app);
        let (Some(folder), Some(id)) = (self.folder, entry.map(|e| e.id.clone())) else {
            self.rebuild(apps);
            return;
        };
        if !self.on_card(x, y) {
            if self.arranged(apps).take_out(folder, &id) {
                self.changed(apps);
                self.close_folder(apps);
            }
            return;
        }
        let place = |node: NodeId| self.cells.iter().position(|&c| c == node);
        let to = self.ui.hit(x, y).and_then(place);
        let from = self.node_of(Target::Inside(app)).and_then(place);
        let by = match (from, to) {
            (Some(from), Some(to)) => to as isize - from as isize,
            _ => 0,
        };
        if by != 0 && self.arranged(apps).move_in_folder(folder, &id, by) {
            self.changed(apps);
        } else {
            self.rebuild(apps);
        }
    }

    /// Ends a drag with the list as it was.
    pub(super) fn cancel_drag(&mut self, apps: &Apps) {
        if let Some(drag) = self.drag.take() {
            self.ui.lift(None);
            self.arrangement = drag.before;
            self.rebuild(apps);
        }
    }

    /// Runs `change` (which rebuilds the cells) and lets each cell glide from where it
    /// was drawn to its new place; at once with Animations off.
    pub(super) fn glide(&mut self, apps: &Apps, change: impl FnOnce(&mut Self, &Apps)) {
        let was: Vec<(CellKey, Rect)> = self.drawn_cells(apps);
        change(self, apps);
        if !self.animate {
            return;
        }
        let held = self.drag.as_ref().map(|d| d.what);
        let targets = self.targets.clone();
        for (node, target) in targets {
            if Some(target) == held {
                continue;
            }
            let (Some(key), Some(now)) = (self.cell_key(target, apps), self.ui.drawn_rect(node))
            else {
                continue;
            };
            if let Some((_, old)) = was.iter().find(|(k, _)| *k == key) {
                let by = (old.x - now.x, old.y - now.y);
                if by != (0, 0) {
                    self.ui.slide_by(node, by, self.now, GLIDE);
                }
            }
        }
    }

    fn drawn_cells(&self, apps: &Apps) -> Vec<(CellKey, Rect)> {
        self.targets
            .iter()
            .filter_map(|&(n, t)| Some((self.cell_key(t, apps)?, self.ui.drawn_rect(n)?)))
            .collect()
    }

    /// What a cell shows, whatever its place.
    fn cell_key(&self, target: Target, apps: &Apps) -> Option<CellKey> {
        match target {
            Target::Inside(i) => Some(CellKey(i, true)),
            Target::Item(at) => match self.items(apps).into_iter().find(|(a, _)| *a == at)?.1 {
                Cell::App(i) => Some(CellKey(i, false)),
                Cell::Folder(_, inside) => Some(CellKey(*inside.first()?, false)),
            },
            _ => None,
        }
    }
}

#[derive(PartialEq, Eq)]
struct CellKey(usize, bool);
