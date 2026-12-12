//! The route seam of `traffic.routes@1` ([`route_seam`]) driven by a real provider: a native time-minimising router
//! behind `provider::testing::Harness`, so every exchange crosses the real frame encoder, the guest driver and its
//! graph cache, and every path crosses the host validator and the compressed-route encoder.
//!
//! The test city is 8 x 8 cells: a two-way road along row 2 for walkers, cars and freight trucks, lots beside it that
//! take commuters and freight, and sources beside the road. Each source holds one freight trip and one commute trip,
//! both waiting to be re-routed (state 17). Both are eligible for the provider: the freight leg is one way to a
//! place, the commute a round trip whose return leg is a request of its own. Older tests scope themselves to one-way
//! legs with [`one_way`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ::av_lib::limit_timer::LimitTimer;
use ::av_lib::property::PropertyHolder;
use av_testkit::api::{
    FakeLotInterface, FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface,
    FakeOrdinanceSimulatorInterface, FakeTrafficSource,
};
use av_testkit::{FakeCity, World};
use avenue_mod_api::provider::schema::{
    BeginRecord, ErrorCode, OpenRecord, ReadyRecord, RouteRequest, RouteResult, SealRecord,
};
use avenue_mod_api::provider::sdk::{EdgeId, FindPath, Found, NodeId, ProviderError, SingleTrip, TrafficWorld, Trip};
use avenue_mod_api::provider::testing::{Harness, HarnessError};
use avenue_mod_api::{CostDelta, RouteCostTransformEvent};
use framework::clock::{ThreadDeterministic, deterministic_on_this_thread};
use framework::object::Object;

use super::projection::costs::CostAnswer;
use super::projection::pages::Delta;
use super::projection::port::{PortFault, RoutePort};
use super::route_seam::encode::encode_compressed;
use super::route_seam::validate::{PathFault, PathNode, ValidPath, validate};
use super::route_seam::{SeamHandle, SeamLink, SeamMode, SeamStats, lock};
use super::snapshot::{NetworkMirror, SnapshotWorld};
use super::trip_engine::{TRIP_FAILED, TRIP_REROUTE, TRIP_ROUTED};
use super::*;
use crate::aura_simulator::tests_support::grid;
use crate::path_finder::PathFinderTrafficSim;

const SIDE: i32 = 8;
const ROAD: i32 = 2;
/// The freight truck travel type (freight travels as types 4 and 5; 4 is the road one).
const TRUCK: i32 = 4;
/// The lots: rectangle and trip capacity for purposes 0 to 3.
const LOTS: [((i32, i32, i32, i32), [u32; 4]); 3] =
    [((6, 3, 7, 3), [60, 0, 0, 400]), ((2, 3, 2, 3), [40, 0, 0, 400]), ((5, 1, 5, 1), [30, 0, 0, 0])];
/// Where the freight trips go: one cell of a lot that takes freight.
const FREIGHT_DESTS: [(i16, i16); 2] = [(6, 3), (2, 3)];
const SOURCE_CELLS: [(i32, i32); 6] = [(1, 3), (3, 3), (4, 3), (1, 1), (3, 1), (6, 1)];
const SOURCES: u8 = 24;

type TripList = Rc<RefCell<Vec<Rc<TripData>>>>;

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

struct Ordinances;
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn is_ordinance_on(&self, _id: u32) -> bool {
        false
    }
}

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

/// A trip waiting to be re-routed to the cell `dest`.
fn reroute(count: u32, purpose: u8, dest: (i16, i16)) -> Rc<TripData> {
    Rc::new(TripData {
        value_30: count,
        byte_34: purpose,
        byte_37: TRIP_REROUTE,
        short_38: dest.0,
        short_3a: dest.1,
        ..TripData::default()
    })
}

/// Source `i`: a freight trip (one way) and a commute (a round trip).
fn source(i: u8) -> Rc<Source> {
    let n = u32::from(i);
    let freight = reroute(1 + n % 4, 3, FREIGHT_DESTS[usize::from(i) % FREIGHT_DESTS.len()]);
    let commute = reroute(1 + n % 3, 0, (2, 3));
    Rc::new(Source {
        cell: SOURCE_CELLS[usize::from(i) % SOURCE_CELLS.len()],
        trips: Rc::new(RefCell::new(vec![freight, commute])),
    })
}

struct City {
    sim: Rc<TrafficSimulator>,
    lots: Rc<Lots>,
    sources: Vec<Rc<Source>>,
    _mode: ThreadDeterministic,
    _world: World,
}

fn city() -> City {
    let lots = Rc::new(Lots::default());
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
    for x in 0..SIDE {
        for network in [0, 1] {
            let info = sim.add_network_info(network, x, ROAD);
            let mut n = info.borrow_mut();
            (n.network_type, n.capacity_inverse, n.damage_penalty) = (0, 1.0, 1.0);
        }
        for from in 0..4 {
            for travel in [0, 1, TRUCK] {
                if x > 0 {
                    sim.full_set_path_node_connection(x, ROAD, from, 0, travel);
                }
                if x < last {
                    sim.full_set_path_node_connection(x, ROAD, from, 2, travel);
                }
            }
        }
    }
    *sim.traffic_grids.borrow_mut() = (0..6).map(|_| grid::<f32>(1, SIDE, 0.0)).collect();
    *sim.transit_switch_key_grid.borrow_mut() = Some(grid::<u32>(1, SIDE, 0));
    *sim.trip_length_map.borrow_mut() = Some(grid::<u8>(1, SIDE, 0));
    for edge in &sim.neighbor_edges {
        *edge.borrow_mut() = (0..SIDE)
            .map(|_| NeighborEdgeEntry { capacity_bits: 1.0f32.to_bits(), ..NeighborEdgeEntry::default() })
            .collect();
    }
    THREAD_STATE.with(|tls| {
        let mut speeds = tls.inverse_maximum_speed.borrow_mut();
        speeds[0][0] = 2.0;
        speeds[1][0] = 1.0;
        speeds[TRUCK.wrap::<usize>()][0] = 1.5;
        let mut affected = tls.travel_type_affected_by_traffic.borrow_mut();
        affected[1] = true;
        affected[TRUCK.wrap::<usize>()] = true;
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
    fn restart_sources(&self) {
        self.sim.traffic_source_iterator.borrow().as_ref().expect("an iterator").connection_index.set(0);
        self.sim.put_need_next_source(1);
        self.sim.put_path_search_state(0);
    }

    /// Puts every trip back to waiting for a re-route, keeping what the network and the lots got.
    fn mark_all_for_reroute(&self) {
        for s in &self.sources {
            for t in s.trips.borrow_mut().iter_mut() {
                Rc::make_mut(t).byte_37 = TRIP_REROUTE;
            }
        }
    }

    /// Runs a re-route pass to its end with work calls of `ms` each.
    fn reroute(&self, ms: f32) {
        self.restart_sources();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let timer = LimitTimer::start_ms(ms);
            if self.sim.work_on_re_route_trips(&timer) {
                return;
            }
            assert!(Instant::now() < deadline, "the re-route pass does not end");
            std::thread::sleep(Duration::from_micros(50));
        }
    }

    /// Starts a re-route pass from the first source and runs work calls of `ms` until the pass ends (true) or `stop`
    /// holds after a call (false).
    fn reroute_until(&self, ms: f32, stop: impl FnMut(&TripWorkerState) -> bool) -> bool {
        self.restart_sources();
        self.continue_until(ms, stop)
    }

    /// Runs re-route work calls of `ms` until the pass ends (true) or `stop` holds after a call (false).
    fn continue_until(&self, ms: f32, mut stop: impl FnMut(&TripWorkerState) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let timer = LimitTimer::start_ms(ms);
            if self.sim.work_on_re_route_trips(&timer) {
                return true;
            }
            if stop(&self.sim.trip_worker.borrow()) {
                return false;
            }
            assert!(Instant::now() < deadline, "the re-route pass does not end");
            std::thread::sleep(Duration::from_micros(50));
        }
    }

    fn trips(&self, source: usize) -> Vec<TripData> {
        self.sources[source].trips.borrow().iter().map(|t| (**t).clone()).collect()
    }

    fn all_trips(&self) -> Vec<Vec<TripData>> {
        (0..self.sources.len()).map(|i| self.trips(i)).collect()
    }

    fn used_capacities(&self) -> Vec<[i32; 4]> {
        let lots = self.lots.0.borrow();
        lots.iter().map(|l| std::array::from_fn(|k| get_trip_capacity(&*l.holder, 4 + k.wrap::<u32>()))).collect()
    }

    fn bind(&self, link: &SeamHandle) {
        self.sim.bind_route_seam(Some(Arc::clone(link)));
    }
}

