// SPDX-License-Identifier: Apache-2.0

//! The launcher by keyboard: the arrows through the apps, the recent files and the
//! footer; moving a pinned app with Ctrl; a folder's name while it is typed.

use super::*;
use sash_ui::Key;

/// Where the keyboard is: a part, and the place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Field,
    Ends(usize),
    Name,
    Cell(usize),
    File(usize),
    Footer(usize),
}

/// A move inside a grid of `len` cells, `across` side by side and `page` cells a page:
/// the cell moved to, or None when it leaves the grid (or cannot move: `stay`).
fn grid_move(at: usize, len: usize, across: usize, page: usize, key: Key) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let column = at % across;
    match key {
        Key::Left if column > 0 => Some(at - 1),
        Key::Right if column + 1 < across && at < last => Some(at + 1),
        Key::Left | Key::Right => Some(at),
        Key::Home => Some(0),
        Key::End => Some(last),
        Key::PageUp => Some(if at >= page { at - page } else { column }),
        Key::PageDown => Some((at + page).min(last)),
        Key::Up => at.checked_sub(across),
        // The next row may be shorter: its last cell.
        Key::Down if at / across < last / across => Some((at + across).min(last)),
        _ => None,
    }
}

impl Launcher {
    fn nodes(&self, part: impl Fn(&Target) -> bool) -> Vec<NodeId> {
        self.targets
            .iter()
            .filter(|(_, t)| part(t))
            .map(|(n, _)| *n)
            .collect()
    }

    fn end_nodes(&self) -> Vec<NodeId> {
        self.nodes(|t| matches!(t, Target::Show(_) | Target::Clear))
    }

    fn file_nodes(&self) -> Vec<NodeId> {
        self.nodes(|t| matches!(t, Target::File(_)))
    }

    fn footer_nodes(&self) -> Vec<NodeId> {
        self.nodes(|t| {
            matches!(
                t,
                Target::Account | Target::Power | Target::Cancel | Target::Yes(_) | Target::Undo
            )
        })
    }

    fn spot(&self) -> Option<Spot> {
        let on = self.ui.focused()?;
        if on == self.field {
            return Some(Spot::Field);
        }
        let place = |nodes: &[NodeId]| nodes.iter().position(|&n| n == on);
        if self.node_of(Target::FolderName) == Some(on) {
            return Some(Spot::Name);
        }
        place(&self.cells)
            .map(Spot::Cell)
            .or_else(|| place(&self.end_nodes()).map(Spot::Ends))
            .or_else(|| place(&self.file_nodes()).map(Spot::File))
            .or_else(|| place(&self.footer_nodes()).map(Spot::Footer))
    }

