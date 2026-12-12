//! Applying the worker's chunks on the main thread, under a time limit per slice.
//!
//! A chunk of a batch whose epoch still matches the network is applied exactly: every write the worker
//! recorded lands as it was made. When the network changed since the gather, the chunk is reconciled
//! instead: capacities are re-checked against the live destinations and writes only land where the
//! cell, switch, key or destination still exists. Either way a source whose trip list changed since the
//! gather is skipped (its trips are searched again next pass), the apply stops at its deadline and
//! resumes from its cursor, and a save finishes the partial chunk first ([`flush_pending_apply`]).

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;

use super::gather::{PendingBatch, source_unchanged};
use super::projection::journal::Mark;
use super::snapshot::{FerryUse, SourceResult, TripChunk};
use super::{PROP_NEIGHBOR_CONNECTION_CAPACITY, PROP_NEIGHBOR_TRIPS, TrafficSimulator, TransitSwitch};
use super::{get_trip_capacity, prop_u32s, set_trip_capacity};
use crate::path_finder::PathFinderTrafficSim;
use avenue_mod_api::provider::schema::PAGE_TILE_SHIFT;

/// The longest an apply slice runs, in milliseconds.
pub const APPLY_DEADLINE_MS: f32 = 0.4;
/// How many writes an apply makes between two clock checks.
pub const OPS_PER_CLOCK_CHECK: usize = 64;

/// Whether a chunk lands as recorded or is reconciled with a changed network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApplyMode {
    #[default]
    Exact,
    Reconciled,
}

/// Where the apply of the current chunk stands between slices.
#[derive(Debug, Default)]
pub struct ApplyCursor {
    /// The chunk being applied.
    pub chunk: Option<Box<TripChunk>>,
    pub mode: ApplyMode,
    /// The next source of the chunk.
    pub source: usize,
    /// The next write of the chunk's current list.
    pub op: usize,
}

/// The sections of a chunk, in the order they are applied. `cursor.source` holds the section being
/// applied and `cursor.op` the next write inside it, so a resumed slice continues on the exact write
/// where the previous one stopped.
mod section {
    pub const SOURCES: usize = 0;
    pub const TRAFFIC: usize = 1;
    pub const SWITCH_LOADS: usize = 2;
    pub const EDGE_DENSITIES: usize = 3;
    pub const FERRY_USES: usize = 4;
    pub const CAPACITIES: usize = 5;
    pub const NEIGHBOR_TRIPS: usize = 6;
    pub const DESTINATION_FLAGS: usize = 7;
    pub const TRIP_LENGTH_FILLS: usize = 8;
    pub const NEIGHBOR_TRIP_LENGTHS: usize = 9;
    /// The destination counts and the statistics, as one write.
    pub const TOTALS: usize = 10;
    pub const COMMUTE_EVENTS: usize = 11;
    pub const COUNT: usize = 12;
}

/// How many writes `section` of `chunk` holds.
fn section_len(chunk: &TripChunk, section: usize) -> usize {
    match section {
        section::SOURCES => chunk.sources.len(),
        section::TRAFFIC => chunk.traffic.len(),
        section::SWITCH_LOADS => chunk.switch_loads.len(),
        section::EDGE_DENSITIES => chunk.edge_densities.len(),
        section::FERRY_USES => chunk.ferry_uses.len(),
        section::CAPACITIES => chunk.capacities.len(),
        section::NEIGHBOR_TRIPS => chunk.neighbor_trips.len(),
        section::DESTINATION_FLAGS => chunk.destination_flags.len(),
        section::TRIP_LENGTH_FILLS => chunk.trip_length_fills.len(),
        section::NEIGHBOR_TRIP_LENGTHS => chunk.neighbor_trip_lengths.len(),
        section::TOTALS => 1,
        section::COMMUTE_EVENTS => chunk.commute_events.len(),
        _ => 0,
    }
}

/// Applies the cursor's chunk exactly until `out_of_time` says so (checked every
/// [`OPS_PER_CLOCK_CHECK`] writes); true when the chunk is done.
pub fn apply_exact(
    sim: &TrafficSimulator,
    pending: &mut PendingBatch,
    cursor: &mut ApplyCursor,
    out_of_time: &mut dyn FnMut() -> bool,
) -> bool {
    run(sim, pending, cursor, out_of_time, false)
}

