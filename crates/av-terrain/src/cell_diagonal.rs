//! Which diagonal a terrain cell is drawn split along.
//! Every cell is split along the (0,0)-(1,1) diagonal, the fixed split. A cell uses the other diagonal where the game
//! flips it deliberately (vertex flags 0x1000 and 0x2000), or where a registered chunk-diagonal provider answers
//! `Anti` for a free cell: the drawn split of a free cell is the provider's answer. Cells the game pins
//! ([`PINNED_FLAGS`]: networks, lots, foundations, lot base textures, cliff flips, locked altitudes) keep the fixed
//! split whatever the provider answers, so nothing laid on the terrain is pierced. With no provider every free
//! cell keeps the fixed split, the original's terrain exactly.
//! Render only: `GetAltitude` keeps the fixed split, so simulation, saves and deterministic runs are unchanged.

/// The diagonal a terrain cell is split along. Corners are named (x, z) inside the cell: `00` is
/// the cell's own vertex, `10` the next one in x, `01` the next one in z.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellDiagonal {
    /// (0,0)-(1,1): the original's split for every cell without flip bits.
    Main,
    /// (1,0)-(0,1): the original's split for flipped cells (vertex flags 0x3000).
    Anti,
}

/// The vertex flags (u16 at offset 0x22 of the cell's vertex) that keep a cell on the fixed split:
/// - 0x20/0x40 hidden even/odd triangle. Set for networks, underground connections, lots and foundations that hide the terrain (bits 0-1). Which triangle they name depends on the split.
/// - 0x200 covered by a lot base texture (bit 2).
/// - 0x800 flipped cliff triangulation (set when a cliff is marked).
/// - 0x1000/0x2000 internal/external flip, for cliffs and networks with flag 0x01000000.
/// - 0x4000 locked altitude.
///   Not pinned (natural terrain and transient marks): 0x1/0x2/0x10 brush and region marks, 0x4 shore cliff, 0x8 cliff vertex, 0x400 volcanic ash.
pub const PINNED_FLAGS: u16 = 0x7a60;

/// The side of the square chunk of cells one [`ChunkDiagonals`] answers for.
pub const DIAGONAL_CHUNK_CELLS: u32 = 64;

/// The drawn split of every cell of one chunk of [`DIAGONAL_CHUNK_CELLS`] x [`DIAGONAL_CHUNK_CELLS`] cells: bit
/// `x` of row `z` set means the cell `(x, z)` of the chunk is drawn along the `Anti` diagonal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkDiagonals(pub [u64; DIAGONAL_CHUNK_CELLS as usize]);

impl ChunkDiagonals {
    /// Every cell of the chunk on the `Main` diagonal.
    pub const MAIN: ChunkDiagonals = ChunkDiagonals([0; DIAGONAL_CHUNK_CELLS as usize]);

    /// The split of the chunk's cell `(x, z)` (each below [`DIAGONAL_CHUNK_CELLS`]).
    #[must_use]
    pub fn of(&self, x: u32, z: u32) -> CellDiagonal {
        if self.0[(z % DIAGONAL_CHUNK_CELLS) as usize] >> (x % DIAGONAL_CHUNK_CELLS) & 1 != 0 {
            CellDiagonal::Anti
        } else {
            CellDiagonal::Main
        }
    }

    /// This chunk with the cell `(x, z)` drawn along `diagonal`.
    #[must_use]
    pub fn with(mut self, x: u32, z: u32, diagonal: CellDiagonal) -> ChunkDiagonals {
        let (row, bit) = ((z % DIAGONAL_CHUNK_CELLS) as usize, 1u64 << (x % DIAGONAL_CHUNK_CELLS));
        if diagonal == CellDiagonal::Anti {
            self.0[row] |= bit;
        } else {
            self.0[row] &= !bit;
        }
        self
    }
}

/// A host-registered provider of the drawn splits of a chunk, by chunk column and row: `None` leaves the chunk to
/// the game. It runs on the thread that builds the terrain geometry.
pub type ChunkDiagonalsFn = fn(chunk_x: u32, chunk_z: u32) -> Option<ChunkDiagonals>;

/// The registered provider.
static CHUNK_PROVIDER: std::sync::RwLock<Option<ChunkDiagonalsFn>> = std::sync::RwLock::new(None);
/// Whether a provider is registered: the one load an unregistered split pays.
static CHUNK_PROVIDER_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Goes up whenever a kept chunk answer may be stale (a provider registered or removed, altitudes changed).
static CHUNK_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The last chunk answer read on a thread: `(generation, chunk_x, chunk_z, answer)`.
type KeptChunk = Option<(u64, u32, u32, Option<ChunkDiagonals>)>;

thread_local! {
    /// The last chunk answer read on this thread: a geometry build walks a chunk's cells one after another.
    static KEPT_CHUNK: std::cell::RefCell<KeptChunk> = const { std::cell::RefCell::new(None) };
}