    /// The launcher's own use of a key; true when it was used here.
    pub(super) fn key(&mut self, key: Key, apps: &Apps) -> bool {
        if self.drag.is_some() {
            if key == Key::Escape {
                self.cancel_drag(apps);
            }
            return true;
        }
        if self.renaming.is_some() {
            return self.name_key(key, apps);
        }
        if key == Key::F2 {
            return self.rename_key(apps);
        }
        let Some(spot) = self.spot() else {
            return false;
        };
        // Backspace takes from the search wherever the keyboard is, as typing adds.
        if key == Key::Backspace && spot != Spot::Field && self.folder.is_none() {
            let mut query = self.search_text();
            if query.pop().is_some() {
                self.ui.set_focus(Some(self.field));
                self.ui.set_field_text(self.field, &query);
            }
            return true;
        }
        let arrow = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down);
        if arrow && self.modifiers.ctrl && self.move_by_key(key, apps) {
            return true;
        }
        let page = matches!(key, Key::Home | Key::End | Key::PageUp | Key::PageDown);
        if !arrow && !page {
            return false;
        }
        match self.moved(spot, key) {
            Some(to) => {
                self.ui.set_focus(Some(to));
                true
            }
            // The field keeps its own keys (a selection's Left and Right).
            None => spot != Spot::Field || matches!(key, Key::Up | Key::Down),
        }
    }

    /// Where a key takes the keyboard from `spot` (None: nowhere).
    fn moved(&self, spot: Spot, key: Key) -> Option<NodeId> {
        let (ends, files, footer) = (self.end_nodes(), self.file_nodes(), self.footer_nodes());
        let first_cell = self.cells.first().copied();
        // Below the cells, on the side the keyboard was on.
        let below = |right: bool| {
            files
                .get(usize::from(right))
                .or(files.first())
                .or(footer.first())
                .copied()
        };
        let last_row = |right: bool| {
            let start = self.cells.len().checked_sub(1)? / self.across * self.across;
            let column = if right { self.across / 2 } else { 0 };
            self.cells
                .get(start + column)
                .or(self.cells.last())
                .copied()
        };
        match (spot, key) {
            // The best match is what Enter opens already: Down goes to the next.
            (Spot::Field, Key::Down) if self.results.best.is_some() => {
                self.cells.get(1).copied().or(first_cell)
            }
            (Spot::Field, Key::Down) => first_cell.or_else(|| below(false)),
            (Spot::Field, _) => None,
            (Spot::Ends(i), Key::Left) => match i {
                0 => Some(self.field),
                _ => ends.get(i - 1).copied(),
            },
            (Spot::Ends(i), Key::Right) => ends.get(i + 1).copied(),
            (Spot::Ends(_), Key::Down) => first_cell.or_else(|| below(true)),
            (Spot::Ends(_), Key::Up) => Some(self.field),
            (Spot::Name, Key::Down) => first_cell,
            (Spot::Cell(i), _) => {
                let page = self.across * self.rows.max(1);
                let to = grid_move(i, self.cells.len(), self.across, page, key);
                match (to, key) {
                    (Some(to), _) => self.cells.get(to).copied(),
                    (None, Key::Up) if self.folder.is_some() => self.node_of(Target::FolderName),
                    (None, Key::Up) => Some(self.field),
                    (None, Key::Down) if self.folder.is_none() => {
                        below(i % self.across >= self.across.div_ceil(2))
                    }
                    _ => None,
                }
            }
            (Spot::File(i), Key::Left | Key::Right | Key::Up | Key::Down) => {
                match grid_move(i, files.len(), 2, 4, key) {
                    Some(to) => files.get(to).copied(),
                    None if key == Key::Down => footer.first().copied(),
                    None => last_row(i % 2 == 1).or(Some(self.field)),
                }
            }
            (Spot::Footer(i), Key::Left) => i.checked_sub(1).and_then(|i| footer.get(i).copied()),
            (Spot::Footer(i), Key::Right) => footer.get(i + 1).copied(),
            (Spot::Footer(_), Key::Up) => files
                .last()
                .copied()
                .or_else(|| last_row(false))
                .or(Some(self.field)),
            _ => None,
        }
    }

    /// Keys while a folder's name is typed.
    fn name_key(&mut self, key: Key, apps: &Apps) -> bool {
        match key {
            Key::Backspace => {
                if let Some((name, all)) = &mut self.renaming {
                    if std::mem::take(all) {
                        name.clear();
                    } else {
                        name.pop();
                    }
                }
                self.rebuild(apps);
            }
            Key::Enter | Key::Tab | Key::BackTab | Key::Down | Key::Up => {
                self.keep_name(apps);
                if key != Key::Enter
                    && let Some(&first) = self.cells.first()
                {
                    self.ui.set_focus(Some(first));
                }
            }
            Key::Left | Key::Right | Key::Home | Key::End => {
                if let Some((_, all)) = &mut self.renaming {
                    *all = false;
                }
                self.rebuild(apps);
            }
            // The space comes as text.
            Key::Space => {}
            // Escape: the old name stays (handle).
            _ => return false,
        }
        true
    }

    /// F2: the open folder's name, or the name of the folder the keyboard is on.
    fn rename_key(&mut self, apps: &Apps) -> bool {
        if self.folder.is_none() {
            let on = self.ui.focused().and_then(|n| self.target(n));
            let Some(Target::Item(at)) = on else {
                return false;
            };
            let folder = self
                .items(apps)
                .iter()
                .any(|(a, c)| *a == at && matches!(c, Cell::Folder(..)));
            if !folder {
                return false;
            }
            self.open_folder(at, apps);
        }
        self.start_renaming(apps);
        true
    }

    /// Ctrl and an arrow moves the pinned app or folder the keyboard is on; with Shift,
    /// Left and Right put it in a folder with that neighbour; in an open folder Up takes
    /// it out. True when there was something to move.
    fn move_by_key(&mut self, key: Key, apps: &Apps) -> bool {
        let on = self.ui.focused().and_then(|n| self.target(n));
        match (on, self.folder) {
            (Some(Target::Item(at)), None) => {
                let shown: Vec<usize> = self.items(apps).iter().map(|(a, _)| *a).collect();
                let Some(place) = shown.iter().position(|&a| a == at) else {
                    return false;
                };
                let Some(to) = grid_move(place, shown.len(), self.across, 1, key) else {
                    return true;
                };
                let to = shown[to];
                if to == at {
                    return true;
                }
                let sideways = matches!(key, Key::Left | Key::Right);
                let end = if self.modifiers.shift && sideways {
                    self.arranged(apps).drop_on(at, to)
                } else {
                    self.arranged(apps).move_item(at, to).then_some(to)
                };
                if let Some(end) = end {
                    self.glide(apps, |l, apps| l.changed(apps));
                    let node = self.node_of(Target::Item(end));
                    self.ui.set_focus(node);
                }
                true
            }
            (Some(Target::Inside(i)), Some(folder)) => {
                let Some(id) = apps.entries.get(i).map(|e| e.id.clone()) else {
                    return false;
                };
                let by = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    Key::Up => {
                        if self.arranged(apps).take_out(folder, &id) {
                            self.changed(apps);
                            self.close_folder(apps);
                        }
                        return true;
                    }
                    _ => return true,
                };
                if self.arranged(apps).move_in_folder(folder, &id, by) {
                    self.glide(apps, |l, apps| l.changed(apps));
                    let node = self.node_of(Target::Inside(i));
                    self.ui.set_focus(node);
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_move_by_position() {
        let go = |at, key| grid_move(at, 9, 6, 18, key);
        assert_eq!((go(0, Key::Right), go(5, Key::Right)), (Some(1), Some(5)));
        assert_eq!((go(0, Key::Left), go(8, Key::Right)), (Some(0), Some(8)));
        assert_eq!((go(1, Key::Down), go(5, Key::Down)), (Some(7), Some(8)));
        assert_eq!((go(7, Key::Down), go(2, Key::Up)), (None, None));
        assert_eq!((go(8, Key::Up), go(4, Key::End)), (Some(2), Some(8)));
        assert_eq!(
            (go(8, Key::PageUp), go(1, Key::PageDown)),
            (Some(2), Some(8))
        );
        assert_eq!(grid_move(0, 0, 6, 18, Key::Down), None);
    }
}