/// Applies the cursor's chunk against a changed network until `out_of_time` says so; true when the
/// chunk is done.
///
/// Sources that changed or went away are skipped, so their trips are searched again on the next pass.
/// Traffic, switch loads and edge densities only land where the cell, switch or key still exists; a
/// cell's destination flags only lose the bits the worker cleared; a destination's used capacity never
/// drops below what it is now nor exceeds its live maximum; and the destination counts (which the live
/// simulator keeps up to date itself) are left alone.
pub fn apply_reconciled(
    sim: &TrafficSimulator,
    pending: &mut PendingBatch,
    cursor: &mut ApplyCursor,
    out_of_time: &mut dyn FnMut() -> bool,
) -> bool {
    run(sim, pending, cursor, out_of_time, true)
}

/// Finishes the cursor's chunk without a deadline (before a save), without waiting for the worker.
pub fn flush_pending_apply(sim: &TrafficSimulator, pending: &mut PendingBatch, cursor: &mut ApplyCursor) {
    let mut never = || false;
    match cursor.mode {
        ApplyMode::Exact => apply_exact(sim, pending, cursor, &mut never),
        ApplyMode::Reconciled => apply_reconciled(sim, pending, cursor, &mut never),
    };
}

/// The shared walk over the sections: one write at a time, the clock read after every
/// [`OPS_PER_CLOCK_CHECK`] writes (so a slice always makes progress), the cursor advanced after each
/// write.
fn run(
    sim: &TrafficSimulator,
    pending: &mut PendingBatch,
    cursor: &mut ApplyCursor,
    out_of_time: &mut dyn FnMut() -> bool,
    reconciled: bool,
) -> bool {
    let Some(chunk) = cursor.chunk.take() else {
        cursor.source = 0;
        cursor.op = 0;
        return true;
    };
    let mut writes = 0usize;
    while cursor.source < section::COUNT {
        let len = section_len(&chunk, cursor.source);
        while cursor.op < len {
            if writes > 0 && writes % OPS_PER_CLOCK_CHECK == 0 && out_of_time() {
                cursor.chunk = Some(chunk);
                return false;
            }
            write_op(sim, pending, &chunk, cursor.source, cursor.op, reconciled);
            cursor.op += 1;
            writes += 1;
        }
        cursor.source += 1;
        cursor.op = 0;
    }
    cursor.source = 0;
    cursor.op = 0;
    mark_traffic(sim, &chunk);
    true
}

/// Tells the route projection which tiles' congestion the chunk changed: the tiles of its traffic writes, and every
/// switch entry cost when it loaded a switch. Nothing is evaluated while no provider is bound (the journal is
/// detached).
fn mark_traffic(sim: &TrafficSimulator, chunk: &TripChunk) {
    if !chunk.traffic.is_empty() {
        sim.mark_projection(|| {
            let shift = sim.cell_shift();
            let tiles_shift = shift.saturating_sub(PAGE_TILE_SHIFT);
            let mut tiles: Vec<u32> = chunk
                .traffic
                .iter()
                .map(|&(_, key, _)| {
                    let (x, z) = (key >> shift, key & ((1u32 << shift) - 1));
                    (x >> PAGE_TILE_SHIFT) << tiles_shift | (z >> PAGE_TILE_SHIFT)
                })
                .collect();
            tiles.sort_unstable();
            tiles.dedup();
            Mark::Traffic(tiles)
        });
    }
    if !chunk.switch_loads.is_empty() {
        sim.mark_switches();
    }
}

