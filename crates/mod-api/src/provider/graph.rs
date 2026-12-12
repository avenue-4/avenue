//! The pure applier of published pages, shared by the host's tests and the guest SDK so both compute one digest and
//! read one graph.
//!
//! A [`GraphCache`] applies `Begin`, `Page`* and `Seal` (projection schema 1), keeps the decoded tiles of the last
//! sealed revision, and answers the graph queries a route provider needs: [`GraphCache::outgoing`],
//! [`GraphCache::may_follow`], [`GraphCache::cost_ms`] and [`GraphCache::switch_entry_ms`].
//!
//! Layout of projection schema 1 (all little-endian, no padding):
//! - A node is a cell key `x << cell_shift | z`. A tile (page) holds 16x16 cells: page id
//!   `(x >> 4) << (cell_shift - 4) | (z >> 4)`, local index `(x & 15) << 4 | (z & 15)`.
//! - An edge id is `key * 40 + type * 4 + exit side` (type 0..=8, side 0..=3: -x, -z, +x, +z), and jump `k` of a
//!   cell is `key * 40 + 36 + k`.
//! - Topology body: `cells:u16`, then per cell in ascending local order `local:u8, types:u16, masks:[u16;
//!   popcount(types)], jumps:u8, [to_key:u32; jumps]`. Bit `to + from * 4` of a type's mask lets a traveller who
//!   entered from side `from` leave by side `to`.
//! - Dynamic body: `entries:u16`, then `local:u8, type:u8, cost_ms:u32` each; then `switches:u16`, then `local:u8,
//!   entry_ms:u32` each.
//! - A tombstone has an empty body and removes the tile.

use std::collections::BTreeMap;

use super::schema::{BeginRecord, ErrorCode, OpenRecord, PAGE_TILE_SHIFT, PageKind, PageRecord, SealRecord};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Travel types of a cell.
pub const TRAVEL_TYPES: u32 = 9;
/// Edge ids per cell key: nine types times four sides, then four jumps.
pub const EDGES_PER_CELL: u32 = 40;
/// The first jump slot of a cell's edge ids.
pub const FIRST_JUMP: u32 = 36;
/// The most jumps one cell may carry.
pub const MAX_JUMPS: u8 = 4;
/// The cell step of each exit side, in x and z.
const SIDE_DX: [i32; 4] = [-1, 0, 1, 0];
const SIDE_DZ: [i32; 4] = [0, -1, 0, 1];

fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME))
}

/// The digest of one tile: FNV-1a 64 over its encoded page body.
#[must_use]
pub fn tile_digest(body: &[u8]) -> u64 {
    fnv1a(FNV_OFFSET, body)
}

/// The digest of a projection: FNV-1a 64 over `(page id: u32 LE, tile digest: u64 LE)` of every present tile, in
/// ascending page order.
#[must_use]
pub fn projection_digest<'a>(tiles: impl IntoIterator<Item = (&'a u32, &'a u64)>) -> u64 {
    tiles
        .into_iter()
        .fold(FNV_OFFSET, |hash, (page, digest)| fnv1a(fnv1a(hash, &page.to_le_bytes()), &digest.to_le_bytes()))
}

/// An edge id of projection schema 1, taken apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Leaves cell `key` by side `side` travelling as type `travel`.
    Step { key: u32, travel: u8, side: u8 },
    /// Takes jump `index` of cell `key`.
    Jump { key: u32, index: u8 },
}

impl Edge {
    /// The parts of an edge id.
    #[must_use]
    pub fn of(id: u32) -> Edge {
        let (key, slot) = (id / EDGES_PER_CELL, id % EDGES_PER_CELL);
        if slot >= FIRST_JUMP {
            Edge::Jump { key, index: (slot - FIRST_JUMP) as u8 }
        } else {
            Edge::Step { key, travel: (slot / 4) as u8, side: (slot % 4) as u8 }
        }
    }

    /// The edge id; `None` when it does not fit a `u32` (the host refuses such cities at admission).
    #[must_use]
    pub fn id(self) -> Option<u32> {
        let (key, slot) = match self {
            Edge::Step { key, travel, side } => (key, u32::from(travel) * 4 + u32::from(side)),
            Edge::Jump { key, index } => (key, FIRST_JUMP + u32::from(index)),
        };
        key.checked_mul(EDGES_PER_CELL)?.checked_add(slot)
    }
}

