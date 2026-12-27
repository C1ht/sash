// SPDX-License-Identifier: Apache-2.0

//! The files in groups under headings (docs/design.md, "FILES", "Groups"; crate::groups
//! says which): where the headings stand, folding, "Select all", the keyboard past and
//! onto them, and a new file sliding in while what is looked at stays where it is.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    path::PathBuf,
    time::{Duration, Instant},
};

use sash_ui::{
    Key, Text,
    group_heading::{self, GroupHeading},
    scroll::Go,
    tree::Node,
};

use super::{FilesApp, Line, Target, view};
use crate::{
    format,
    groups::{self, Key as GroupKey, Within},
    io::Item,
    listing::SortBy,
};

/// A new file slides in, the ones it moves make way (docs/design.md).
const COMES: Duration = Duration::from_millis(144);
/// How many items from the top may be new ones that slide.
const LOOKED_AT: usize = 200;

/// Where things were in the window before a file came.
pub(super) struct Moves {
    since: Duration,
    at: Instant,
    items: HashMap<PathBuf, (i32, i32)>,
    heads: HashMap<GroupKey, i32>,
    fresh: HashSet<PathBuf>,
}

/// What showed before the folder was read again.
pub(super) struct Before {
    offset: i32,
    /// From the first that shows whole on: what stays where it is, and how far from the
    /// top.
    stay: Vec<(PathBuf, i32)>,
    all: Vec<Item>,
    items: HashMap<PathBuf, (i32, i32)>,
    heads: HashMap<GroupKey, i32>,
}

/// The keyboard's stops in the folder.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Head(usize),
    All(usize),
    Items,
}

impl FilesApp {
    /// The time now, seconds since the epoch.
    pub(super) fn time(&self) -> i64 {
        self.time_for_tests
            .unwrap_or_else(sash_ui::clock::epoch_now)
    }

    fn today(&self) -> i64 {
        sash_ui::clock::local(self.time()).map_or(0, |t| format::day_number(&t))
    }

