// SPDX-License-Identifier: Apache-2.0

//! The fill of a segmented control (docs/design.md, "SEGMENTED CONTROL"): one box under
//! the segments that slides from the old choice to the new one, in place and in width,
//! while the names fade between their two levels. Like a switch's knob it goes on when
//! its page is built again, and a page just opened shows it at rest.

use std::time::Duration;

use super::Ui;
use crate::{
    anim::Tween,
    canvas::{Canvas, Color, to_device},
    geometry::Rect,
    tree::{Container, Kind, Node, NodeId, Text},
};

/// A box from the group's corner: left, top, right, bottom (logical pixels).
type Edges = (f32, f32, f32, f32);

/// What is drawn of a group that was drawn at least once, or built again for one that was.
pub(super) struct Fill {
    chosen: Option<usize>,
    at: Tween<Edges>,
    /// How much of the chosen look each name has, 0 to 1. By time and not by place: a
    /// name passed over stays quiet.
    inks: Vec<Tween<f32>>,
    /// No frame has shown its last change yet: it sets out with the one that does.
    waiting: bool,
    /// The clock was moved since that change.
    set_out: bool,
}

impl Fill {
    fn at_rest(chosen: Option<usize>, edges: Edges, count: usize) -> Self {
        let ink = |i| Tween::at(f32::from(chosen == Some(i)));
        Self {
            chosen,
            at: Tween::at(edges),
            inks: (0..count).map(ink).collect(),
            waiting: false,
            set_out: false,
        }
    }

    fn running(&self, now: Duration) -> bool {
        self.at.running(now) || self.inks.iter().any(|t| t.running(now))
    }

    fn follow(&mut self, chosen: Option<usize>, edges: Edges, count: usize, now: Duration) {
        self.inks.truncate(count);
        self.inks.resize(count, Tween::at(0.0));
        if chosen == self.chosen {
            // The same choice, elsewhere or wider (another text size): no slide for that.
            self.at.aim(edges, now);
            return;
        }
        // From no choice, or to none, there is nothing to slide between.
        if self.chosen.is_some() && chosen.is_some() {
            self.at.follow(edges, now);
        } else {
            self.at.jump(edges);
        }
        for (i, ink) in self.inks.iter_mut().enumerate() {
            ink.follow(f32::from(chosen == Some(i)), now);
        }
        self.chosen = chosen;
        (self.waiting, self.set_out) = (true, false);
    }

    fn set_out(&mut self, now: Duration) {
        self.at.set_out(now);
        for ink in &mut self.inks {
            ink.set_out(now);
        }
        self.set_out = true;
    }
}

/// A group taken away before its page was drawn again.
pub(super) struct GoneFill {
    name: Text,
    rect: Rect,
    fill: Fill,
}

pub(super) fn is_group(node: &Node) -> bool {
    matches!(&node.kind, Kind::Container(c) if c.segments.is_some())
}

impl Ui {
    /// The choice of a group, the edges of its segment and how many there are.
    fn segments_of(&self, group: NodeId) -> Option<(Option<usize>, Edges, usize)> {
        let node = self.tree.get(group).filter(|n| is_group(n))?;
        let chosen = node
            .children()
            .iter()
            .position(|&c| self.is_on(c) == Some(true));
        let at = chosen.and_then(|i| self.tree.get(node.children()[i]));
        let edges = at.map_or((0.0, 0.0, 0.0, 0.0), |n| {
            let (f, g) = (n.frame, node.frame);
            (
                (f.x - g.x) as f32,
                (f.y - g.y) as f32,
                (f.right() - g.x) as f32,
                (f.bottom() - g.y) as f32,
            )
        });
        Some((chosen, edges, node.children().len()))
    }

    /// A segment was chosen or left (`set_checked`): its group is drawn again.
    pub(super) fn segment_changed(&mut self, id: NodeId) {
        let group = self.tree.get(id).and_then(Node::parent);
        if let Some(rect) = group
            .and_then(|g| self.tree.get(g))
            .filter(|n| is_group(n))
            .map(Node::rect)
        {
            self.fills_stale = true;
            self.mark(rect);
        }
    }

    /// Before a group is taken away: where its fill is, for the same one of the page
    /// built again.
    pub(super) fn keep_fill(&mut self, id: NodeId) {
        let Some(fill) = self.fills.remove(&id) else {
            return;
        };
        if let Some(node) = self.tree.get(id)
            && let Some(name) = node.name()
            && node.rect.w > 0
        {
            self.fills_gone.push(GoneFill {
                name: name.clone(),
                rect: node.rect,
                fill,
            });
        }
    }

    /// After the page was laid out: a group built again where one of its name stood goes
    /// on with that one's fill. Its row or its column is the same; along the other way it
    /// may have moved (a dock grows from its middle).
    pub(super) fn carry_fills(&mut self) {
        self.fills_stale = true;
        let mut new = std::mem::take(&mut self.fills_new);
        new.retain(|&id| {
            let Some(node) = self.tree.get(id) else {
                return false;
            };
            let (Some(name), rect) = (node.name(), node.rect) else {
                return false;
            };
            let away = |g: &GoneFill| (g.rect.x - rect.x).abs() + (g.rect.y - rect.y).abs();
            let same = self
                .fills_gone
                .iter()
                .enumerate()
                .filter(|(_, g)| g.name == *name && (g.rect.x == rect.x || g.rect.y == rect.y));
            let Some((i, _)) = same.min_by_key(|(_, g)| away(g)) else {
                return true;
            };
            let gone = self.fills_gone.swap_remove(i);
            self.fills.insert(id, gone.fill);
            false
        });
        self.fills_new = new;
    }

