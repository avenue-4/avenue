//! Public projection v1: the traffic mirror cut into 16x16-cell tiles, each published as a topology page and a
//! dynamic page, with revisions and digests the guest's `GraphCache` reproduces.
//!
//! - A node is an active cell key (`x << cell_shift | z`): a cell with a connection mask, a tunnel mouth or a
//!   transit switch. An edge id is `key * 40 + type * 4 + exit side`, and `key * 40 + 36 + k` is jump `k`; both are
//!   derived from the key, so an edit never shifts the ids of another cell.
//! - Topology body: `cells:u16`, then per cell `local:u8 ((x & 15) << 4 | z & 15), types:u16, masks:[u16; popcount
//!   (types)], jumps:u8, [to_key:u32; jumps]`.
//! - Dynamic body: `entries:u16`, then per entry `local:u8, type:u8, cost_ms:u32`; then `switches:u16`, then per
//!   switch `local:u8, entry_ms:u32`. `cost_ms` is the step cost of entering the cell with that type, in integer
//!   milli-cost rounded to nearest with ties to even. Congestion is the batch mirror's: pinned for the pass.
//! - Tombstone: an empty body; the tile has no active cell any more.
//!
//! Revisions are this projection's own, never `world_epoch`: `graph` advances by one when a topology page changes,
//! `inputs` by one when a dynamic page changes in a tile whose topology did not. Both use checked arithmetic;
//! exhaustion is a fault.

use std::collections::{BTreeMap, BTreeSet};

use av_iface::GridRect;
use avenue_mod_api::provider::graph::{projection_digest, tile_digest};
use avenue_mod_api::provider::schema::{PAGE_TILE_SHIFT, PageKind, PageRecord};

use super::super::snapshot::SnapshotWorld;
use super::costs::Costs;
use super::journal::{Mark, Marks};
use crate::path_finder::{K_TRAVEL_MODE_TO_TRANSIT_NETWORK, PathWorld, network_step_cost};

/// The largest cell shift projection v1 publishes: every edge id of a 1024x1024 key space fits a `u32`.
pub(crate) const MAX_CELL_SHIFT: u32 = 10;
/// Cells per tile side.
const TILE_SHIFT: u32 = PAGE_TILE_SHIFT;
const TILE: i32 = 1 << TILE_SHIFT;
/// Travel types of a cell record.
const TYPES: usize = 9;

/// Work and traffic counters of one projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectionStats {
    /// Cells read from the mirror (host scans, counted apart from bytes sent).
    pub cells_scanned: u64,
    /// Pages encoded, tombstones included.
    pub pages_built: u64,
    pub topology_bytes: u64,
    pub dynamic_bytes: u64,
    pub tombstones: u64,
}

/// One publication: a baseline, or a delta from `base`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delta {
    /// `(graph, inputs)` the delta applies on.
    pub base: (u64, u64),
    /// `(graph, inputs)` it makes.
    pub target: (u64, u64),
    pub baseline: bool,
    pub pages: Vec<PageRecord>,
    /// The projection digest of the target.
    pub digest: u64,
}

impl Delta {
    /// The bytes of the pages' bodies.
    pub(crate) fn body_bytes(&self) -> u64 {
        self.pages.iter().map(|page| page.body.len() as u64).sum()
    }
}

/// Admits a provider whose store must hold the baseline's pages plus its declared workspace.
///
/// # Errors
/// [`ProjectionFault::AdmissionRefused`] with the needed and available bytes when they do not fit.
pub(crate) fn admit(baseline: &Delta, workspace_bytes: u64, store_bytes: u64) -> Result<(), ProjectionFault> {
    let needed = baseline.body_bytes().saturating_add(workspace_bytes);
    if needed > store_bytes {
        return Err(ProjectionFault::AdmissionRefused { needed, available: store_bytes });
    }
    Ok(())
}

/// Why a projection cannot advance or start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectionFault {
    /// A revision would pass `u64::MAX`.
    RevisionExhausted,
    /// The city's key space does not fit the v1 edge ids.
    CellShift { cell_shift: u32, max: u32 },
    /// The encoded projection plus the provider's workspace does not fit its store.
    AdmissionRefused { needed: u64, available: u64 },
}

