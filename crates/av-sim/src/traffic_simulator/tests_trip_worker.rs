//! The background trip worker of states 17 and 18 ([`TrafficSimulator::trip_worker_enabled`]).
//!
//! The test city is 8 x 8 cells: a two-way road for walkers and cars along row 2 with a transit switch
//! in its middle, five lots beside it that take trips of one to three purposes, and 80 traffic sources
//! beside the road with two waiting trips each (more sources than one worker chunk holds). Capacities
//! run out during the pass, so it routes, splits and fails trips, fills lots and clears their
//! destination flags.

use std::time::{Duration, Instant};

use ::av_lib::limit_timer::LimitTimer;
use ::av_lib::property::PropertyHolder;
use av_testkit::api::{
    FakeLotInterface, FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface,
    FakeOrdinanceSimulatorInterface, FakeTrafficSource,
};
use av_testkit::{FakeCity, World};
use framework::clock::{ThreadDeterministic, deterministic_on_this_thread};
use framework::object::Object;

use super::snapshot::CHUNK_MAX_SOURCES;
use super::trip_engine::{TRIP_FAILED, TRIP_FULL, TRIP_REROUTE, TRIP_ROUTED};
use super::*;
use crate::aura_simulator::tests_support::grid;
use crate::path_finder::PathFinderTrafficSim;

/// Cells per side of the city.
const SIDE: i32 = 8;
/// The row of the road.
const ROAD: i32 = 2;
/// The road cell of the transit switch, and its key.
const SWITCH_CELL: (usize, usize) = (4, 2);
const SWITCH_KEY: u32 = 7;
/// The lots: their rectangle `(x1, z1, x2, z2)` and their trip capacity for purposes 0 to 3. A lot is a
/// destination of each purpose it has a capacity for.
const LOTS: [((i32, i32, i32, i32), [u32; 4]); 5] = [
    ((2, 3, 2, 3), [30, 0, 0, 0]),
    ((6, 3, 7, 3), [60, 40, 0, 0]),
    ((1, 1, 1, 1), [0, 25, 0, 0]),
    ((5, 1, 5, 1), [20, 20, 15, 0]),
    ((7, 1, 7, 1), [0, 0, 10, 0]),
];
/// The cells the sources stand on, in turn: beside the road, off the lots.
const SOURCE_CELLS: [(i32, i32); 8] = [(1, 3), (3, 3), (4, 3), (5, 3), (2, 1), (3, 1), (4, 1), (6, 1)];
const SOURCES: u8 = 80;
const _: () = assert!(SOURCES as usize > CHUNK_MAX_SOURCES, "the pass spans more than one worker chunk");

type TripList = Rc<RefCell<Vec<Rc<TripData>>>>;

/// A lot standing on `rect`, its properties in `holder`.
struct Lot {
    rect: GridRect<i32>,
    holder: Rc<dyn PropertyHolderInterface>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect;
    }
}

/// The lot manager: a lot is found from any cell of its rectangle. Taking a lot out is a bulldozer.
#[derive(Default)]
struct Lots(RefCell<Vec<Rc<Lot>>>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        let lots = self.0.borrow();
        let lot = lots.iter().find(|l| l.rect.x1 <= x && x <= l.rect.x2 && l.rect.y1 <= z && z <= l.rect.y2)?;
        Some(lot.clone())
    }
}

/// A region with no neighbor connections.
struct Neighbors;
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn find_connection(
        &self,
        _connection_type: NeighborsSimulator_ConnectionType,
        _x: i32,
        _z: i32,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        None
    }
    fn get_all_connections(&self, _out: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {}
}

/// Every ordinance off.
struct Ordinances;
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn is_ordinance_on(&self, _id: u32) -> bool {
        false
    }
}

/// A traffic source standing on one cell, with its trip list.
struct Source {
    cell: (i32, i32),
    trips: TripList,
}
impl Object for Source {}
impl FakeTrafficSource for Source {
    fn get_trip_data_list(&self) -> TripList {
        self.trips.clone()
    }
    fn get_source_cells(&self) -> GridRect<i32> {
        let (x, z) = self.cell;
        GridRect { x1: x, y1: z, x2: x, y2: z }
    }
}

