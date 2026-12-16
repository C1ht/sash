// SPDX-License-Identifier: Apache-2.0

//! The desktop's grid (docs/design.md, "DESKTOP"): fixed cells in logical pixels from
//! the top left of the usable area (inside the dock's zone and the outer gap), filled
//! top to bottom, then left to right. Pure geometry: where a cell is, which cell is
//! under a point, the first free cell, where a dragged group lands, and how strongly
//! the flashlight lights a cell.

use sash_ui::Rect;

use crate::dock;

/// A cell, logical pixels (docs/design.md, "DESKTOP", PROPOSAL): the icon 55 (the
/// dock's), two lines of 17 and the cell's padding.
pub const CELL: (i32, i32) = (89, 110);
/// Between cells (the inner gap).
pub const SPACING: i32 = 8;
/// From the usable area's edges (the outer gap).
pub const OUTER: i32 = 13;
/// The flashlight reaches this many cells from the pointer's cell (gone at it).
pub const REACH: f32 = 2.5;

/// A cell of the grid: its column (from the left) and row (from the top).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cell {
    pub col: u16,
    pub row: u16,
}

impl Cell {
    pub const fn new(col: u16, row: u16) -> Self {
        Self { col, row }
    }
}

/// The grid on an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Grid {
    /// The first cell's top left (logical, on the output).
    pub origin: (i32, i32),
    pub cols: u16,
    pub rows: u16,
}

impl Grid {
    /// The grid on an output of `size` (logical) with the dock on `side` and its zone
    /// `zone` deep (110 at the default icon size): the usable area is the output less
    /// the dock's zone on its edge, and the cells start the outer gap inside it; as
    /// many whole cells as fit.
    pub fn new(size: (i32, i32), side: dock::Side, zone: i32) -> Self {
        let (mut x, mut y, mut w, mut h) = (0, 0, size.0, size.1);
        match side {
            dock::Side::Bottom => h -= zone,
            dock::Side::Left => {
                x += zone;
                w -= zone;
            }
            dock::Side::Right => w -= zone,
        }
        x += OUTER;
        y += OUTER;
        w -= 2 * OUTER;
        h -= 2 * OUTER;
        let fit = |space: i32, cell: i32| {
            if space < cell {
                0
            } else {
                ((space - cell) / (cell + SPACING) + 1).min(i32::from(u16::MAX)) as u16
            }
        };
        Self {
            origin: (x, y),
            cols: fit(w, CELL.0),
            rows: fit(h, CELL.1),
        }
    }

    /// How many cells there are.
    pub fn len(&self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, cell: Cell) -> bool {
        cell.col < self.cols && cell.row < self.rows
    }

    /// The cell's place in the filling order (top to bottom, then left to right).
    pub fn order(&self, cell: Cell) -> usize {
        usize::from(cell.col) * usize::from(self.rows) + usize::from(cell.row)
    }

    /// The cell at place `i` of the filling order.
    pub fn cell(&self, i: usize) -> Option<Cell> {
        if self.rows == 0 || i >= self.len() {
            return None;
        }
        let rows = usize::from(self.rows);
        Some(Cell::new((i / rows) as u16, (i % rows) as u16))
    }

    /// The cell's rectangle (logical).
    pub fn rect(&self, cell: Cell) -> Rect {
        Rect::new(
            self.origin.0 + i32::from(cell.col) * (CELL.0 + SPACING),
            self.origin.1 + i32::from(cell.row) * (CELL.1 + SPACING),
            CELL.0,
            CELL.1,
        )
    }

    /// The whole grid's rectangle (logical).
    pub fn bounds(&self) -> Rect {
        Rect::new(
            self.origin.0,
            self.origin.1,
            (i32::from(self.cols) * (CELL.0 + SPACING) - SPACING).max(0),
            (i32::from(self.rows) * (CELL.1 + SPACING) - SPACING).max(0),
        )
    }

    /// The cell whose rectangle holds (x, y), None between cells and outside.
    pub fn at(&self, x: f64, y: f64) -> Option<Cell> {
        let cell = self.nearest(x, y)?;
        let r = self.rect(cell);
        r.contains(x.floor() as i32, y.floor() as i32)
            .then_some(cell)
    }

    /// The cell nearest to (x, y): the one whose pitch (the cell and half the spacing
    /// around it) holds the point, clamped to the grid. None for an empty grid.
    pub fn nearest(&self, x: f64, y: f64) -> Option<Cell> {
        if self.is_empty() {
            return None;
        }
        let along = |p: f64, origin: i32, cell: i32, count: u16| -> u16 {
            let pitch = f64::from(cell + SPACING);
            let at = ((p - f64::from(origin) + f64::from(SPACING) / 2.0) / pitch).floor();
            at.clamp(0.0, f64::from(count - 1)) as u16
        };
        Some(Cell::new(
            along(x, self.origin.0, CELL.0, self.cols),
            along(y, self.origin.1, CELL.1, self.rows),
        ))
    }

    /// The first free cell in the filling order.
    pub fn first_free(&self, taken: impl Fn(Cell) -> bool) -> Option<Cell> {
        (0..self.len())
            .filter_map(|i| self.cell(i))
            .find(|c| !taken(*c))
    }