/// Makes write `op` of `section`.
fn write_op(
    sim: &TrafficSimulator,
    pending: &mut PendingBatch,
    chunk: &TripChunk,
    section: usize,
    op: usize,
    reconciled: bool,
) {
    match section {
        section::SOURCES => apply_source(pending, &chunk.sources[op]),
        section::TRAFFIC => {
            let (network, key, value) = chunk.traffic[op];
            apply_traffic(sim, network, key, value, reconciled);
        }
        section::SWITCH_LOADS => {
            let (id, delta) = chunk.switch_loads[op];
            let mut switches = sim.transit_switches.borrow_mut();
            if reconciled {
                if let Some(ts) = switches.get_mut(&id) {
                    ts.traffic_load_bits = (f32::from_bits(ts.traffic_load_bits) + delta).to_bits();
                }
            } else {
                let ts = switches.get_or_insert_with(id, TransitSwitch::default);
                ts.traffic_load_bits = (f32::from_bits(ts.traffic_load_bits) + delta).to_bits();
            }
        }
        section::EDGE_DENSITIES => {
            let (key, from, to, amount) = chunk.edge_densities[op];
            apply_edge_density(sim, key, usize::from(from), usize::from(to), amount, reconciled);
        }
        section::FERRY_USES => apply_ferry_use(sim, chunk.ferry_uses[op]),
        section::CAPACITIES => {
            let (dest, purpose, used) = chunk.capacities[op];
            apply_capacity(pending, dest, purpose, used, reconciled);
        }
        section::NEIGHBOR_TRIPS => {
            let (dest, purpose, travel_type, count) = chunk.neighbor_trips[op];
            apply_neighbor_trips(pending, dest, purpose, travel_type, count);
        }
        section::DESTINATION_FLAGS => {
            let (index, flags) = chunk.destination_flags[op];
            apply_destination_flags(sim, pending, index, flags, reconciled);
        }
        section::TRIP_LENGTH_FILLS => {
            let (rect, value) = chunk.trip_length_fills[op];
            apply_trip_length_fill(sim, rect, value);
        }
        section::NEIGHBOR_TRIP_LENGTHS => {
            let (x, z, length) = chunk.neighbor_trip_lengths[op];
            apply_neighbor_trip_length(x, z, length);
        }
        section::TOTALS => apply_totals(sim, pending, chunk, reconciled),
        section::COMMUTE_EVENTS => {
            let event = &chunk.commute_events[op];
            av_mods::site::commute_trip(|| event.clone());
        }
        _ => {}
    }
}

/// Writes one source's whole trip list back. A source that went away, or whose trips changed since the
/// gather (another simulator rebuilt its list), is skipped: the results were searched from records it no
/// longer has.
fn apply_source(pending: &PendingBatch, result: &SourceResult) {
    let index = result.source.wrap::<usize>();
    let Some((weak, _)) = pending.sources.get(index) else { return };
    let Some(source) = weak.upgrade() else { return };
    if !source_unchanged(pending, result.source) {
        return;
    }
    let list = source.get_trip_data_list();
    let mut trips = list.borrow_mut();
    let rebuilt: Vec<Rc<TripData>> = result
        .trips
        .iter()
        .enumerate()
        .map(|(i, r)| {
            // A trip keeps the routes of the live trip at its position (a split trip starts from the
            // last one); the pass only replaces the routes it wrote.
            let mut trip = trips.get(i).or_else(|| trips.last()).map_or_else(TripData::default, |t| (**t).clone());
            let s = &r.scalars;
            trip.value_30 = s.count;
            trip.byte_34 = s.purpose;
            trip.byte_35 = s.wealth;
            trip.byte_36 = s.flags;
            trip.byte_37 = s.state;
            trip.short_38 = s.dest_x;
            trip.short_3a = s.dest_z;
            trip.float_3c = s.length;
            trip.version_2_extra = s.travel_types;
            if let Some(route) = &r.outward {
                trip.vec_0.clone_from(route);
            }
            if let Some(route) = &r.back {
                trip.vec_18.clone_from(route);
            }
            Rc::new(trip)
        })
        .collect();
    *trips = rebuilt;
}

/// Writes the final traffic of one (network, cell key). Reconciled, only where the network still has
/// a record at that cell.
fn apply_traffic(sim: &TrafficSimulator, network: u8, key: u32, value: f32, reconciled: bool) {
    let shift = sim.cell_shift();
    let (x, z) = (key >> shift, key & ((1u32 << shift) - 1));
    let (Ok(x), Ok(z)) = (usize::try_from(x), usize::try_from(z)) else { return };
    if reconciled {
        let (Ok(xi), Ok(zi)) = (i32::try_from(x), i32::try_from(z)) else { return };
        if PathFinderTrafficSim::get_network_info(sim, u32::from(network), xi, zi).is_none() {
            return;
        }
    }
    let grids = sim.traffic_grids.borrow();
    let Some(grid) = grids.get(usize::from(network)) else { return };
    let rows = grid.get_grid_data();
    if let Some(cell) = rows.get(x).and_then(|row| row.get(z)) {
        cell.set(value);
    }
}

