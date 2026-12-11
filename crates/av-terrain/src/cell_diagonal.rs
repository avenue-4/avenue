//! Which diagonal a terrain cell is split along.
//! Fixed cells are split along the (0,0)-(1,1) diagonal. They use the other diagonal only where the game flips them deliberately (vertex flags 0x1000 and 0x2000). Slopes facing the perpendicular direction would otherwise get saw-tooth ridges and corners. A registered chunk-diagonal provider may split free cells along the diagonal with the smaller altitude difference (the standard adaptive quad split), so slopes look the same in all four directions.
//! Render only: `GetAltitude` keeps the fixed split, so simulation, saves and deterministic runs are unchanged. Cliff-flipped cells already draw with a split `GetAltitude` does not follow; this extends that to the cells this rule flips.
//! Vertex normals are per vertex (the sum of the six fixed-split faces), and texture coordinates are per vertex, so lighting and textures stay continuous with either split.
//! Nothing pokes through. Everything laid on the terrain follows `GetAltitude`'s fixed split: roads, rails and bridge ends, lot foundations, lot base textures, flora and props. A plain surface road sets no terrain flag at all; network hiding writes only the hidden triangles and flips, and lot base textures set bit 2. So a flag check alone cannot keep grass out of a road. Two rules together do:
//! - Flags (`PINNED_FLAGS`): every cell the game marks keeps the fixed split.
//! - Geometry (`anti_stays_below_main`): a free cell is flipped only when the flipped surface lies at or below the fixed one everywhere in the cell. The two splits share the four corners and the four edges, and their difference is a pyramid with its apex at the centre, (h10 + h01) / 2 against (h00 + h11) / 2. The sign of that one difference therefore holds for the whole cell. Whatever sits on a cell at `GetAltitude` (or above it) is never pierced by the drawn terrain, occupied or not, with no occupant lookup and no re-split when an occupant arrives. Neighbour cells cannot poke either, because the shared edges are the same with both splits.
//! - Gap (`centre_gap_is_bounded`): the flipped surface may sink below the fixed one only by the slope it fixes (or `MAX_CENTER_GAP`). This keeps a steep ridge whose ends nearly tie from drawing a deep notch under the cursor and whatever sits on the cell.
//! The price: a cell whose lone corner is low (a valley or a dip) keeps the fixed split, since the flipped one would rise above the fixed one there. Peaks, ridges and saddle sides facing any direction still get the smooth split.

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

/// The diagonal with the smaller altitude difference between its ends; ties (flat cells,
/// planar slopes along x or z) keep the original's `Main`.
pub fn choose_cell_diagonal(h00: f32, h10: f32, h01: f32, h11: f32) -> CellDiagonal {
    if (h00 - h11).abs() <= (h10 - h01).abs() { CellDiagonal::Main } else { CellDiagonal::Anti }
}

/// True when the `Anti` split of the cell lies at or below the `Main` split (the one `GetAltitude` and everything laid on the terrain follow) at every point of the cell. Equivalently, the centre of `Anti`, (h10 + h01) / 2, is not above the centre of `Main`, (h00 + h11) / 2.
pub fn anti_stays_below_main(h00: f32, h10: f32, h01: f32, h11: f32) -> bool {
    h10 + h01 <= h00 + h11
}

/// The centre gap (how far the `Anti` surface drops below `Main`'s at the cell centre,
/// where the two differ most) any flip may have, however small its diagonal margin.
pub const MAX_CENTER_GAP: f32 = 1.5;

/// True when the drop of the flipped surface below `GetAltitude`'s, at most ((h00 + h11) - (h10 + h01)) / 2 at the centre, is bounded. It is bounded if it is within [`MAX_CENTER_GAP`], or within the margin by which `Anti` wins the minimum-delta choice, |h00 - h11| - |h10 - h01|.
/// A lone raised corner, a planar diagonal slope and a valley between unequal banks pass, because the flip fixes a slope at least as large as the gap. A steep ridge along the main diagonal whose two ends nearly tie, e.g. (10, 0, 0, 8), does not. The flip would drop the drawn centre 9 m below where the cursor picks and where lots, props and networks sit.
pub fn centre_gap_is_bounded(h00: f32, h10: f32, h01: f32, h11: f32) -> bool {
    let gap = ((h00 + h11) - (h10 + h01)) * 0.5;
    let margin = (h00 - h11).abs() - (h10 - h01).abs();
    gap <= MAX_CENTER_GAP.max(margin)
}

/// True when the adaptive rule alone draws the cell along the `Anti` diagonal: no pinned flag (`PINNED_FLAGS`),
/// `choose_cell_diagonal` says `Anti`, the flipped surface does not rise above the fixed one
/// (`anti_stays_below_main`) nor sink far below it (`centre_gap_is_bounded`). The heights are read only when needed
/// (`heights` gives h00, h10, h01, h11).
pub fn adaptive_flip_with(flags: u16, heights: impl FnOnce() -> [f32; 4]) -> bool {
    if flags & PINNED_FLAGS != 0 {
        return false;
    }
    let [h00, h10, h01, h11] = heights();
    choose_cell_diagonal(h00, h10, h01, h11) == CellDiagonal::Anti
        && anti_stays_below_main(h00, h10, h01, h11)
        && centre_gap_is_bounded(h00, h10, h01, h11)
}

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
mod tests;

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

#[cfg(test)]
mod tests_centre_gap {
    use super::*;

    /// A steep ridge along the main diagonal whose ends nearly tie (10 and 8 over a 0/0 anti diagonal) is not flipped. The flip would sink the drawn centre 9 m below `GetAltitude`, where the pick and everything laid on the cell are.
    #[test]
    fn steep_ridge_with_near_tied_ends_keeps_the_fixed_split() {
        let h = [10.0f32, 0.0, 0.0, 8.0];
        assert_eq!(choose_cell_diagonal(h[0], h[1], h[2], h[3]), CellDiagonal::Anti);
        assert!(anti_stays_below_main(h[0], h[1], h[2], h[3]));
        assert!(!centre_gap_is_bounded(h[0], h[1], h[2], h[3]));
        assert!(!adaptive_flip_with(0, || h));
    }

    /// The flips the adaptive split is for keep happening: a lone raised corner, a valley between unequal
    /// banks, a planar diagonal slope and a gentle near-tie within `MAX_CENTER_GAP`.
    #[test]
    fn peaks_valleys_and_planes_still_flip() {
        for h in [[50.0f32, 10.0, 10.0, 10.0], [30.0, 0.0, 0.0, 5.0], [0.0, 10.0, 10.0, 20.0], [1.0, 0.0, 0.0, 0.9]] {
            assert!(adaptive_flip_with(0, || h), "{h:?}");
        }
    }
}