/// Everything a trip pass writes, floats as bits.
#[derive(Debug, PartialEq)]
struct Digest {
    trips: Vec<Vec<TripData>>,
    traffic: Vec<Vec<u32>>,
    edge_densities: Vec<(u32, TrafficEdgeDensity)>,
    used_capacities: Vec<[i32; 4]>,
    destination_flags: Vec<Vec<u8>>,
    stats: Vec<u64>,
    counters: Vec<i32>,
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
    let mut edge_densities: Vec<(u32, TrafficEdgeDensity)> =
        s.edge_densities.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
    edge_densities.sort_unstable_by_key(|e| e.0);
    let stats = vec![
        u64::from(s.trip_length_sum().to_bits()),
        u64::from(s.trip_length_count()),
        u64::from(s.sum_878_f32().to_bits()),
        u64::from(s.count_87c()),
        s.route_cost_sum().to_bits(),
    ];
    Digest {
        trips: (0..c.sources.len()).map(|i| c.trips(i)).collect(),
        traffic,
        edge_densities,
        used_capacities: c.used_capacities(),
        destination_flags: s.commute_bits_grid.borrow().clone(),
        stats,
        counters: (0..24).map(|i| s.trip_counter(i)).collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// The providers.
// ---------------------------------------------------------------------------------------------

/// A time-minimising router: Dijkstra over (last edge) states with the published step costs, ties broken by edge
/// id. It never starts or arrives on a corner cell of a request rectangle (diagonal to the lot), unless `corners`
/// makes it take the whole goal rectangle as it is, judged by the router itself rather than by the SDK's `is_goal`
/// (which leaves the corners out), so it arrives diagonally to a lot. `corrupt` answers that request number (1-based) with its first
/// edge twice, a discontinuous path, and `corrupt_start` (`corrupt_goal`) does so for every request whose start (goal)
/// rectangle is `(x1, z1, x2, z2)`; `delegate` answers every trip with `Delegate`.
#[derive(Clone, Copy, Default)]
struct TimeRouter {
    corrupt: Option<u64>,
    corrupt_start: Option<(i16, i16, i16, i16)>,
    corrupt_goal: Option<(i16, i16, i16, i16)>,
    delegate: bool,
    corners: bool,
    answered: u64,
}

/// The cell shift of the test city's projection keys (the game's key layout: x above an 8-bit z).
const SHIFT: u32 = 8;

/// The cell of `node`.
fn cell(node: NodeId) -> (i16, i16) {
    ((node.0 >> SHIFT) as i16, (node.0 & ((1 << SHIFT) - 1)) as i16)
}

/// Whether `node` is one of the four corner cells of `rect`: a cell diagonal to the lot the rectangle grows.
fn corner(rect: &avenue_mod_api::provider::schema::RouteRect, node: NodeId) -> bool {
    let (x, z) = cell(node);
    (x == rect.x1 || x == rect.x2) && (z == rect.z1 || z == rect.z2)
}

/// Whether `node` lies in `rect`, corners included.
fn inside(rect: &avenue_mod_api::provider::schema::RouteRect, node: NodeId) -> bool {
    let (x, z) = cell(node);
    (rect.x1..=rect.x2).contains(&x) && (rect.z1..=rect.z2).contains(&z)
}

impl FindPath for TimeRouter {
    fn find_path(
        &mut self,
        world: &dyn TrafficWorld,
        trip: &Trip,
        path: &mut Vec<EdgeId>,
    ) -> Result<Found, ProviderError> {
        self.answered += 1;
        if self.delegate {
            return Ok(Found::Delegate);
        }
        let mut best: std::collections::BTreeMap<u32, (u64, Option<u32>)> = std::collections::BTreeMap::new();
        let mut open: std::collections::BTreeSet<(u64, u32)> = std::collections::BTreeSet::new();
        for &start in world.starts(trip).iter().filter(|&&n| self.corners || !corner(&trip.start, n)) {
            for e in world.outgoing(start) {
                if e.allowed && trip.start_modes >> e.mode & 1 != 0 && trip.allowed_modes >> e.mode & 1 != 0 {
                    let cost = u64::from(e.cost_ms);
                    if best.get(&e.id.0).is_none_or(|b| cost < b.0) {
                        best.insert(e.id.0, (cost, None));
                        open.insert((cost, e.id.0));
                    }
                }
            }
        }
        let mut goal = None;
        while let Some((cost, id)) = open.pop_first() {
            if best[&id].0 != cost {
                continue;
            }
            let to = edge_target(world, id);
            if let Some(to) = to
                && (if self.corners {
                    inside(&trip.goal, to)
                } else {
                    world.is_goal(trip, to) && !corner(&trip.goal, to)
                })
            {
                goal = Some(id);
                break;
            }
            let Some(to) = to else { continue };
            for e in world.outgoing(to) {
                if !e.allowed || trip.allowed_modes >> e.mode & 1 == 0 || !world.may_follow(EdgeId(id), e.id) {
                    continue;
                }
                let next = cost + u64::from(e.cost_ms);
                if best.get(&e.id.0).is_none_or(|b| next < b.0) {
                    best.insert(e.id.0, (next, Some(id)));
                    open.insert((next, e.id.0));
                }
            }
        }
        let Some(mut at) = goal else { return Ok(Found::Unreachable) };
        let mut edges = vec![at];
        while let Some(prev) = best[&at].1 {
            edges.push(prev);
            at = prev;
        }
        edges.reverse();
        let start = (trip.start.x1, trip.start.z1, trip.start.x2, trip.start.z2);
        let goal = (trip.goal.x1, trip.goal.z1, trip.goal.x2, trip.goal.z2);
        if self.corrupt == Some(self.answered) || self.corrupt_start == Some(start) || self.corrupt_goal == Some(goal) {
            // The first edge twice: the second does not start where the first arrives.
            edges = vec![edges[0], edges[0]];
        }
        path.extend(edges.into_iter().map(EdgeId));
        Ok(Found::Path)
    }
}

/// Where edge `id` arrives, found among the outgoing edges of its cell.
fn edge_target(world: &dyn TrafficWorld, id: u32) -> Option<NodeId> {
    let key = id / avenue_mod_api::provider::graph::EDGES_PER_CELL;
    world.outgoing(NodeId(key)).iter().find(|e| e.id.0 == id).map(|e| e.to)
}

/// Counters of one harness-backed port, shared with the test.
#[derive(Default)]
struct PortCounters {
    instantiations: AtomicU64,
    opens: AtomicU64,
    publishes: AtomicU64,
    pages: AtomicU64,
    topology_pages: AtomicU64,
    solves: AtomicU64,
    /// The requests of every `Solve`, in order.
    solved: std::sync::Mutex<Vec<Vec<RouteRequest>>>,
}

enum Call {
    Open(OpenRecord),
    Publish(Delta),
    Solve((u64, u64), Vec<RouteRequest>),
}

enum Answer {
    Ready(Result<ReadyRecord, PortFault>),
    Published(Result<(), PortFault>),
    Solved(Result<Vec<RouteResult>, PortFault>),
}

/// A [`RoutePort`] over a `Harness` living on its own thread (the harness is not `Send`; the provider instance of
/// the real port is), so the worker can own the port like the real one.
struct HarnessPort {
    calls: Sender<Call>,
    answers: Receiver<Answer>,
    counters: Arc<PortCounters>,
}

impl HarnessPort {
    fn new(router: TimeRouter, counters: &Arc<PortCounters>) -> HarnessPort {
        let (calls, call_rx) = channel::<Call>();
        let (answer_tx, answers) = channel::<Answer>();
        let shared = Arc::clone(counters);
        std::thread::spawn(move || {
            shared.instantiations.fetch_add(1, Ordering::Relaxed);
            let mut harness = Harness::new(Box::new(SingleTrip(router)));
            let refused = |e: HarnessError| match e {
                HarnessError::Guest(record) => {
                    PortFault::Refused(ErrorCode::from_raw(record.code).unwrap_or(ErrorCode::ProviderError))
                }
                HarnessError::Empty | HarnessError::Malformed(_) => PortFault::Refused(ErrorCode::BadEnvelope),
            };
            while let Ok(call) = call_rx.recv() {
                let answer = match call {
                    Call::Open(open) => Answer::Ready(harness.open(&open).map_err(refused)),
                    Call::Publish(delta) => {
                        let begin = BeginRecord {
                            base_graph: delta.base.0,
                            base_inputs: delta.base.1,
                            target_graph: delta.target.0,
                            target_inputs: delta.target.1,
                            pages: u32::try_from(delta.pages.len()).expect("pages fit"),
                            baseline: delta.baseline,
                        };
                        let seal = SealRecord { graph: delta.target.0, inputs: delta.target.1, digest: delta.digest };
                        Answer::Published(harness.publish(&begin, &delta.pages, &seal).map_err(refused).and_then(
                            |digest| {
                                if digest == delta.digest {
                                    Ok(())
                                } else {
                                    Err(PortFault::Refused(ErrorCode::DigestMismatch))
                                }
                            },
                        ))
                    }
                    Call::Solve(revision, requests) => {
                        Answer::Solved(harness.solve(revision, &requests).map_err(refused))
                    }
                };
                if answer_tx.send(answer).is_err() {
                    return;
                }
            }
        });
        HarnessPort { calls, answers, counters: Arc::clone(counters) }
    }

    fn call(&self, call: Call) -> Answer {
        self.calls.send(call).expect("the harness thread runs");
        self.answers.recv().expect("the harness thread answers")
    }
}

impl RoutePort for HarnessPort {
    fn open(&mut self, open: &OpenRecord) -> Result<ReadyRecord, PortFault> {
        self.counters.opens.fetch_add(1, Ordering::Relaxed);
        match self.call(Call::Open(open.clone())) {
            Answer::Ready(r) => r,
            _ => unreachable!("open answers ready"),
        }
    }
    fn publish(&mut self, delta: &Delta) -> Result<(), PortFault> {
        self.counters.publishes.fetch_add(1, Ordering::Relaxed);
        self.counters.pages.fetch_add(delta.pages.len() as u64, Ordering::Relaxed);
        let topology = delta.pages.iter().filter(|p| p.kind != avenue_mod_api::provider::schema::PageKind::Dynamic);
        self.counters.topology_pages.fetch_add(topology.count() as u64, Ordering::Relaxed);
        match self.call(Call::Publish(delta.clone())) {
            Answer::Published(r) => r,
            _ => unreachable!("publish answers published"),
        }
    }
    fn solve(
        &mut self,
        revision: (u64, u64),
        requests: &[RouteRequest],
        out: &mut Vec<RouteResult>,
    ) -> Result<(), PortFault> {
        self.counters.solves.fetch_add(1, Ordering::Relaxed);
        self.counters.solved.lock().expect("the counters").push(requests.to_vec());
        match self.call(Call::Solve(revision, requests.to_vec())) {
            Answer::Solved(r) => {
                out.extend(r?);
                Ok(())
            }
            _ => unreachable!("solve answers results"),
        }
    }
    fn cancel(&mut self, _sequence: u64) {}
    fn close(&mut self) {}
}

fn link(mode: SeamMode, router: TimeRouter) -> (SeamHandle, Arc<PortCounters>) {
    let counters = Arc::new(PortCounters::default());
    let port = HarnessPort::new(router, &counters);
    (SeamLink::new(mode, Box::new(port), 1).into_handle(), counters)
}

fn stats(link: &SeamHandle) -> SeamStats {
    lock(link).stats()
}

/// A city routed natively on the worker: the reference every other run is compared with.
fn native_reroute() -> Digest {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    c.reroute(0.0);
    digest(&c)
}

/// The freight trips of a digest (the first trip of each source).
fn freight(d: &Digest) -> Vec<&TripData> {
    d.trips.iter().map(|t| &t[0]).collect()
}

/// How many commutes of a digest were searched (the others lost their destination's capacity first and went back
/// to waiting).
fn searched_commutes(d: &Digest) -> u64 {
    d.trips.iter().filter(|t| t[1].byte_37 == TRIP_ROUTED || t[1].byte_37 == TRIP_FAILED).count() as u64
}

// ---------------------------------------------------------------------------------------------
// Validation and encoding.
// ---------------------------------------------------------------------------------------------

/// A world over the city's gathered mirror, for the validator and encoder tests.
fn gathered_world(c: &City) -> SnapshotWorld {
    let mut cursor = gather::GatherACursor { phase: Some(TripPhase::ReRoute), ..Default::default() };
    let mut pending = gather::PendingBatch::default();
    loop {
        if let Some(batch) = gather::gather_a_slice(&c.sim, &mut cursor, &mut pending, &mut || false) {
            return SnapshotWorld::new(batch);
        }
    }
}

/// The edges of a native compressed route of the test city (adjacent steps only), as projection schema 1 names
/// them: each step leaves its cell by its direction, travelling as the type of the cell it leaves.
fn edges_of(route: &[u8], shift: u32) -> Vec<u32> {
    let (mut ty, mut x, mut z) = (route[0], i32::from(route[1]), i32::from(route[2]));
    let mut nodes = vec![(x, z, ty)];
    let mut i = 3;
    while i < route.len() {
        let head = route[i];
        assert_eq!(head & 0xc0, 0x40, "the test city's routes are direction runs");
        ty = head & 0x3f;
        let run = route[i + 1];
        for step in 0..run {
            let dir = route[i + 2 + usize::from(step >> 2)] >> ((step & 3) * 2) & 3;
            x += crate::path_finder::K_DX[usize::from(dir)];
            z += crate::path_finder::K_DZ[usize::from(dir)];
            nodes.push((x, z, ty));
        }
        i += 2 + usize::from(run >> 2) + usize::from(run & 3 != 0);
    }
    nodes
        .windows(2)
        .map(|w| {
            let ((x0, z0, t0), (x1, z1, _)) = (w[0], w[1]);
            let side = (0..4)
                .find(|&d| x0 + crate::path_finder::K_DX[d] == x1 && z0 + crate::path_finder::K_DZ[d] == z1)
                .unwrap();
            let key = (x0.cast_unsigned() << shift) | z0.cast_unsigned();
            key * 40 + u32::from(t0) * 4 + side as u32
        })
        .collect()
}

fn request(start: (i16, i16, i16, i16), goal: (i16, i16, i16, i16), types: u16) -> RouteRequest {
    use avenue_mod_api::provider::schema::RouteRect;
    RouteRequest {
        id: 1,
        leg: 0,
        start: RouteRect { x1: start.0, z1: start.1, x2: start.2, z2: start.3 },
        goal: RouteRect { x1: goal.0, z1: goal.1, x2: goal.2, z2: goal.3 },
        start_types: types,
        allowed_types: types,
        max_edges: 16_384,
        travellers: 1,
        purpose: 3,
    }
}

/// Behaviour: every route the native search found in the test city, taken apart into projection edges, validated
/// and encoded again, gives back the very same bytes and travel types.
/// Why: an authoritative path enters the game as a compressed route; it must be the format the game writes itself.
#[test]
fn native_routes_re_encode_byte_for_byte() {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    c.reroute(0.0);
    let world = gathered_world(&c);
    let shift = world.mirror.cell_shift;
    let mut checked = 0;
    for s in 0..c.sources.len() {
        for t in c.trips(s).iter().filter(|t| t.byte_37 == TRIP_ROUTED && !t.vec_0.is_empty()) {
            let edges = edges_of(&t.vec_0, shift);
            if edges.is_empty() {
                continue;
            }
            let req = request((0, 0, 7, 7), (0, 0, 7, 7), 0x1ff);
            let path = validate(&world.mirror, &req, &edges).expect("a native route is a valid path");
            let (mut bytes, mut types) = (Vec::new(), 0u32);
            encode_compressed(&path, &world.mirror, &mut bytes, &mut types);
            assert_eq!(bytes, t.vec_0, "source {s}");
            assert_eq!(types & t.version_2_extra, types, "source {s}: the route's types are the trip's");
            checked += 1;
        }
    }
    assert!(checked > 10, "routes checked: {checked}");
}

/// Behaviour: the validator refuses each broken path with its own fault, before anything is written.
/// Why: a provider path is untrusted input; only a continuous, legal, in-scope path may become a route.
#[test]
fn the_validator_names_each_broken_rule() {
    let c = city();
    let mut world = gathered_world(&c);
    let shift = world.mirror.cell_shift;
    let key = |x: u32, z: u32| (x << shift) | z;
    // At (2, 2) a truck that came from the west may not turn back west.
    world.mirror.cells[key(2, ROAD.cast_unsigned()) as usize].connection_masks[TRUCK.wrap::<usize>()] &= !1;
    let m: &NetworkMirror = &world.mirror;
    let step = |x: u32, side: u32, travel: u32| key(x, ROAD.cast_unsigned()) * 40 + travel * 4 + side;
    let truck = 1u16 << TRUCK;
    let ok = request((1, 1, 1, 3), (4, 1, 4, 3), truck);
    let east = |x| step(x, 2, TRUCK.cast_unsigned());
    let good = [east(1), east(2), east(3)];
    let path = validate(m, &ok, &good).expect("a straight road path");
    assert_eq!(path.arrival(), (4, ROAD));
    assert_eq!(path.nodes[0], PathNode { x: 1, z: ROAD, travel: 4 });
    assert_eq!(validate(m, &ok, &[]), Err(PathFault::Empty));
    assert_eq!(validate(m, &RouteRequest { max_edges: 2, ..ok.clone() }, &good), Err(PathFault::TooLong(3)));
    assert_eq!(validate(m, &ok, &[key(1, 5) * 40 + 16]), Err(PathFault::UnknownEdge(key(1, 5) * 40 + 16)));
    assert_eq!(validate(m, &ok, &[east(1), east(3)]), Err(PathFault::Discontinuous { at: 1 }));
    assert_eq!(validate(m, &ok, &[east(1), step(2, 0, 4)]), Err(PathFault::IllegalTurn { at: 1 }));
    assert_eq!(validate(m, &ok, &[east(1), step(2, 2, 1)]), Err(PathFault::IllegalTransfer { at: 1 }));
    let car_only = RouteRequest { allowed_types: 1 << 1, start_types: truck, ..ok.clone() };
    assert_eq!(validate(m, &car_only, &good), Err(PathFault::ModeNotAllowed { at: 0 }));
    assert_eq!(validate(m, &request((5, 1, 5, 3), (4, 1, 4, 3), truck), &good), Err(PathFault::StartOutside));
    assert_eq!(validate(m, &request((1, 1, 1, 3), (6, 1, 6, 3), truck), &good), Err(PathFault::GoalOutside));
    let _: &ValidPath = &path;
}

/// Behaviour: a path may start and arrive on any cell of its request rectangles but their four corners: a path that
/// leaves from a corner of the start rectangle or arrives on a corner of the goal rectangle (a cell diagonal to the
/// lot) is refused, while the same road arriving on a cell beside the lot is accepted.
/// Why: the game's own search seeds only the cells sharing a side with the start lot and arrives only on a cell sharing
/// a side with the end lot (`PathFinderState::create_start_nodes`, `at_goal`); a provider may not commit an arrival
/// the game could never produce (SCHEMA.md decision (seam)).
#[test]
fn a_diagonal_departure_or_arrival_is_refused() {
    let c = city();
    let world = gathered_world(&c);
    let m: &NetworkMirror = &world.mirror;
    assert_eq!(m.cell_shift, SHIFT);
    let east = |x: u32| ((x << SHIFT) | ROAD.cast_unsigned()) * 40 + TRUCK.cast_unsigned() * 4 + 2;
    let truck = 1u16 << TRUCK;
    // The lot (2, 3) grown by one, to the lot (5, 3) grown by one; the road runs along row 2.
    let ask = request((1, 2, 3, 4), (4, 2, 6, 4), truck);
    let path = validate(m, &ask, &[east(2), east(3), east(4)]).expect("beside both lots");
    assert_eq!((path.nodes[0].x, path.nodes[0].z, path.arrival()), (2, ROAD, (5, ROAD)));
    assert_eq!(validate(m, &ask, &[east(1), east(2), east(3), east(4)]), Err(PathFault::DiagonalStart));
    assert_eq!(validate(m, &ask, &[east(3), east(4)]), Err(PathFault::DiagonalStart));
    assert_eq!(validate(m, &ask, &[east(2), east(3)]), Err(PathFault::DiagonalArrival));
    assert_eq!(validate(m, &ask, &[east(2), east(3), east(4), east(5)]), Err(PathFault::DiagonalArrival));
    // A lot on the map edge: its rectangle reaches one cell past the map, so the edge cell beside it is no corner.
    let edge = request((1, 2, 3, 4), (5, 2, 8, 4), truck);
    assert_eq!(validate(m, &edge, &[east(2), east(3), east(4), east(5), east(6)]).map(|p| p.arrival()), Ok((7, ROAD)));
}

/// Behaviour: every request's rectangles are its lots grown by one cell on each side, even past the map edge, so
/// their corner cells are exactly the cells diagonal to the lots.
/// Why: the corner rule must be computable from the request alone, by the host's validator and by a guest; clamping
/// a rectangle to the map would turn a legal edge cell into a corner.
#[test]
fn request_rectangles_are_the_lots_grown_by_one_cell() {
    let (c, link, counters) = bound(TimeRouter::default());
    one_way(&link);
    c.reroute(0.0);
    let solved = counters.solved.lock().expect("the counters").concat();
    assert_eq!(solved.len(), usize::from(SOURCES));
    let grown = |(x1, z1, x2, z2): (i32, i32, i32, i32)| {
        let r = (x1 - 1, z1 - 1, x2 + 1, z2 + 1);
        (r.0 as i16, r.1 as i16, r.2 as i16, r.3 as i16)
    };
    let rect = |r: &avenue_mod_api::provider::schema::RouteRect| (r.x1, r.z1, r.x2, r.z2);
    for (i, request) in solved.iter().enumerate() {
        let (sx, sz) = SOURCE_CELLS[i % SOURCE_CELLS.len()];
        let (dx, dz) = FREIGHT_DESTS[i % FREIGHT_DESTS.len()];
        let lot = LOTS.iter().map(|l| l.0).find(|l| (l.0..=l.2).contains(&i32::from(dx)) && l.1 == i32::from(dz));
        assert_eq!(rect(&request.start), grown((sx, sz, sx, sz)), "source {i}");
        assert_eq!(rect(&request.goal), grown(lot.expect("a freight lot")), "source {i}");
    }
}

/// Behaviour: a provider that takes the request rectangles whole, corners included, arrives diagonally to a lot: the
/// validator refuses that path, the link pauses naming the request and the fault, and the faulting source keeps its
/// trips exactly.
/// Why: a diagonal arrival is refused before effects, like any other illegal path (contract section 5, item 4).
#[test]
fn a_corner_arrival_discards_the_source_and_pauses() {
    let before = city().all_trips();
    let (c, link, _) = bound(TimeRouter { corners: true, ..TimeRouter::default() });
    c.reroute(0.0);
    let why = lock(&link).paused().map(str::to_string).expect("the link is paused");
    assert!(why.contains("Diagonal"), "{why}");
    let request: usize = why
        .strip_prefix("request ")
        .and_then(|rest| rest.split(':').next())
        .and_then(|n| n.parse().ok())
        .expect("the diagnostic names the request");
    // Request n is the freight leg of source n - 1.
    assert_eq!(c.trips(request - 1), before[request - 1], "the faulting source is untouched");
    assert_eq!(stats(&link).invalid, 1);
}

// ---------------------------------------------------------------------------------------------
// Shadow and authoritative passes.
// ---------------------------------------------------------------------------------------------

/// Behaviour: a shadow provider sees every eligible leg (only the freight ones), its answers are validated and
/// compared, and the city ends bit for bit as the native run.
/// Why: shadow mode measures a provider without effects (contract section 5, "Shadow").
#[test]
fn a_shadow_run_writes_nothing() {
    let reference = native_reroute();
    assert!(freight(&reference).iter().filter(|t| t.byte_37 == TRIP_ROUTED).count() > 10);

    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, counters) = link(SeamMode::Shadow, TimeRouter::default());
    one_way(&link);
    c.bind(&link);
    c.reroute(0.0);
    assert_eq!(digest(&c), reference);
    let s = stats(&link);
    assert_eq!(s.asked, u64::from(SOURCES), "one question per freight leg: {s:?}");
    assert_eq!(s.asked, s.agreed + s.differed + s.invalid, "{s:?}");
    assert_eq!(s.native_searches, searched_commutes(&reference), "the ineligible legs: {s:?}");
    assert_eq!(s.invalid, 0, "{s:?}");
    // Starting and arriving only beside the lots, as the game's search does, the router finds the game's own routes.
    assert_eq!((s.agreed, s.differed), (u64::from(SOURCES), 0), "{s:?}");
    assert_eq!(counters.opens.load(Ordering::Relaxed), 1);
    assert_eq!(counters.solves.load(Ordering::Relaxed), u64::from(SOURCES));

    // A router that also uses the corner cells answers diagonal paths: refused and counted, and still nothing written.
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (wide, _) = self::link(SeamMode::Shadow, TimeRouter { corners: true, ..TimeRouter::default() });
    one_way(&wide);
    c.bind(&wide);
    c.reroute(0.0);
    assert_eq!(digest(&c), reference);
    let s = stats(&wide);
    assert!(s.invalid > 0 && lock(&wide).paused().is_none(), "{s:?}");
}

/// Behaviour: an authoritative provider routes the freight legs: each routed freight trip carries the provider's
/// path as a compressed route, every commute is searched natively, nothing is delegated, and runs with different
/// apply timing give the same city.
/// Why: the provider replaces the search for eligible legs only, and its answers commit exactly once.
#[test]
fn one_way_trips_are_routed_by_the_provider() {
    let reference = native_reroute();
    let run = |ms: f32| {
        let c = city();
        c.sim.force_trip_worker(Some(true));
        let (link, counters) = link(SeamMode::Authoritative, TimeRouter::default());
        one_way(&link);
        c.bind(&link);
        c.reroute(ms);
        (digest(&c), stats(&link), counters)
    };
    let (slow, s, counters) = run(0.0);
    assert_eq!(s.requests, u64::from(SOURCES), "{s:?}");
    assert_eq!(s.native_searches, searched_commutes(&slow), "the commutes only: {s:?}");
    assert_eq!((s.delegated, s.invalid, s.stale), (0, 0, 0), "{s:?}");
    assert_eq!(counters.solves.load(Ordering::Relaxed), u64::from(SOURCES));
    let routed = freight(&slow).iter().filter(|t| t.byte_37 == TRIP_ROUTED).count();
    assert!(routed > 10, "routed freight trips: {routed}");
    // The commutes went through the native search, untouched by the provider.
    let commutes = |d: &Digest| d.trips.iter().map(|t| t[1].clone()).collect::<Vec<_>>();
    assert_eq!(freight(&slow).len(), freight(&reference).len());
    assert!(freight(&slow).iter().all(|t| t.byte_37 == TRIP_ROUTED || t.byte_37 == TRIP_FAILED));
    let (fast, _, _) = run(60_000.0);
    assert_eq!(fast, slow, "apply timing never changes provider results");
    assert_eq!(commutes(&fast), commutes(&slow));
}

/// Behaviour: a provider that delegates every leg gives the native city exactly; each eligible leg is searched
/// natively once.
/// Why: an explicit `Delegate` is the only way back to the game's search (contract section 5, item 2).
#[test]
fn an_explicit_delegate_runs_the_original_search_once() {
    let reference = native_reroute();
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, _) = link(SeamMode::Authoritative, TimeRouter { delegate: true, ..TimeRouter::default() });
    one_way(&link);
    c.bind(&link);
    c.reroute(0.0);
    assert_eq!(digest(&c), reference);
    let s = stats(&link);
    assert_eq!(s.delegated, u64::from(SOURCES), "{s:?}");
    assert_eq!(s.native_searches, u64::from(SOURCES) + searched_commutes(&reference), "each leg once: {s:?}");
}

