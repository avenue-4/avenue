//! Gathering a trip batch on the main thread, in slices that each stay under half a millisecond.
//!
//! Gather A copies the network into a [`NetworkMirror`] (cell records, network records, grids,
//! switches, ferries, map edges, destinations) and ends with the [`TripBatch`] the worker starts from.
//! Gather B then walks the traffic sources and streams them to the worker as [`SourceLite`]s while it
//! already searches. The main thread keeps the live handles of everything it sent in a
//! [`PendingBatch`]; the worker only ever sees their indices.

use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::{GridRect, LotInterface, NeighborConnectionInterface, PropertyHolderInterface, TrafficSource, TripData};
use framework::cast::*;
use framework::libcxx::UnorderedMap;

use super::projection::journal::Marks;
use super::snapshot::{
    DestLite, NetworkMirror, SourceLite, SwitchLite, TrafficRules, TrafficTables, TripBatch, TripPhase, TripStats,
};
use super::{CONGESTION_TO_INVERSE_SPEED_CURVE, CellPathRecord, FerryTerminal, TrafficSimulator};
use crate::path_finder::{APPLY_TRAFFIC_ORDINANCE, PathFinderNetworkInfo, PathFinderTrafficSim};
use crate::thread_state::THREAD_STATE;

/// The property of a lot's trip capacities.
const PROP_TRIP_CAPACITY: u32 = 0x8a0b_4100;
/// Cells copied between two reads of the clock.
const CELL_CHUNK: usize = 256;
/// List entries copied between two reads of the clock.
const ITEM_CHUNK: usize = 64;

/// The live object behind one destination of the mirror. The handles are weak: a destination the
/// player removes while the worker searches simply stops taking writes.
#[derive(Clone)]
pub enum PendingDest {
    /// A lot; its property holder keeps the trip capacities.
    Lot(Weak<dyn LotInterface>),
    /// A neighbor pool, keyed or the common one: the property holder itself.
    Pool(Weak<dyn PropertyHolderInterface>),
    /// A neighbor connection; its property holder keeps the capacities and the daily neighbor trips.
    Connection(Weak<dyn NeighborConnectionInterface>),
}

impl PendingDest {
    /// The destination's property holder, while the destination is alive and has one.
    pub fn holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        match self {
            Self::Lot(lot) => lot.upgrade()?.as_property_holder(),
            Self::Pool(holder) => holder.upgrade(),
            Self::Connection(connection) => connection.upgrade()?.as_isc_property_holder(),
        }
    }
}

/// The live side of a batch: the sources and destinations the worker's indices refer to, and the
/// values the apply measures the worker's writes against.
#[derive(Default)]
pub struct PendingBatch {
    /// The network epoch when the gather began.
    pub epoch: u64,
    /// The previous-connection policy revision when the gather began
    /// ([`TrafficSimulator::prior_policy_rev`]).
    pub prior_rev: u64,
    /// Each source sent, with the trip records it had then (to tell whether the source changed before
    /// its results come back).
    pub sources: Vec<(Weak<dyn TrafficSource>, Vec<Rc<TripData>>)>,
    /// The live destination of each entry of the mirror's destinations, index for index: the lots,
    /// then the neighbor pools, the common pool and the neighbor connections.
    pub dests: Vec<PendingDest>,
    /// The destination flags as gathered, laid out like the mirror's (to tell which bits the worker
    /// cleared when the network changed meanwhile).
    pub destination_flags: Box<[u8]>,
    /// The trip counters as last applied (the gathered ones before the first chunk). Chunks carry
    /// absolute counters; the apply adds their growth, so the main thread's own changes (the daily
    /// pacing counter, the lot bucket key) survive.
    pub counters: [u32; 24],
    /// The projection marks drained from the journal when the gather began, before any cell was copied: every
    /// change they name is in this batch's mirror or later. A consumer that drops the batch unused hands them back
    /// with [`TrafficSimulator::restore_projection_marks`].
    pub(crate) marks: Marks,
}

/// The part of the mirror Gather A copies next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GatherStep {
    /// The cell records and rail words.
    #[default]
    Cells,
    /// The network records.
    Networks,
    /// The traffic grids, the transit switch keys and the trip length map.
    Grids,
    /// The transit switches, tunnels and ferries.
    Switches,
    /// The map edges and neighbor pools.
    Edges,
    /// The lots and their capacities.
    Destinations,
    /// The tables; the batch is ready.
    Done,
}

/// Where Gather A stands between slices.
#[derive(Debug, Default)]
pub struct GatherACursor {
    pub phase: Option<TripPhase>,
    pub step: GatherStep,
    /// The next cell key (or list index) of the step.
    pub next: usize,
    /// The mirror filled so far.
    pub mirror: Box<NetworkMirror>,
}

/// Where Gather B stands between slices.
#[derive(Debug, Default)]
pub struct GatherBCursor {
    /// Sources sent so far.
    pub sent: u32,
    /// Whether the source iterator is exhausted.
    pub done: bool,
}

/// What one Gather B slice produced.
#[derive(Debug, PartialEq)]
pub enum GatherBSlice {
    /// Sources to feed the worker; more follow.
    Sources(Vec<SourceLite>),
    /// The last sources; the iterator is exhausted.
    Last(Vec<SourceLite>),
}