/// How the source iterator reaches a source: as the traffic source of a connection on its cell.
struct Feed(Rc<Source>);
impl Object for Feed {}
impl FakeNeighborConnectionInterface for Feed {
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        Some(self.0.clone())
    }
    fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.0.cell;
    }
}

/// A waiting trip of `count` travellers.
fn trip(count: u32, purpose: u8, wealth: u8, flags: u8) -> Rc<TripData> {
    Rc::new(TripData {
        value_30: count,
        byte_34: purpose,
        byte_35: wealth,
        byte_36: flags,
        byte_37: TRIP_FULL,
        ..TripData::default()
    })
}

/// Source `i`: two waiting trips whose size, purpose and wealth vary with `i`; every fifth one takes
/// any job.
fn source(i: u8) -> Rc<Source> {
    let n = u32::from(i);
    let any_job = if i % 5 == 0 { 2 } else { 0 };
    let trips = vec![trip(1 + n * 7 % 11, i % 3, i % 3, any_job), trip(1 + n * 5 % 6, (i + 1) % 3, (i + 2) % 3, 0)];
    Rc::new(Source { cell: SOURCE_CELLS[usize::from(i) % SOURCE_CELLS.len()], trips: Rc::new(RefCell::new(trips)) })
}

/// The test city, set up as state 18 finds it: the source iterator at its start, no source open.
struct City {
    sim: Rc<TrafficSimulator>,
    lots: Rc<Lots>,
    sources: Vec<Rc<Source>>,
    _mode: ThreadDeterministic,
    _world: World,
}