/// Behaviour: when the provider answers a discontinuous path for request 10, the source being searched keeps its
/// trips exactly, the sources applied before it keep their results, the link pauses with a diagnostic naming the
/// request and the fault, and the next pass sends nothing and searches no eligible leg natively.
/// Why: the commit point (contract section 5): a fault discards the unfinished source and pauses required work;
/// there is no silent fallback to the game's search.
#[test]
fn an_invalid_path_discards_the_source_and_pauses() {
    let before: Vec<Vec<TripData>> = {
        let c = city();
        (0..c.sources.len()).map(|i| c.trips(i)).collect()
    };
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, counters) = link(SeamMode::Authoritative, TimeRouter { corrupt: Some(10), ..TimeRouter::default() });
    one_way(&link);
    c.bind(&link);
    c.reroute(0.0);
    let after = digest(&c);
    // Request n is the freight leg of source n - 1.
    assert_eq!(after.trips[9], before[9], "the faulting source is untouched");
    assert!(after.trips[..9].iter().all(|t| t[0].byte_37 != TRIP_REROUTE), "earlier sources are applied");
    let why = lock(&link).paused().map(str::to_string).expect("the link is paused");
    assert!(why.contains("request 10") && why.contains("Discontinuous"), "{why}");
    let s = stats(&link);
    assert_eq!(s.invalid, 1, "{s:?}");

    let solves = counters.solves.load(Ordering::Relaxed);
    let native = s.native_searches;
    c.mark_all_for_reroute();
    for _ in 0..3 {
        c.reroute(0.0);
    }
    let s = stats(&link);
    assert_eq!(counters.solves.load(Ordering::Relaxed), solves, "a paused link makes no call");
    assert!(s.paused_legs > 0, "{s:?}");
    // Only commutes of sources before a paused freight leg were searched natively.
    assert!(s.native_searches - native <= 3 * u64::from(SOURCES), "{s:?}");
    assert_eq!(s.delegated, 0);
    assert!(digest(&c).trips.iter().all(|t| t[0].byte_37 == TRIP_REROUTE), "freight waits while paused");
}