    /// `cell` if it is free, else the next free one in the filling order (from there,
    /// round to the start).
    pub fn free_from(&self, cell: Cell, taken: impl Fn(Cell) -> bool) -> Option<Cell> {
        if !self.contains(cell) {
            return self.first_free(taken);
        }
        let start = self.order(cell);
        let n = self.len();
        (0..n)
            .filter_map(|k| self.cell((start + k) % n))
            .find(|c| !taken(*c))
    }

    /// Cells in the rectangle `r` (logical): every cell it touches.
    pub fn touched(&self, r: Rect) -> Vec<Cell> {
        (0..self.len())
            .filter_map(|i| self.cell(i))
            .filter(|c| !self.rect(*c).intersect(&r).is_empty())
            .collect()
    }

    /// Where a dragged group lands (docs/design.md, "DESKTOP"): the item held at `from`
    /// goes to `to`, the others keep their place relative to it; a cell outside the
    /// grid, or taken (by an item that stays, or by one placed before), gives the next
    /// free one. `moving` is (key, its cell now); the held one is placed first, then
    /// the rest in the filling order. Returns (key, its new cell); a key with no free
    /// cell left is not in it.
    pub fn land<K: Copy + PartialEq>(
        &self,
        from: Cell,
        to: Cell,
        moving: &[(K, Cell)],
        stays: impl Fn(Cell) -> bool,
    ) -> Vec<(K, Cell)> {
        let (dc, dr) = (
            i32::from(to.col) - i32::from(from.col),
            i32::from(to.row) - i32::from(from.row),
        );
        let mut order: Vec<(K, Cell)> = moving.to_vec();
        order.sort_by_key(|(_, c)| (*c != from, self.order(*c)));
        let mut placed: Vec<(K, Cell)> = Vec::with_capacity(order.len());
        for (key, cell) in order {
            let col = i32::from(cell.col) + dc;
            let row = i32::from(cell.row) + dr;
            let wanted = if (0..i32::from(self.cols)).contains(&col)
                && (0..i32::from(self.rows)).contains(&row)
            {
                Cell::new(col as u16, row as u16)
            } else {
                // Outside: the nearest cell inside, then the next free.
                Cell::new(
                    col.clamp(0, i32::from(self.cols) - 1).max(0) as u16,
                    row.clamp(0, i32::from(self.rows) - 1).max(0) as u16,
                )
            };
            let taken = |c: Cell| stays(c) || placed.iter().any(|(_, p)| *p == c);
            if let Some(cell) = self.free_from(wanted, taken) {
                placed.push((key, cell));
            }
        }
        placed
    }
}

/// How strongly the flashlight lights `cell` while the pointer is over `pointer`
/// (docs/design.md, "DESKTOP"): full (1) at the pointer's cell, fading linearly with
/// the distance in cells, gone at REACH.
pub fn flashlight(pointer: Cell, cell: Cell) -> f32 {
    let dc = f32::from(cell.col) - f32::from(pointer.col);
    let dr = f32::from(cell.row) - f32::from(pointer.row);
    (1.0 - dc.hypot(dr) / REACH).clamp(0.0, 1.0)
}