/// Runs one Gather A slice: copies the next parts of the network until `out_of_time` says so. Returns
/// the batch when the mirror is complete (the cursor is then back at the start for the next gather).
///
/// Every step does at least one chunk of work per call, so repeated calls always finish. The clock is
/// read after every chunk of [`CELL_CHUNK`] cells or [`ITEM_CHUNK`] list entries.
pub fn gather_a_slice(
    sim: &TrafficSimulator,
    cursor: &mut GatherACursor,
    pending: &mut PendingBatch,
    out_of_time: &mut dyn FnMut() -> bool,
) -> Option<TripBatch> {
    if cursor.step == GatherStep::Cells && cursor.next == 0 && cursor.mirror.cells.is_empty() {
        // Before the first cell is copied: a change marked later may or may not be in this mirror, and is
        // rescanned by the next pass.
        pending.marks.append(sim.drain_projection_marks());
    }
    loop {
        let step_done = match cursor.step {
            GatherStep::Cells => gather_cells(sim, cursor, out_of_time),
            GatherStep::Networks => gather_networks(sim, cursor, out_of_time),
            GatherStep::Grids => gather_grids(sim, cursor, out_of_time),
            GatherStep::Switches => gather_switches(sim, cursor, out_of_time),
            GatherStep::Edges => gather_edges(sim, cursor, out_of_time),
            GatherStep::Destinations => gather_destinations(sim, cursor, pending, out_of_time),
            GatherStep::Done if pending.prior_rev != sim.prior_policy_rev() => {
                // The policy changed under the gather: words copied earlier pair with the old policy, so the
                // batch is gathered again from the start under the new one.
                restart(sim, cursor, pending);
                return None;
            }
            GatherStep::Done => return Some(finish(sim, cursor, pending)),
        };
        if step_done {
            cursor.step = match cursor.step {
                GatherStep::Cells => GatherStep::Networks,
                GatherStep::Networks => GatherStep::Grids,
                GatherStep::Grids => GatherStep::Switches,
                GatherStep::Switches => GatherStep::Edges,
                GatherStep::Edges => GatherStep::Destinations,
                GatherStep::Destinations | GatherStep::Done => GatherStep::Done,
            };
            cursor.next = 0;
        }
        if out_of_time() {
            return None;
        }
    }
}

/// Puts Gather A back at its start for the same phase, under the simulator's current epoch and policy revision.
/// Gather A sends nothing, so no source is lost.
fn restart(sim: &TrafficSimulator, cursor: &mut GatherACursor, pending: &mut PendingBatch) {
    *cursor = GatherACursor { phase: cursor.phase, ..GatherACursor::default() };
    let marks = std::mem::take(&mut pending.marks);
    *pending =
        PendingBatch { epoch: sim.world_epoch(), prior_rev: sim.prior_policy_rev(), marks, ..PendingBatch::default() };
}

/// The number of cell keys of the city (every key `x << shift | z` is below it).
fn key_count(shift: u32) -> usize {
    1usize << (2 * shift)
}

/// The city's cell counts along x and z (never negative).
fn cell_counts(sim: &TrafficSimulator) -> (usize, usize) {
    (sim.cell_count_x().max(0).wrap::<usize>(), sim.cell_count_z().max(0).wrap::<usize>())
}

/// Cell `i` of the row-major walk over a city `cz` cells deep: its x, its z and its key.
fn walk_cell(i: usize, cz: usize, shift: u32) -> (usize, usize, usize) {
    let (x, z) = (i / cz, i % cz);
    (x, z, x << shift | z)
}

/// Copies the cell records and the rail words. Returns whether the step is done.
fn gather_cells(sim: &TrafficSimulator, cursor: &mut GatherACursor, out_of_time: &mut dyn FnMut() -> bool) -> bool {
    let m = &mut *cursor.mirror;
    if m.cells.is_empty() {
        m.cell_shift = sim.cell_shift();
        m.map_rect = GridRect {
            x1: sim.min_cell_x(),
            y1: sim.min_cell_z(),
            x2: sim.max_cell_x_2f0.get(),
            y2: sim.max_cell_z_2f4.get(),
        };
        m.highway_return_bounds = (sim.max_cell_x(), sim.max_cell_z());
        let count = key_count(m.cell_shift);
        m.cells = vec![CellPathRecord::INIT; count].into_boxed_slice();
        m.rail_prior = sim
            .rail_prior_bits
            .borrow()
            .as_ref()
            .map(|_| vec![[[0xffff; 4]; super::prior_groups::MAX_PRIOR_GROUPS]; count].into_boxed_slice());
    }
    let records = sim.cell_path_records.borrow();
    let rail = sim.rail_prior_bits.borrow();
    let total = m.cells.len();
    while cursor.next < total {
        let from = cursor.next;
        let end = (from + CELL_CHUNK).min(total);
        if let Some(src) = records.as_ref() {
            let to = end.min(src.len());
            if from < to {
                m.cells[from..to].copy_from_slice(&src[from..to]);
            }
        }
        if let (Some(dst), Some(src)) = (m.rail_prior.as_mut(), rail.as_ref()) {
            let to = end.min(src.len());
            if from < to {
                dst[from..to].copy_from_slice(&src[from..to]);
            }
        }
        cursor.next = end;
        if cursor.next < total && out_of_time() {
            return false;
        }
    }
    true
}