/// Adds to one edge density, saturating at `u16::MAX`. Reconciled, only to a key that still exists.
fn apply_edge_density(sim: &TrafficSimulator, key: u32, from: usize, to: usize, amount: u32, reconciled: bool) {
    if from >= 4 || to >= 4 {
        return;
    }
    let mut densities = sim.edge_densities.borrow_mut();
    let density =
        if reconciled { densities.get_mut(&key) } else { Some(densities.get_or_insert_with(key, Default::default)) };
    if let Some(d) = density {
        let v = u32::from(d.grid_22[from][to]).wrapping_add(amount);
        d.grid_22[from][to] = if v >= 0xffff { 0xffff } else { v.trunc::<u16>() };
    }
}

/// Adds one ferry use (wrapping, as the counters do); a terminal or link that is gone is skipped.
fn apply_ferry_use(sim: &TrafficSimulator, used: FerryUse) {
    let mut terminals = sim.ferry_terminals.borrow_mut();
    match used {
        FerryUse::Terminal { terminal, amount } => {
            if let Some(t) = terminals.get_mut(terminal.wrap::<usize>()) {
                t.use_count_cur = t.use_count_cur.wrapping_add(amount);
            }
        }
        FerryUse::NeighborLink { terminal, link, forward, back } => {
            let l = terminals
                .get_mut(terminal.wrap::<usize>())
                .and_then(|t| t.neighbor_links.get_mut(link.wrap::<usize>()));
            if let Some(l) = l {
                l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
                l.use_back_cur = l.use_back_cur.wrapping_add(back);
            }
        }
        FerryUse::TerminalLink { terminal, link, forward, back } => {
            let l = terminals
                .get_mut(terminal.wrap::<usize>())
                .and_then(|t| t.terminal_links.get_mut(link.wrap::<usize>()));
            if let Some(l) = l {
                l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
                l.use_back_cur = l.use_back_cur.wrapping_add(back);
            }
        }
    }
}

/// The property holder of destination `dest` (a lot, a neighbor pool or a neighbor connection) while it
/// is still alive.
fn live_holder(pending: &PendingBatch, dest: u32) -> Option<Rc<dyn PropertyHolderInterface>> {
    pending.dests.get(dest.wrap::<usize>())?.holder()
}

/// Writes the final used capacity of one (destination, purpose). Reconciled, the value is held to the
/// live maximum and never lowers what the destination already has in use. A destination that is gone
/// (a demolished lot, a removed pool or connection) is skipped.
fn apply_capacity(pending: &PendingBatch, dest: u32, purpose: u8, used: u32, reconciled: bool) {
    let Some(holder) = live_holder(pending, dest) else { return };
    let slot = u32::from(purpose).wrapping_add(4);
    if reconciled {
        let max = get_trip_capacity(&*holder, u32::from(purpose)).cast_unsigned();
        let live = get_trip_capacity(&*holder, slot).cast_unsigned();
        let value = used.min(max);
        if value > live {
            set_trip_capacity(&*holder, slot, value);
        }
    } else {
        set_trip_capacity(&*holder, slot, used);
    }
}

/// Adds trips to a neighbor connection's daily neighbor trip counts.
fn apply_neighbor_trips(pending: &PendingBatch, dest: u32, purpose: u8, travel_type: u8, count: u32) {
    let Some(holder) = live_holder(pending, dest) else { return };
    let id = PROP_NEIGHBOR_TRIPS.wrapping_add(u32::from(purpose));
    let mut v = Vec::new();
    if !prop_u32s(&*holder, id, &mut v) {
        v.resize(9, 0);
    }
    if let Some(slot) = v.get_mut(usize::from(travel_type)) {
        *slot = slot.wrapping_add(count);
        ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&*holder, id, &v);
    }
}

/// Writes the destination flags of one `[x + 1][z + 1]` cell (index is row-major over the live grid).
/// Reconciled, the cell only loses the bits the worker cleared since the gather (the worker never sets
/// one), so bits the main thread set or cleared meanwhile stay as they are.
fn apply_destination_flags(sim: &TrafficSimulator, pending: &PendingBatch, index: u32, flags: u8, reconciled: bool) {
    let mut grid = sim.commute_bits_grid.borrow_mut();
    let stride = grid.first().map_or(0, Vec::len);
    if stride == 0 {
        return;
    }
    let index = index.wrap::<usize>();
    let Some(cell) = grid.get_mut(index / stride).and_then(|row| row.get_mut(index % stride)) else { return };
    if reconciled {
        let gathered = pending.destination_flags.get(index).copied().unwrap_or(flags);
        *cell &= !(gathered & !flags);
    } else {
        *cell = flags;
    }
}