/// Behaviour: the provider is opened once across passes, phase switches and worker restarts; an unchanged network
/// publishes no topology after the baseline.
/// Why: the instance lives in the simulator's worker state, not in the thread (a4 finding 3), and an unchanged
/// city is never sent again (contract section 4).
#[test]
fn the_provider_session_survives_worker_restarts() {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, counters) = link(SeamMode::Authoritative, TimeRouter::default());
    c.bind(&link);
    c.reroute(0.0);
    let topology = counters.topology_pages.load(Ordering::Relaxed);
    assert!(topology > 0, "the baseline");
    for _ in 0..2 {
        c.sim.stop_trip_worker();
        c.mark_all_for_reroute();
        c.reroute(0.0);
    }
    let timer = LimitTimer::start_ms(60_000.0);
    c.restart_sources();
    while !c.sim.work_on_full_trips(&timer) {}
    c.mark_all_for_reroute();
    c.reroute(0.0);
    assert_eq!(counters.instantiations.load(Ordering::Relaxed), 1);
    assert_eq!(counters.opens.load(Ordering::Relaxed), 1);
    assert_eq!(counters.topology_pages.load(Ordering::Relaxed), topology, "no topology sent again");
    assert!(lock(&link).paused().is_none());
}

/// Behaviour: with no provider bound, a pass carries no route link, the journal stays detached and the projection
/// scans nothing.
/// Why: vanilla stays bit-exact: the seam costs nothing when the slot is unclaimed.
#[test]
fn unclaimed_slot_takes_the_old_path() {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    c.reroute(0.0);
    assert!(c.sim.route_seam().is_none());
    assert!(!c.sim.projection_journal.borrow().attached());
    let world = gathered_world(&c);
    assert!(world.mirror.route.is_none());
}

/// Behaviour: with a provider bound, applying a pass's chunks journals the tiles whose traffic changed, so the next
/// pass republishes their congestion; with none bound nothing is journaled.
/// Why: congestion is pinned per pass, and a provider must see the congestion the previous pass left.
#[test]
fn applied_traffic_is_journaled_for_the_next_publication() {
    use super::projection::journal::{Mark, Marks};
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, _) = link(SeamMode::Authoritative, TimeRouter::default());
    c.bind(&link);
    c.reroute(0.0);
    let Marks::Some(marks) = c.sim.drain_projection_marks() else { panic!("the journal overflowed") };
    assert!(marks.contains(&Mark::Traffic(vec![0])), "{marks:?}");

    let vanilla = city();
    vanilla.sim.force_trip_worker(Some(true));
    vanilla.reroute(0.0);
    assert_eq!(vanilla.sim.drain_projection_marks(), Marks::default());
}

// ---------------------------------------------------------------------------------------------
// The inline runner, the commit point and the failure rows.
// ---------------------------------------------------------------------------------------------

/// A city with an authoritative provider over `router` bound, the worker asked for (a deterministic run never starts
/// it).
fn bound(router: TimeRouter) -> (City, SeamHandle, Arc<PortCounters>) {
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (link, counters) = link(SeamMode::Authoritative, router);
    c.bind(&link);
    (c, link, counters)
}

/// The e2e generator's draws so far (a deterministic run's `rand()`).
fn draws() -> u64 {
    framework::libc_rand::e2e_trace_state().1
}