fn city() -> City {
    let lots = Rc::new(Lots::default());
    // Cells are 16 m wide.
    let world = World::builder()
        .city(FakeCity::new().with_size(128.0, 128.0).rc())
        .lot_manager(lots.clone())
        .neighbors_sim(Rc::new(Neighbors))
        .ordinance_sim(Rc::new(Ordinances))
        .build();
    let mode = deterministic_on_this_thread(false);

    let sim = TrafficSimulator::new();
    let last = SIDE - 1;
    sim.put_cell_count_x(SIDE);
    sim.put_cell_count_z(SIDE);
    sim.max_cell_x_2f0.set(last);
    sim.max_cell_z_2f4.set(last);
    sim.put_max_cell_x(last);
    sim.put_max_cell_z(last);
    sim.alloc_cell_records();
    let side = SIDE.wrap::<usize>();
    *sim.network_info_grid.borrow_mut() = vec![vec![None; side]; side];
    // The road: walkers (network 0) and cars (network 1), entered from any side, leaving West or East
    // except off the map.
    for x in 0..SIDE {
        for network in [0, 1] {
            let info = sim.add_network_info(network, x, ROAD);
            let mut n = info.borrow_mut();
            (n.network_type, n.capacity_inverse, n.damage_penalty) = (0, 1.0, 1.0);
        }
        for from in 0..4 {
            for network in [0, 1] {
                if x > 0 {
                    sim.full_set_path_node_connection(x, ROAD, from, 0, network);
                }
                if x < last {
                    sim.full_set_path_node_connection(x, ROAD, from, 2, network);
                }
            }
        }
    }
    *sim.traffic_grids.borrow_mut() = (0..6).map(|_| grid::<f32>(1, SIDE, 0.0)).collect();
    let keys = grid::<u32>(1, SIDE, 0);
    keys.get_grid_data()[SWITCH_CELL.0][SWITCH_CELL.1].set(SWITCH_KEY);
    *sim.transit_switch_key_grid.borrow_mut() = Some(keys);
    sim.transit_switches
        .borrow_mut()
        .insert(SWITCH_KEY, TransitSwitch { capacity: 40.0, entry_cost_factor: 1.0, ..TransitSwitch::default() });
    *sim.trip_length_map.borrow_mut() = Some(grid::<u8>(1, SIDE, 0));
    for edge in &sim.neighbor_edges {
        *edge.borrow_mut() = (0..SIDE)
            .map(|_| NeighborEdgeEntry { capacity_bits: 1.0f32.to_bits(), ..NeighborEdgeEntry::default() })
            .collect();
    }

    // The tunables: cars are faster than walkers and slowed by congestion.
    THREAD_STATE.with(|tls| {
        let mut speeds = tls.inverse_maximum_speed.borrow_mut();
        speeds[0][0] = 2.0;
        speeds[1][0] = 1.0;
        tls.travel_type_affected_by_traffic.borrow_mut()[1] = true;
    });
    CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| {
        c.borrow_mut().set_response_curve_data(&[GridPoint { x: 0.0, y: 1.0 }, GridPoint { x: 5.0, y: 4.0 }]);
    });
    *sim.travel_mode_costs.borrow_mut() = [1.0; 9];
    *sim.travel_type_traffic_flags.borrow_mut() = [true; 9];
    *sim.travel_type_flags_e95.borrow_mut() = [true; 9];
    *sim.initial_costs_f04.borrow_mut() = [0.5; 9];
    *sim.initial_costs_f28.borrow_mut() = [0.75; 9];
    *sim.initial_costs_ee0.borrow_mut() = [1.0; 9];
    sim.put_value_ea8(1);
    sim.put_value_f60(1.0);
    sim.put_trip_scale(100.0);
    sim.put_transit_switch_entry_cost_value(0.5);
    *sim.mode_stats_590.borrow_mut() = vec![0; 9];
    *sim.mode_stats_5a8.borrow_mut() = vec![0; 9];

    // The lots, their destination flags and the destination counts.
    let mut flags = vec![vec![0u8; side + 2]; side + 2];
    let mut counts = [0u32; 4];
    for ((x1, z1, x2, z2), capacities) in LOTS {
        let holder: Rc<dyn PropertyHolderInterface> = PropertyHolder::new().into_rc();
        let mut bits = 0u8;
        for (purpose, capacity) in (0u8..).zip(capacities) {
            set_trip_capacity(&*holder, u32::from(purpose), capacity);
            if capacity > 0 {
                bits |= 1 << purpose;
                counts[usize::from(purpose)] += 1;
            }
        }
        for x in x1..=x2 {
            for z in z1..=z2 {
                flags[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()] |= bits;
            }
        }
        lots.0.borrow_mut().push(Rc::new(Lot { rect: GridRect { x1, y1: z1, x2, y2: z2 }, holder }));
    }
    *sim.commute_bits_grid.borrow_mut() = flags;
    for (kind, count) in counts.into_iter().enumerate() {
        PathFinderTrafficSim::set_destination_count(&*sim, kind, count);
    }

    // The path finders, and the sources behind the source iterator.
    let outward = sim.create_path_finder_impl();
    let back = sim.create_path_finder_impl();
    {
        let mut p = sim.standard_trip_params.borrow_mut();
        p.path_finder_a = Some(Rc::downgrade(&outward));
        p.path_finder_b = Some(Rc::downgrade(&back));
    }
    *sim.path_finder_outward.borrow_mut() = Some(outward);
    *sim.path_finder_return.borrow_mut() = Some(back);
    let sources: Vec<Rc<Source>> = (0..SOURCES).map(source).collect();
    let it = TrafficSourceIterator::default();
    it.lots_done.set(1);
    *it.connections.borrow_mut() =
        sources.iter().map(|s| Rc::new(Feed(s.clone())) as Rc<dyn NeighborConnectionInterface>).collect();
    *sim.traffic_source_iterator.borrow_mut() = Some(Box::new(it));
    sim.put_need_next_source(1);
    sim.put_path_search_state(0);
    City { sim, lots, sources, _mode: mode, _world: world }
}

impl City {
    /// Puts the source iterator back at its start, as entering states 17 and 18 does.
    fn restart_sources(&self) {
        self.sim.traffic_source_iterator.borrow().as_ref().expect("an iterator").connection_index.set(0);
        self.sim.put_need_next_source(1);
        self.sim.put_path_search_state(0);
    }