/// Fills a rectangle of the trip length map, clipped to the map.
fn apply_trip_length_fill(sim: &TrafficSimulator, rect: GridRect<i32>, value: u8) {
    let Some(grid) = sim.trip_length_map.borrow().clone() else { return };
    let rows = grid.get_grid_data();
    for x in rect.x1.max(0)..=rect.x2 {
        let Some(row) = rows.get(x.wrap::<usize>()) else { break };
        for z in rect.y1.max(0)..=rect.y2 {
            let Some(cell) = row.get(z.wrap::<usize>()) else { break };
            cell.set(value);
        }
    }
}

/// Stores the average trip length on the neighbor connection at (x, z), if there is one.
fn apply_neighbor_trip_length(x: i32, z: i32, length: f32) {
    let Some(ns) = ctx().try_neighbors_sim() else { return };
    for t in 0..=12u32 {
        if let Some(c) = ns.find_connection(NeighborsSimulator_ConnectionType(t), x, z) {
            if let Some(h) = c.as_isc_property_holder() {
                ::av_lib::property::PropertyHelp::set_property_value_float32(
                    &*h,
                    PROP_NEIGHBOR_CONNECTION_CAPACITY,
                    length,
                );
            }
            return;
        }
    }
}

/// Stores the statistics the chunk ended with and, exactly, the destination counts. The trip counters
/// grow by what the worker added since the last chunk, so changes the main thread made to them meanwhile
/// (the daily pacing, the lot bucket key) are kept.
fn apply_totals(sim: &TrafficSimulator, pending: &mut PendingBatch, chunk: &TripChunk, reconciled: bool) {
    let s = &chunk.stats;
    sim.put_trip_count_0(s.attempted[0]);
    sim.put_trip_count_1(s.attempted[1]);
    sim.put_trip_count_2(s.attempted[2]);
    sim.put_trip_total_0(s.routed[0]);
    sim.put_trip_total_1(s.routed[1]);
    sim.put_trip_total_2(s.routed[2]);
    sim.put_trip_length_sum(s.routed_length_sum);
    sim.put_trip_length_count(s.routed_length_count);
    sim.put_sum_878_f32(s.freight_length_sum);
    sim.put_count_87c(s.freight_length_count);
    {
        let mut modes = sim.mode_stats_5a8.borrow_mut();
        for (slot, v) in modes.iter_mut().zip(s.mode_trips) {
            *slot = v;
        }
    }
    sim.put_route_cost_sum(s.route_cost);
    sim.put_transit_switch_cost_sum(s.transit_switch_cost);
    for (i, (base, v)) in pending.counters.iter_mut().zip(s.counters).enumerate() {
        let grown = v.wrapping_sub(*base);
        sim.put_trip_counter(i, sim.trip_counter(i).wrapping_add(grown.cast_signed()));
        *base = v;
    }
    if !reconciled {
        for (kind, v) in chunk.destination_counts.iter().enumerate() {
            PathFinderTrafficSim::set_destination_count(sim, kind, *v);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};

    use av_testkit::api::FakeTrafficSource;

    use super::super::snapshot::{SourceResult, TripResult};
    use super::super::trip_engine::TripScalars;
    use super::super::{FerryNeighborLink, FerryTerminal, TrafficSimulator, TransitSwitch};
    use super::*;

    type TripList = Rc<RefCell<Vec<Rc<TripData>>>>;

    struct Source(TripList);
    impl Object for Source {}
    impl FakeTrafficSource for Source {
        fn get_trip_data_list(&self) -> TripList {
            self.0.clone()
        }
    }

    fn trip(count: u32) -> TripData {
        TripData { value_30: count, vec_0: vec![1, 2], ..TripData::default() }
    }

    /// A batch of one live source holding one trip, and its trip list.
    fn batch() -> (Rc<Source>, PendingBatch, TripList) {
        let list: TripList = Rc::new(RefCell::new(vec![Rc::new(trip(1))]));
        let source = Rc::new(Source(list.clone()));
        let weak: Weak<dyn TrafficSource> = Rc::downgrade(&(source.clone() as Rc<dyn TrafficSource>));
        let sent = list.borrow().clone();
        (source, PendingBatch { sources: vec![(weak, sent)], ..PendingBatch::default() }, list)
    }

    /// A simulator with one ferry terminal (one neighbor link) and one transit switch.
    fn sim() -> Rc<TrafficSimulator> {
        let sim = TrafficSimulator::new();
        sim.ferry_terminals
            .borrow_mut()
            .push(FerryTerminal { neighbor_links: vec![FerryNeighborLink::default()], ..FerryTerminal::default() });
        sim.transit_switches.borrow_mut().get_or_insert_with(7, TransitSwitch::default);
        sim
    }

    /// A chunk with a lot of writes of every kind that needs no grid or game context.
    fn chunk(extra: usize) -> TripChunk {
        let mut chunk = TripChunk::default();
        chunk.sources.push(SourceResult {
            source: 0,
            trips: vec![TripResult {
                scalars: TripScalars { count: 9, state: 3, ..TripScalars::default() },
                outward: Some(vec![5, 6, 7]),
                back: None,
            }],
        });
        for i in 0..(70 + extra) {
            chunk.switch_loads.push((7, 1.0));
            chunk.edge_densities.push((3, 1, 2, 10));
            chunk.ferry_uses.push(FerryUse::Terminal { terminal: 0, amount: 1 });
            chunk.ferry_uses.push(FerryUse::NeighborLink { terminal: 0, link: 0, forward: 2, back: 1 });
            // A write to a terminal that does not exist.
            chunk.ferry_uses.push(FerryUse::Terminal { terminal: 99 + u32::try_from(i).unwrap(), amount: 1 });
        }
        chunk.stats.attempted = [4, 5, 6];
        chunk.stats.route_cost = 2.5;
        chunk.destination_counts = [1, 2, 3, 4];
        chunk
    }

    /// Everything the chunk writes, read back.
    fn state(sim: &TrafficSimulator, list: &TripList) -> String {
        let load = f32::from_bits(sim.transit_switches.borrow().get(&7).unwrap().traffic_load_bits);
        let density = sim.edge_densities.borrow().get(&3).map(|d| d.grid_22[1][2]);
        let t = &sim.ferry_terminals.borrow()[0];
        let trips: Vec<_> = list.borrow().iter().map(|t| (**t).clone()).collect();
        format!(
            "{load} {density:?} {} {} {} {:?} {} {} {trips:?}",
            t.use_count_cur,
            t.neighbor_links[0].use_forward_cur,
            t.neighbor_links[0].use_back_cur,
            [sim.trip_count_0(), sim.trip_count_1(), sim.trip_count_2()],
            sim.route_cost_sum(),
            sim.commute_count_0(),
        )
    }

    fn cursor(chunk: TripChunk, mode: ApplyMode) -> ApplyCursor {
        ApplyCursor { chunk: Some(Box::new(chunk)), mode, source: 0, op: 0 }
    }

    /// Behaviour: stopping at every clock check and resuming gives the same state as one slice, with no
    /// write made twice or lost.
    /// Why: the apply cursor records the exact write it stopped at, and every slice makes progress
    /// before it looks at the clock again.
    #[test]
    fn multi_slice_apply_matches_a_single_slice() {
        let (_keep_a, mut pending_a, list_a) = batch();
        let sim_a = sim();
        assert!(apply_exact(&sim_a, &mut pending_a, &mut cursor(chunk(0), ApplyMode::Exact), &mut || false));

        let (_keep_b, mut pending_b, list_b) = batch();
        let sim_b = sim();
        let mut c = cursor(chunk(0), ApplyMode::Exact);
        let mut slices = 1;
        while !apply_exact(&sim_b, &mut pending_b, &mut c, &mut || true) {
            slices += 1;
            assert!(c.chunk.is_some());
        }
        assert!(slices > 5, "the chunk's {slices} slices should be many");
        assert_eq!(state(&sim_a, &list_a), state(&sim_b, &list_b));
        assert_eq!(f32::from_bits(sim_b.transit_switches.borrow().get(&7).unwrap().traffic_load_bits), 70.0);
        assert_eq!(sim_b.ferry_terminals.borrow()[0].use_count_cur, 70);
        assert_eq!(sim_b.edge_densities.borrow().get(&3).unwrap().grid_22[1][2], 700);
        assert!(c.chunk.is_none() && c.source == 0 && c.op == 0);
        assert_eq!(list_b.borrow()[0].value_30, 9);
        assert_eq!(list_b.borrow()[0].vec_0, vec![5, 6, 7]);
    }

    /// Behaviour: the clock is read once per 64 writes.
    /// Why: the deadline check costs a timer read, so it runs every OPS_PER_CLOCK_CHECK writes.
    #[test]
    fn the_clock_is_read_every_64_writes() {
        let (_keep, mut pending, _list) = batch();
        let sim = sim();
        let mut c = cursor(chunk(0), ApplyMode::Exact);
        let mut reads = 0;
        assert!(apply_exact(&sim, &mut pending, &mut c, &mut || {
            reads += 1;
            false
        }));
        let writes = 1 + 70 + 70 + 70 * 3 + 1;
        assert_eq!(reads, (writes - 1) / OPS_PER_CLOCK_CHECK);
    }

    /// Behaviour: a flush after a partial slice applies the rest once.
    /// Why: a save must find every write of the chunk applied exactly once.
    #[test]
    fn flush_finishes_a_partial_chunk_without_double_applying() {
        let (_keep_a, mut pending_a, list_a) = batch();
        let sim_a = sim();
        apply_exact(&sim_a, &mut pending_a, &mut cursor(chunk(0), ApplyMode::Exact), &mut || false);

        let (_keep_b, mut pending_b, list_b) = batch();
        let sim_b = sim();
        let mut c = cursor(chunk(0), ApplyMode::Exact);
        assert!(!apply_exact(&sim_b, &mut pending_b, &mut c, &mut || true));
        assert!(c.chunk.is_some());
        flush_pending_apply(&sim_b, &mut pending_b, &mut c);
        assert!(c.chunk.is_none() && c.source == 0 && c.op == 0);
        assert_eq!(state(&sim_a, &list_a), state(&sim_b, &list_b));
        flush_pending_apply(&sim_b, &mut pending_b, &mut c);
        assert_eq!(state(&sim_a, &list_a), state(&sim_b, &list_b));
    }

    /// Behaviour: a reconciled apply skips a source that went away, a switch that was removed, an
    /// edge density key that was erased and ferry or destination ids that do not exist, without panic.
    /// Why: the player may have demolished any of them while the worker searched.
    #[test]
    fn reconciled_apply_skips_what_is_gone() {
        let (source, mut pending, list) = batch();
        let sim = sim();
        drop(source);
        let mut ch = chunk(0);
        ch.switch_loads.push((1234, 5.0));
        ch.traffic.push((200, 0xffff_ffff, 1.0));
        ch.capacities.push((5, 0, 3));
        ch.neighbor_trips.push((5, 0, 0, 1));
        ch.destination_flags.push((u32::MAX, 1));
        ch.trip_length_fills.push((GridRect { x1: -3, y1: -3, x2: 400, y2: 400 }, 9));
        let mut c = cursor(ch, ApplyMode::Reconciled);
        assert!(apply_reconciled(&sim, &mut pending, &mut c, &mut || false));
        assert!(c.chunk.is_none());
        // The source was dropped, so its list is untouched; the missing switch was not created.
        assert_eq!(list.borrow()[0].value_30, 1);
        assert!(sim.transit_switches.borrow().get(&1234).is_none());
        // The edge density key never existed, so it was not created either.
        assert!(sim.edge_densities.borrow().get(&3).is_none());
        assert_eq!(sim.ferry_terminals.borrow()[0].use_count_cur, 70);
        assert_eq!(sim.trip_count_1(), 5);
        assert_eq!(sim.commute_count_0(), 0);
    }

    /// Behaviour: a reconciled apply leaves alone a source whose trips changed since the gather and
    /// writes one that did not.
    /// Why: a changed source is searched again next pass; its old results would overwrite the change.
    #[test]
    fn reconciled_apply_skips_a_changed_source() {
        let (_keep, mut pending, list) = batch();
        let sim = sim();
        let mut c = cursor(chunk(0), ApplyMode::Reconciled);
        assert!(apply_reconciled(&sim, &mut pending, &mut c, &mut || false));
        assert_eq!(list.borrow()[0].value_30, 9);

        let (_keep, mut pending, list) = batch();
        list.borrow_mut().push(Rc::new(trip(4)));
        let mut c = cursor(chunk(0), ApplyMode::Reconciled);
        assert!(apply_reconciled(&sim, &mut pending, &mut c, &mut || false));
        assert_eq!(list.borrow().len(), 2);
        assert_eq!(list.borrow()[0].value_30, 1);
    }
}