    /// Every fill heads for the choice its group has now. Done once for all changes since
    /// the last frame: between "this one is not chosen" and "that one is" nothing is.
    pub(super) fn follow_choices(&mut self) {
        if !std::mem::take(&mut self.fills_stale) {
            return;
        }
        let now = self.now;
        for id in self.fills.keys().copied().collect::<Vec<_>>() {
            let Some((chosen, edges, count)) = self.segments_of(id) else {
                self.fills.remove(&id);
                continue;
            };
            if let Some(fill) = self.fills.get_mut(&id) {
                fill.follow(chosen, edges, count, now);
            }
        }
    }

    /// Whether a fill is on its way, or will be with the next frame.
    pub(super) fn fills_running(&self) -> bool {
        self.fills.iter().any(|(id, f)| {
            f.running(self.now)
                || self.fills_stale
                    && crate::scroll::animations()
                    && self.segments_of(*id).is_some_and(|s| s.0 != f.chosen)
        })
    }

    /// The part of `advance`: what moved between two times is drawn again.
    pub(super) fn mark_fills(&mut self, then: Duration) {
        let moving = self.fills.iter().filter(|(_, f)| f.running(then));
        for id in moving.map(|(&id, _)| id).collect::<Vec<_>>() {
            if let Some(rect) = self.tree.get(id).map(Node::rect) {
                self.mark(rect);
            }
        }
    }

    pub(super) fn set_out_fills(&mut self) {
        for fill in self.fills.values_mut().filter(|f| f.waiting) {
            fill.set_out(self.now);
        }
    }

    /// The last changes are shown: with a frame, or `drawn` after the clock was moved.
    pub(super) fn fills_shown(&mut self, drawn: bool) {
        for fill in self.fills.values_mut() {
            fill.waiting &= drawn && !fill.set_out;
        }
    }

    /// Where the fill of a segmented control is drawn, from the group's corner (logical:
    /// left, top, right, bottom); None without a choice.
    pub fn drawn_fill(&self, group: NodeId) -> Option<(f32, f32, f32, f32)> {
        match self.fills.get(&group) {
            Some(f) => f.chosen.map(|_| f.at.value(self.now)),
            None => self
                .segments_of(group)
                .and_then(|(chosen, edges, _)| chosen.map(|_| edges)),
        }
    }

    /// How much of the chosen look segment `id`'s name is drawn with, 0 to 1; None when it
    /// is not a segment.
    pub fn drawn_ink(&self, id: NodeId) -> Option<f32> {
        let group = self.tree.get(id)?.parent()?;
        let node = self.tree.get(group).filter(|n| is_group(n))?;
        let fill = self.fills.get(&group);
        let at = node.children().iter().position(|&c| c == id)?;
        let moving = fill.and_then(|f| f.inks.get(at));
        Some(moving.map_or_else(
            || f32::from(self.is_on(id) == Some(true)),
            |t| t.value(self.now),
        ))
    }

    /// The colour of what segment `parent` holds; None for anything else.
    pub(super) fn segment_color(&self, parent: Option<NodeId>) -> Option<Color> {
        let parent = parent?;
        let group = self.tree.get(parent)?.parent()?;
        let Kind::Container(c) = &self.tree.get(group)?.kind else {
            return None;
        };
        let look = c.segments?;
        let ink = self.drawn_ink(parent)?;
        let (off, on) = (self.drawn.text(look.off), self.drawn.text(look.on));
        Some(off.mix(on, ink))
    }

    /// The fill, over the group's own and under its segments.
    pub(super) fn draw_fill(&mut self, canvas: &mut Canvas, id: NodeId, c: &Container, rect: Rect) {
        let Some(look) = c.segments else {
            return;
        };
        let Some((chosen, edges, count)) = self.segments_of(id) else {
            return;
        };
        let now = self.now;
        let fill = self
            .fills
            .entry(id)
            .or_insert_with(|| Fill::at_rest(chosen, edges, count));
        if fill.chosen.is_none() {
            return;
        }
        let at = fill.at.value(now);
        let moving = fill.at.running(now);
        let s = canvas.scale();
        let d = if moving {
            let edge = |from: i32, v: f32| ((from as f32 + v) * s).round() as i32;
            let (x, y) = (edge(rect.x, at.0), edge(rect.y, at.1));
            Rect::new(x, y, edge(rect.x, at.2) - x, edge(rect.y, at.3) - y)
        } else {
            let i = |v: f32| v as i32;
            let (x, y) = (rect.x + i(at.0), rect.y + i(at.1));
            to_device(Rect::new(x, y, i(at.2 - at.0), i(at.3 - at.1)), s)
        };
        let d = Rect::new(d.x, d.y + self.slid, d.w, d.h);
        canvas.fill_rounded(d, look.radius * s, self.paint(look.fill));
    }
}