/// Copies the network records into the CSR arrays: a first pass counts the records of each key, the
/// prefix sums give `network_start`, and a second pass writes the records. `next` runs over the cells
/// in the first pass, then is `cells + 1 + i` in the second.
fn gather_networks(sim: &TrafficSimulator, cursor: &mut GatherACursor, out_of_time: &mut dyn FnMut() -> bool) -> bool {
    let (cx, cz) = cell_counts(sim);
    let cells = cx * cz;
    let m = &mut *cursor.mirror;
    let keys = key_count(m.cell_shift);
    if m.network_start.is_empty() {
        m.network_start = vec![0; keys + 1].into_boxed_slice();
    }
    let grid = sim.network_info_grid.borrow();
    let chain_of = |x: usize, z: usize| grid.get(x).and_then(|row| row.get(z)).and_then(Option::clone);
    while cursor.next < cells {
        let end = (cursor.next + CELL_CHUNK).min(cells);
        for i in cursor.next..end {
            let (x, z, key) = walk_cell(i, cz, m.cell_shift);
            let mut count = 0u32;
            let mut p = chain_of(x, z);
            while let Some(n) = p {
                count += 1;
                p = n.borrow().next.clone();
            }
            m.network_start[key + 1] = count;
        }
        cursor.next = end;
        if out_of_time() {
            return false;
        }
    }
    if cursor.next == cells {
        for k in 0..keys {
            m.network_start[k + 1] += m.network_start[k];
        }
        let total = m.network_start[keys] as usize;
        m.networks = vec![(0u8, PathFinderNetworkInfo::default()); total].into_boxed_slice();
        cursor.next = cells + 1;
    }
    let mut i = cursor.next - cells - 1;
    while i < cells {
        let end = (i + CELL_CHUNK).min(cells);
        for j in i..end {
            let (x, z, key) = walk_cell(j, cz, m.cell_shift);
            let mut at = m.network_start[key] as usize;
            let mut p = chain_of(x, z);
            while let Some(n) = p {
                let r = n.borrow();
                m.networks[at] = (
                    r.transit_network,
                    PathFinderNetworkInfo {
                        congestion_scale: r.capacity_inverse,
                        kind: r.network_type,
                        extra_step_cost: r.damage_penalty,
                    },
                );
                at += 1;
                p = r.next.clone();
            }
        }
        i = end;
        cursor.next = cells + 1 + i;
        if i < cells && out_of_time() {
            return false;
        }
    }
    true
}

/// Copies the traffic grids, the transit switch keys and the trip length map, by cell key.
fn gather_grids(sim: &TrafficSimulator, cursor: &mut GatherACursor, out_of_time: &mut dyn FnMut() -> bool) -> bool {
    let (cx, cz) = cell_counts(sim);
    let cells = cx * cz;
    let m = &mut *cursor.mirror;
    let keys = key_count(m.cell_shift);
    if m.transit_switch_keys.is_empty() {
        m.traffic = std::array::from_fn(|_| vec![0.0f32; keys].into_boxed_slice());
        m.transit_switch_keys = vec![0u32; keys].into_boxed_slice();
        m.trip_length = vec![0u8; keys].into_boxed_slice();
    }
    while cursor.next < cells {
        let end = (cursor.next + CELL_CHUNK).min(cells);
        for (n, grid) in sim.traffic_grids.borrow().iter().take(6).enumerate() {
            let rows = grid.get_grid_data();
            for i in cursor.next..end {
                let (x, z, key) = walk_cell(i, cz, m.cell_shift);
                if let Some(c) = rows.get(x).and_then(|r| r.get(z)) {
                    m.traffic[n][key] = c.get();
                }
            }
        }
        if let Some(grid) = sim.transit_switch_key_grid.borrow().as_ref() {
            let rows = grid.get_grid_data();
            for i in cursor.next..end {
                let (x, z, key) = walk_cell(i, cz, m.cell_shift);
                if let Some(c) = rows.get(x).and_then(|r| r.get(z)) {
                    m.transit_switch_keys[key] = c.get();
                }
            }
        }
        if let Some(grid) = sim.trip_length_map.borrow().as_ref() {
            let rows = grid.get_grid_data();
            for i in cursor.next..end {
                let (x, z, key) = walk_cell(i, cz, m.cell_shift);
                if let Some(c) = rows.get(x).and_then(|r| r.get(z)) {
                    m.trip_length[key] = c.get();
                }
            }
        }
        cursor.next = end;
        if cursor.next < cells && out_of_time() {
            return false;
        }
    }
    true
}

/// A map of cell key to list index, as a list sorted by key.
fn sorted_pairs(map: &UnorderedMap<u32, usize>) -> Vec<(u32, usize)> {
    let mut v: Vec<(u32, usize)> = map.iter().map(|(&k, &i)| (k, i)).collect();
    v.sort_by_key(|e| e.0);
    v
}