/// The encoded pages of one tile, when it has an active cell.
struct TileBodies {
    topology: Vec<u8>,
    dynamic: Vec<u8>,
}

/// The host side of a projection: the tile digests of the last published revision.
#[derive(Debug)]
pub(crate) struct Projection {
    city: u64,
    epoch: u32,
    cell_shift: u32,
    graph: u64,
    inputs: u64,
    topology: BTreeMap<u32, u64>,
    dynamic: BTreeMap<u32, u64>,
    stats: ProjectionStats,
    /// The costs the composed cost transforms moved; every other entry publishes the game's cost.
    costs: Costs,
    /// Tiles whose adjusted costs changed since the last publication: the next advance rescans them.
    repriced: BTreeSet<u32>,
}

impl Projection {
    /// An empty projection of city generation `city`, before its baseline.
    ///
    /// # Errors
    /// [`ProjectionFault::CellShift`] for a key space over [`MAX_CELL_SHIFT`], before anything is scanned.
    pub(crate) fn new(city: u64, cell_shift: u32) -> Result<Projection, ProjectionFault> {
        if cell_shift > MAX_CELL_SHIFT {
            return Err(ProjectionFault::CellShift { cell_shift, max: MAX_CELL_SHIFT });
        }
        Ok(Projection {
            city,
            epoch: 1,
            cell_shift,
            graph: 0,
            inputs: 0,
            topology: BTreeMap::new(),
            dynamic: BTreeMap::new(),
            stats: ProjectionStats::default(),
            costs: Costs::new(),
            repriced: BTreeSet::new(),
        })
    }

    /// A new projection of `world` and its baseline: the reference an incremental projection must match.
    ///
    /// # Errors
    /// As [`Projection::new`] and [`Projection::baseline`].
    pub(crate) fn fresh(city: u64, world: &SnapshotWorld) -> Result<(Projection, Delta), ProjectionFault> {
        let mut projection = Projection::new(city, world.mirror.cell_shift)?;
        let delta = projection.baseline(world)?;
        Ok((projection, delta))
    }

    #[cfg(test)]
    pub(crate) fn seed_revisions(&mut self, graph: u64, inputs: u64) {
        (self.graph, self.inputs) = (graph, inputs);
    }

    pub(crate) fn city(&self) -> u64 {
        self.city
    }

    pub(crate) fn epoch(&self) -> u32 {
        self.epoch
    }

    pub(crate) fn cell_shift(&self) -> u32 {
        self.cell_shift
    }

    /// The `(graph, inputs)` of the last publication.
    pub(crate) fn revision(&self) -> (u64, u64) {
        (self.graph, self.inputs)
    }

    pub(crate) fn stats(&self) -> ProjectionStats {
        self.stats
    }

    /// The cost the composed cost transforms in force give `(cell key, travel type)`, if they moved it.
    pub(crate) fn adjusted_cost(&self, key: u32, travel: u8) -> Option<u32> {
        self.costs.get(&(key, travel)).copied()
    }

    /// The composed cost transforms the next publication applies. The tiles of every cost that differs from the
    /// costs in force are rescanned by the next [`Projection::advance`], so a change of pricing alone publishes only
    /// the dynamic pages it moves, and an unchanged pricing publishes nothing.
    pub(crate) fn set_costs(&mut self, costs: Costs) {
        let mut moved: BTreeSet<(u32, u8)> = BTreeSet::new();
        moved.extend(self.costs.iter().filter(|(entry, cost)| costs.get(entry) != Some(cost)).map(|(e, _)| *e));
        moved.extend(costs.iter().filter(|(entry, cost)| self.costs.get(entry) != Some(cost)).map(|(e, _)| *e));
        let shift = self.tiles_shift();
        let low_bits = (1u32 << self.cell_shift) - 1;
        self.repriced.extend(moved.into_iter().map(|(key, _)| {
            let (x, z) = (key >> self.cell_shift, key & low_bits);
            (x >> TILE_SHIFT) << shift | (z >> TILE_SHIFT)
        }));
        self.costs = costs;
    }

    /// The projection digest: FNV-1a 64 over `(page, tile digest)` of the topology tiles, then of the dynamic tiles,
    /// each in ascending page order (as `GraphCache::digest`).
    pub(crate) fn digest(&self) -> u64 {
        projection_digest(self.topology.iter().chain(self.dynamic.iter()))
    }