/// Behaviour: in a deterministic run with a provider bound, the re-route pass runs inline on the simulation thread:
/// no worker starts, every freight leg goes to the provider, and the city ends bit for bit as the live worker run
/// with the same provider, whatever the work call budget.
/// Why: a deterministic run must not route a claimed slot's trips with the game's own search (a4 finding 5); the
/// inline runner runs the worker's engine, so both modes commit the same results in the same order.
#[test]
fn deterministic_runs_route_inline_as_the_worker_does() {
    let (worker, worker_stats) = {
        let (c, link, _) = bound(TimeRouter::default());
        one_way(&link);
        c.reroute(0.0);
        (digest(&c), stats(&link))
    };
    let inline = |ms: f32| {
        let (c, link, counters) = bound(TimeRouter::default());
        one_way(&link);
        let _det = deterministic_on_this_thread(true);
        assert!(!c.sim.trip_worker_enabled());
        c.reroute(ms);
        {
            let st = c.sim.trip_worker.borrow();
            assert!(st.worker.is_none(), "no worker in a deterministic run");
            assert!(st.inline_passes >= 1, "the pass ran inline");
            assert_eq!(st.stage, TripPassStage::Idle);
        }
        assert_eq!(counters.opens.load(Ordering::Relaxed), 1);
        (digest(&c), stats(&link))
    };
    let (whole, s) = inline(60_000.0);
    assert_eq!(whole, worker, "inline and worker commit the same city");
    assert_eq!(s.requests, u64::from(SOURCES), "{s:?}");
    assert_eq!((s.delegated, s.invalid, s.stale), (0, 0, 0), "{s:?}");
    assert_eq!(s.native_searches, worker_stats.native_searches, "the commutes only: {s:?}");
    let (sliced, _) = inline(0.0);
    assert_eq!(whole, sliced, "the work call budget never changes provider results");
}

/// Behaviour: with no provider bound, a deterministic re-route pass is the in-thread pass over the live city, as
/// before the seam existed: no inline pass, no gather, no worker, a detached journal, the same city as the trip
/// engine run directly over the live world, and the same number of `rand()` draws.
/// Why: vanilla deterministic runs stay bit-exact; the inline runner exists only for a claimed slot.
#[test]
fn vanilla_deterministic_runs_keep_the_in_thread_pass() {
    let (reference, reference_draws) = {
        let c = city();
        let _det = deterministic_on_this_thread(true);
        c.restart_sources();
        let before = draws();
        let timer = LimitTimer::start_ms(60_000.0);
        loop {
            let mut clock = LiveTripClock::new(&TIMER_HISTORY_REROUTE_TRIPS, &timer);
            if trip_engine::work_on_re_route_trips(&mut LiveTripWorld::new(&c.sim), &mut clock) {
                break;
            }
        }
        (digest(&c), draws() - before)
    };
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let _det = deterministic_on_this_thread(true);
    let before = draws();
    // The in-thread search of a deterministic run needs time in its work call to move on.
    c.reroute(60_000.0);
    assert_eq!(draws() - before, reference_draws, "no extra draw");
    let st = c.sim.trip_worker.borrow();
    assert_eq!(st.inline_passes, 0, "no inline pass");
    assert!(st.worker.is_none() && st.inline.is_none() && st.pending.sources.is_empty(), "no gather");
    assert_eq!(st.stage, TripPassStage::Idle);
    drop(st);
    assert!(!c.sim.projection_journal.borrow().attached());
    assert_eq!(digest(&c), reference);
}

/// Behaviour: a road edit while the worker searches makes every chunk searched before it stale: the first one the
/// main thread meets is dropped whole and the pass ends, so the sources it had sent but not applied keep their
/// waiting trips exactly; nothing is salvaged by reconciliation, no lot goes over capacity, and the next pass
/// publishes the edit as one graph revision.
/// Why: contract section 5, "The commit point": stale provider work is rejected before the reconcile path.
#[test]
fn a_mid_search_road_edit_drops_stale_answers() {
    let (c, link, _) = bound(TimeRouter::default());
    let ended = c.reroute_until(0.0, |st| st.gather_b.sent >= 8);
    assert!(!ended, "the pass is streaming sources");
    let graph = lock(&link).projection().expect("published").revision().0;
    let at_edit = c.all_trips();
    c.sim.do_connections_changed(5, ROAD, 5, ROAD);

    assert!(c.continue_until(0.0, |_| false));
    let s = stats(&link);
    assert!(s.stale >= 1, "{s:?}");
    let dropped = (0..c.sources.len())
        .filter(|&i| at_edit[i].iter().all(|t| t.byte_37 == TRIP_REROUTE) && c.trips(i) == at_edit[i])
        .count();
    assert!(dropped >= 1, "a source sent before the edit was dropped, not reconciled");
    assert_eq!(lock(&link).projection().expect("published").revision().0, graph + 1, "the edit, published once");
    let lots = c.lots.0.borrow();
    for (lot, used) in lots.iter().zip(c.used_capacities()) {
        for (k, used) in (0u32..).zip(used) {
            assert!(used <= get_trip_capacity(&*lot.holder, k), "lot {:?} purpose {k}", lot.rect);
        }
    }
}

/// Behaviour: a provider source with far more writes than one apply slice is committed within one work call: between
/// two calls no chunk of an authoritative pass is ever half applied, even with no time left.
/// Why: contract section 5: commit without edits, saves or unloads interleaving; a stale guard meeting a half-applied
/// source would leave half of it in the city.
#[test]
fn an_authoritative_source_commits_in_one_work_call() {
    let (c, link, _) = bound(TimeRouter::default());
    one_way(&link);
    c.sources[0].trips.borrow_mut().extend((0..40).map(|i| reroute(1 + i % 3, 3, FREIGHT_DESTS[0])));
    let mut calls = 0;
    c.reroute_until(0.0, |st| {
        calls += 1;
        assert!(st.cursor.chunk.is_none(), "call {calls}: a provider chunk is half applied");
        false
    });
    assert!(c.trips(0).iter().all(|t| t.byte_37 != TRIP_REROUTE), "the big source was routed");
    assert_eq!(stats(&link).requests, u64::from(SOURCES) + 40);
}

/// Behaviour: the host refuses to send more than 32 requests in one `Solve` before numbering or sending any of them,
/// and sends 32 as one `Solve` whose answers come back one per request, in order.
/// Why: the batch bound of contract section 7 (up to 32 independent requests per solve) is the host's to enforce.
#[test]
fn the_host_sends_at_most_32_requests_in_one_solve() {
    use avenue_mod_api::provider::schema::{MAX_REQUESTS, ResultKind};
    let (c, link, counters) = bound(TimeRouter::default());
    c.reroute(0.0);
    let solves = counters.solves.load(Ordering::Relaxed);
    let requests = stats(&link).requests;
    // Source (1, 3) to the lot (6, 3), both grown by one.
    let ask = request((0, 2, 2, 4), (5, 2, 8, 4), 1 << TRUCK);
    let mut l = lock(&link);
    let why = l.solve_batch(&mut vec![ask.clone(); MAX_REQUESTS + 1]).expect_err("33 requests are refused");
    assert!(why.contains("33"), "{why}");
    assert_eq!(counters.solves.load(Ordering::Relaxed), solves, "nothing was sent");
    assert_eq!(l.stats().requests, requests, "no request was numbered");
    let mut full = vec![ask; MAX_REQUESTS];
    let (results, _) = l.solve_batch(&mut full).expect("32 requests fit one solve");
    assert_eq!(counters.solves.load(Ordering::Relaxed), solves + 1);
    assert_eq!(l.stats().requests, requests + 32);
    for (i, (asked, result)) in full.iter().zip(&results).enumerate() {
        assert_eq!(asked.id, requests + 1 + i as u64, "numbered in order");
        assert_eq!((result.request, result.kind), (asked.id, ResultKind::Path), "one answer each, in order");
    }
}

/// Behaviour: the eligible legs of one source share a `Solve`, up to 32 at a time (41 freight legs: a solve of 32, then
/// one of 9), and the city, the committed-route notices (but their solve sequence and city generation) and the request
/// numbers are exactly those of one request per solve; on the worker, sliced and whole, and inline.
/// Why: contract section 5, item 3: batch only independent decisions, in source order; grouping must not change
/// accepted trips. Test batch sizes 1 and 32.
#[test]
fn up_to_32_requests_share_a_solve_and_grouping_changes_nothing() {
    let run = |limit: usize, ms: f32, inline: bool| {
        let (c, link, counters) = bound(TimeRouter::default());
        one_way(&link);
        let extra = (0..40u32).map(|i| reroute(1 + i % 3, 3, FREIGHT_DESTS[(i % 2) as usize]));
        c.sources[0].trips.borrow_mut().extend(extra);
        lock(&link).set_batch_limit(limit);
        let _det = deterministic_on_this_thread(inline);
        c.reroute(ms);
        assert_eq!(c.sim.trip_worker.borrow().inline_passes >= 1, inline);
        let sizes: Vec<usize> = counters.solved.lock().expect("the counters").iter().map(Vec::len).collect();
        let notices: Vec<_> = notices(&link)
            .into_iter()
            .map(|n| avenue_mod_api::RouteCommittedEvent { sequence: 0, city: 0, ..n })
            .collect();
        let s = stats(&link);
        assert_eq!((s.requests, s.invalid, s.delegated), (u64::from(SOURCES) + 40, 0, 0), "{s:?}");
        (digest(&c), notices, sizes)
    };
    for (ms, inline) in [(0.0, false), (60_000.0, false), (0.0, true)] {
        let (single, single_notices, single_sizes) = run(1, ms, inline);
        let (batched, batched_notices, sizes) = run(32, ms, inline);
        assert!(single_sizes.iter().all(|&n| n == 1), "{single_sizes:?}");
        assert_eq!(single_sizes.len(), usize::from(SOURCES) + 40);
        assert_eq!(sizes[..2], [32, 9], "the big source: one full solve, then the rest: {sizes:?}");
        assert!(sizes[2..].iter().all(|&n| n == 1), "one freight leg in each other source: {sizes:?}");
        let routed = batched.trips[0].iter().filter(|t| t.byte_37 == TRIP_ROUTED).count();
        assert!(routed > 30, "ms {ms} inline {inline}: routed {routed}");
        assert_eq!(batched, single, "ms {ms} inline {inline}: grouping changed the city");
        assert_eq!(batched_notices, single_notices, "ms {ms} inline {inline}");
    }
}

