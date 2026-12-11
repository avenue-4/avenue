//! Cache of cell info for the current solve, keyed by cell id, plus a second map that Push stores a copy in for Pop to restore.
//! Iteration order follows the hash map's internal node list. Push and Pop rebuild a map by inserting the other map's entries in its list order, which changes the order the next `GetAllCells` sees.
//! use `std::rc::Rc`;

use std::rc::Rc;

use av_iface::*;
use framework::libcxx::UnorderedMap;

/// Cell value stored in the cache maps. Only the fields the cache uses are named.
/// Fields that default construction leaves uninitialized start at 0 here.
/// #[derive(Clone)]
#[derive(Clone)]
pub struct NetworkCellInfo {
    /// Twelve bytes, copied by memcpy.
    pub words_00: [u32; 3],
    /// COM pointer to the network occupant, reference-counted: copying a cell adds a reference, and cleanup releases it. Null by default.
    /// The interface is the one implied by the network tool's occupant-creation call.
    pub occupant: Option<Rc<dyn NetworkOccupantInterface>>,
    /// 8 bytes.
    pub words_18: [u32; 2],
    /// 13 `TileNeighborhoodCompact` (copied one by one), 0 by default.
    pub neighborhoods: [TileNeighborhoodCompact; 13],
    /// One more `TileNeighborhoodCompact`, 0 by default.
    pub neighborhood_54: TileNeighborhoodCompact,
    /// Byte the default constructor zeroes (start of the block `GetAllCells` copies whole).
    pub byte_58: u8,
    /// The rest of that block, up to `solved_cell_id`.
    pub bytes_59: [u8; 0x67],
    /// Cell id; -1 by default and after `ResetSolvedCellIDs`.
    pub solved_cell_id: i32,
}

impl Default for NetworkCellInfo {
    fn default() -> Self {
        Self {
            words_00: [0; 3],
            occupant: None,
            words_18: [0; 2],
            neighborhoods: [TileNeighborhoodCompact(0); 13],
            neighborhood_54: TileNeighborhoodCompact(0),
            byte_58: 0,
            bytes_59: [0; 0x67],
            solved_cell_id: -1,
        }
    }
}

/// NetworkWorldCache (sizeof 0x50).
pub struct NetworkWorldCache {
    /// Map from cell id to cell info (`max_load_factor` 1.0).
    pub cells: UnorderedMap<u32, NetworkCellInfo>,
    /// The copy Push keeps (`max_load_factor` 1.0).
    pub saved: UnorderedMap<u32, NetworkCellInfo>,
}

impl Default for NetworkWorldCache {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkWorldCache {
    /// Creates an empty cache: both maps are empty and their max load factor is 1.0.
    pub fn new() -> Self {
        Self { cells: UnorderedMap::new(), saved: UnorderedMap::new() }
    }

    /// Looks up a cell by id, returning it if present and None otherwise.
    pub fn get_cell(&mut self, id: u32) -> Option<&mut NetworkCellInfo> {
        self.cells.get_mut(&id)
    }

    /// Returns the cell for this id, inserting a default cell if the id is new.
    pub fn create_cell(&mut self, id: u32) -> &mut NetworkCellInfo {
        self.cells.get_or_insert_with(id, NetworkCellInfo::default)
    }

    /// Removes all cells from both maps. The maps keep their bucket capacity.
    pub fn clear(&mut self) {
        self.cells.clear();
        self.saved.clear();
    }

    /// Saves the current cells into the backup map: clears the backup, copies the load factor across (both stay 1.0), and inserts each cell in the current map's list order.
    pub fn push(&mut self) {
        self.saved.clear();
        for (k, v) in &self.cells {
            self.saved.insert(*k, v.clone());
        }
    }

    /// Restores the current cells from the backup map, mirroring push.
    pub fn pop(&mut self) {
        self.cells.clear();
        for (k, v) in &self.saved {
            self.cells.insert(*k, v.clone());
        }
    }

    /// Appends a copy of every cell to `out`, in the current map's list order.
    pub fn get_all_cells(&self, out: &mut Vec<NetworkCellInfo>) {
        for (_, v) in &self.cells {
            out.push(v.clone());
        }
    }

    /// Sets the solved-id field of every cell to -1.
    pub fn reset_solved_cell_ids(&mut self) {
        for (_, v) in self.cells.iter_mut() {
            v.solved_cell_id = -1;
        }
    }
}

impl Drop for NetworkWorldCache {
    /// Releases the backup map before the current map so cell occupant references are dropped in that order.
    /// Declaration order would drop them the other way round.
    fn drop(&mut self) {
        self.saved.clear();
        self.cells.clear();
    }
}
