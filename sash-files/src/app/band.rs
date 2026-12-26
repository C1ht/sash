// SPDX-License-Identifier: Apache-2.0

//! The box drawn by dragging on empty space (docs/design.md, "FILES"): it selects what
//! it touches; with Ctrl or Shift what was selected stays. It does not scroll.

use std::collections::BTreeSet;

use sash_ui::{
    Rect,
    tree::{Node, NodeId, Paint, Size},
};

use super::{FilesApp, Target, actions::DRAG_START, within};

pub(super) struct Band {
    from: (f64, f64),
    to: (f64, f64),
    /// Moved far enough to be a box.
    drawn: bool,
    /// Selected before it.
    kept: BTreeSet<usize>,
    node: Option<NodeId>,
}

impl Band {
    fn rect(&self) -> Rect {
        let (x0, x1) = (self.from.0.min(self.to.0), self.from.0.max(self.to.0));
        let (y0, y1) = (self.from.1.min(self.to.1), self.from.1.max(self.to.1));
        Rect::new(
            x0 as i32,
            y0 as i32,
            ((x1 - x0) as i32).max(1),
            ((y1 - y0) as i32).max(1),
        )
    }
}

impl FilesApp {
    /// Where the files are.
    fn files_rect(&self) -> Option<Rect> {
        let node = self.content_node?;
        self.ui.tree().get(node).map(|n| n.rect())
    }

    /// A press on the files' empty space: nothing is selected any more, and a box may
    /// start.
    pub(super) fn band_press(&mut self, x: f64, y: f64) {
        if !self.files_rect().is_some_and(|r| within(r, x, y)) {
            return;
        }
        let keep = self.modifiers.ctrl || self.modifiers.shift;
        if !keep {
            self.selected.clear();
            self.cursor = None;
            self.anchor = None;
        }
        self.told();
        self.band = Some(Band {
            from: (x, y),
            to: (x, y),
            drawn: false,
            kept: self.selected.clone(),
            node: None,
        });
        self.rebuild();
    }

    /// Motion with the press held; true while a box is drawn.
    pub(super) fn band_motion(&mut self, x: f64, y: f64) -> bool {
        let Some(area) = self.files_rect() else {
            return false;
        };
        let Some(band) = &mut self.band else {
            return false;
        };
        band.to = (
            x.clamp(f64::from(area.x), f64::from(area.x + area.w)),
            y.clamp(f64::from(area.y), f64::from(area.y + area.h)),
        );
        let first = !band.drawn;
        if first && (x - band.from.0).hypot(y - band.from.1) < DRAG_START {
            return false;
        }
        band.drawn = true;
        let rect = band.rect();
        let node = band.node;
        let mut selected = band.kept.clone();
        for (node, target) in &self.targets {
            if let Target::Item(i) = target
                && let Some(n) = self.ui.tree().get(*node)
                && !n.rect().intersect(&rect).is_empty()
            {
                selected.insert(*i);
            }
        }
        if first || selected != self.selected {
            self.selected = selected;
            self.cursor = self.selected.last().copied();
            self.anchor = self.cursor;
            self.rebuild();
        } else if let Some(node) = node {
            self.ui.set_at(node, rect.x - area.x, rect.y - area.y);
            self.ui.set_width(node, Size::Fixed(rect.w));
            self.ui.set_height(node, Size::Fixed(rect.h));
        }
        true
    }

    /// The release (or the pointer leaving): the box goes, what it selected stays.
    pub(super) fn band_end(&mut self) -> bool {
        let Some(band) = self.band.take() else {
            return false;
        };
        if band.drawn {
            self.rebuild();
        }
        band.drawn
    }

    pub(super) fn build_band(&mut self, files: NodeId) {
        let origin = (self.side_width(), super::view::BAR + self.tab_row());
        let Some(band) = self.band.as_mut().filter(|b| b.drawn) else {
            return;
        };
        let r = band.rect();
        band.node = Some(
            self.ui.add(
                files,
                Node::row()
                    .width(Size::Fixed(r.w))
                    .height(Size::Fixed(r.h))
                    .fill(Paint::AccentAt(12))
                    .ring(Paint::AccentAt(60), 1.0)
                    .at(r.x - origin.0, r.y - origin.1),
            ),
        );
    }
}