    /// `f` with what the groups go by.
    fn with_groups<T>(&self, f: impl FnOnce(Within<'_>) -> T) -> T {
        let root = self.search_folder().filter(|_| self.searching());
        f(match root.as_deref() {
            _ if !self.remembered.groups => Within::Sorting,
            Some(root) => Within::Place(root),
            None if self.in_trash() => Within::Deleted,
            None => Within::Sorting,
        })
    }

    /// `all` sorted into `shown`, and its groups.
    pub(super) fn sort_and_group(&mut self) {
        let (by, up, now) = (self.remembered.sort, self.remembered.ascending, self.time());
        self.shown = self.with_groups(|w| groups::order(&self.all, by, up, w, now));
        self.regroup();
    }

    fn regroup(&mut self) {
        let (by, now) = (self.remembered.sort, self.time());
        self.groups = if self.remembered.groups {
            self.with_groups(|w| groups::groups(&self.all, &self.shown, by, w, now))
        } else {
            Vec::new()
        };
        self.grouped_on = self.today();
    }

    /// After midnight today's files are yesterday's.
    pub(super) fn keep_to_the_day(&mut self) -> bool {
        if self.groups.is_empty() || self.today() == self.grouped_on {
            return false;
        }
        self.folded.clear();
        self.regroup();
        true
    }

    /// Whether headings show: one group alone has none.
    pub(super) fn headed(&self) -> bool {
        self.groups.len() > 1
    }

    pub(super) fn sort_by(&mut self, by: SortBy, ascending: bool) {
        self.remembered.sort = by;
        self.remembered.ascending = ascending;
        self.folded.clear();
        self.save_folder_view();
    }

    // ---- Geometry ----------------------------------------------------------------

    fn is_open(&self, group: usize) -> bool {
        !self.folded.contains(&self.groups[group].key)
    }

    /// The room over group `g`'s heading, and under it.
    pub(super) fn around_heading(&self, g: usize) -> (i32, i32) {
        let icons = |g: usize| self.grid() && self.is_open(g);
        let above = match g.checked_sub(1) {
            None => 0,
            // Every row of icons has its own gap under it.
            Some(last) if icons(last) => group_heading::ABOVE - view::CELL_GAP,
            Some(_) => group_heading::ABOVE,
        };
        (
            above,
            if icons(g) {
                group_heading::BEFORE_ICONS
            } else {
                0
            },
        )
    }

    /// Where each line starts, and the end of the last.
    fn tops(&self, lines: &[Line]) -> Vec<i32> {
        let mut at = 0;
        let mut out = vec![0];
        for i in 0..lines.len() {
            at += self.height_of(lines, i);
            out.push(at);
        }
        out
    }

    /// Where the heading on line `i` stands.
    fn heading_top(&self, lines: &[Line], tops: &[i32], i: usize) -> i32 {
        let above = match lines[i] {
            Line::Head(g) => self.around_heading(g).0,
            _ => 0,
        };
        let room = if i == 0 { self.room_above() } else { 0 };
        tops[i] + room + above
    }

    /// Where the list is, or goes when it is built next.
    fn offset(&self, tops: &[i32]) -> i32 {
        if self.go == Go::Jump {
            return tops[self.top.min(tops.len() - 1)];
        }
        self.ui.scroll_offset(view::ITEMS).map_or(0, |o| o.0)
    }

    /// The offset nearest to this one that shows line `i` whole, clear of the heading
    /// that stays at the top; with its own heading when it is the first under that.
    pub(super) fn reveal_under_heading(&self, lines: &[Line], i: usize) -> i32 {
        let tops = self.tops(lines);
        let offset = self.offset(&tops);
        let up = match i.checked_sub(1).map(|h| lines[h]) {
            _ if matches!(lines[i], Line::Head(_)) => self.heading_top(lines, &tops, i),
            Some(Line::Head(0)) => 0,
            Some(Line::Head(_)) => self.heading_top(lines, &tops, i - 1),
            _ => tops[i] - group_heading::HEIGHT,
        };
        let down = tops[i + 1] - self.available();
        offset.max(down).min(up)
    }

    /// Whether the list has somewhere to go; forgotten if not.
    pub(super) fn has_aim(&mut self) -> bool {
        let at = self.ui.scroll_offset(view::ITEMS).map(|o| o.0);
        self.aim = self.aim.filter(|a| Some(*a) != at);
        self.aim.is_some()
    }

    // ---- Folding and selecting -----------------------------------------------------

    fn group_of(&self, index: usize) -> Option<usize> {
        let g = self.groups.partition_point(|g| g.end <= index);
        (g < self.groups.len()).then_some(g)
    }

    fn is_folded(&self, index: usize) -> bool {
        self.headed()
            && !self.folded.is_empty()
            && self.group_of(index).is_some_and(|g| !self.is_open(g))
    }

    /// Items `a` to `b`, without the ones folded away.
    pub(super) fn unfolded(&self, a: usize, b: usize) -> Vec<usize> {
        (a..=b).filter(|&i| !self.is_folded(i)).collect()
    }

    /// The item after `at` (or before it) that is not folded away; from nothing the
    /// first (or the last).
    pub(super) fn beside(&self, at: Option<usize>, forward: bool) -> Option<usize> {
        let n = self.shown.len();
        let open = |i: &usize| !self.is_folded(*i);
        if forward {
            (at.map_or(0, |a| a + 1)..n).find(open)
        } else {
            (0..at.unwrap_or(n)).rev().find(open)
        }
    }

    /// The group of item `index` opens, so it can be shown.
    pub(super) fn unfold_for(&mut self, index: usize) {
        if self.is_folded(index)
            && let Some(g) = self.group_of(index)
        {
            self.folded.remove(&self.groups[g].key);
        }
    }

    /// A heading was pressed: its group folds away, or opens again. The heading stays
    /// where it is, and nothing folded away stays selected.
    pub(super) fn fold(&mut self, key: GroupKey) {
        let Some(g) = self.groups.iter().position(|g| g.key == key) else {
            return;
        };
        self.told();
        let lines = self.lines();
        let tops = self.tops(&lines);
        let own = lines.iter().position(|l| *l == Line::Head(g));
        let top = own.map_or(0, |i| self.heading_top(&lines, &tops, i));
        // At the very top the room over the first one shows.
        let top = if g == 0 { 0 } else { top };
        self.aim = Some(self.offset(&tops).min(top));
        if !self.folded.remove(&key) {
            self.folded.insert(key.clone());
            let gone = self.groups[g].clone();
            self.selected.retain(|&i| !gone.holds(i));
            self.cursor = self.cursor.filter(|&i| !gone.holds(i));
            self.anchor = self.anchor.filter(|&i| !gone.holds(i));
        }
        self.focus_after = Some(Target::Head(key));
        self.rebuild();
    }

    /// "Select all" of a group: only it, or it too with Ctrl.
    pub(super) fn select_group(&mut self, key: GroupKey) {
        let Some(group) = self.groups.iter().find(|g| g.key == key).cloned() else {
            return;
        };
        self.told();
        if !self.modifiers.ctrl {
            self.selected.clear();
        }
        self.selected.extend(group.start..group.end);
        let seen = Some(group.start).filter(|&i| !self.is_folded(i));
        self.cursor = seen;
        self.anchor = seen;
        self.focus_after = Some(Target::SelectGroup(key));
        self.rebuild();
    }

    // ---- The keyboard --------------------------------------------------------------

    /// Tab goes from the files to the next heading, its "Select all" and the one after
    /// it, built or not; from a heading the arrows go to the files beside it. False: the
    /// key means what it always does.
    pub(super) fn heading_key(&mut self, key: Key) -> bool {
        if !self.headed() {
            return false;
        }
        let place = |k: &GroupKey| self.groups.iter().position(|g| g.key == *k);
        let at = match self.ui.focused().and_then(|f| self.target(f)) {
            Some(Target::Item(_)) => Some(Stop::Items),
            Some(Target::Head(k)) => place(&k).map(Stop::Head),
            Some(Target::SelectGroup(k)) => place(&k).map(Stop::All),
            _ => None,
        };
        let Some(at) = at else {
            return false;
        };
        match (key, at) {
            (Key::Tab | Key::BackTab, _) => self.tab_from(at, key == Key::BackTab),
            (Key::Down, Stop::Head(g) | Stop::All(g)) => {
                let start = self.groups[g].start;
                if let Some(to) = self.beside(start.checked_sub(1), true) {
                    self.move_cursor(to);
                }
            }
            (Key::Up, Stop::Head(g) | Stop::All(g)) => {
                if let Some(to) = self.beside(Some(self.groups[g].start), false) {
                    self.move_cursor(to);
                }
            }
            _ => return false,
        }
        true
    }

    fn tab_from(&mut self, at: Stop, back: bool) {
        let item = self
            .cursor
            .filter(|&c| !self.is_folded(c))
            .or_else(|| self.beside(None, true));
        let own = item.and_then(|i| self.group_of(i));
        let mut stops = Vec::new();
        for g in 0..self.groups.len() {
            stops.extend([Stop::Head(g), Stop::All(g)]);
            if own == Some(g) {
                stops.push(Stop::Items);
            }
        }
        let here = stops.iter().position(|s| *s == at);
        let to = here.and_then(|i| if back { i.checked_sub(1) } else { Some(i + 1) });
        let lines = self.lines();
        let (line, target) = match to.and_then(|i| stops.get(i)) {
            Some(Stop::Items) => {
                let Some(i) = item else { return };
                (self.line_of(&lines, i), Target::Item(i))
            }
            Some(&(Stop::Head(g) | Stop::All(g))) => {
                let key = self.groups[g].key.clone();
                let target = if to.is_some_and(|i| stops[i] == Stop::All(g)) {
                    Target::SelectGroup(key)
                } else {
                    Target::Head(key)
                };
                let line = lines.iter().position(|l| *l == Line::Head(g));
                // One that stays at the top is there already.
                let shows = self
                    .node_of(&target)
                    .is_some_and(|n| self.ui.fully_shown(n));
                (line.filter(|_| !shows), target)
            }
            // Out of the folder.
            None => {
                if let Some(items) = self.built.as_ref().map(|b| b.items) {
                    self.ui.tab_past(items, back);
                }
                return;
            }
        };
        if let Some(line) = line {
            self.aim = Some(self.reveal_under_heading(&lines, line));
            self.go = Go::Glide;
        }
        self.focus_after = Some(target);
        self.rebuild();
    }

    // ---- The folder read again -------------------------------------------------------

    /// Notes what shows, before the same folder's files are taken anew.
    pub(super) fn before_change(&mut self) -> Option<Before> {
        if !self.headed() || self.searching() || self.loading {
            return None;
        }
        let area = self
            .content_node
            .and_then(|n| self.ui.tree().get(n))?
            .rect();
        let lines = self.lines();
        let tops = self.tops(&lines);
        let offset = self.offset(&tops);
        let built = self.built.as_ref()?;
        let mut stay = Vec::new();
        for &(i, _) in &built.built {
            let first = match lines.get(i) {
                Some(Line::Cells { start, .. }) => *start,
                Some(Line::Row(i)) => *i,
                _ => continue,
            };
            if tops[i] >= offset + group_heading::HEIGHT
                && let Some(item) = self.item(first)
            {
                stay.push((item.path.clone(), tops[i] - offset));
            }
        }
        let rect = |node| self.ui.tree().get(node).map(Node::rect);
        let mut items = HashMap::new();
        for (node, target) in &self.targets {
            if let Target::Item(i) = target
                && let (Some(r), Some(item)) = (rect(*node), self.item(*i))
            {
                items.insert(item.path.clone(), (r.x - area.x, r.y - area.y));
            }
        }
        let head = |h: &view::Head| {
            let key = self.groups.get(h.group)?.key.clone();
            Some((key, rect(h.node)?.y - area.y))
        };
        let heads = built.heads.iter().filter_map(head).collect();
        Some(Before {
            offset,
            stay: if offset > 0 { stay } else { Vec::new() },
            all: std::mem::take(&mut self.all),
            items,
            heads,
        })
    }

    /// The files are taken: what was looked at stays where it is; at the top a new file
    /// slides in. With `aimed` something is to be shown instead.
    pub(super) fn after_change(&mut self, before: Option<Before>, aimed: bool) {
        let Some(before) = before else {
            return;
        };
        if before.offset > 0 && !aimed {
            let lines = self.lines();
            let tops = self.tops(&lines);
            let kept = before.stay.iter().find_map(|(path, y)| {
                let index = self.shown.iter().position(|&a| self.all[a].path == *path)?;
                Some(tops[self.line_of(&lines, index)?] - y)
            });
            self.aim = kept.map(|to| to.max(0)).filter(|to| *to != before.offset);
            return;
        }
        let at_top = before.offset == 0 && self.aim.is_none_or(|a| a == 0);
        let on = self.value("effects.animations") != "off";
        if !at_top || !on || !self.headed() || self.remembered.sort != SortBy::Modified {
            return;
        }
        let known: HashSet<&OsStr> = before
            .all
            .iter()
            .map(|i| i.entry.name.as_os_str())
            .collect();
        let fresh: HashSet<PathBuf> = (self.shown.iter().take(LOOKED_AT))
            .map(|&a| &self.all[a])
            .filter(|i| !known.contains(i.entry.name.as_os_str()))
            .map(|i| i.path.clone())
            .collect();
        if !fresh.is_empty() {
            self.moves = Some(Moves {
                since: self.now,
                at: Instant::now(),
                items: before.items,
                heads: before.heads,
                fresh,
            });
        }
    }

    /// What a new file moved goes on from where it was, also in a window built again
    /// meanwhile. A new row comes from under its heading, a new icon fades in.
    pub(super) fn slide_moved(&mut self) {
        let Some(moves) = self.moves.take() else {
            return;
        };
        let gone = moves.at.elapsed();
        let Some(left) = COMES.checked_sub(gone).filter(|l| !l.is_zero()) else {
            return;
        };
        let Some(built) = &self.built else {
            return;
        };
        let Some(area) = self.content_node.and_then(|n| self.ui.tree().get(n)) else {
            return;
        };
        let area = area.rect();
        let part = (left.as_secs_f32() / COMES.as_secs_f32()).powi(3);
        let now = moves.since + gone;
        let place = |node| {
            let r = self.ui.tree().get(node).map(Node::rect);
            r.map_or((0, 0), |r| (r.x - area.x, r.y - area.y))
        };
        let mut slides = Vec::new();
        let mut fades = Vec::new();
        for (node, target) in &self.targets {
            let Target::Item(i) = target else { continue };
            let Some(item) = self.item(*i) else { continue };
            let (x, y) = place(*node);
            if let Some(&(was_x, was_y)) = moves.items.get(&item.path) {
                slides.push((*node, (was_x - x, was_y - y)));
            } else if moves.fresh.contains(&item.path) {
                if self.grid() {
                    fades.push(*node);
                } else {
                    slides.push((*node, (0, -super::ROW)));
                }
            }
        }
        for head in &built.heads {
            let key = self.groups.get(head.group).map(|g| &g.key);
            if let Some(was) = key.and_then(|k| moves.heads.get(k)) {
                slides.push((head.node, (0, was - place(head.node).1)));
            }
        }
        for (node, (x, y)) in slides {
            let from = ((x as f32 * part).round(), (y as f32 * part).round());
            if from != (0.0, 0.0) {
                self.ui
                    .slide_by(node, (from.0 as i32, from.1 as i32), now, left);
            }
        }
        for node in fades {
            self.ui.fade(node, 1.0 - part, now, Duration::ZERO);
            self.ui.fade(node, 1.0, now, left);
        }
        self.moves = Some(moves);
    }

    // ---- The headings ----------------------------------------------------------------

    /// The headings of the groups that show, each before its first line that is built;
    /// the first one stays at the top while its own line is scrolled away.
    pub(super) fn place_headings(&mut self, lines: &[Line]) {
        if !self.headed() {
            return;
        }
        let Some(mut built) = self.built.take() else {
            return;
        };
        let first = built.built.first().map_or(0, |b| b.0);
        let last = built.built.last().map_or(0, |b| b.0);
        let from = (0..=first.min(lines.len() - 1))
            .rev()
            .find(|&i| matches!(lines[i], Line::Head(_)))
            .unwrap_or(0);
        let needed: Vec<(usize, usize)> = (from..=last.min(lines.len() - 1))
            .filter_map(|i| match lines[i] {
                Line::Head(g) => Some((i, g)),
                _ => None,
            })
            .collect();
        built.heads.retain(|h| {
            let stays = needed.contains(&(h.line, h.group));
            if !stays {
                self.take_away(h.node);
            }
            stays
        });
        if built.heads.len() < needed.len() {
            let tops = self.tops(lines);
            for (at, &(line, group)) in needed.iter().enumerate() {
                if built.heads.get(at).is_some_and(|h| h.group == group) {
                    continue;
                }
                let y = self.heading_top(lines, &tops, line);
                let next = (line + 1..lines.len()).find(|&i| matches!(lines[i], Line::Head(_)));
                let icons = self.grid() && self.is_open(group);
                let end =
                    tops[next.unwrap_or(lines.len())] - if icons { view::CELL_GAP } else { 0 };
                let node = self.heading(built.items, group, (y, end - y));
                let over = built.built.iter().filter(|b| b.0 < line).count();
                self.ui.place(node, 1 + over + at);
                built.heads.insert(at, view::Head { line, group, node });
            }
        }
        self.built = Some(built);
    }

    fn heading(
        &mut self,
        items: sash_ui::NodeId,
        group: usize,
        stays: (i32, i32),
    ) -> sash_ui::NodeId {
        let g = self.groups[group].clone();
        let title: Text = match (&g.key, &self.search_root) {
            // All of Home was looked through, not the folder shown.
            (GroupKey::Here, Some(root)) => self.folder_words(root),
            (key, _) => key.title(),
        };
        let indent = if self.grid() {
            group_heading::ICONS_INDENT
        } else {
            group_heading::LIST_INDENT
        };
        let heading = GroupHeading::new(title, g.count(), !self.is_open(group));
        let icons = self.loader.clone();
        let made = heading.add(&mut self.ui, items, &icons, indent, stays);
        self.targets
            .push((made.heading, Target::Head(g.key.clone())));
        self.targets
            .push((made.select_all, Target::SelectGroup(g.key)));
        made.row
    }

    /// The headings that show, each with its count (tests).
    pub fn headings(&self) -> Vec<(Text, usize)> {
        if !self.headed() {
            return Vec::new();
        }
        self.groups
            .iter()
            .map(|g| (g.key.title(), g.count()))
            .collect()
    }

    /// Heading `group`'s two buttons, where it is built (tests).
    pub fn heading_nodes(&self, group: usize) -> Option<(sash_ui::NodeId, sash_ui::NodeId)> {
        let key = &self.groups.get(group)?.key;
        Some((
            self.node_of(&Target::Head(key.clone()))?,
            self.node_of(&Target::SelectGroup(key.clone()))?,
        ))
    }
}