/// Behaviour: when a trip predicted in a batch loses its destination before its turn (its lot filled up), its answer is
/// dropped and the next trip takes its own answer: nothing is refused, the batches asked more questions than one
/// request per solve did, and the city is exactly the one-request-per-solve city.
/// Why: an answer is only taken for the very question asked; shared capacity is checked in source order and grouping
/// must not change accepted trips (contract section 5, item 3).
#[test]
fn a_predicted_leg_whose_trip_loses_its_lot_is_dropped() {
    let run = |limit: usize| {
        let (c, link, counters) = bound(TimeRouter::default());
        set_trip_capacity(&*c.lots.0.borrow()[0].holder, 3, 12);
        let extra = (0..40u32).map(|i| reroute(1 + i % 3, 3, FREIGHT_DESTS[(i % 2) as usize]));
        c.sources[0].trips.borrow_mut().extend(extra);
        lock(&link).set_batch_limit(limit);
        c.reroute(0.0);
        let s = stats(&link);
        assert_eq!((s.invalid, s.delegated), (0, 0), "limit {limit}: {s:?}");
        assert!(lock(&link).paused().is_none(), "limit {limit}");
        let asked: usize = counters.solved.lock().expect("the counters").iter().map(Vec::len).sum();
        (digest(&c), asked)
    };
    let (single, searched) = run(1);
    let lost = single.trips[0].iter().filter(|t| t.byte_37 == super::trip_engine::TRIP_FULL).count();
    assert!(lost > 0, "the lot filled up in the middle of the big source");
    let (batched, asked) = run(32);
    assert!(asked > searched, "the lost trips' answers were dropped: asked {asked}, searched {searched}");
    assert_eq!(batched, single, "grouping changed the city");
}

/// Scopes a test to one-way legs: its commutes are searched by the game, as predeclared delegates. Production links
/// route round trips; this test-only switch keeps the freight-slice counts of the older tests readable.
fn one_way(link: &SeamHandle) {
    lock(link).allow_round_trips(false);
}

/// The start rectangle of a commute's return leg: the commute lot grown by one.
const RETURN_START: (i16, i16, i16, i16) = (1, 2, 3, 4);

/// Behaviour: with a provider bound and no test switch, a commute (a round trip) sends its outward leg and then its
/// return leg to the provider, on the worker and inline alike: every leg of the pass is a request, none is searched
/// natively, the routed commutes keep both provider routes, and both modes commit the same city.
/// Why: packet 5B: round trips are part of the production slice (contract section 5, item 2); the return leg is a
/// request of its own, sent only after the outward one was validated.
#[test]
fn round_trips_send_both_legs_to_the_provider() {
    let run = |inline: bool| {
        let (c, link, counters) = bound(TimeRouter::default());
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        let s = stats(&link);
        let commutes: Vec<TripData> = (0..c.sources.len()).map(|i| c.trips(i)[1].clone()).collect();
        let routed = commutes.iter().filter(|t| t.byte_37 == TRIP_ROUTED).count() as u64;
        assert!(routed > 0, "inline {inline}");
        assert!(
            commutes.iter().filter(|t| t.byte_37 == TRIP_ROUTED).all(|t| !t.vec_0.is_empty() && !t.vec_18.is_empty()),
            "inline {inline}"
        );
        assert_eq!(s.requests, u64::from(SOURCES) + 2 * routed, "inline {inline}: {s:?}");
        assert_eq!((s.native_searches, s.invalid, s.delegated), (0, 0, 0), "inline {inline}: {s:?}");
        let returns = counters.solved.lock().expect("the counters").iter().flatten().filter(|r| r.leg == 1).count();
        assert_eq!(returns as u64, routed, "one return request per routed commute, inline {inline}");
        digest(&c)
    };
    assert_eq!(run(true), run(false), "inline and worker commit the same city");
}

/// Behaviour: when a round trip's outward leg is valid and its return path is not, the whole source is discarded:
/// with the fault in the first source the city is exactly as before the pass, the link pauses naming the request and
/// the fault, and no later source commits anything; on the worker and inline.
/// Why: a required return leg must succeed before the round trip can affect the city (contract section 5, item 6).
#[test]
fn a_failed_return_leg_writes_nothing() {
    for inline in [true, false] {
        let before = digest(&city());
        let (c, link, _) = bound(TimeRouter { corrupt_start: Some(RETURN_START), ..TimeRouter::default() });
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        assert_eq!(digest(&c), before, "inline {inline}: nothing of the faulting source, nothing after it");
        let s = stats(&link);
        assert_eq!((s.requests, s.invalid), (3, 1), "inline {inline}: freight, commute out, commute back: {s:?}");
        let why = lock(&link).paused().map(str::to_string).expect("the link is paused");
        assert!(why.contains("request 3") && why.contains("Discontinuous"), "{why}");
        assert!(s.paused_legs > 0, "{s:?}");
    }
}

/// The road cell where the multimodal city's commuters change between car and walking.
const SWITCH: (i32, i32) = (4, ROAD);
/// The goal rectangle of the return leg of a commute from the source on (6, 1): that cell grown by one.
const TRANSFER_RETURN_GOAL: (i16, i16, i16, i16) = (5, 0, 7, 2);
/// The sources on (6, 1), whose commutes drive to the switch and walk on.
const DRIVERS: [usize; 4] = [5, 11, 17, 23];

/// The test city with a park-and-ride: a transit switch on the road at [`SWITCH`], and no car west of it (cars may
/// not leave the switch westward either). A commuter from (6, 1) to the lot on (2, 3) drives to the switch and walks
/// on (6 against 8 for walking all the way), so the outward route changes travel type and its return leg has a preset
/// transfer cell: a multimodal round trip.
fn multimodal_city(c: &City) {
    let (x, z) = SWITCH;
    let id = 1;
    c.sim.transit_switch_key_grid.borrow().as_ref().expect("a switch grid").get_grid_data()[x.wrap::<usize>()]
        [z.wrap::<usize>()]
    .set(id);
    let ts = TransitSwitch { entry_cost_factor: 1.0, capacity: 100.0, ..TransitSwitch::default() };
    c.sim.transit_switches.borrow_mut().insert(id, ts);
    let mut records = c.sim.cell_path_records.borrow_mut();
    let records = records.as_mut().expect("cell records");
    for cx in 0..x {
        records[c.sim.cell_idx(cx, z).wrap::<usize>()].connection_masks[1] = 0;
    }
    // At the switch a car may leave east only (side 2), from any entry side.
    let east_only = (0..4).fold(0u16, |m, from| m | 1 << (2 + from * 4));
    records[c.sim.cell_idx(x, z).wrap::<usize>()].connection_masks[1] &= east_only;
}

/// The cells and travel types of a compressed route of the test city (adjacent steps only).
fn route_cells(route: &[u8]) -> Vec<(i32, i32, u8)> {
    let (mut ty, mut x, mut z) = (route[0] & 0x3f, i32::from(route[1]), i32::from(route[2]));
    let mut nodes = vec![(x, z, ty)];
    let mut i = 3;
    while i < route.len() {
        ty = route[i] & 0x3f;
        let run = route[i + 1];
        for step in 0..run {
            let dir = route[i + 2 + usize::from(step >> 2)] >> ((step & 3) * 2) & 3;
            x += crate::path_finder::K_DX[usize::from(dir)];
            z += crate::path_finder::K_DZ[usize::from(dir)];
            nodes.push((x, z, ty));
        }
        i += 2 + usize::from(run >> 2) + usize::from(run & 3 != 0);
    }
    nodes
}

/// Behaviour: in the park-and-ride city, a commute that drives to the switch and walks on has a return leg with a
/// preset transfer cell, and that leg goes to the provider like any other: no leg is searched natively, the return
/// request leaves the lot for the driver's source, and the committed return walks to the switch and drives home; on
/// the worker and inline, with the same city.
/// Why: packet 5B: transfer legs of multimodal trips are in the production slice; the game's preset transfer is a
/// search hint the projection's switch rule already expresses, so the provider answers over the published graph.
#[test]
fn a_multimodal_return_leg_goes_to_the_provider() {
    let run = |inline: bool| {
        let (c, link, counters) = bound(TimeRouter::default());
        multimodal_city(&c);
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        let s = stats(&link);
        assert_eq!((s.native_searches, s.invalid, s.delegated), (0, 0, 0), "inline {inline}: {s:?}");
        let goal = |r: &&RouteRequest| (r.goal.x1, r.goal.z1, r.goal.x2, r.goal.z2) == TRANSFER_RETURN_GOAL;
        let solved = counters.solved.lock().expect("the counters").concat();
        let transfer_returns = solved.iter().filter(|r| r.leg == 1).filter(goal).count();
        let mut drove = 0;
        for i in DRIVERS {
            let commute = &c.trips(i)[1];
            if commute.byte_37 != TRIP_ROUTED {
                continue;
            }
            drove += 1;
            let types = |route: &[u8]| route_cells(route).into_iter().map(|n| n.2).collect::<Vec<_>>();
            assert_eq!(types(&commute.vec_0)[..2], [1, 1], "source {i}: the outward leg drives first");
            assert_eq!(*types(&commute.vec_0).last().expect("a route"), 0, "source {i}: and walks last");
            assert_eq!(types(&commute.vec_18)[0], 0, "source {i}: the return leg walks first");
            assert!(types(&commute.vec_18).contains(&1), "source {i}: and drives home from the switch");
        }
        assert!(drove > 0, "inline {inline}: some driver was routed");
        assert_eq!(transfer_returns, drove, "inline {inline}: each driver's return leg was a request");
        digest(&c)
    };
    assert_eq!(run(true), run(false), "inline and worker commit the same city");
}

/// Behaviour: when the return leg of a multimodal commute (a leg with a preset transfer cell) comes back invalid, the
/// whole source is dropped: its trips keep exactly what they had, the sources before it keep what they committed, no
/// later source commits, and the city equals a pass over the sources before it alone; on the worker and inline.
/// Why: a required return leg must succeed before the round trip can affect the city (contract section 5, item 6).
#[test]
fn a_failed_transfer_leg_writes_nothing() {
    let first = DRIVERS[0];
    for inline in [true, false] {
        // The reference: the same pass over the sources before the driver's only.
        let reference = {
            let (c, _link, _) = bound(TimeRouter::default());
            multimodal_city(&c);
            let it = c.sim.traffic_source_iterator.borrow();
            it.as_ref().expect("an iterator").connections.borrow_mut().truncate(first);
            drop(it);
            let _det = deterministic_on_this_thread(inline);
            c.reroute(0.0);
            digest(&c)
        };
        let initial = city().all_trips();
        let (c, link, _) = bound(TimeRouter { corrupt_goal: Some(TRANSFER_RETURN_GOAL), ..TimeRouter::default() });
        multimodal_city(&c);
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        let d = digest(&c);
        assert_eq!(d.trips[..first], reference.trips[..first], "inline {inline}: the sources before keep theirs");
        assert_eq!(d.trips[first..], initial[first..], "inline {inline}: nothing of the driver's source or after");
        assert_eq!(
            (&d.traffic, &d.edge_densities, &d.used_capacities, &d.stats),
            (&reference.traffic, &reference.edge_densities, &reference.used_capacities, &reference.stats),
            "inline {inline}: no partial write of the dropped source"
        );
        let s = stats(&link);
        assert_eq!(s.invalid, 1, "inline {inline}: {s:?}");
        let why = lock(&link).paused().map(str::to_string).expect("the link is paused");
        assert!(why.contains("Discontinuous"), "{why}");
    }
}