    /// The tile digests `(topology, dynamic)` of page `page`, while it is present.
    #[cfg(test)]
    pub(crate) fn tile(&self, page: u32) -> Option<(u64, u64)> {
        Some((*self.topology.get(&page)?, *self.dynamic.get(&page)?))
    }

    /// Scans every tile and publishes all present ones as a baseline at the next graph revision (a first open, or a
    /// re-seed after a lost update).
    ///
    /// # Errors
    /// [`ProjectionFault::RevisionExhausted`] when the graph revision is at its end; nothing changes then.
    pub(crate) fn baseline(&mut self, world: &SnapshotWorld) -> Result<Delta, ProjectionFault> {
        self.check_shift(world)?;
        let graph = self.graph.checked_add(1).ok_or(ProjectionFault::RevisionExhausted)?;
        let base = self.revision();
        let mut pages = Vec::new();
        self.repriced.clear();
        let (mut topology, mut dynamic) = (BTreeMap::new(), BTreeMap::new());
        for page in self.all_tiles(world) {
            let Some(bodies) = self.build(world, page) else { continue };
            topology.insert(page, tile_digest(&bodies.topology));
            dynamic.insert(page, tile_digest(&bodies.dynamic));
            self.push(&mut pages, page, PageKind::Topology, bodies.topology);
            self.push(&mut pages, page, PageKind::Dynamic, bodies.dynamic);
        }
        (self.topology, self.dynamic, self.graph) = (topology, dynamic, graph);
        Ok(Delta { base, target: self.revision(), baseline: true, pages, digest: self.digest() })
    }

