//! Which cells hold a tile of an intersection, so the signal tick walks only those cells' chains.

use std::collections::{BTreeMap, HashMap};

/// The cells of every occupant's tiles, and for each cell the number of its tiles whose occupant is in the
/// intersection map.
///
/// The traffic map updates it on every change of its tile chains and of its intersection map, so a cell
/// holds a tile of an intersection exactly when it is listed here. The cells are kept sorted (by tile index,
/// so row by row and then cell by cell), which lets the signal tick visit them in the order of a walk of the
/// whole view. The per-occupant table is never iterated, so its order is irrelevant.
#[derive(Default)]
pub struct IntersectionCells {
    /// The cell (tile index) of every tile, one entry per tile, keyed by the address of the tile's occupant.
    tiles_of: HashMap<usize, Vec<usize>>,
    /// The cells holding at least one tile of an intersection, with the number of such tiles.
    cells: BTreeMap<usize, u32>,
}

impl IntersectionCells {
    /// A tile of the occupant at `occ` was linked into cell `idx`.
    pub fn tile_added(&mut self, occ: usize, idx: usize, is_intersection: bool) {
        self.tiles_of.entry(occ).or_default().push(idx);
        if is_intersection {
            *self.cells.entry(idx).or_insert(0) += 1;
        }
    }

    /// `n` tiles of the occupant at `occ` were unlinked from cell `idx`.
    pub fn tiles_removed(&mut self, occ: usize, idx: usize, n: usize, is_intersection: bool) {
        let Some(tiles) = self.tiles_of.get_mut(&occ) else { return };
        let mut removed = 0;
        while removed < n {
            let Some(i) = tiles.iter().position(|&t| t == idx) else { break };
            tiles.swap_remove(i);
            removed += 1;
        }
        if tiles.is_empty() {
            self.tiles_of.remove(&occ);
        }
        if is_intersection {
            self.forget(idx, removed);
        }
    }

    /// The occupant at `occ` entered the intersection map.
    pub fn intersection_added(&mut self, occ: usize) {
        for &idx in self.tiles_of.get(&occ).map_or(&[][..], Vec::as_slice) {
            *self.cells.entry(idx).or_insert(0) += 1;
        }
    }

    /// The occupant at `occ` left the intersection map.
    pub fn intersection_removed(&mut self, occ: usize) {
        let Some(tiles) = self.tiles_of.get(&occ) else { return };
        for &idx in tiles {
            Self::forget_in(&mut self.cells, idx, 1);
        }
    }

    /// The intersection map was emptied.
    pub fn intersections_cleared(&mut self) {
        self.cells.clear();
    }

    /// Every tile chain was dropped.
    pub fn tiles_cleared(&mut self) {
        self.tiles_of.clear();
        self.cells.clear();
    }

    /// The first cell in `from..=to` that holds a tile of an intersection.
    pub fn next_cell(&self, from: usize, to: usize) -> Option<usize> {
        self.cells.range(from..=to).next().map(|(&idx, _)| idx)
    }

    fn forget(&mut self, idx: usize, n: usize) {
        Self::forget_in(&mut self.cells, idx, n);
    }

    fn forget_in(cells: &mut BTreeMap<usize, u32>, idx: usize, n: usize) {
        if n == 0 {
            return;
        }
        let count = cells.get_mut(&idx).expect("a cell with a tile of an intersection is listed");
        *count -= u32::try_from(n).expect("tile count fits 32 bits");
        if *count == 0 {
            cells.remove(&idx);
        }
    }
}