/// Behaviour: two freight legs of one source that ask the same lot's last space share one `Solve`; the first in trip
/// order takes the space and the second finds the lot full, whether the questions share a solve or go one by one, on
/// the worker and inline: the four runs commit the very same city.
/// Why: contract section 5, item 3: capacity shared within a batch is validated sequentially against the host's
/// ledger in source order, and grouping must not change accepted trips.
#[test]
fn two_requests_of_one_solve_compete_for_the_last_space() {
    let run = |limit: usize, inline: bool| {
        let (c, link, counters) = bound(TimeRouter::default());
        // Lot A takes two freight travellers: source 0's own freight leg and one of the two extra legs behind it.
        set_trip_capacity(&*c.lots.0.borrow()[0].holder, 3, 2);
        Rc::make_mut(&mut c.sources[0].trips.borrow_mut()[0]).value_30 = 1;
        c.sources[0].trips.borrow_mut().extend([reroute(1, 3, (6, 3)), reroute(1, 3, (6, 3))]);
        lock(&link).set_batch_limit(limit);
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        let first_solve = counters.solved.lock().expect("the counters")[0].len();
        let s = stats(&link);
        assert_eq!((s.invalid, s.delegated, s.native_searches), (0, 0, 0), "limit {limit} inline {inline}: {s:?}");
        (digest(&c), first_solve)
    };
    let (reference, one) = run(1, false);
    assert_eq!(one, 1);
    let states: Vec<u8> = reference.trips[0].iter().map(|t| t.byte_37).collect();
    assert_eq!(states[0], TRIP_ROUTED, "source 0's own freight leg: {states:?}");
    assert_eq!(states[2], TRIP_ROUTED, "the first competitor takes the last space: {states:?}");
    assert_eq!(states[3], super::trip_engine::TRIP_FULL, "the second finds the lot full: {states:?}");
    for (limit, inline) in [(32, false), (1, true), (32, true)] {
        let (d, first_solve) = run(limit, inline);
        if limit == 32 {
            assert_eq!(first_solve, 3, "the source's three freight legs share the first solve");
        }
        assert_eq!(d, reference, "limit {limit} inline {inline}");
    }
}

/// Behaviour: unloading the city (or unbinding the provider) in the middle of a pass, inline or on the worker, drops
/// the pass between whole sources: nothing is half applied, the pass state is gone, the provider is not called for
/// the dropped pass, and after unbinding the trips go back to the game's own search.
/// Why: contract section 5: unloads wait for the next safe point; a dropped pass must leave whole sources only.
#[test]
fn unloading_mid_pass_leaves_whole_sources() {
    for inline in [false, true] {
        let initial = city().all_trips();
        let (c, link, counters) = bound(TimeRouter::default());
        let _det = deterministic_on_this_thread(inline);
        let ended = c.reroute_until(0.0, |st| st.gather_b.sent >= 6);
        assert!(!ended, "inline {inline}: the pass runs");
        assert!(c.sim.trip_worker.borrow().cursor.chunk.is_none(), "inline {inline}: whole sources only");
        c.sim.stop_trip_worker();
        {
            let st = c.sim.trip_worker.borrow();
            assert!(st.worker.is_none() && st.inline.is_none(), "inline {inline}");
            assert_eq!(st.stage, TripPassStage::Idle, "inline {inline}");
        }
        for (i, trips) in c.all_trips().iter().enumerate() {
            let untouched = trips == &initial[i];
            let whole = trips.iter().all(|t| t.byte_37 != TRIP_REROUTE);
            assert!(untouched || whole, "inline {inline}: source {i} is half routed: {trips:?}");
        }
        let ended = c.reroute_until(0.0, |st| st.gather_b.sent >= 3);
        assert!(!ended, "inline {inline}: the next pass runs");
        c.sim.bind_route_seam(None);
        {
            let st = c.sim.trip_worker.borrow();
            assert!(st.inline.is_none() && st.route.is_none(), "inline {inline}");
            assert_eq!(st.stage, TripPassStage::Idle, "inline {inline}");
        }
        let solves = counters.solves.load(Ordering::Relaxed);
        assert!(!c.sim.projection_journal.borrow().attached(), "inline {inline}");
        c.mark_all_for_reroute();
        c.reroute(60_000.0);
        assert_eq!(counters.solves.load(Ordering::Relaxed), solves, "inline {inline}: unbound, never called");
        assert!(c.sim.trip_worker.borrow().inline.is_none(), "inline {inline}");
        assert!(lock(&link).paused().is_none(), "inline {inline}");
    }
}

/// Behaviour: when the freight lots have room for only part of the freight, the provider's answers compete for it in
/// source order: no lot goes over capacity, some freight finds no room, and inline and worker runs commit the same
/// city.
/// Why: contract section 5, item 3: shared capacity is validated sequentially against the host's ledger.
#[test]
fn capacity_contention_commits_in_source_order() {
    let run = |inline: bool| {
        let (c, _link, _) = bound(TimeRouter::default());
        for lot in c.lots.0.borrow().iter().take(2) {
            set_trip_capacity(&*lot.holder, 3, 6);
        }
        let _det = deterministic_on_this_thread(inline);
        c.reroute(0.0);
        let lots = c.lots.0.borrow();
        for (lot, used) in lots.iter().zip(c.used_capacities()) {
            for (k, used) in (0u32..).zip(used) {
                assert!(used <= get_trip_capacity(&*lot.holder, k), "lot {:?} purpose {k}", lot.rect);
            }
        }
        drop(lots);
        digest(&c)
    };
    let worker = run(false);
    let unplaced = freight(&worker).iter().filter(|t| t.byte_37 != TRIP_ROUTED).count();
    assert!(unplaced > 0, "the lots were contended");
    assert!(freight(&worker).iter().any(|t| t.byte_37 == TRIP_ROUTED));
    assert_eq!(run(true), worker);
}

/// Behaviour: three re-route passes give the same city whether the provider is kept warm across passes (one Open,
/// then deltas) or replaced cold before every pass (an Open and a baseline each time).
/// Why: a provider's cache is an optimisation; what it was sent incrementally must equal a fresh baseline.
#[test]
fn cold_and_warm_providers_give_the_same_city() {
    let passes = |cold: bool| {
        let (c, _first, counters) = bound(TimeRouter::default());
        let _det = deterministic_on_this_thread(true);
        let mut ports = vec![counters];
        let mut links = Vec::new();
        for pass in 0..3 {
            if cold && pass > 0 {
                let (fresh, counters) = link(SeamMode::Authoritative, TimeRouter::default());
                c.bind(&fresh);
                links.push(fresh);
                ports.push(counters);
            }
            c.mark_all_for_reroute();
            c.reroute(0.0);
        }
        let opens: u64 = ports.iter().map(|p| p.opens.load(Ordering::Relaxed)).sum();
        (digest(&c), opens)
    };
    let (warm, warm_opens) = passes(false);
    let (cold, cold_opens) = passes(true);
    assert_eq!((warm_opens, cold_opens), (1, 3));
    assert_eq!(cold, warm);
}

/// Behaviour: the route port the app offers at city open is taken by the next trip pass and bound as the
/// authoritative link; a port whose owner is off refuses `Open`, so the link pauses with that diagnostic and the city
/// is left exactly as it was: no provider answer, and every source holding a claimed leg is dropped whole.
/// Why: the hand-off from the booted provider mod (av-mods) to the seam; a failed owner keeps its claim and pauses
/// the work instead of falling back to vanilla (SCHEMA.md decision).
#[test]
fn an_offered_route_port_is_bound_by_the_next_pass() {
    let before = digest(&city());
    let c = city();
    c.sim.force_trip_worker(Some(true));
    av_mods::provider::offer_route_port(Some(av_mods::provider::ModsRoutePort::paused(7)));
    c.reroute(0.0);
    assert!(av_mods::provider::take_route_port().is_none(), "the offer was taken");
    let link = c.sim.route_seam().expect("the offered port is bound");
    let l = lock(&link);
    assert_eq!(l.mode(), SeamMode::Authoritative);
    let why = l.paused().expect("an owner that is off pauses the link");
    assert!(why.contains("refused Open"), "{why}");
    let s = l.stats();
    assert_eq!((s.requests, s.publishes, s.delegated), (0, 0, 0), "{s:?}");
    assert!(s.paused_legs > 0, "the claimed legs wait: {s:?}");
    drop(l);
    assert_eq!(digest(&c), before);
}

// ---------------------------------------------------------------------------------------------
// Committed-route notices (hook 76).
// ---------------------------------------------------------------------------------------------

/// Every committed-route notice of `link` so far: those already delivered, then those still queued.
fn notices(link: &SeamHandle) -> Vec<avenue_mod_api::RouteCommittedEvent> {
    lock(link).notices()
}

/// Checks the notices of one clean pass over `c`: exactly one per provider route the city holds, in commit (source)
/// order, each describing its committed route.
fn assert_one_notice_per_committed_route(c: &City, link: &SeamHandle) {
    let notices = notices(link);
    let (city, shift) = {
        let l = lock(link);
        let p = l.projection().expect("published");
        (p.city(), p.cell_shift())
    };
    let routed: Vec<TripData> =
        c.all_trips().into_iter().map(|t| t[0].clone()).filter(|t| t.byte_37 == TRIP_ROUTED).collect();
    assert!(routed.len() > 10, "routed freight trips: {}", routed.len());
    assert_eq!(notices.len(), routed.len(), "one notice per committed provider route: {notices:?}");
    for (notice, trip) in notices.iter().zip(&routed) {
        assert_eq!((notice.city, notice.system.0), (city, 1), "{notice:?}");
        assert_ne!(notice.request, 0, "{notice:?}");
        assert_eq!(notice.edges as usize, edges_of(&trip.vec_0, shift).len(), "{notice:?}");
        assert_eq!(notice.transfers, 0, "freight stays on its truck road: {notice:?}");
        assert!(notice.cost_ms > 0, "{notice:?}");
    }
    assert!(notices.windows(2).all(|w| w[0].request < w[1].request && w[0].sequence < w[1].sequence), "{notices:?}");
}