    /// Rescans the tiles `marks` name and publishes what changed. `Ok(None)` when nothing did: no pages, no call.
    ///
    /// # Errors
    /// [`ProjectionFault::RevisionExhausted`] when a revision would wrap; the projection keeps its last revision.
    pub(crate) fn advance(&mut self, world: &SnapshotWorld, marks: &Marks) -> Result<Option<Delta>, ProjectionFault> {
        self.check_shift(world)?;
        // On a full rescan a tile published before but outside the map now is rescanned too: it becomes a tombstone.
        let tiles: BTreeSet<u32> = match self.scope(world, marks) {
            Scope::All => self.all_tiles(world).chain(self.topology.keys().copied()).collect(),
            Scope::Tiles(mut tiles) => {
                tiles.extend(self.repriced.iter().copied());
                tiles
            }
        };
        self.repriced.clear();
        let mut changes = Vec::new();
        for page in tiles {
            let now = self.build(world, page);
            let (old_topology, old_dynamic) = (self.topology.get(&page).copied(), self.dynamic.get(&page).copied());
            match now {
                None if old_topology.is_none() => {}
                None => changes.push((page, Change::Tombstone)),
                Some(bodies) => {
                    let topology = (old_topology != Some(tile_digest(&bodies.topology))).then_some(bodies.topology);
                    let dynamic = (old_dynamic != Some(tile_digest(&bodies.dynamic))).then_some(bodies.dynamic);
                    if topology.is_some() || dynamic.is_some() {
                        changes.push((page, Change::Bodies { topology, dynamic }));
                    }
                }
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let graph_moved = changes.iter().any(|(_, change)| change.moves_graph());
        let inputs_moved = changes.iter().any(|(_, change)| !change.moves_graph());
        let graph = if graph_moved { self.graph.checked_add(1) } else { Some(self.graph) };
        let inputs = if inputs_moved { self.inputs.checked_add(1) } else { Some(self.inputs) };
        let (Some(graph), Some(inputs)) = (graph, inputs) else { return Err(ProjectionFault::RevisionExhausted) };
        let base = self.revision();
        let mut pages = Vec::new();
        for (page, change) in changes {
            match change {
                Change::Tombstone => {
                    self.topology.remove(&page);
                    self.dynamic.remove(&page);
                    self.push(&mut pages, page, PageKind::Tombstone, Vec::new());
                }
                Change::Bodies { topology, dynamic } => {
                    if let Some(body) = topology {
                        self.topology.insert(page, tile_digest(&body));
                        self.push(&mut pages, page, PageKind::Topology, body);
                    }
                    if let Some(body) = dynamic {
                        self.dynamic.insert(page, tile_digest(&body));
                        self.push(&mut pages, page, PageKind::Dynamic, body);
                    }
                }
            }
        }
        (self.graph, self.inputs) = (graph, inputs);
        Ok(Some(Delta { base, target: (graph, inputs), baseline: false, pages, digest: self.digest() }))
    }

    /// Checks that `world` is this projection's key space.
    fn check_shift(&self, world: &SnapshotWorld) -> Result<(), ProjectionFault> {
        let cell_shift = world.mirror.cell_shift;
        if cell_shift > MAX_CELL_SHIFT || cell_shift != self.cell_shift {
            return Err(ProjectionFault::CellShift { cell_shift, max: MAX_CELL_SHIFT });
        }
        Ok(())
    }

    fn push(&mut self, pages: &mut Vec<PageRecord>, page: u32, kind: PageKind, body: Vec<u8>) {
        self.stats.pages_built += 1;
        let bytes = body.len() as u64;
        match kind {
            PageKind::Topology => self.stats.topology_bytes += bytes,
            PageKind::Dynamic => self.stats.dynamic_bytes += bytes,
            PageKind::Tombstone => self.stats.tombstones += 1,
        }
        pages.push(PageRecord { kind, page, epoch: self.epoch, body });
    }

    /// The tiles a set of marks reaches.
    fn scope(&self, world: &SnapshotWorld, marks: &Marks) -> Scope {
        let Marks::Some(marks) = marks else { return Scope::All };
        let mut tiles = BTreeSet::new();
        for mark in marks {
            match mark {
                Mark::Topology(rect) => tiles.extend(self.tiles_of(world, rect)),
                Mark::Inputs(class, Some(rect)) if class.projected() => tiles.extend(self.tiles_of(world, rect)),
                Mark::Inputs(class, None) if class.projected() => return Scope::All,
                Mark::Inputs(..) => {}
                Mark::Traffic(pages) => tiles.extend(pages.iter().copied()),
                Mark::TopologyAll | Mark::Policy | Mark::CityReset => return Scope::All,
            }
        }
        Scope::Tiles(tiles)
    }

    /// The key-space rectangle of the city's cells, clipped to the keys.
    fn map(&self, world: &SnapshotWorld) -> GridRect<i32> {
        let side = 1i32 << self.cell_shift;
        let m = world.mirror.map_rect;
        GridRect { x1: m.x1.max(0), y1: m.y1.max(0), x2: m.x2.min(side - 1), y2: m.y2.min(side - 1) }
    }

    fn all_tiles(&self, world: &SnapshotWorld) -> impl Iterator<Item = u32> + use<> {
        let map = self.map(world);
        self.tiles_of(world, &map)
    }

    /// The pages of the tiles a rectangle of cells overlaps, inside the map, in ascending page order.
    fn tiles_of(&self, world: &SnapshotWorld, rect: &GridRect<i32>) -> impl Iterator<Item = u32> + use<> {
        let map = self.map(world);
        let (x1, z1, x2, z2) = (rect.x1.max(map.x1), rect.y1.max(map.y1), rect.x2.min(map.x2), rect.y2.min(map.y2));
        let shift = self.tiles_shift();
        let (tx, tz) = if x1 > x2 || z1 > z2 {
            (1..=0, 1..=0)
        } else {
            (x1 >> TILE_SHIFT..=x2 >> TILE_SHIFT, z1 >> TILE_SHIFT..=z2 >> TILE_SHIFT)
        };
        tx.flat_map(move |tx| tz.clone().map(move |tz| (tx.cast_unsigned() << shift) | tz.cast_unsigned()))
    }

    /// Bits of a page id's z part.
    fn tiles_shift(&self) -> u32 {
        self.cell_shift.saturating_sub(TILE_SHIFT)
    }

    /// Encodes tile `page` from the mirror; `None` when it has no active cell.
    fn build(&mut self, world: &SnapshotWorld, page: u32) -> Option<TileBodies> {
        let m = &world.mirror;
        let shift = self.cell_shift;
        let tiles_shift = self.tiles_shift();
        let (x0, z0) = (((page >> tiles_shift) as i32) << TILE_SHIFT, ((page & low(tiles_shift)) as i32) << TILE_SHIFT);
        let (mut topology, mut entries, mut switches) = (Vec::new(), Vec::new(), Vec::new());
        let (mut cells, mut entry_count, mut switch_count) = (0u16, 0u16, 0u16);
        let map = self.map(world);
        for x in x0..(x0 + TILE).min(map.x2 + 1) {
            for z in z0..(z0 + TILE).min(map.y2 + 1) {
                self.stats.cells_scanned += 1;
                let key = (x << shift | z).cast_unsigned();
                let record = &m.cells[key as usize];
                let tunnel = m.tunnels.binary_search_by_key(&key, |t| t.0).ok().map(|i| &m.tunnels[i].1);
                let switch = m.transit_switch_keys[key as usize];
                let types = (0..TYPES).filter(|&t| record.connection_masks[t] != 0).fold(0u16, |b, t| b | 1 << t);
                if types == 0 && tunnel.is_none() && switch == 0 {
                    continue;
                }
                let local = (((x & (TILE - 1)) << TILE_SHIFT) | (z & (TILE - 1))) as u8;
                cells += 1;
                topology.push(local);
                topology.extend_from_slice(&types.to_le_bytes());
                for t in (0..TYPES).filter(|&t| types >> t & 1 != 0) {
                    topology.extend_from_slice(&record.connection_masks[t].to_le_bytes());
                    if let Some(cost) = entry_cost(world, x, z, t) {
                        let cost = self.costs.get(&(key, t as u8)).copied().unwrap_or(cost);
                        entry_count += 1;
                        entries.push(local);
                        entries.push(t as u8);
                        entries.extend_from_slice(&cost.to_le_bytes());
                    }
                }
                match tunnel {
                    Some(t) => {
                        topology.push(1);
                        let to = (u32::from(t.other_x) << shift) | u32::from(t.other_z);
                        topology.extend_from_slice(&to.to_le_bytes());
                    }
                    None => topology.push(0),
                }
                if switch != 0 {
                    switch_count += 1;
                    switches.push(local);
                    switches.extend_from_slice(&milli(world.transit_switch_entry_cost(switch)).to_le_bytes());
                }
            }
        }
        if cells == 0 {
            return None;
        }
        let mut topology_body = Vec::with_capacity(2 + topology.len());
        topology_body.extend_from_slice(&cells.to_le_bytes());
        topology_body.extend_from_slice(&topology);
        let mut dynamic = Vec::with_capacity(4 + entries.len() + switches.len());
        dynamic.extend_from_slice(&entry_count.to_le_bytes());
        dynamic.extend_from_slice(&entries);
        dynamic.extend_from_slice(&switch_count.to_le_bytes());
        dynamic.extend_from_slice(&switches);
        Some(TileBodies { topology: topology_body, dynamic })
    }
}

/// Which tiles an advance rescans.
enum Scope {
    All,
    Tiles(BTreeSet<u32>),
}

/// What changed in one rescanned tile.
enum Change {
    Tombstone,
    Bodies { topology: Option<Vec<u8>>, dynamic: Option<Vec<u8>> },
}

impl Change {
    fn moves_graph(&self) -> bool {
        matches!(self, Change::Tombstone | Change::Bodies { topology: Some(_), .. })
    }
}

fn low(bits: u32) -> u32 {
    (1u32 << bits) - 1
}

/// The game's published cost of entering cell `(x, z)` as travel type `travel`, in milli-cost; `None` when the cell
/// has no network for the type (the dynamic page then carries no entry for it).
pub(crate) fn entry_cost(world: &SnapshotWorld, x: i32, z: i32, travel: usize) -> Option<u32> {
    let net = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[travel];
    let info = world.network_info(net, x, z)?;
    Some(milli(network_step_cost(world, false, travel, net, x, z, &info)))
}

/// A cost in integer milli-cost, rounded to nearest with ties to even; negative saturates at 0, a value too large or
/// not a number at `u32::MAX` (impassable).
pub(crate) fn milli(cost: f32) -> u32 {
    let value = (f64::from(cost) * 1000.0).round_ties_even();
    if value.is_nan() { u32::MAX } else { value as u32 }
}