/// One active cell of a topology page.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cell {
    local: u8,
    /// The connection mask of each travel type (zero for types the cell does not have).
    masks: [u16; TRAVEL_TYPES as usize],
    jumps: Vec<u32>,
}

/// The decoded topology page of one tile, cells in ascending local order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct TopologyTile {
    cells: Vec<Cell>,
}

/// The decoded dynamic page of one tile, each list in ascending order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DynamicTile {
    costs: Vec<((u8, u8), u32)>,
    switches: Vec<(u8, u32)>,
}

/// Reads little-endian fields off a page body; every short read is a bad body.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], ErrorCode> {
        let (head, rest) = self.0.split_first_chunk::<N>().ok_or(ErrorCode::BadEnvelope)?;
        self.0 = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8, ErrorCode> {
        Ok(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, ErrorCode> {
        self.take().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, ErrorCode> {
        self.take().map(u32::from_le_bytes)
    }

    fn end(&self) -> Result<(), ErrorCode> {
        if self.0.is_empty() { Ok(()) } else { Err(ErrorCode::BadEnvelope) }
    }
}

impl TopologyTile {
    fn decode(body: &[u8]) -> Result<TopologyTile, ErrorCode> {
        let mut r = Reader(body);
        let count = r.u16()?;
        let mut cells: Vec<Cell> = Vec::with_capacity(usize::from(count).min(256));
        for _ in 0..count {
            let local = r.u8()?;
            if cells.last().is_some_and(|last| last.local >= local) {
                return Err(ErrorCode::BadEnvelope);
            }
            let types = r.u16()?;
            if types >> TRAVEL_TYPES != 0 {
                return Err(ErrorCode::BadEnvelope);
            }
            let mut masks = [0u16; TRAVEL_TYPES as usize];
            for (t, mask) in masks.iter_mut().enumerate() {
                if types >> t & 1 != 0 {
                    *mask = r.u16()?;
                }
            }
            let jumps = r.u8()?;
            if jumps > MAX_JUMPS {
                return Err(ErrorCode::BadEnvelope);
            }
            let jumps = (0..jumps).map(|_| r.u32()).collect::<Result<Vec<u32>, ErrorCode>>()?;
            cells.push(Cell { local, masks, jumps });
        }
        r.end()?;
        Ok(TopologyTile { cells })
    }
}

impl DynamicTile {
    fn decode(body: &[u8]) -> Result<DynamicTile, ErrorCode> {
        let mut r = Reader(body);
        let count = r.u16()?;
        let mut costs: Vec<((u8, u8), u32)> = Vec::with_capacity(usize::from(count).min(2304));
        for _ in 0..count {
            let at = (r.u8()?, r.u8()?);
            if u32::from(at.1) >= TRAVEL_TYPES || costs.last().is_some_and(|last| last.0 >= at) {
                return Err(ErrorCode::BadEnvelope);
            }
            costs.push((at, r.u32()?));
        }
        let count = r.u16()?;
        let mut switches: Vec<(u8, u32)> = Vec::with_capacity(usize::from(count).min(256));
        for _ in 0..count {
            let local = r.u8()?;
            if switches.last().is_some_and(|last| last.0 >= local) {
                return Err(ErrorCode::BadEnvelope);
            }
            switches.push((local, r.u32()?));
        }
        r.end()?;
        Ok(DynamicTile { costs, switches })
    }
}

/// The tile digests of one revision, by page kind and page id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Tiles {
    topology: BTreeMap<u32, u64>,
    dynamic: BTreeMap<u32, u64>,
}

impl Tiles {
    fn digest(&self) -> u64 {
        projection_digest(self.topology.iter().chain(self.dynamic.iter()))
    }
}

/// An update between `Begin` and `Seal`: the digests of the result, and only the decoded tiles it changes (`None`
/// removes the tile). Activated only by a matching seal.
#[derive(Debug)]
struct Staged {
    begin: BeginRecord,
    applied: u32,
    tiles: Tiles,
    topology: BTreeMap<u32, Option<TopologyTile>>,
    dynamic: BTreeMap<u32, Option<DynamicTile>>,
}

/// The pages of the last sealed revision, and the update being received.
#[derive(Debug, Default)]
pub struct GraphCache {
    /// The key layout of the open session: `cell_shift`, and the epoch pages must carry. `None` before
    /// [`GraphCache::open`]; pages then apply without an epoch check and the graph queries answer nothing.
    layout: Option<(u8, u32)>,
    revision: Option<(u64, u64)>,
    tiles: Tiles,
    topology: BTreeMap<u32, TopologyTile>,
    dynamic: BTreeMap<u32, DynamicTile>,
    staged: Option<Staged>,
}

impl GraphCache {
    /// An empty cache: no revision until a baseline is sealed.
    #[must_use]
    pub fn new() -> GraphCache {
        GraphCache::default()
    }

    /// Starts a session: drops everything held (pages, revision, open update) and takes the key layout of `open`.
    pub fn open(&mut self, open: &OpenRecord) {
        *self = GraphCache { layout: Some((open.cell_shift, open.epoch)), ..GraphCache::default() };
    }

    /// The `(graph, inputs)` revision last sealed; `None` before the first baseline.
    #[must_use]
    pub fn revision(&self) -> Option<(u64, u64)> {
        self.revision
    }

    /// The projection digest of the sealed revision.
    #[must_use]
    pub fn digest(&self) -> u64 {
        self.tiles.digest()
    }

    /// The number of tiles of the sealed revision.
    #[must_use]
    pub fn tiles(&self) -> usize {
        self.tiles.topology.len()
    }

    /// Starts an update. A baseline starts from nothing; a delta must name the sealed revision as its base.
    ///
    /// # Errors
    /// [`ErrorCode::MissingBase`] for a delta whose base is not the sealed revision; [`ErrorCode::OutOfOrderPage`]
    /// while another update is open.
    pub fn begin(&mut self, begin: &BeginRecord) -> Result<(), ErrorCode> {
        if self.staged.is_some() {
            return Err(ErrorCode::OutOfOrderPage);
        }
        let tiles = if begin.baseline {
            Tiles::default()
        } else if self.revision == Some((begin.base_graph, begin.base_inputs)) {
            self.tiles.clone()
        } else {
            return Err(ErrorCode::MissingBase);
        };
        self.staged = Some(Staged {
            begin: begin.clone(),
            applied: 0,
            tiles,
            topology: BTreeMap::new(),
            dynamic: BTreeMap::new(),
        });
        Ok(())
    }

    /// Applies one page of the open update. A tombstone removes the tile from both kinds.
    ///
    /// # Errors
    /// [`ErrorCode::OutOfOrderPage`] with no open update or past the pages `Begin` announced;
    /// [`ErrorCode::BadEnvelope`] for a body that does not decode, a non-empty tombstone or a page of another epoch.
    /// The update is dropped on any error.
    pub fn page(&mut self, page: &PageRecord) -> Result<(), ErrorCode> {
        let result = self.apply_page(page);
        if result.is_err() {
            self.staged = None;
        }
        result
    }

    fn apply_page(&mut self, page: &PageRecord) -> Result<(), ErrorCode> {
        let epoch = self.layout.map(|(_, epoch)| epoch);
        let Some(staged) = self.staged.as_mut().filter(|staged| staged.applied < staged.begin.pages) else {
            return Err(ErrorCode::OutOfOrderPage);
        };
        if epoch.is_some_and(|epoch| epoch != page.epoch) {
            return Err(ErrorCode::BadEnvelope);
        }
        staged.applied += 1;
        let digest = tile_digest(&page.body);
        match page.kind {
            PageKind::Topology => {
                staged.topology.insert(page.page, Some(TopologyTile::decode(&page.body)?));
                staged.tiles.topology.insert(page.page, digest);
            }
            PageKind::Dynamic => {
                staged.dynamic.insert(page.page, Some(DynamicTile::decode(&page.body)?));
                staged.tiles.dynamic.insert(page.page, digest);
            }
            PageKind::Tombstone => {
                if !page.body.is_empty() {
                    return Err(ErrorCode::BadEnvelope);
                }
                staged.topology.insert(page.page, None);
                staged.dynamic.insert(page.page, None);
                staged.tiles.dynamic.remove(&page.page);
                staged.tiles.topology.remove(&page.page);
            }
        }
        Ok(())
    }

    /// Activates the open update when every announced page arrived, the seal names the update's target and its
    /// digest is the applied pages' digest; answers that digest. On any refusal the update is dropped and the sealed
    /// revision stays as it was.
    ///
    /// # Errors
    /// [`ErrorCode::OutOfOrderPage`] with no open update, a missing page, or a seal for another revision;
    /// [`ErrorCode::DigestMismatch`] when the digests differ.
    pub fn seal(&mut self, seal: &SealRecord) -> Result<u64, ErrorCode> {
        let staged = self.staged.take().ok_or(ErrorCode::OutOfOrderPage)?;
        let target = (staged.begin.target_graph, staged.begin.target_inputs);
        if staged.applied != staged.begin.pages || (seal.graph, seal.inputs) != target {
            return Err(ErrorCode::OutOfOrderPage);
        }
        let digest = staged.tiles.digest();
        if digest != seal.digest {
            return Err(ErrorCode::DigestMismatch);
        }
        if staged.begin.baseline {
            self.topology.clear();
            self.dynamic.clear();
        }
        for (page, tile) in staged.topology {
            match tile {
                Some(tile) => self.topology.insert(page, tile),
                None => self.topology.remove(&page),
            };
        }
        for (page, tile) in staged.dynamic {
            match tile {
                Some(tile) => self.dynamic.insert(page, tile),
                None => self.dynamic.remove(&page),
            };
        }
        self.tiles = staged.tiles;
        self.revision = Some(target);
        Ok(digest)
    }

    /// The page and local index of cell `key`, under the open layout.
    fn place(&self, key: u32) -> Option<(u32, u8, i32, i32)> {
        let (shift, _) = self.layout?;
        let shift = u32::from(shift);
        let (x, z) = (key >> shift, key & ((1u32 << shift) - 1));
        if x >> shift != 0 {
            return None;
        }
        let tiles_shift = shift.saturating_sub(PAGE_TILE_SHIFT);
        let page = (x >> PAGE_TILE_SHIFT) << tiles_shift | (z >> PAGE_TILE_SHIFT);
        let tile = (1u32 << PAGE_TILE_SHIFT) - 1;
        let local = ((x & tile) << PAGE_TILE_SHIFT | (z & tile)) as u8;
        Some((page, local, x as i32, z as i32))
    }

    fn cell(&self, key: u32) -> Option<&Cell> {
        let (page, local, _, _) = self.place(key)?;
        let cells = &self.topology.get(&page)?.cells;
        cells.binary_search_by_key(&local, |cell| cell.local).ok().map(|i| &cells[i])
    }

    /// The key of the cell one step from `key` by `side`; `None` off the key space.
    fn neighbour(&self, key: u32, side: u8) -> Option<u32> {
        let (shift, _) = self.layout?;
        let (_, _, x, z) = self.place(key)?;
        let (nx, nz) = (x + SIDE_DX[usize::from(side)], z + SIDE_DZ[usize::from(side)]);
        let side_len = 1i32 << shift;
        if nx < 0 || nz < 0 || nx >= side_len || nz >= side_len {
            return None;
        }
        Some((nx.cast_unsigned() << shift) | nz.cast_unsigned())
    }

    /// Whether cell `key` lets a traveller of type `travel` leave by `side` (from any entry side).
    fn leaves(&self, key: u32, travel: u8, side: u8) -> bool {
        self.cell(key).is_some_and(|cell| {
            let mask = cell.masks[usize::from(travel)];
            (0..4).any(|from| mask >> (u32::from(side) + from * 4) & 1 != 0)
        })
    }

    /// The edges leaving node (cell key) `node` in the sealed revision, in id order: each type and exit side some
    /// entry side allows, then its jumps.
    #[must_use]
    pub fn outgoing(&self, node: u32) -> Vec<u32> {
        let Some(cell) = self.cell(node) else { return Vec::new() };
        let steps = (0..TRAVEL_TYPES as u8)
            .flat_map(|travel| (0..4u8).map(move |side| (travel, side)))
            .filter(|&(travel, side)| self.leaves(node, travel, side))
            .map(|(travel, side)| Edge::Step { key: node, travel, side });
        let jumps = (0..cell.jumps.len() as u8).map(|index| Edge::Jump { key: node, index });
        steps.chain(jumps).filter_map(Edge::id).collect()
    }

    /// Whether edge `next` may follow edge `prev` in a path of the sealed revision. Both must exist. A step leads to
    /// the neighbour on its side, and `next` must leave that cell by a side its mask allows for the traveller who
    /// entered from the opposite side; a type change is allowed only at a cell with a transit switch. A jump leads
    /// to its target cell, where any existing edge may follow (schema 1 does not carry a jump's travel type).
    #[must_use]
    pub fn may_follow(&self, prev: u32, next: u32) -> bool {
        let Edge::Step { key: next_key, travel: next_travel, side: next_side } = Edge::of(next) else {
            // A jump follows like a step into its cell: it must exist and start where `prev` arrives.
            return self.arrival(prev).is_some_and(|(at, _)| Edge::of(next).key() == at && self.exists(next));
        };
        let Some((at, entry)) = self.arrival(prev) else { return false };
        if at != next_key || !self.exists(next) {
            return false;
        }
        let Some(cell) = self.cell(at) else { return false };
        if let (Edge::Step { travel, .. }, Some(entry)) = (Edge::of(prev), entry) {
            if travel != next_travel && self.switch_entry_ms(at).is_none() {
                return false;
            }
            return cell.masks[usize::from(next_travel)] >> (u32::from(next_side) + u32::from(entry) * 4) & 1 != 0;
        }
        true
    }

    /// Where edge `prev` arrives: the cell, and the side it enters by (`None` after a jump).
    fn arrival(&self, prev: u32) -> Option<(u32, Option<u8>)> {
        if !self.exists(prev) {
            return None;
        }
        match Edge::of(prev) {
            Edge::Step { key, side, .. } => Some((self.neighbour(key, side)?, Some((side + 2) % 4))),
            Edge::Jump { key, index } => Some((*self.cell(key)?.jumps.get(usize::from(index))?, None)),
        }
    }

    fn exists(&self, edge: u32) -> bool {
        match Edge::of(edge) {
            Edge::Step { key, travel, side } => u32::from(travel) < TRAVEL_TYPES && self.leaves(key, travel, side),
            Edge::Jump { key, index } => self.cell(key).is_some_and(|cell| usize::from(index) < cell.jumps.len()),
        }
    }

    /// The published step cost of entering node `node` as type `travel`, in milli-cost.
    #[must_use]
    pub fn cost_ms(&self, node: u32, travel: u8) -> Option<u32> {
        let (page, local, _, _) = self.place(node)?;
        let costs = &self.dynamic.get(&page)?.costs;
        costs.binary_search_by_key(&(local, travel), |entry| entry.0).ok().map(|i| costs[i].1)
    }

    /// The published entry cost of the transit switch at node `node`, in milli-cost.
    #[must_use]
    pub fn switch_entry_ms(&self, node: u32) -> Option<u32> {
        let (page, local, _, _) = self.place(node)?;
        let switches = &self.dynamic.get(&page)?.switches;
        switches.binary_search_by_key(&local, |entry| entry.0).ok().map(|i| switches[i].1)
    }
}

impl Edge {
    /// The cell the edge leaves.
    #[must_use]
    pub fn key(self) -> u32 {
        match self {
            Edge::Step { key, .. } | Edge::Jump { key, .. } => key,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begin(base: (u64, u64), target: (u64, u64), pages: u32, baseline: bool) -> BeginRecord {
        BeginRecord {
            base_graph: base.0,
            base_inputs: base.1,
            target_graph: target.0,
            target_inputs: target.1,
            pages,
            baseline,
        }
    }

    fn page(kind: PageKind, page: u32, body: &[u8]) -> PageRecord {
        PageRecord { kind, page, epoch: 1, body: body.to_vec() }
    }

    /// A topology body: per cell `(local, [(type, mask)], jumps)`.
    fn topology(cells: &[(u8, &[(u8, u16)], &[u32])]) -> Vec<u8> {
        let mut out = (cells.len() as u16).to_le_bytes().to_vec();
        for &(local, masks, jumps) in cells {
            out.push(local);
            out.extend_from_slice(&masks.iter().fold(0u16, |b, &(t, _)| b | 1 << t).to_le_bytes());
            for &(_, mask) in masks {
                out.extend_from_slice(&mask.to_le_bytes());
            }
            out.push(jumps.len() as u8);
            jumps.iter().for_each(|to| out.extend_from_slice(&to.to_le_bytes()));
        }
        out
    }

    /// A dynamic body: `[(local, type, cost)]`, `[(local, entry)]`.
    fn dynamic(costs: &[(u8, u8, u32)], switches: &[(u8, u32)]) -> Vec<u8> {
        let mut out = (costs.len() as u16).to_le_bytes().to_vec();
        for &(local, t, cost) in costs {
            out.extend_from_slice(&[local, t]);
            out.extend_from_slice(&cost.to_le_bytes());
        }
        out.extend_from_slice(&(switches.len() as u16).to_le_bytes());
        for &(local, entry) in switches {
            out.push(local);
            out.extend_from_slice(&entry.to_le_bytes());
        }
        out
    }

    fn open(cell_shift: u8) -> OpenRecord {
        OpenRecord { cell_shift, epoch: 1, ..OpenRecord::default() }
    }

    /// Behaviour: the digests are FNV-1a 64 as written out by hand: the empty body is the offset basis, and one tile
    /// hashes its page id then its digest, little-endian.
    #[test]
    fn digests_are_fnv1a_over_the_documented_bytes() {
        assert_eq!(tile_digest(&[]), 0xcbf2_9ce4_8422_2325);
        assert_eq!(tile_digest(b"a"), 0xaf63_dc4c_8601_ec8c);
        let tiles = BTreeMap::from([(1u32, 0u64)]);
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for byte in [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
            hash = (hash ^ byte).wrapping_mul(0x0100_0000_01b3);
        }
        assert_eq!(projection_digest(&tiles), hash);
    }

    /// Behaviour: a baseline of pages becomes the sealed revision only with the seal's matching digest; a wrong
    /// digest is `DigestMismatch` and keeps the last sealed revision; a delta applies on that base, and a delta from a
    /// base the cache does not hold is `MissingBase`.
    #[test]
    fn graph_cache_applies_pages_and_verifies_the_seal_digest() {
        let road = topology(&[(0, &[(1, 0x0004)], &[])]);
        let (cost, toll) = (dynamic(&[(0, 1, 500)], &[]), dynamic(&[(0, 1, 900)], &[]));
        let mut cache = GraphCache::new();
        cache.begin(&begin((0, 0), (17, 4), 2, true)).expect("a baseline");
        cache.page(&page(PageKind::Topology, 3, &road)).expect("page 0");
        cache.page(&page(PageKind::Dynamic, 3, &cost)).expect("page 1");
        // The topology tiles then the dynamic tiles, each `(page id, tile digest)`, chained by hand.
        let entry = |hash: u64, page: u32, body: &[u8]| {
            fnv1a(fnv1a(hash, &page.to_le_bytes()), &tile_digest(body).to_le_bytes())
        };
        let sealed = entry(entry(FNV_OFFSET, 3, &road), 3, &cost);
        assert_eq!(cache.seal(&SealRecord { graph: 17, inputs: 4, digest: sealed }), Ok(sealed));
        assert_eq!(cache.revision(), Some((17, 4)));
        assert_eq!(cache.digest(), sealed);

        cache.begin(&begin((17, 4), (17, 5), 1, false)).expect("a delta on the sealed base");
        cache.page(&page(PageKind::Dynamic, 3, &toll)).expect("page 0");
        assert_eq!(cache.seal(&SealRecord { graph: 17, inputs: 5, digest: 1 }), Err(ErrorCode::DigestMismatch));
        assert_eq!((cache.revision(), cache.digest()), (Some((17, 4)), sealed), "nothing activated");

        assert_eq!(cache.begin(&begin((16, 4), (18, 5), 0, false)), Err(ErrorCode::MissingBase));
        cache.begin(&begin((17, 4), (18, 4), 1, false)).expect("a delta");
        cache.page(&page(PageKind::Tombstone, 3, b"")).expect("a tombstone");
        let empty = projection_digest(&BTreeMap::new());
        assert_eq!(cache.seal(&SealRecord { graph: 18, inputs: 4, digest: empty }), Ok(empty));
        assert_eq!(cache.revision(), Some((18, 4)));
    }

    /// Behaviour: a page with no open update or past the announced count, a seal before the last page, and a seal for
    /// another revision are `OutOfOrderPage`, and the update is dropped.
    #[test]
    fn pages_out_of_order_drop_the_update() {
        let x = topology(&[(0, &[(0, 1)], &[])]);
        let mut cache = GraphCache::new();
        assert_eq!(cache.page(&page(PageKind::Topology, 0, &x)), Err(ErrorCode::OutOfOrderPage));
        cache.begin(&begin((0, 0), (1, 1), 1, true)).expect("a baseline");
        assert_eq!(cache.begin(&begin((0, 0), (1, 1), 1, true)), Err(ErrorCode::OutOfOrderPage), "one at a time");
        cache.page(&page(PageKind::Topology, 0, &x)).expect("page 0");
        assert_eq!(cache.page(&page(PageKind::Topology, 1, &x)), Err(ErrorCode::OutOfOrderPage), "past the count");
        assert_eq!(cache.seal(&SealRecord { graph: 1, inputs: 1, digest: 0 }), Err(ErrorCode::OutOfOrderPage));
        cache.begin(&begin((0, 0), (1, 1), 2, true)).expect("a baseline");
        cache.page(&page(PageKind::Topology, 0, &x)).expect("page 0");
        assert_eq!(cache.seal(&SealRecord { graph: 1, inputs: 1, digest: 0 }), Err(ErrorCode::OutOfOrderPage));
        cache.begin(&begin((0, 0), (1, 1), 0, true)).expect("a baseline");
        let empty = projection_digest(&BTreeMap::new());
        assert_eq!(cache.seal(&SealRecord { graph: 2, inputs: 1, digest: empty }), Err(ErrorCode::OutOfOrderPage));
        assert_eq!(cache.revision(), None);
    }

    /// Behaviour: bodies that do not decode (short, trailing bytes, locals out of order, a type past 8, a non-empty
    /// tombstone, a page of another epoch) are `BadEnvelope` and drop the update.
    /// Why: the receiver validates before applying; a half-applied tile must never be searched.
    #[test]
    fn malformed_bodies_are_refused_and_drop_the_update() {
        let good = topology(&[(1, &[(0, 1)], &[])]);
        let mut trailing = good.clone();
        trailing.push(0);
        let unordered = topology(&[(2, &[(0, 1)], &[]), (1, &[(0, 1)], &[])]);
        let bad_type = dynamic(&[(0, 9, 1)], &[]);
        let cases: [(PageKind, &[u8], u32); 6] = [
            (PageKind::Topology, &good[..3], 1),
            (PageKind::Topology, &trailing, 1),
            (PageKind::Topology, &unordered, 1),
            (PageKind::Dynamic, &bad_type, 1),
            (PageKind::Tombstone, &[0], 1),
            (PageKind::Topology, &good, 2),
        ];
        for (i, (kind, body, epoch)) in cases.into_iter().enumerate() {
            let mut cache = GraphCache::new();
            cache.open(&open(8));
            cache.begin(&begin((0, 0), (1, 0), 2, true)).expect("a baseline");
            let record = PageRecord { kind, page: 0, epoch, body: body.to_vec() };
            assert_eq!(cache.page(&record), Err(ErrorCode::BadEnvelope), "case {i}");
            assert_eq!(cache.seal(&SealRecord { graph: 1, inputs: 0, digest: 0 }), Err(ErrorCode::OutOfOrderPage));
        }
    }

    /// Behaviour: after a sealed baseline, `outgoing` lists each type and side some entry allows plus the jumps, as
    /// `key * 40 + type * 4 + side` and `key * 40 + 36 + k`; `may_follow` accepts a step into the neighbour that
    /// leaves by a side allowed for the entry side, refuses a disallowed turn, a non-adjacent cell and a type change
    /// without a switch, and accepts it at a switch. A tombstone removes the tile's edges; `open` forgets everything.
    /// Why: the guest SDK and the host overlay answer route legality from this one implementation.
    #[test]
    fn the_sealed_graph_answers_edges_and_legal_successors() {
        // Cell shift 5: tiles of 16 cells, page = (x >> 4) << 1 | z >> 4. A road along z = 2 from x = 14 to 17
        // crosses pages 0 and 2. Car (type 1) masks: from -x (side 0) to +x (side 2) is bit 2 + 0 * 4.
        let key = |x: u32, z: u32| x << 5 | z;
        let east = 1u16 << 2;
        let both = east | 1 << 4 * 2;
        let west_tile = topology(&[(14 << 4 | 2, &[(1, east)], &[]), (15 << 4 | 2, &[(1, both), (3, east)], &[99])]);
        let east_tile = topology(&[(2, &[(1, both)], &[]), (1 << 4 | 2, &[(1, both)], &[])]);
        let switch = dynamic(&[(2, 1, 750)], &[(2, 40)]);
        let mut cache = GraphCache::new();
        cache.open(&open(5));
        cache.begin(&begin((0, 0), (1, 0), 3, true)).expect("a baseline");
        cache.page(&page(PageKind::Topology, 0, &west_tile)).expect("west");
        cache.page(&page(PageKind::Topology, 2, &east_tile)).expect("east");
        cache.page(&page(PageKind::Dynamic, 2, &switch)).expect("costs");
        let digest = cache.staged.as_ref().expect("open").tiles.digest();
        cache.seal(&SealRecord { graph: 1, inputs: 0, digest }).expect("sealed");

        let id = |key: u32, t: u32, side: u32| key * 40 + t * 4 + side;
        let at15 = key(15, 2);
        assert_eq!(cache.outgoing(at15), vec![id(at15, 1, 0), id(at15, 1, 2), id(at15, 3, 2), at15 * 40 + 36]);
        assert_eq!(cache.outgoing(key(3, 3)), Vec::<u32>::new(), "no such cell");
        assert_eq!(Edge::of(at15 * 40 + 36), Edge::Jump { key: at15, index: 0 });
        assert_eq!(cache.cost_ms(key(16, 2), 1), Some(750));
        assert_eq!(cache.switch_entry_ms(key(16, 2)), Some(40));

        let (into15, into16) = (id(key(14, 2), 1, 2), id(at15, 1, 2));
        assert!(cache.may_follow(into15, into16), "straight on across the page boundary");
        assert!(!cache.may_follow(into15, id(at15, 1, 0)), "a U-turn the mask does not allow");
        assert!(cache.may_follow(into16, id(key(16, 2), 1, 2)));
        assert!(!cache.may_follow(into15, id(key(16, 2), 1, 2)), "not the neighbour");
        assert!(!cache.may_follow(into15, id(at15, 3, 2)), "a type change without a switch");
        assert!(!cache.may_follow(id(key(14, 2), 1, 0), into16), "prev does not exist");

        cache.begin(&begin((1, 0), (2, 0), 1, false)).expect("a delta");
        cache.page(&page(PageKind::Tombstone, 2, b"")).expect("a tombstone");
        let digest = cache.staged.as_ref().expect("open").tiles.digest();
        cache.seal(&SealRecord { graph: 2, inputs: 0, digest }).expect("sealed");
        assert_eq!(cache.outgoing(key(16, 2)), Vec::<u32>::new());
        assert_eq!(cache.cost_ms(key(16, 2), 1), None);
        assert!(!cache.may_follow(into16, id(key(16, 2), 1, 2)));
        assert_eq!(cache.outgoing(at15).len(), 4, "the other tile is untouched");

        cache.open(&open(5));
        assert_eq!((cache.revision(), cache.tiles(), cache.outgoing(at15).len()), (None, 0, 0));
    }

    /// Behaviour: a type change is a legal successor at a cell with a transit switch.
    #[test]
    fn a_type_change_needs_a_switch() {
        let key = |x: u32, z: u32| x << 5 | z;
        let east = 1u16 << 2;
        let tile = topology(&[(1 << 4, &[(1, east)], &[]), (2 << 4, &[(1, east), (3, east)], &[])]);
        let mut cache = GraphCache::new();
        cache.open(&open(5));
        for (switches, legal) in [(&[][..], false), (&[(2 << 4, 10u32)][..], true)] {
            let costs = dynamic(&[], switches);
            cache.begin(&begin((0, 0), (1, 0), 2, true)).expect("a baseline");
            cache.page(&page(PageKind::Topology, 0, &tile)).expect("topology");
            cache.page(&page(PageKind::Dynamic, 0, &costs)).expect("dynamic");
            let digest = cache.staged.as_ref().expect("open").tiles.digest();
            cache.seal(&SealRecord { graph: 1, inputs: 0, digest }).expect("sealed");
            let into = key(1, 0) * 40 + 4 + 2;
            assert_eq!(cache.may_follow(into, key(2, 0) * 40 + 3 * 4 + 2), legal);
        }
    }
}
