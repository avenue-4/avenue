//! Route searches over the traffic simulator's worker-thread snapshot: the same `SnapshotWorld` and
//! `PathFinderState` searches the trip phase runs for every commuter group.

use std::hint::black_box;

use av_api::GridRect;
use av_sim::path_finder::PathFinderNetworkInfo;
use av_sim::traffic_simulator::CellPathRecord;
use av_sim::traffic_simulator::snapshot::{NetworkMirror, SnapshotWorld, TripBatch, TripPhase, TripStats};
use av_sim::traffic_simulator::trip_engine::{Leg, TripGoal, TripSearchSetup, TripTravel, TripWorld};

use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};

/// Bits per cell axis of the cell keys for cities up to 256 cells a side.
const CELL_SHIFT: u32 = 8;
/// Every cell key of that shift.
const KEYS: usize = 1 << (2 * CELL_SHIFT);
/// A road every this many cells in both directions: city blocks of three by three lots.
const BLOCK: i32 = 4;
/// Searches per iteration.
const ROUTES: u64 = 8;
/// The walking travel type: its bit in the travel type masks, and the transit network it uses.
const WALK_TYPES: u16 = 1;
const WALK_NETWORK: u8 = 0;

pub fn specs() -> Vec<BenchSpec> {
    vec![
        BenchSpec { name: "traffic_snapshot_route/street_grid_64", ops_per_iter: ROUTES, build: || routes(64) },
        BenchSpec { name: "traffic_snapshot_route/street_grid_128", ops_per_iter: ROUTES, build: || routes(128) },
    ]
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

fn key(x: i32, z: i32) -> usize {
    usize::try_from(x << CELL_SHIFT | z).expect("cell inside the key range")
}

fn is_road(x: i32, z: i32) -> bool {
    x % BLOCK == 0 || z % BLOCK == 0
}

/// A `cells` x `cells` city whose roads form a street grid. Every road cell carries the walking
/// network and lets a walker leave by any edge it entered from; nothing else is built.
pub(crate) fn street_grid_mirror(cells: i32) -> Box<NetworkMirror> {
    let side = usize::try_from(cells + 2).expect("positive city size");
    let mut m = Box::new(NetworkMirror {
        cell_shift: CELL_SHIFT,
        map_rect: rect(0, 0, cells - 1, cells - 1),
        highway_return_bounds: (cells - 1, cells - 1),
        cells: vec![CellPathRecord::INIT; KEYS].into_boxed_slice(),
        transit_switch_keys: vec![0; KEYS].into_boxed_slice(),
        cell_dest: vec![0; KEYS].into_boxed_slice(),
        destination_flags: vec![0; side * side].into_boxed_slice(),
        destination_flags_stride: side,
        trip_length: vec![0; KEYS].into_boxed_slice(),
        ..NetworkMirror::default()
    });
    m.traffic = std::array::from_fn(|_| vec![0.0; KEYS].into_boxed_slice());
    let t = &mut m.tables;
    t.travel_type_costs = [1.0; 9];
    t.network_traffic_enabled = [true; 9];
    t.travel_type_ends_in_cell = [true; 9];
    t.default_starting_costs = [0.5; 9];
    t.initial_costs = [[0.5; 9]; 3];
    t.start_ring_count = 1;
    t.path_heuristic_weight = 1.0;
    t.trip_scale = 100.0;
    t.inverse_maximum_speed[0][0] = 2.0;
    t.transit_switch_entry_cost = Some(0.5);

    // The network records are stored by ascending cell key: x major, z minor.
    let info = PathFinderNetworkInfo { congestion_scale: 1.0, kind: 0, extra_step_cost: 1.0 };
    let mut start = vec![0u32; KEYS + 1];
    let mut networks = Vec::new();
    for x in 0..cells {
        for z in 0..cells {
            if is_road(x, z) {
                m.cells[key(x, z)].connection_masks[0] = 0xffff;
                start[key(x, z) + 1] += 1;
                networks.push((WALK_NETWORK, info));
            }
        }
    }
    for k in 0..KEYS {
        start[k + 1] += start[k];
    }
    m.network_start = start.into_boxed_slice();
    m.networks = networks.into_boxed_slice();
    m
}

/// The searches of one iteration: from the west map edge on a street row to a street corner in the
/// eastern part of the city, spread over the whole height.
fn trips(cells: i32) -> Vec<(GridRect<i32>, GridRect<i32>)> {
    let streets = cells / BLOCK;
    (0..i32::try_from(ROUTES).expect("few routes"))
        .map(|i| {
            let from_z = (i * 3 % streets) * BLOCK;
            let to_x = cells - BLOCK - (i % 3) * BLOCK;
            let to_z = ((i * 5 + 2) % streets) * BLOCK;
            (rect(-1, from_z, -1, from_z), rect(to_x, to_z, to_x, to_z))
        })
        .collect()
}

/// One walking search per trip through the snapshot world's outward search.
pub(crate) fn search(world: &mut SnapshotWorld, from: GridRect<i32>, to: GridRect<i32>, route: &mut Vec<u8>) -> u64 {
    world.reset_search(Leg::Outward);
    world.configure_trip_search(&TripSearchSetup {
        density: 4,
        goal: TripGoal::Place(to),
        max_work_time_ms: 0,
        start_rect: from,
        max_trip_length: 10_000.0,
        travel: TripTravel::Other,
    });
    world.set_travel_types(Leg::Outward, WALK_TYPES, WALK_TYPES);
    let status = world.find_path(Leg::Outward);
    let (end_x, end_z) = world.end_cell(Leg::Outward);
    let mut travel_types = 0;
    world.compressed_route(Leg::Outward, route, &mut travel_types);
    let mut hash = fold(FOLD_SEED, u64::from(status.cast_unsigned()));
    hash = fold(hash, u64::from(end_x.cast_unsigned()) << 32 | u64::from(end_z.cast_unsigned()));
    hash = fold(hash, u64::from(world.trip_length(Leg::Outward).to_bits()));
    hash = fold(hash, u64::from(travel_types));
    route.iter().fold(hash, |h, &b| fold(h, u64::from(b)))
}

fn routes(cells: i32) -> Iteration {
    let mut world = SnapshotWorld::new(TripBatch {
        epoch: 1,
        phase: TripPhase::Full,
        mirror: street_grid_mirror(cells),
        stats: TripStats::default(),
    });
    let trips = trips(cells);
    let mut route = Vec::new();
    Box::new(move || {
        let mut hash = FOLD_SEED;
        for &(from, to) in &trips {
            hash = fold(hash, search(&mut world, black_box(from), black_box(to), &mut route));
        }
        // Searches record nothing unless mods listen, but the chunk is drained so it can never grow.
        drop(world.take_chunk());
        hash
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: every benchmark trip finds a route that ends on its target corner and crosses the city.
    /// Why: a failing search stops early and would measure almost nothing.
    #[test]
    fn every_trip_reaches_its_target() {
        for cells in [64, 128] {
            let mut world = SnapshotWorld::new(TripBatch {
                epoch: 1,
                phase: TripPhase::Full,
                mirror: street_grid_mirror(cells),
                stats: TripStats::default(),
            });
            let mut route = Vec::new();
            for (from, to) in trips(cells) {
                search(&mut world, from, to, &mut route);
                assert_eq!(world.end_cell(Leg::Outward), (to.x1, to.y1), "trip {from:?} -> {to:?} on {cells}");
                assert!(!route.is_empty());
                assert!(world.trip_length(Leg::Outward) >= f32::from(u16::try_from(to.x1).unwrap()));
            }
        }
    }

    /// Behaviour: the trips start on street rows at the west edge and end on street corners.
    /// Why: starts and ends off the street grid would have no network to search.
    #[test]
    fn trips_start_and_end_on_streets() {
        for (from, to) in trips(64) {
            assert_eq!(from.x1, -1);
            assert!(is_road(0, from.y1));
            assert!(is_road(to.x1, to.y1) && to.x1 >= 52);
        }
    }
}