    /// Asks the routed trips of every other source to be routed again (state 17).
    fn mark_for_reroute(&self) {
        for s in self.sources.iter().step_by(2) {
            for t in s.trips.borrow_mut().iter_mut().filter(|t| t.byte_37 == TRIP_ROUTED) {
                Rc::make_mut(t).byte_37 = TRIP_REROUTE;
            }
        }
    }

    /// One work call of `phase` with `ms` of time.
    fn work(&self, phase: TripPhase, ms: f32) -> bool {
        let timer = LimitTimer::start_ms(ms);
        match phase {
            TripPhase::ReRoute => self.sim.work_on_re_route_trips(&timer),
            TripPhase::Full => self.sim.work_on_full_trips(&timer),
        }
    }

    /// Runs `phase` to its end with work calls of `ms` each; returns how many calls it took.
    fn run(&self, phase: TripPhase, ms: f32) -> u32 {
        self.run_until(phase, ms, |_| false).expect("the pass ends")
    }

    /// Runs `phase` with work calls of `ms` until it ends (the call count) or `stop` holds after a
    /// call (`None`). Between calls the worker gets a moment.
    fn run_until(&self, phase: TripPhase, ms: f32, mut stop: impl FnMut(&TripWorkerState) -> bool) -> Option<u32> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut calls = 0;
        loop {
            calls += 1;
            if self.work(phase, ms) {
                return Some(calls);
            }
            if stop(&self.sim.trip_worker.borrow()) {
                return None;
            }
            assert!(Instant::now() < deadline, "the {phase:?} pass does not end ({calls} calls)");
            std::thread::sleep(Duration::from_micros(50));
        }
    }

    fn trips(&self, source: usize) -> Vec<TripData> {
        self.sources[source].trips.borrow().iter().map(|t| (**t).clone()).collect()
    }

    /// The used capacity of each lot still standing, per purpose.
    fn used_capacities(&self) -> Vec<[i32; 4]> {
        let lots = self.lots.0.borrow();
        lots.iter().map(|l| std::array::from_fn(|k| get_trip_capacity(&*l.holder, 4 + k.wrap::<u32>()))).collect()
    }
}

/// Everything a trip pass writes, floats as bits.
#[derive(Debug, PartialEq)]
struct Digest {
    trips: Vec<Vec<TripData>>,
    traffic: Vec<Vec<u32>>,
    switch_loads: Vec<(u32, u32)>,
    edge_densities: Vec<(u32, TrafficEdgeDensity)>,
    used_capacities: Vec<[i32; 4]>,
    destination_flags: Vec<Vec<u8>>,
    destination_counts: Vec<u32>,
    trip_lengths: Vec<u8>,
    stats: Vec<u64>,
    mode_stats: (Vec<u32>, Vec<u32>),
    counters: Vec<i32>,
    need_next_source: u8,
}

fn cells<T: Copy>(rows: &[Vec<Cell<T>>]) -> Vec<T> {
    rows.iter().flat_map(|row| row.iter().map(Cell::get)).collect()
}

fn digest(c: &City) -> Digest {
    let s = &*c.sim;
    let traffic = s
        .traffic_grids
        .borrow()
        .iter()
        .map(|g| cells(&g.get_grid_data()).into_iter().map(f32::to_bits).collect())
        .collect();
    let mut switch_loads: Vec<(u32, u32)> =
        s.transit_switches.borrow().iter().map(|(k, v)| (*k, v.traffic_load_bits)).collect();
    switch_loads.sort_unstable();
    let mut edge_densities: Vec<(u32, TrafficEdgeDensity)> =
        s.edge_densities.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
    edge_densities.sort_unstable_by_key(|e| e.0);
    let lengths = s.trip_length_map.borrow().clone().expect("a trip length map");
    let stats = vec![
        u64::from(s.trip_count_0()),
        u64::from(s.trip_count_1()),
        u64::from(s.trip_count_2()),
        u64::from(s.trip_total_0()),
        u64::from(s.trip_total_1()),
        u64::from(s.trip_total_2()),
        u64::from(s.trip_length_sum().to_bits()),
        u64::from(s.trip_length_count()),
        u64::from(s.sum_878_f32().to_bits()),
        u64::from(s.count_87c()),
        s.route_cost_sum().to_bits(),
        s.transit_switch_cost_sum().to_bits(),
    ];
    Digest {
        trips: (0..c.sources.len()).map(|i| c.trips(i)).collect(),
        traffic,
        switch_loads,
        edge_densities,
        used_capacities: c.used_capacities(),
        destination_flags: s.commute_bits_grid.borrow().clone(),
        destination_counts: (0..4).map(|k| PathFinderTrafficSim::destination_count(s, k)).collect(),
        trip_lengths: cells(&lengths.get_grid_data()),
        stats,
        mode_stats: (s.mode_stats_590.borrow().clone(), s.mode_stats_5a8.borrow().clone()),
        counters: (0..24).map(|i| s.trip_counter(i)).collect(),
        need_next_source: s.need_next_source(),
    }
}