/// Behaviour: a clean authoritative pass gives exactly one committed-route notice per provider route the city now
/// holds, with its request, solve sequence, system, city, edge count, transfers and cost, in commit order; on the
/// worker (sliced and whole) and inline in a deterministic run alike.
/// Why: hook 76 observers see committed work only, once each (contract section 5, item 6).
#[test]
fn each_committed_provider_route_is_noticed_once() {
    for ms in [0.0, 60_000.0] {
        let (c, link, _) = bound(TimeRouter::default());
        one_way(&link);
        c.reroute(ms);
        assert_one_notice_per_committed_route(&c, &link);
    }
    let (c, link, _) = bound(TimeRouter::default());
    one_way(&link);
    let _det = deterministic_on_this_thread(true);
    c.reroute(0.0);
    assert!(c.sim.trip_worker.borrow().inline_passes >= 1, "the pass ran inline");
    assert_one_notice_per_committed_route(&c, &link);
}

/// Behaviour: when a road edit drops the chunks searched before it, no notice names a dropped route: the notices
/// match the provider routes the city holds, one each.
/// Why: a stale chunk never commits, so it must never be observed (contract section 5, item 6).
#[test]
fn dropped_chunks_give_no_notice() {
    let (c, link, _) = bound(TimeRouter::default());
    one_way(&link);
    assert!(!c.reroute_until(0.0, |st| st.gather_b.sent >= 8));
    c.sim.do_connections_changed(5, ROAD, 5, ROAD);
    assert!(c.continue_until(0.0, |_| false));
    assert!(stats(&link).stale >= 1);
    let routed = c.all_trips().iter().filter(|t| t[0].byte_37 == TRIP_ROUTED).count();
    let notices = notices(&link);
    assert_eq!(notices.len(), routed, "{notices:?}");
    let mut requests: Vec<u64> = notices.iter().map(|n| n.request).collect();
    requests.dedup();
    assert_eq!(requests.len(), notices.len(), "each request noticed once");
}

/// Behaviour: a faulted source (a discontinuous answer) gives no notice for any of its routes, while the sources
/// committed before it give theirs.
/// Why: a dropped source never reaches observers.
#[test]
fn a_faulted_source_gives_no_notice() {
    let (c, link, _) = bound(TimeRouter { corrupt: Some(10), ..TimeRouter::default() });
    one_way(&link);
    c.reroute(0.0);
    assert!(lock(&link).paused().is_some());
    let notices = notices(&link);
    let routed = c.all_trips().iter().filter(|t| t[0].byte_37 == TRIP_ROUTED).count();
    assert!(routed > 0);
    assert_eq!(notices.len(), routed, "{notices:?}");
    assert!(notices.iter().all(|n| n.request < 10), "{notices:?}");
}

/// Behaviour: the notice queue keeps at most its bound; past it the oldest are dropped and counted, and the next
/// delivery starts with one resync notice (`request` 0, `sequence` the number lost) before the newest notices. A
/// delivery without loss has no resync, and a delivered queue is empty.
/// Why: an optional observer that falls behind must never grow host memory nor silently miss work.
#[test]
fn the_notice_queue_is_bounded_and_resyncs_after_loss() {
    use avenue_mod_api::RouteCommittedEvent;
    use avenue_mod_api::types::SystemId;
    let (link, _) = link(SeamMode::Authoritative, TimeRouter::default());
    let notice = |request: u64| RouteCommittedEvent {
        city: 9,
        sequence: request,
        request,
        system: SystemId(1),
        edges: 3,
        cost_ms: 7,
        transfers: 0,
    };
    let cap = route_seam::MAX_ROUTE_NOTICES as u64;
    lock(&link).queue_notices((1..=cap + 6).map(notice).collect());
    let delivered = lock(&link).take_notices();
    assert_eq!(delivered.len() as u64, cap + 1);
    assert_eq!((delivered[0].request, delivered[0].sequence, delivered[0].city), (0, 6, 9), "the resync first");
    assert_eq!(delivered[1], notice(7), "the oldest six were lost");
    assert_eq!(*delivered.last().expect("notices"), notice(cap + 6));
    assert!(lock(&link).take_notices().is_empty());
    lock(&link).queue_notices(vec![notice(1), notice(2)]);
    assert_eq!(lock(&link).take_notices(), [notice(1), notice(2)], "no loss, no resync");
}

/// Behaviour: in a deterministic run, a road edit between two inline work calls makes the inline pass's world stale:
/// the next call ends the pass at its last committed source without sending a request or committing anything, counts
/// it stale, and the following pass publishes the edit once and finishes the city.
/// Why: the inline runner keeps its world across work calls; answers searched over a network that moved must never
/// commit (contract section 5), and the check runs before any work of the call.
#[test]
fn an_inline_pass_goes_stale_when_the_network_moves_between_calls() {
    let (c, link, _) = bound(TimeRouter::default());
    let _det = deterministic_on_this_thread(true);
    let streaming =
        |st: &TripWorkerState| st.inline.as_ref().is_some_and(|p| p.world.is_some()) && st.gather_b.sent >= 4;
    assert!(!c.reroute_until(0.0, streaming), "the inline pass is streaming sources");
    let graph = lock(&link).projection().expect("published").revision().0;
    let at_edit = c.all_trips();
    assert!(at_edit.iter().any(|t| t[0].byte_37 == TRIP_ROUTED), "some sources were committed before the edit");
    assert!(at_edit.iter().any(|t| t[0].byte_37 == TRIP_REROUTE), "some sources wait");
    let before = stats(&link);
    c.sim.do_connections_changed(5, ROAD, 5, ROAD);

    assert!(!c.sim.work_on_re_route_trips(&LimitTimer::start_ms(0.0)));
    let after = stats(&link);
    assert_eq!(after.stale, before.stale + 1, "{after:?}");
    assert_eq!(after.requests, before.requests, "no request over the stale world: {after:?}");
    assert_eq!(c.all_trips(), at_edit, "nothing of the stale world is committed");
    assert!(c.sim.trip_worker.borrow().inline.is_none(), "the stale pass ended");

    assert!(c.continue_until(0.0, |_| false));
    assert_eq!(lock(&link).projection().expect("published").revision().0, graph + 1, "the edit, published once");
}

// ---------------------------------------------------------------------------------------------
// Cost transforms with no provider bound: the game's own search reads the pricing.
// ---------------------------------------------------------------------------------------------

/// Removes the test pricer when the test ends, however it ends.
struct PricerGuard;
impl Drop for PricerGuard {
    fn drop(&mut self) {
        route_seam::set_test_pricer(None);
    }
}

/// Installs a pricer answering `answers` for every pass; returns the events it was asked.
fn install_pricer(answers: Vec<CostAnswer>) -> (Rc<RefCell<Vec<RouteCostTransformEvent>>>, PricerGuard) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    route_seam::set_test_pricer(Some(Rc::new(move |event: &RouteCostTransformEvent| {
        seen.borrow_mut().push(*event);
        answers.clone()
    })));
    (asked, PricerGuard)
}

/// The truck step leaving road cell (x, ROAD) by a side its record allows, and that cell's key.
fn truck_step(c: &City, x: i32) -> (u32, u32) {
    let world = gathered_world(c);
    let key = (x << world.mirror.cell_shift | ROAD).cast_unsigned();
    let mask = world.mirror.cells[key as usize].connection_masks[TRUCK as usize];
    let side = (0..4u32).find(|&s| (0..4u32).any(|from| mask >> (s + from * 4) & 1 != 0)).expect("a road cell");
    (key * 40 + TRUCK.cast_unsigned() * 4 + side, key)
}

/// Behaviour: with no provider bound and a running cost transform, a deterministic re-route pass runs inline (the
/// in-thread search over the live city reads no pricing): the pricer is asked once on the game thread with the city,
/// graph 0 and the world epoch, both searches of the inline world add +5 min to entering the priced road cell, and
/// the city ends as the vanilla live worker leaves it (the only road is the route either way, and pricing never
/// reaches the trip lengths). A pricer that moves nothing gives the same city.
/// Why: contract section 5 (cost transforms) and "requires deterministic = run": a transform must apply in
/// deterministic runs too, and it moves the objective only.
#[test]
fn a_pricer_with_no_provider_prices_the_deterministic_inline_search() {
    let reference = native_reroute();
    for priced in [true, false] {
        let c = city();
        c.sim.force_trip_worker(Some(true));
        let (edge, key) = truck_step(&c, 3);
        let answers =
            if priced { vec![("toll".to_owned(), vec![CostDelta { edge, delta_ms: 300_000 }])] } else { vec![] };
        let (asked, _guard) = install_pricer(answers);
        let _det = deterministic_on_this_thread(true);
        let mut table = None;
        let ended = c.reroute_until(0.0, |st| {
            table = st
                .inline
                .as_ref()
                .and_then(|p| p.world.as_deref())
                .map(|w| w.native_step_costs().map(|t| t.map(|t| t.delta(key, TRUCK.trunc::<u8>()))));
            table.is_some()
        });
        assert!(!ended, "a 0 ms deterministic pass yields between sources");
        let want = if priced { Some(300.0) } else { None };
        assert_eq!(table, Some([want, want]), "priced {priced}");
        assert!(c.continue_until(0.0, |_| false));
        let st = c.sim.trip_worker.borrow();
        assert!(st.worker.is_none() && st.inline_passes == 1, "one inline pass, no worker");
        drop(st);
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "asked once per pass");
        assert_eq!((asked[0].city, asked[0].graph), (c.sim.projection_city(), 0));
        assert_eq!(asked[0].inputs, c.sim.world_epoch());
        assert_eq!(digest(&c), reference, "priced {priced}: the trip lengths and routes are the game's");
    }
}

/// Behaviour: on the live worker with no provider bound, the pricer is asked once per pass on the game thread (two
/// passes, two events), and with no pricer it is never asked and the trip pass is the vanilla one.
#[test]
fn a_pricer_with_no_provider_is_asked_once_per_worker_pass() {
    let reference = native_reroute();
    let c = city();
    c.sim.force_trip_worker(Some(true));
    let (asked, guard) = install_pricer(Vec::new());
    c.reroute(0.0);
    assert_eq!(asked.borrow().len(), 1);
    assert_eq!(digest(&c), reference);
    c.mark_all_for_reroute();
    c.reroute(0.0);
    assert_eq!(asked.borrow().len(), 2);
    drop(guard);
    c.mark_all_for_reroute();
    c.reroute(0.0);
    assert_eq!(asked.borrow().len(), 2, "no listener, nobody asked");
    assert_eq!(c.sim.trip_worker.borrow().inline_passes, 0);
}