/// Registers `provider` as the source of the drawn splits; it replaces any provider before it.
pub fn register_chunk_diagonals(provider: ChunkDiagonalsFn) {
    *CHUNK_PROVIDER.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(provider);
    CHUNK_PROVIDER_ON.store(true, std::sync::atomic::Ordering::Release);
    invalidate_chunk_diagonals();
}

/// Removes the provider: every cell is split by the game again.
pub fn unregister_chunk_diagonals() {
    CHUNK_PROVIDER_ON.store(false, std::sync::atomic::Ordering::Release);
    *CHUNK_PROVIDER.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    invalidate_chunk_diagonals();
}

/// Whether a provider is registered.
#[must_use]
pub fn chunk_diagonals_registered() -> bool {
    CHUNK_PROVIDER_ON.load(std::sync::atomic::Ordering::Acquire)
}

/// Drops every kept chunk answer, so the provider is asked again (its answers changed, or the altitudes did).
pub fn invalidate_chunk_diagonals() {
    CHUNK_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// The provider's split of the cell `(x, z)`; `None` with no provider or when it leaves the chunk to the game.
#[must_use]
pub fn provided_diagonal(x: u32, z: u32) -> Option<CellDiagonal> {
    if !chunk_diagonals_registered() {
        return None;
    }
    let (chunk_x, chunk_z) = (x / DIAGONAL_CHUNK_CELLS, z / DIAGONAL_CHUNK_CELLS);
    let generation = CHUNK_GENERATION.load(std::sync::atomic::Ordering::Acquire);
    let kept = KEPT_CHUNK.with_borrow(|kept| match kept {
        Some((seen, cx, cz, answer)) if (*seen, *cx, *cz) == (generation, chunk_x, chunk_z) => Some(*answer),
        _ => None,
    });
    let answer = kept.unwrap_or_else(|| {
        // Copied out, so the provider runs with no lock held.
        let provider = *CHUNK_PROVIDER.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let answer = provider.and_then(|provider| provider(chunk_x, chunk_z));
        KEPT_CHUNK.set(Some((generation, chunk_x, chunk_z, answer)));
        answer
    });
    answer.map(|chunk| chunk.of(x, z))
}

/// Whether the drawn split of the cell `(x, z)` with vertex flags `flags` is the `Anti` one by the game's own flip
/// rules: a pinned cell (`PINNED_FLAGS`) keeps the fixed split; else a registered provider's answer decides, and a
/// chunk it leaves to the game keeps the fixed split.
pub fn cell_flip(x: u32, z: u32, flags: u16) -> bool {
    flags & PINNED_FLAGS == 0 && provided_diagonal(x, z) == Some(CellDiagonal::Anti)
}

/// Whether a cell's drawn split may follow its altitudes, so the cells around changed altitudes are re-split: a
/// provider is registered.
#[must_use]
pub fn split_follows_altitudes() -> bool {
    chunk_diagonals_registered()
}

#[cfg(test)]
mod tests_chunk_provider {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// How many times [`far_chunk`] ran.
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    /// The chunk the test provider answers for, far from every other test's terrain.
    const CHUNK: u32 = 7;

    /// Answers chunk (7, 7) only: its cell (1, 2) is drawn along `Anti`, every other cell along `Main`.
    fn far_chunk(chunk_x: u32, chunk_z: u32) -> Option<ChunkDiagonals> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        (chunk_x == CHUNK && chunk_z == CHUNK).then(|| ChunkDiagonals::MAIN.with(1, 2, CellDiagonal::Anti))
    }

    /// Holds the test lock and removes the provider when dropped.
    struct Registered {
        _held: crate::horizon_rules::test_lock::Held,
    }

    impl Drop for Registered {
        fn drop(&mut self) {
            unregister_chunk_diagonals();
        }
    }

    fn registered() -> Registered {
        let held = crate::horizon_rules::test_lock::hold();
        CALLS.store(0, Ordering::SeqCst);
        register_chunk_diagonals(far_chunk);
        Registered { _held: held }
    }

    /// The cell of chunk (7, 7) at `(x, z)` inside it.
    fn cell(x: u32, z: u32) -> (u32, u32) {
        (CHUNK * DIAGONAL_CHUNK_CELLS + x, CHUNK * DIAGONAL_CHUNK_CELLS + z)
    }

    /// Behaviour: a chunk bitset reads and writes each cell's bit, and nothing else.
    #[test]
    fn a_chunk_bitset_keeps_each_cell_apart() {
        let chunk = ChunkDiagonals::MAIN.with(63, 0, CellDiagonal::Anti).with(0, 63, CellDiagonal::Anti);
        assert_eq!(chunk.of(63, 0), CellDiagonal::Anti);
        assert_eq!(chunk.of(0, 63), CellDiagonal::Anti);
        assert_eq!(chunk.of(0, 0), CellDiagonal::Main);
        assert_eq!(chunk.of(62, 0), CellDiagonal::Main);
        assert_eq!(chunk.with(63, 0, CellDiagonal::Main).of(63, 0), CellDiagonal::Main);
        assert_eq!(chunk.with(63, 0, CellDiagonal::Main).of(0, 63), CellDiagonal::Anti);
    }

    /// Behaviour: with no provider every split is the fixed one, and altitude changes re-split nothing.
    /// Why: unsubscribed, the drawn terrain is the original's exactly.
    #[test]
    fn with_no_provider_the_fixed_split_decides() {
        let _lock = crate::horizon_rules::test_lock::hold();
        let (x, z) = cell(1, 2);
        assert!(!chunk_diagonals_registered());
        assert_eq!(provided_diagonal(x, z), None);
        assert!(!split_follows_altitudes());
        assert!(!cell_flip(x, z, 0), "original: the fixed split");
    }

    /// Behaviour: with no provider a free cell whose heights an adaptive split would flip (a raised (0,0) corner)
    /// keeps the fixed split, also through the terrain's own triangulation query the overlays read.
    /// Why: unsubscribed, the drawn split depends on the flags alone, never on the heights (the original's terrain).
    #[test]
    fn without_a_provider_every_free_cell_keeps_the_fixed_split() {
        use crate::terrain::{TVertex, Terrain};
        let _lock = crate::horizon_rules::test_lock::hold();
        let terrain = Terrain::new();
        terrain.cell_count_x.set(2);
        terrain.cell_count_z.set(2);
        terrain.vert_count_x.set(3);
        terrain.vert_count_z.set(3);
        terrain.vertex_count.set(9);
        let mut vertices = vec![TVertex { altitude: 10.0, ..TVertex::default() }; 9];
        vertices[0].altitude = 50.0;
        *terrain.vertices.borrow_mut() = vertices;
        assert!(!cell_flip(0, 0, 0), "a free cell keeps the fixed split");
        for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert!(!terrain.is_triangulation_flipped(x, z), "cell ({x}, {z}) keeps the fixed split");
        }
    }

    /// Behaviour: every flag the game pins a cell with keeps the fixed split even where the provider answers
    /// `Anti`; the natural and transient bits alone do not pin.
    /// Why: whatever is laid on a pinned cell (networks, lots, foundations, cliffs) follows the fixed split.
    #[test]
    fn pinned_cells_keep_the_fixed_split_whatever_the_provider_answers() {
        let _provider = registered();
        let (x, z) = cell(1, 2);
        for bit in [0x20u16, 0x40, 0x200, 0x800, 0x1000, 0x2000, 0x4000] {
            assert_eq!(bit & PINNED_FLAGS, bit);
            assert!(!cell_flip(x, z, bit), "{bit:#x} pins the cell");
            assert!(!cell_flip(x, z, bit | 0x8), "{bit:#x} with a cliff vertex pins the cell");
        }
        for natural in [0x1u16, 0x2, 0x4, 0x8, 0x10, 0x400, 0x41f] {
            assert_eq!(natural & PINNED_FLAGS, 0);
            assert!(cell_flip(x, z, natural), "{natural:#x} leaves the cell to the provider");
        }
    }

    /// Behaviour: a registered provider's bit decides a free cell of a chunk it answers, a pinned cell keeps the
    /// fixed split, and a chunk it leaves goes to the fixed split.
    /// Why: a mod supplies the split as a per-chunk bitset, and the engine keeps what is laid on the terrain
    /// unpierced.
    #[test]
    fn a_registered_provider_decides_the_free_cells_of_its_chunks() {
        let _provider = registered();
        assert!(split_follows_altitudes());
        let (x, z) = cell(1, 2);
        assert_eq!(provided_diagonal(x, z), Some(CellDiagonal::Anti));
        assert!(cell_flip(x, z, 0), "the provider flips a flat cell");
        assert!(!cell_flip(x, z, 0x4000), "a pinned cell keeps the fixed split");
        let (mx, mz) = cell(2, 1);
        assert!(!cell_flip(mx, mz, 0), "the provider's Main stays Main");
        let (ox, oz) = (CHUNK * DIAGONAL_CHUNK_CELLS - 1, z);
        assert_eq!(provided_diagonal(ox, oz), None, "chunk (6, 7) is left to the game");
        assert!(!cell_flip(ox, oz, 0), "a chunk left to the game keeps the fixed split");
    }

    /// Behaviour: one chunk's answer is asked once per thread until invalidated; removing the provider drops it.
    /// Why: a geometry build reads every cell of a chunk, the provider is asked once per chunk.
    #[test]
    fn a_chunk_is_asked_once_until_invalidated() {
        let provider = registered();
        let (x, z) = cell(1, 2);
        let (x2, z2) = cell(5, 9);
        assert_eq!(provided_diagonal(x, z), Some(CellDiagonal::Anti));
        assert_eq!(provided_diagonal(x2, z2), Some(CellDiagonal::Main));
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        invalidate_chunk_diagonals();
        assert_eq!(provided_diagonal(x, z), Some(CellDiagonal::Anti));
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
        drop(provider);
        assert_eq!(provided_diagonal(x, z), None);
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }
}