/// How many trips of the digest are in `state`.
fn trips_in(d: &Digest, state: u8) -> usize {
    d.trips.iter().flatten().filter(|t| t.byte_37 == state).count()
}

/// Behaviour: the same city routed on the worker (Simulator B: gather in many slices, a chunk applied
/// over many calls) ends bit for bit as routed on the main thread in one call (Simulator A): every
/// trip with its routes, the traffic, the switch loads, the edge densities, the lots' used
/// capacities, the destination flags and counts, the trip length map and the statistics. Then the
/// same holds for a re-route pass (state 17) over half of the routed trips.
/// Why: the worker runs the trip engine over a copy of the network, and the main thread applies its
/// writes in the order the engine made them; while nothing changes in between, a live game must not
/// see a difference.
#[test]
fn a_city_routed_on_the_worker_ends_as_one_routed_on_the_main_thread() {
    let (full_a, reroute_a) = {
        let a = city();
        a.sim.force_trip_worker(Some(false));
        a.run(TripPhase::Full, 60_000.0);
        let full = digest(&a);
        a.mark_for_reroute();
        a.restart_sources();
        a.run(TripPhase::ReRoute, 60_000.0);
        assert!(a.sim.trip_worker.borrow().worker.is_none(), "the main thread routed alone");
        (full, digest(&a))
    };
    assert!(trips_in(&full_a, TRIP_ROUTED) > 20, "routed trips: {}", trips_in(&full_a, TRIP_ROUTED));
    assert!(trips_in(&full_a, TRIP_FAILED) > 20, "failed trips: {}", trips_in(&full_a, TRIP_FAILED));
    assert!(full_a.trips.iter().any(|t| t.len() > 2), "a trip was split");
    assert_ne!(full_a.destination_counts, [3, 3, 2, 0], "a lot filled up");
    assert_ne!(full_a.trips, reroute_a.trips, "the re-route pass changed trips");

    let b = city();
    b.sim.force_trip_worker(Some(true));
    let calls = b.run(TripPhase::Full, 0.0);
    assert!(calls > u32::from(SOURCES), "a spent timer gathers one source per call: {calls} calls");
    assert!(b.sim.trip_worker.borrow().worker.is_some(), "the worker stays for the next pass");
    assert_eq!(b.sim.trip_worker.borrow().stage, TripPassStage::Idle);
    assert_eq!(digest(&b), full_a);
    b.mark_for_reroute();
    b.restart_sources();
    b.run(TripPhase::ReRoute, 0.0);
    assert_eq!(digest(&b), reroute_a);
}