/// The cells the flashlight lights (alpha above 0), with their alpha.
pub fn lit(grid: &Grid, pointer: Cell) -> Vec<(Cell, f32)> {
    let reach = REACH.ceil() as i32;
    let mut out = Vec::new();
    for dc in -reach..=reach {
        for dr in -reach..=reach {
            let (col, row) = (i32::from(pointer.col) + dc, i32::from(pointer.row) + dr);
            if col < 0 || row < 0 {
                continue;
            }
            let cell = Cell::new(col as u16, row as u16);
            if !grid.contains(cell) {
                continue;
            }
            let a = flashlight(pointer, cell);
            if a > 0.0 {
                out.push((cell, a));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid::new((800, 600), dock::Side::Bottom, dock::ZONE)
    }

    #[test]
    fn the_grid_starts_inside_the_outer_gap_and_misses_the_dock() {
        let g = grid();
        assert_eq!(g.origin, (13, 13));
        // 800 - 26 = 774 wide: 8 cells of 89 with 8 between (8 * 97 - 8 = 768).
        assert_eq!(g.cols, 8);
        // 600 - 110 - 26 = 464 high: 4 cells of 110 with 8 between (4 * 118 - 8 = 464).
        assert_eq!(g.rows, 4);
        assert!(g.bounds().bottom() <= 600 - dock::ZONE - OUTER);
        let left = Grid::new((800, 600), dock::Side::Left, dock::ZONE);
        assert_eq!(left.origin, (dock::ZONE + OUTER, 13));
        // 600 - 26 = 574 high: 4 rows; 800 - 110 - 26 = 664 wide: 6 columns.
        assert_eq!((left.cols, left.rows), (6, 4));
        let right = Grid::new((800, 600), dock::Side::Right, dock::ZONE);
        assert_eq!(right.origin, (13, 13));
        assert!(right.bounds().right() <= 800 - dock::ZONE - OUTER);
        // A larger dock (89 px icons: a zone of 13 + 131 = 144) leaves fewer rows.
        let big = Grid::new((800, 600), dock::Side::Bottom, dock::zone(89));
        assert_eq!(dock::zone(89), 144);
        assert!(big.bounds().bottom() <= 600 - 144 - OUTER);
        assert_eq!(big.rows, 3);
    }

    #[test]
    fn cells_fill_top_to_bottom_then_left_to_right() {
        let g = grid();
        assert_eq!(g.cell(0), Some(Cell::new(0, 0)));
        assert_eq!(g.cell(1), Some(Cell::new(0, 1)));
        assert_eq!(g.cell(4), Some(Cell::new(1, 0)));
        assert_eq!(g.cell(g.len()), None);
        for i in 0..g.len() {
            assert_eq!(g.order(g.cell(i).unwrap()), i);
        }
        assert_eq!(
            g.rect(Cell::new(1, 2)),
            Rect::new(13 + 97, 13 + 2 * 118, 89, 110)
        );
    }

    #[test]
    fn the_first_free_cell_skips_taken_ones() {
        let g = grid();
        let taken = [Cell::new(0, 0), Cell::new(0, 1), Cell::new(0, 3)];
        assert_eq!(g.first_free(|c| taken.contains(&c)), Some(Cell::new(0, 2)));
        assert_eq!(
            g.free_from(Cell::new(0, 3), |c| taken.contains(&c)),
            Some(Cell::new(1, 0))
        );
        assert_eq!(g.first_free(|_| true), None);
    }

    #[test]
    fn points_find_their_cell() {
        let g = grid();
        assert_eq!(g.at(13.0, 13.0), Some(Cell::new(0, 0)));
        assert_eq!(g.at(13.0 + 89.0 + 2.0, 20.0), None, "between cells");
        assert_eq!(g.nearest(13.0 + 89.0 + 2.0, 20.0), Some(Cell::new(0, 0)));
        assert_eq!(g.nearest(13.0 + 89.0 + 6.0, 20.0), Some(Cell::new(1, 0)));
        assert_eq!(
            g.nearest(5000.0, 5000.0),
            Some(Cell::new(g.cols - 1, g.rows - 1))
        );
        assert_eq!(g.nearest(-50.0, -50.0), Some(Cell::new(0, 0)));
    }

    #[test]
    fn the_flashlight_is_full_at_the_pointer_and_gone_two_and_a_half_cells_away() {
        let p = Cell::new(3, 2);
        assert_eq!(flashlight(p, p), 1.0);
        assert!((flashlight(p, Cell::new(4, 2)) - 0.6).abs() < 1e-6);
        assert!((flashlight(p, Cell::new(5, 2)) - 0.2).abs() < 1e-6);
        assert!((flashlight(p, Cell::new(4, 3)) - (1.0 - 2f32.sqrt() / 2.5)).abs() < 1e-6);
        assert_eq!(flashlight(p, Cell::new(6, 2)), 0.0);
        assert_eq!(flashlight(p, Cell::new(5, 4)), 0.0);
        // Fading: never brighter farther away.
        let lit = lit(&grid(), p);
        assert!(lit.iter().all(|(_, a)| *a > 0.0 && *a <= 1.0));
        assert!(lit.iter().any(|(c, a)| *c == p && *a == 1.0));
        assert!(!lit.iter().any(|(c, _)| *c == Cell::new(6, 2)));
    }

    #[test]
    fn a_dragged_group_keeps_its_arrangement_and_skips_taken_cells() {
        let g = grid();
        // Two items, one below the other, held by the top one, dropped on (3, 1).
        let moving = [(1, Cell::new(0, 0)), (2, Cell::new(0, 1))];
        let none = |_: Cell| false;
        assert_eq!(
            g.land(Cell::new(0, 0), Cell::new(3, 1), &moving, none),
            vec![(1, Cell::new(3, 1)), (2, Cell::new(3, 2))]
        );
        // The cell under the second is taken by an item that stays: the next free.
        let stays = |c: Cell| c == Cell::new(3, 2);
        assert_eq!(
            g.land(Cell::new(0, 0), Cell::new(3, 1), &moving, stays),
            vec![(1, Cell::new(3, 1)), (2, Cell::new(3, 3))]
        );
        // Dropped on an occupied cell: the held one takes the next free one.
        let stays = |c: Cell| c == Cell::new(3, 1);
        assert_eq!(
            g.land(Cell::new(0, 0), Cell::new(3, 1), &moving, stays),
            vec![(1, Cell::new(3, 2)), (2, Cell::new(3, 3))]
        );
        // Off the bottom: clamped into the grid, then the next free.
        let r = g.land(Cell::new(0, 0), Cell::new(2, g.rows - 1), &moving, none);
        assert_eq!(r[0], (1, Cell::new(2, g.rows - 1)));
        assert_eq!(r[1], (2, Cell::new(3, 0)));
        // A full grid places nothing.
        assert!(
            g.land(Cell::new(0, 0), Cell::new(1, 1), &moving, |_| true)
                .is_empty()
        );
    }
}