/// Copies the transit switches, the tunnels and the ferries; `next` counts the lists done. The lists
/// are small (hundreds of entries), so the clock is read between lists.
fn gather_switches(sim: &TrafficSimulator, cursor: &mut GatherACursor, out_of_time: &mut dyn FnMut() -> bool) -> bool {
    let m = &mut *cursor.mirror;
    while cursor.next < 3 {
        match cursor.next {
            0 => {
                let mut all: Vec<(u32, SwitchLite, f32)> = sim
                    .transit_switches
                    .borrow()
                    .iter()
                    .map(|(&id, ts)| {
                        let lite = SwitchLite {
                            load: f32::from_bits(ts.traffic_load_bits),
                            entry_cost: ts.entry_cost_factor,
                            fare: ts.value_3c,
                        };
                        (id, lite, ts.capacity)
                    })
                    .collect();
                all.sort_by_key(|e| e.0);
                m.switches = all.iter().map(|&(id, lite, _)| (id, lite)).collect();
                m.switch_capacities = all.iter().map(|e| e.2).collect();
            }
            1 => {
                m.tunnels = sim.tunnels.borrow().iter().map(|(&k, t)| (k, t.clone())).collect();
                m.tunnels.sort_by_key(|e| e.0);
            }
            _ => {
                m.ferries = sim
                    .ferry_terminals
                    .borrow()
                    .iter()
                    .map(|t| {
                        let mut t: FerryTerminal = t.clone();
                        t.terminal_links.iter_mut().for_each(|l| l.route = Vec::new());
                        t.neighbor_links.iter_mut().for_each(|l| {
                            l.route_forward = Vec::new();
                            l.route_back = Vec::new();
                        });
                        t
                    })
                    .collect();
                m.ferry_by_first_end = sorted_pairs(&sim.ferry_by_first_end.borrow());
                m.ferry_by_second_end = sorted_pairs(&sim.ferry_by_second_end.borrow());
            }
        }
        cursor.next += 1;
        if cursor.next < 3 && out_of_time() {
            return false;
        }
    }
    true
}

/// Copies the four map edge lists, [`ITEM_CHUNK`] entries at a time (`next` counts the entries done,
/// edge after edge).
fn gather_edges(sim: &TrafficSimulator, cursor: &mut GatherACursor, out_of_time: &mut dyn FnMut() -> bool) -> bool {
    let m = &mut *cursor.mirror;
    let lens: [usize; 4] = std::array::from_fn(|e| sim.neighbor_edges[e].borrow().len());
    let total: usize = lens.iter().sum();
    while cursor.next < total {
        let end = (cursor.next + ITEM_CHUNK).min(total);
        let mut at = 0;
        for (e, len) in lens.iter().enumerate() {
            let (from, to) = (cursor.next.max(at), end.min(at + len));
            if from < to {
                m.neighbor_edges[e].extend_from_slice(&sim.neighbor_edges[e].borrow()[from - at..to - at]);
            }
            at += len;
        }
        cursor.next = end;
        if cursor.next < total && out_of_time() {
            return false;
        }
    }
    true
}

/// The trip capacity `index` of a property holder (0 when it has none), without the panics of the live
/// reader on an empty array.
fn trip_capacity(holder: &dyn PropertyHolderInterface, index: usize) -> u32 {
    let Some(prop) = holder.get_property(PROP_TRIP_CAPACITY) else { return 0 };
    let v = prop.get_property_value_mut();
    if v.get_type() == 0x8004 {
        v.uint16_values().get(index).copied().map_or(0, u32::from)
    } else {
        v.uint32_values().get(index).copied().unwrap_or(0)
    }
}