/// Behaviour: when the city changes under a running pass (the epoch moves, a lot is bulldozed, two
/// sources already sent get new trip lists), the pass ends without a panic: the changed sources keep
/// exactly what they have now, every other source is routed or failed, and no lot ends up using more
/// than its capacity.
/// Why: the worker's results were searched over the old city, so from the change on they are
/// reconciled with the live one, and a source whose trips changed is searched again next pass.
#[test]
fn a_city_changed_under_a_running_pass_keeps_its_changes() {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let started = c.run_until(TripPhase::Full, 0.0, |st| st.gather_b.sent >= 8);
    assert_eq!(started, None, "the pass is streaming sources");

    c.sim.bump_world_epoch();
    c.lots.0.borrow_mut().remove(1);
    let replaced = vec![trip(5, 1, 0, 0)];
    c.sources[0].trips.borrow_mut().clone_from(&replaced);
    c.sources[1].trips.borrow_mut().push(trip(3, 2, 1, 0));
    let grown = c.trips(1);
    assert_eq!(grown.len(), 3);

    c.run(TripPhase::Full, 0.0);
    assert!(!c.sim.trip_worker.borrow().failed, "the worker did not fail");
    assert_eq!(c.trips(0), [(*replaced[0]).clone()]);
    assert_eq!(c.trips(1), grown);
    for i in 2..c.sources.len() {
        let trips = c.trips(i);
        assert!(trips.iter().all(|t| t.byte_37 == TRIP_ROUTED || t.byte_37 == TRIP_FAILED), "source {i}: {trips:?}");
    }
    let lots = c.lots.0.borrow();
    for (lot, used) in lots.iter().zip(c.used_capacities()) {
        for (k, used) in (0u32..).zip(used) {
            assert!(used <= get_trip_capacity(&*lot.holder, k), "lot {:?} purpose {k}", lot.rect);
        }
    }
}

/// Behaviour: a save while a chunk is half applied finishes that chunk at once, without waiting for
/// the worker; the pass goes on afterwards and ends as usual.
/// Why: `write_to` calls `flush_trip_worker_apply` first, so every source is saved with all or none of
/// its results, and the main thread never blocks on the worker.
#[test]
fn a_save_finishes_the_chunk_being_applied_without_waiting_for_the_worker() {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let caught = c.run_until(TripPhase::Full, 0.0, |st| st.cursor.chunk.is_some());
    assert_eq!(caught, None, "a chunk is half applied");
    let routed =
        |c: &City| c.sources.iter().filter(|s| s.trips.borrow().iter().all(|t| t.byte_37 != TRIP_FULL)).count();
    let before = routed(&c);

    let start = Instant::now();
    c.sim.flush_trip_worker_apply();
    assert!(start.elapsed() < Duration::from_secs(1), "the flush does not wait for the worker");
    let st = c.sim.trip_worker.borrow();
    assert!(st.cursor.chunk.is_none(), "the chunk is applied");
    assert_ne!(st.stage, TripPassStage::Idle, "the pass goes on");
    drop(st);
    assert!(routed(&c) >= before.max(CHUNK_MAX_SOURCES), "the chunk's sources are whole: {} before", before);

    c.run(TripPhase::Full, 0.0);
    for i in 0..c.sources.len() {
        assert!(c.trips(i).iter().all(|t| t.byte_37 != TRIP_FULL), "source {i} was routed");
    }
}

/// Behaviour: a deterministic run never starts the worker, even when a test asks for it; the pass runs
/// on the main thread.
/// Why: deterministic runs must stay bit-exact with the original, call for call.
#[test]
fn deterministic_runs_never_start_the_worker() {
    let c = city();
    let _mode = deterministic_on_this_thread(true);
    c.sim.force_trip_worker(Some(true));
    assert!(!c.sim.trip_worker_enabled());
    c.run(TripPhase::Full, 60_000.0);
    let st = c.sim.trip_worker.borrow();
    assert!(st.worker.is_none());
    assert_eq!(st.stage, TripPassStage::Idle);
}

/// Behaviour: `AVENUE_TRAFFIC_WORKER=0` (spaces allowed) turns the worker off, any other value or none
/// leaves it on; a simulator switched off routes on the main thread. A worker that panics mid-pass is
/// reported and dropped: the pass goes on on the main thread, and later passes stay there.
/// Why: the worker is a live-only speed-up; a failure must never lose the city's trips or stop the
/// simulation.
#[test]
fn the_kill_switch_and_a_panicking_worker_fall_back_to_the_main_thread() {
    assert!(!traffic_worker_switch(Some("0")));
    assert!(!traffic_worker_switch(Some(" 0 ")));
    assert!(traffic_worker_switch(Some("1")));
    assert!(traffic_worker_switch(Some("")));
    assert!(traffic_worker_switch(None));

    let off = city();
    off.sim.force_trip_worker(Some(false));
    assert!(!off.sim.trip_worker_enabled());
    off.run(TripPhase::Full, 60_000.0);
    assert!(off.sim.trip_worker.borrow().worker.is_none());
    drop(off);

    let c = city();
    c.sim.force_trip_worker(Some(true));
    let streaming = c.run_until(TripPhase::Full, 0.0, |st| st.gather_b.sent >= 8);
    assert_eq!(streaming, None, "the pass is streaming sources");
    c.sim.trip_worker.borrow().worker.as_ref().expect("a worker").inject_panic();
    // The call that sees the failure hands itself to the main thread, which may or may not end the pass
    // within its spent timer.
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut done = false;
    while !c.sim.trip_worker.borrow().failed {
        assert!(!done && Instant::now() < deadline, "the main thread sees the failure");
        done = c.work(TripPhase::Full, 0.0);
        std::thread::sleep(Duration::from_micros(50));
    }
    {
        let st = c.sim.trip_worker.borrow();
        assert!(st.worker.is_none(), "the worker is joined");
        assert_eq!(st.stage, TripPassStage::Idle);
    }
    assert!(!c.sim.trip_worker_enabled(), "the session stays on the main thread");
    if !done {
        c.run(TripPhase::Full, 60_000.0);
    }
    // The sources the worker never sent back wait for the next pass, which routes them on the main thread.
    let last = c.sources.len() - 1;
    assert!(c.trips(last).iter().all(|t| t.byte_37 != TRIP_FULL), "the main thread went on to the last source");
    c.restart_sources();
    c.run(TripPhase::Full, 60_000.0);
    for i in 0..c.sources.len() {
        assert!(c.trips(i).iter().all(|t| t.byte_37 != TRIP_FULL), "source {i} was routed");
    }
    assert!(c.sim.trip_worker.borrow().worker.is_none());
}

/// Behaviour: a previous-connection policy taken while Gather A runs sends the gather back to its start: the batch
/// carries the new policy, the words rebuilt under it (not the ones copied before), the new revision and the new
/// epoch.
/// Why: words gathered under the old policy paired with the new one would route rail trips on a mix of both, and
/// the batch's chunks would be applied as exact.
#[test]
fn a_policy_change_mid_gather_discards_the_stale_mirror() {
    let c = city();
    let sim = &*c.sim;
    // Column 0 lies in the first chunk of cell keys, which the first slice copies.
    let cell = sim.cell_idx(0, 1).wrap::<usize>();
    sim.rail_prior_bits.borrow_mut().as_mut().expect("rail words")[cell][0] = [0x1234; 4];
    let mut cursor = gather::GatherACursor { phase: Some(TripPhase::Full), ..gather::GatherACursor::default() };
    let mut pending = gather::PendingBatch {
        epoch: sim.world_epoch(),
        prior_rev: sim.prior_policy_rev(),
        ..gather::PendingBatch::default()
    };
    assert!(gather::gather_a_slice(sim, &mut cursor, &mut pending, &mut || true).is_none(), "the cells are copied");
    let b0409 = framework::extension::rules::RuleSet {
        path_prior_check_travel_types: 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8,
        ..framework::extension::rules::RuleSet::default()
    };
    let _rules = crate::extension::test_support::rules(b0409);
    assert!(sim.refresh_prior_policy());
    let batch = loop {
        if let Some(batch) = gather::gather_a_slice(sim, &mut cursor, &mut pending, &mut || false) {
            break batch;
        }
    };
    assert_eq!(batch.mirror.tables.rules.prior, sim.prior_policy());
    let words = batch.mirror.rail_prior.as_ref().expect("rail words in the mirror")[cell][0];
    assert_eq!(words, [0xffff; 4], "the words copied under the old policy are gathered again");
    assert_eq!(pending.prior_rev, sim.prior_policy_rev());
    assert_eq!(batch.epoch, sim.world_epoch(), "the chunks apply exact only against the new network");
}