/// A destination of `rect` with the capacities of `holder`.
fn dest_of(rect: GridRect<i32>, is_lot: bool, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> DestLite {
    let mut d = DestLite { rect, is_lot, has_holder: holder.is_some(), ..DestLite::default() };
    if let Some(h) = holder {
        for k in 0..4 {
            d.max_capacity[k] = trip_capacity(&**h, k);
            d.used_capacity[k] = trip_capacity(&**h, k + 4);
        }
    }
    d
}

/// Adds `dest` to the mirror's destinations and `live` to the pending ones, and returns its id (its
/// index in both).
fn push_dest(m: &mut NetworkMirror, pending: &mut PendingBatch, dest: DestLite, live: PendingDest) -> u32 {
    let id = u32::try_from(m.dests.len()).expect("trip gather: destination table overflow");
    m.dests.push(dest);
    pending.dests.push(live);
    id
}

/// Adds the neighbor pools, the common pool and the neighbor connections after the lots.
fn gather_pools_and_connections(sim: &TrafficSimulator, m: &mut NetworkMirror, pending: &mut PendingBatch) {
    for (&key, holder) in sim.neighbor_pool_holders.borrow().iter() {
        let holder: Rc<dyn PropertyHolderInterface> = holder.clone();
        let live = PendingDest::Pool(Rc::downgrade(&holder));
        let id = push_dest(m, pending, dest_of(GridRect::default(), false, Some(&holder)), live);
        m.pool_dests.push((key, id));
    }
    m.pool_dests.sort_by_key(|e| e.0);
    if let Some(holder) = sim.common_pool_holder.borrow().as_ref() {
        let live = PendingDest::Pool(Rc::downgrade(holder));
        m.common_pool_dest = Some(push_dest(m, pending, dest_of(GridRect::default(), false, Some(holder)), live));
    }
    let Some(neighbors) = ctx().try_neighbors_sim() else { return };
    let mut connections = Vec::new();
    neighbors.get_all_connections(&mut connections);
    for c in &connections {
        let (mut x, mut z) = (0i32, 0i32);
        c.get_connection_cell(&mut x, &mut z);
        let Ok(kind) = u8::try_from(c.get_type()) else { continue };
        let holder = c.as_isc_property_holder();
        let dest = dest_of(GridRect { x1: x, y1: z, x2: x, y2: z }, false, holder.as_ref());
        let id = push_dest(m, pending, dest, PendingDest::Connection(Rc::downgrade(c)));
        m.connection_dests.push(((x, z, kind), id));
    }
    m.connection_dests.sort_by_key(|e| e.0);
}

/// Copies the destination flags and counts, then looks up the lot of each cell. A lot found fills every
/// cell of its rectangle, so each lot is read once.
fn gather_destinations(
    sim: &TrafficSimulator,
    cursor: &mut GatherACursor,
    pending: &mut PendingBatch,
    out_of_time: &mut dyn FnMut() -> bool,
) -> bool {
    let (cx, cz) = cell_counts(sim);
    let cells = cx * cz;
    let m = &mut *cursor.mirror;
    if m.cell_dest.is_empty() {
        m.cell_dest = vec![0u32; key_count(m.cell_shift)].into_boxed_slice();
        let rows = sim.commute_bits_grid.borrow();
        let stride = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut flat = vec![0u8; stride * rows.len()];
        for (r, row) in rows.iter().enumerate() {
            flat[r * stride..r * stride + row.len()].copy_from_slice(row);
        }
        pending.destination_flags = flat.clone().into_boxed_slice();
        m.destination_flags = flat.into_boxed_slice();
        m.destination_flags_stride = stride;
        m.destination_counts = std::array::from_fn(|k| PathFinderTrafficSim::destination_count(sim, k));
        m.dests.clear();
        pending.dests.clear();
    }
    let lots = ctx().try_lot_manager();
    let (max_x, max_z) = (cx.trunc::<i32>() - 1, cz.trunc::<i32>() - 1);
    while let Some(lots) = lots.as_ref().filter(|_| cursor.next < cells) {
        let end = (cursor.next + CELL_CHUNK).min(cells);
        for i in cursor.next..end {
            let (x, z, key) = walk_cell(i, cz, m.cell_shift);
            if m.cell_dest[key] != 0 {
                continue;
            }
            let Some(lot) = lots.get_lot(x.trunc::<i32>(), z.trunc::<i32>(), false) else { continue };
            let mut rect = GridRect::default();
            lot.get_bounding_rect(&mut rect);
            let dest = dest_of(rect, true, lot.as_property_holder().as_ref());
            let id = push_dest(m, pending, dest, PendingDest::Lot(Rc::downgrade(&lot))) + 1;
            for rx in rect.x1.max(0)..=rect.x2.min(max_x) {
                for rz in rect.y1.max(0)..=rect.y2.min(max_z) {
                    m.cell_dest[rx.wrap::<usize>() << m.cell_shift | rz.wrap::<usize>()] = id;
                }
            }
            m.cell_dest[key] = id;
        }
        cursor.next = end;
        if cursor.next < cells && out_of_time() {
            return false;
        }
    }
    gather_pools_and_connections(sim, m, pending);
    debug_assert_eq!(m.dests.len(), pending.dests.len(), "every destination has its live handle");
    true
}

/// The tunables, fixes and settings of the batch.
pub(super) fn gather_tables(sim: &TrafficSimulator) -> TrafficTables {
    let (inverse_maximum_speed, travel_type_affected_by_traffic) =
        THREAD_STATE.with(|tls| (*tls.inverse_maximum_speed.borrow(), *tls.travel_type_affected_by_traffic.borrow()));
    let congestion_curve = CONGESTION_TO_INVERSE_SPEED_CURVE
        .with(|c| c.borrow().data.iter().map(|d| (d.x, d.y)).collect::<Vec<(f32, f32)>>());
    TrafficTables {
        inverse_maximum_speed,
        travel_type_affected_by_traffic,
        congestion_curve,
        travel_type_costs: *sim.travel_mode_costs.borrow(),
        network_traffic_enabled: *sim.travel_type_traffic_flags.borrow(),
        travel_type_ends_in_cell: *sim.travel_type_flags_e95.borrow(),
        default_starting_costs: *sim.initial_costs_ee0.borrow(),
        initial_costs: [
            *sim.initial_costs_f04.borrow(),
            *sim.initial_costs_f28.borrow(),
            *sim.initial_costs_ee0.borrow(),
        ],
        start_ring_count: sim.value_ea8(),
        strike_state: u32::from(sim.strike_state()),
        path_heuristic_weight: sim.value_f60(),
        trip_scale: sim.trip_scale(),
        ferry_use_factor: sim.ferry_use_factor(),
        carpool_ordinance_on: ctx().try_ordinance_sim().is_some_and(|o| o.is_ordinance_on(APPLY_TRAFFIC_ORDINANCE)),
        rules: crate::extension::with_rules(|rules| TrafficRules::resolve(rules, sim.prior_policy())),
        road_driving_side: match ::av_win::controls::value_support::language_utility() {
            Some(u) => u.get_language_road_driving_side(),
            None => true,
        },
        transit_switch_entry_cost: Some(sim.transit_switch_entry_cost_value()),
        mods_listen_commute: av_mods::site::active(),
    }
}

/// The statistics the pass starts from.
fn gather_stats(sim: &TrafficSimulator) -> TripStats {
    let mut mode_trips = [0u32; 9];
    for (dst, src) in mode_trips.iter_mut().zip(sim.mode_stats_5a8.borrow().iter()) {
        *dst = *src;
    }
    TripStats {
        attempted: [sim.trip_count_0(), sim.trip_count_1(), sim.trip_count_2()],
        routed: [sim.trip_total_0(), sim.trip_total_1(), sim.trip_total_2()],
        routed_length_sum: sim.trip_length_sum(),
        routed_length_count: sim.trip_length_count(),
        freight_length_sum: sim.sum_878_f32(),
        freight_length_count: sim.count_87c(),
        mode_trips,
        route_cost: sim.route_cost_sum(),
        transit_switch_cost: sim.transit_switch_cost_sum(),
        counters: std::array::from_fn(|i| sim.trip_counter(i).cast_unsigned()),
    }
}

/// Fills the tables, hands out the batch and puts the cursor back at the start. The batch's counters
/// become the base the apply measures the worker's counters against.
fn finish(sim: &TrafficSimulator, cursor: &mut GatherACursor, pending: &mut PendingBatch) -> TripBatch {
    let mut mirror = std::mem::take(&mut cursor.mirror);
    mirror.tables = gather_tables(sim);
    let phase = cursor.phase.unwrap_or(TripPhase::Full);
    cursor.step = GatherStep::Cells;
    cursor.next = 0;
    let stats = gather_stats(sim);
    pending.counters = stats.counters;
    TripBatch { epoch: pending.epoch, phase, mirror, stats }
}

/// Runs one Gather B slice: takes the next traffic sources from the iterator until `out_of_time` says
/// so, records their live handles in `pending`, and returns their copies. At least one source is taken
/// per call.
pub fn gather_b_slice(
    sim: &TrafficSimulator,
    cursor: &mut GatherBCursor,
    pending: &mut PendingBatch,
    out_of_time: &mut dyn FnMut() -> bool,
) -> GatherBSlice {
    let mut out = Vec::new();
    let mut held: Option<Rc<dyn TrafficSource>> = None;
    loop {
        if cursor.done || !sim.next_trip_source(&mut held) {
            cursor.done = true;
            return GatherBSlice::Last(out);
        }
        // A lot or connection without a traffic source view has nothing to route.
        let Some(src) = held.clone() else { continue };
        let trips: Vec<Rc<TripData>> = src.get_trip_data_list().borrow().clone();
        let index = u32::try_from(pending.sources.len()).expect("trip gather: source table overflow");
        out.push(SourceLite {
            index,
            cells: src.get_source_cells(),
            trips: trips.iter().map(|t| (**t).clone()).collect(),
        });
        pending.sources.push((Rc::downgrade(&src), trips));
        cursor.sent += 1;
        if out_of_time() {
            return GatherBSlice::Sources(out);
        }
    }
}

/// Whether source `index` of `pending` still has the trip records it was sent with (the same records,
/// in the same order).
pub fn source_unchanged(pending: &PendingBatch, index: u32) -> bool {
    let Some((weak, sent)) = pending.sources.get(index as usize) else { return false };
    let Some(src) = weak.upgrade() else { return false };
    let list = src.get_trip_data_list();
    let now = list.borrow();
    now.len() == sent.len() && now.iter().zip(sent).all(|(a, b)| Rc::ptr_eq(a, b))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use av_iface::{GridRect, NeighborConnectionInterface, TripData};
    use av_testkit::api::{FakeNeighborConnectionInterface, FakeTrafficSource};
    use framework::object::Object;

    use super::*;
    use crate::traffic_simulator::{NeighborEdgeEntry, NetworkInfo, TrafficSourceIterator, TransitSwitch, TunnelInfo};

    /// A city of `size` cells with a flagged cell record, a two-record network chain, two switches, two
    /// tunnels and four map edges of 70 entries.
    fn city(size: i32) -> Rc<TrafficSimulator> {
        let s = TrafficSimulator::new();
        s.put_cell_count_x(size);
        s.put_cell_count_z(size);
        s.max_cell_x_2f0.set(size - 1);
        s.max_cell_z_2f4.set(size - 1);
        s.put_max_cell_x(size - 1);
        s.put_max_cell_z(size - 1);
        s.alloc_cell_records();
        let key = s.cell_idx(size - 1, 3) as usize;
        s.cell_path_records.borrow_mut().as_mut().unwrap()[key].flags = 5;
        let second =
            Rc::new(RefCell::new(NetworkInfo { transit_network: 2, network_type: 7, ..NetworkInfo::default() }));
        let first = NetworkInfo {
            transit_network: 1,
            network_type: 3,
            capacity_inverse: 0.5,
            damage_penalty: 2.0,
            next: Some(second),
            ..NetworkInfo::default()
        };
        let mut grid = vec![vec![None; size as usize]; size as usize];
        grid[size as usize - 1][3] = Some(Rc::new(RefCell::new(first)));
        *s.network_info_grid.borrow_mut() = grid;
        for id in [9u32, 4] {
            let ts =
                TransitSwitch { traffic_load_bits: 2.0f32.to_bits(), capacity: id as f32, ..TransitSwitch::default() };
            s.transit_switches.borrow_mut().insert(id, ts);
        }
        for key in [30u32, 10] {
            s.tunnels.borrow_mut().insert(key, TunnelInfo { other_x: 1, ..TunnelInfo::default() });
        }
        for e in 0..4 {
            s.neighbor_edges[e]
                .borrow_mut()
                .extend((0..70).map(|i| NeighborEdgeEntry { pool_key: i, ..NeighborEdgeEntry::default() }));
        }
        *s.commute_bits_grid.borrow_mut() = vec![vec![3u8; size as usize + 2]; size as usize + 2];
        s.put_commute_count_1(11);
        s.put_trip_count_2(5);
        s
    }

    /// Runs Gather A to the end, with the clock running out after every `every` readings (never when 0).
    /// Returns the batch and how many calls it took.
    fn run_a(sim: &TrafficSimulator, every: u32) -> (TripBatch, u32) {
        let mut cursor = GatherACursor::default();
        let mut pending = PendingBatch { epoch: 7, ..PendingBatch::default() };
        let reads = Cell::new(0u32);
        let mut calls = 0;
        loop {
            calls += 1;
            let mut out_of_time = || {
                reads.set(reads.get() + 1);
                every != 0 && reads.get() % every == 0
            };
            if let Some(batch) = gather_a_slice(sim, &mut cursor, &mut pending, &mut out_of_time) {
                assert_eq!((cursor.step, cursor.next), (GatherStep::Cells, 0), "the cursor restarts");
                return (batch, calls);
            }
            assert!(calls < 100_000, "gather A does not finish");
        }
    }

    /// Behaviour: a gather cut into many slices gives the same mirror as one that never runs out of
    /// time, for a 256-cell and a 512-cell city.
    /// Why: a slice ends wherever the clock says, so every step must resume exactly where it stopped.
    #[test]
    fn gather_a_resumes_across_slices_in_both_city_sizes() {
        for (size, shift) in [(40, 8), (300, 9)] {
            let sim = city(size);
            let (whole, calls) = run_a(&sim, 0);
            assert_eq!(calls, 1);
            for every in [1, 3, 5] {
                let (cut, calls) = run_a(&sim, every);
                assert!(calls > 1, "a size {size} gather cut every {every} reads took {calls} calls");
                let (a, b) = (&cut.mirror, &whole.mirror);
                assert_eq!(a.cells, b.cells);
                assert_eq!(a.network_start, b.network_start);
                assert_eq!(a.networks, b.networks);
                assert_eq!(a.switches, b.switches);
                assert_eq!(a.tunnels, b.tunnels);
                assert_eq!(a.destination_flags, b.destination_flags);
                assert_eq!(a.neighbor_edges.each_ref().map(Vec::len), b.neighbor_edges.each_ref().map(Vec::len));
                assert_eq!(a.neighbor_edges[3][69].pool_key, 69);
                assert_eq!((cut.epoch, cut.stats), (whole.epoch, whole.stats));
            }
            let m = &whole.mirror;
            assert_eq!((m.cell_shift, whole.epoch), (shift, 7));
            assert_eq!(m.map_rect, GridRect { x1: 0, y1: 0, x2: size - 1, y2: size - 1 });
            assert_eq!(m.highway_return_bounds, (size - 1, size - 1));
            assert_eq!(m.cells.len(), 1 << (2 * shift));
            assert_eq!(m.cells[sim.cell_idx(size - 1, 3) as usize].flags, 5);
            assert_eq!(m.destination_counts, [0, 11, 0, 0]);
            assert_eq!(whole.stats.attempted, [0, 0, 5]);
            assert_eq!(m.destination_flags_stride, size as usize + 2);
        }
    }

    /// Behaviour: the network records of a cell keep the order of the live chain, in the CSR arrays;
    /// switches and tunnels come sorted.
    /// Why: a search takes the first record of a transit network, and looks switches and tunnels up by
    /// binary search.
    #[test]
    fn gather_a_copies_chains_and_sorts_lists() {
        let sim = city(300);
        let (batch, _) = run_a(&sim, 4);
        let m = &batch.mirror;
        let key = sim.cell_idx(299, 3) as usize;
        let (from, to) = (m.network_start[key] as usize, m.network_start[key + 1] as usize);
        assert_eq!(
            &m.networks[from..to],
            &[
                (1, PathFinderNetworkInfo { congestion_scale: 0.5, kind: 3, extra_step_cost: 2.0 }),
                (2, PathFinderNetworkInfo { congestion_scale: 0.0, kind: 7, extra_step_cost: 0.0 })
            ]
        );
        assert_eq!(m.networks.len(), 2);
        assert_eq!(m.switches.iter().map(|s| s.0).collect::<Vec<_>>(), [4, 9]);
        assert_eq!(m.switch_capacities, [4.0, 9.0]);
        assert_eq!(m.switches[0].1.load, 2.0);
        assert_eq!(m.tunnels.iter().map(|t| t.0).collect::<Vec<_>>(), [10, 30]);
        assert_eq!(m.tables.transit_switch_entry_cost, Some(sim.transit_switch_entry_cost_value()));
    }

    /// A traffic source holding a trip list, standing at the west edge in row `.1`.
    struct Source(Rc<RefCell<Vec<Rc<TripData>>>>, i32);
    impl Object for Source {}
    impl FakeTrafficSource for Source {
        fn get_trip_data_list(&self) -> Rc<RefCell<Vec<Rc<TripData>>>> {
            self.0.clone()
        }
        fn get_source_cells(&self) -> GridRect<i32> {
            GridRect { x1: -1, y1: self.1, x2: -1, y2: self.1 }
        }
    }

    /// A neighbor connection whose traffic source is `Source`.
    struct Connection(Rc<dyn TrafficSource>);
    impl Object for Connection {}
    impl FakeNeighborConnectionInterface for Connection {
        fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
            Some(self.0.clone())
        }
        fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
            (*x, *z) = (-1, 0);
        }
    }

    /// A simulator whose source iterator walks `n` connections (no lots), each source with one trip.
    fn with_sources(n: i32) -> (Rc<TrafficSimulator>, Vec<Rc<dyn TrafficSource>>) {
        let sim = TrafficSimulator::new();
        let sources: Vec<Rc<dyn TrafficSource>> = (0..n)
            .map(|z| {
                let trip = TripData { value_30: z.cast_unsigned() + 1, ..TripData::default() };
                Rc::new(Source(Rc::new(RefCell::new(vec![Rc::new(trip)])), z)) as Rc<dyn TrafficSource>
            })
            .collect();
        let it = TrafficSourceIterator::default();
        it.lots_done.set(1);
        *it.connections.borrow_mut() =
            sources.iter().map(|s| Rc::new(Connection(s.clone())) as Rc<dyn NeighborConnectionInterface>).collect();
        *sim.traffic_source_iterator.borrow_mut() = Some(Box::new(it));
        (sim, sources)
    }

    /// Behaviour: Gather B hands out every source once, in iterator order, with its cells and a copy of its
    /// trips, `Sources` while more follow and `Last` at the end; the pending list has the live handles.
    /// Why: the worker only sees the copies and their indices; the main thread applies results by index.
    #[test]
    fn gather_b_streams_every_source_in_order() {
        let (sim, sources) = with_sources(5);
        let (mut cursor, mut pending) = (GatherBCursor::default(), PendingBatch::default());
        let mut sent = Vec::new();
        let mut slices = 0;
        loop {
            slices += 1;
            // The clock runs out after every second source.
            let mut taken = 0;
            let mut out_of_time = || {
                taken += 1;
                taken % 2 == 0
            };
            match gather_b_slice(&sim, &mut cursor, &mut pending, &mut out_of_time) {
                GatherBSlice::Sources(v) => {
                    assert_eq!(v.len(), 2);
                    sent.extend(v);
                }
                GatherBSlice::Last(v) => {
                    sent.extend(v);
                    break;
                }
            }
        }
        assert_eq!((slices, cursor.sent, cursor.done), (3, 5, true));
        assert_eq!(sent.iter().map(|s| s.index).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        assert_eq!(sent[3].cells, GridRect { x1: -1, y1: 3, x2: -1, y2: 3 });
        assert_eq!(sent[3].trips.len(), 1);
        assert_eq!(sent[3].trips[0].value_30, 4);
        assert_eq!(pending.sources.len(), 5);
        assert!(Rc::ptr_eq(&pending.sources[2].0.upgrade().unwrap(), &sources[2]));
        // After the end, more calls give nothing.
        assert_eq!(gather_b_slice(&sim, &mut cursor, &mut pending, &mut || false), GatherBSlice::Last(Vec::new()));
    }

    /// Behaviour: a source is unchanged while its trip list holds the same records, and changed when a
    /// record is replaced, added or removed, or when the source is gone.
    /// Why: results of a changed or dead source must not overwrite what the main thread has now.
    #[test]
    fn source_unchanged_tells_edits_and_dead_sources() {
        let (sim, mut sources) = with_sources(5);
        let (mut cursor, mut pending) = (GatherBCursor::default(), PendingBatch::default());
        let GatherBSlice::Last(sent) = gather_b_slice(&sim, &mut cursor, &mut pending, &mut || false) else {
            panic!("the iterator ends in one slice")
        };
        assert_eq!(sent.len(), 5);
        assert!((0..5).all(|i| source_unchanged(&pending, i)));
        assert!(!source_unchanged(&pending, 9), "no such source");
        let lists: Vec<_> = sources.iter().map(|s| s.get_trip_data_list()).collect();
        *Rc::make_mut(&mut lists[0].borrow_mut()[0]) = TripData::default();
        lists[1].borrow_mut().push(Rc::new(TripData::default()));
        lists[2].borrow_mut().clear();
        assert_eq!((0..4).map(|i| source_unchanged(&pending, i)).collect::<Vec<_>>(), [false, false, false, true]);
        // A dropped source: every other owner (the connections, the iterator, the trip parameters) lets go.
        drop(lists);
        *sim.traffic_source_iterator.borrow_mut() = None;
        sim.standard_trip_params.borrow_mut().traffic_source = None;
        let dead = sources.pop().unwrap();
        drop(dead);
        assert!(!source_unchanged(&pending, 4));
    }
}
