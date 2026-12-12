//! The city of the independent route proof (docs/WASM-MODDING-PLAN.md, "Replacing route selection" -> "Independent
//! proof"), for integration tests outside this crate: a real [`TrafficSimulator`] over a small fixture city, its trip
//! passes, and what a pass committed. Built only with the `test-support` feature; the game never links it.
//!
//! The city is 8 x 8 cells. One freight source on the cells S = (1,3)..(1,4) holds one freight trip waiting to be
//! re-routed to the lot on L = (6,3)..(6,4). The trip starts beside S and arrives beside L (the native search's rule,
//! which the host validator also enforces on a provider path: a cell sharing a side with the rectangle, never a corner
//! cell diagonal to it), and two legal routes join them:
//! - A, through the freight station: truck east out of (2,4) (180), freight rail east out of the switch X1 = (3,4)
//!   (240), truck east out of the switch X2 = (4,4) (180): 600,000 milli-cost and two transfers;
//! - B, by road: truck east out of (2,3), (3,3) and (4,3), 280 each: 840,000 milli-cost and no transfer.
//!
//! Trucks and freight trains are not slowed by traffic here, so a pass's own traffic never moves the costs.
//!
//! [`ProofTrip::Commute`] opens the same city for people instead: the source holds one commute (a round trip) to the
//! lot, by car on the roads and by passenger train between the switches, at the same step costs. Its outward leg has
//! the same two routes; its return leg leaves the lot for the source by the mirror images of A and B, and after an
//! outward A (car to train at X1) it carries a preset transfer cell: a multimodal round trip.

use std::time::{Duration, Instant};

use ::av_lib::limit_timer::LimitTimer;
use ::av_lib::property::PropertyHolder;
use ::av_lib::sim_grid::{SimGrid, SimGridCity, SimGridValue};
use av_testkit::api::{
    FakeLotInterface, FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface,
    FakeOrdinanceSimulatorInterface, FakeTrafficSource,
};
use av_testkit::{FakeCity, World};
use framework::clock::{ThreadDeterministic, deterministic_on_this_thread};
use framework::object::Object;

use super::trip_engine::TRIP_REROUTE;
use super::*;
use crate::path_finder::PathFinderTrafficSim;

/// Cells per side.
pub const SIDE: i32 = 8;
/// The freight source's cells and the freight lot, as `(x1, z1, x2, z2)`.
pub const SOURCE: (i32, i32, i32, i32) = (1, 3, 1, 4);
pub const LOT: (i32, i32, i32, i32) = (6, 3, 6, 4);
/// The two transit switches of route A: truck to freight rail, then freight rail to truck.
pub const X1: (i32, i32) = (3, 4);
pub const X2: (i32, i32) = (4, 4);
/// The row of route A (through the switches) and of route B (road only).
pub const ROW_A: i32 = 4;
pub const ROW_B: i32 = 3;
/// The freight truck and freight rail travel types.
pub const TRUCK: i32 = 4;
pub const FREIGHT_RAIL: i32 = 5;
/// The car and passenger train travel types (on the same road and rail networks).
pub const CAR: i32 = 1;
pub const PASSENGER_RAIL: i32 = 3;
/// The transit networks of the road and of the rail.
pub const ROAD_NETWORK: usize = 1;
pub const RAIL_NETWORK: usize = 2;
/// The step costs (search cost units) of route A's trucks, route A's train and route B's trucks.
pub const TRUCK_A_COST: f32 = 180.0;
pub const RAIL_COST: f32 = 240.0;
pub const TRUCK_B_COST: f32 = 280.0;
/// The ids of X1 and X2 in the simulator's transit switch table.
const SWITCH_IDS: [u32; 2] = [1, 2];
/// The road kinds (`network_type`) of rows A and B: each has its own truck speed.
const KIND_A: u8 = 0;
const KIND_B: u8 = 1;
/// Exit sides east and west.
const EAST: i32 = 2;
const WEST: i32 = 0;

/// The trip the proof city's source holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofTrip {
    /// One freight trip (one way, by truck and freight rail).
    Freight,
    /// One commute (a round trip, by car and passenger train).
    Commute,
}

impl ProofTrip {
    /// The road and rail travel types, the trip purpose and the exit sides the routes use.
    fn layout(self) -> (i32, i32, u8, &'static [i32]) {
        match self {
            ProofTrip::Freight => (TRUCK, FREIGHT_RAIL, 3, &[EAST]),
            ProofTrip::Commute => (CAR, PASSENGER_RAIL, 0, &[EAST, WEST]),
        }
    }
}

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
    rect: GridRect<i32>,
    trips: TripList,
}
impl Object for Source {}
impl FakeTrafficSource for Source {
    fn get_trip_data_list(&self) -> TripList {
        self.trips.clone()
    }
    fn get_source_cells(&self) -> GridRect<i32> {
        self.rect
    }
}

struct Feed(Rc<Source>);
impl Object for Feed {}
impl FakeNeighborConnectionInterface for Feed {
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        Some(self.0.clone())
    }
    fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (self.0.rect.x2, self.0.rect.y2);
    }
}

/// A square city of `0` cells per side with 16 m cells, for the simulator's grids.
struct GridCity(i32);
impl SimGridCity for GridCity {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.0
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn grid<T: SimGridValue + 'static>(fill: T) -> Rc<dyn SimGridInterface<T>> {
    let g = SimGrid::<T>::new();
    g.set_tract_size_on(1, &GridCity(SIDE));
    let g: Rc<dyn SimGridInterface<T>> = g;
    g.set_tract_values(fill);
    g
}

/// What the route link of the city holds after a pass: the slot's system, its counters and its pause, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkReport {
    pub system: u32,
    /// Requests sent to the provider.
    pub requests: u64,
    /// Explicit `Delegate` answers.
    pub delegated: u64,
    /// Answers the validator refused.
    pub invalid: u64,
    /// Game searches run with the link bound.
    pub native_searches: u64,
    /// Chunks dropped because the network moved under the pass.
    pub stale: u64,
    /// Chunks applied by reconciliation (must stay zero).
    pub reconciled_applies: u64,
    /// Eligible legs refused while the link was paused.
    pub paused_legs: u64,
    /// Publications sent (baselines and deltas).
    pub publishes: u64,
    /// Why the link is paused.
    pub paused: Option<String>,
    /// The `(graph, inputs)` revision published last.
    pub revision: Option<(u64, u64)>,
}

/// Everything a trip pass writes, floats as bits, in separate parts so a proof compares each on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CityDigest {
    /// Every trip of every source (its state, its route and its counters).
    pub trips: Vec<String>,
    /// The traffic grid of each transit network, by cell.
    pub traffic: Vec<Vec<u32>>,
    /// The traffic of each recorded edge, by edge key.
    pub edge_densities: Vec<String>,
    /// The trips each lot took, for purposes 0 to 3.
    pub capacities: Vec<[i32; 4]>,
    /// The destination flags grid.
    pub destinations: Vec<Vec<u8>>,
    /// The trip statistics: length sum and count, the two other sums, the route cost sum.
    pub statistics: Vec<u64>,
    /// The trip counters.
    pub counters: Vec<i32>,
}

/// The proof's city: a real traffic simulator, its lot and its one freight source.
pub struct ProofCity {
    sim: Rc<TrafficSimulator>,
    lots: Rc<Lots>,
    sources: Vec<Rc<Source>>,
    _mode: ThreadDeterministic,
    _world: World,
}

impl ProofCity {
    /// Opens the freight city on this thread. `deterministic` runs it as a replay does (a bound provider's trips run
    /// inline); otherwise as a player's run, with the trip worker forced on.
    pub fn open(deterministic: bool) -> ProofCity {
        ProofCity::open_with(deterministic, ProofTrip::Freight)
    }

    /// Opens the city with `trip` on this thread, as [`ProofCity::open`] does.
    pub fn open_with(deterministic: bool, trip: ProofTrip) -> ProofCity {
        let (road_type, rail_type, purpose, sides) = trip.layout();
        let lots = Rc::new(Lots::default());
        let world = World::builder()
            .city(FakeCity::new().with_size(128.0, 128.0).rc())
            .lot_manager(lots.clone())
            .neighbors_sim(Rc::new(Neighbors))
            .ordinance_sim(Rc::new(Ordinances))
            .build();
        let mode = deterministic_on_this_thread(deterministic);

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
        let road = |x: i32, z: i32, kind: u8| {
            let info = sim.add_network_info(ROAD_NETWORK.wrap::<i32>(), x, z);
            let mut n = info.borrow_mut();
            (n.network_type, n.capacity_inverse, n.damage_penalty) = (kind, 1.0, 0.0);
        };
        let rail = |x: i32, z: i32| {
            let info = sim.add_network_info(RAIL_NETWORK.wrap::<i32>(), x, z);
            let mut n = info.borrow_mut();
            (n.network_type, n.capacity_inverse, n.damage_penalty) = (0, 1.0, 0.0);
        };
        // A step out of the cell west of (x, z) eastward and, for a round trip, the mirror step back west out of the
        // cell east of it.
        let step = |x: i32, z: i32, travel: i32| {
            for &side in sides {
                let cell = if side == EAST { x } else { x + 1 };
                for from in 0..4 {
                    sim.full_set_path_node_connection(cell, z, from, side, travel);
                }
            }
        };
        // Route A: road cells (2..=5, 4), a station at X1 and X2 (rail and road), rail between X1 and X2.
        for x in 2..=5 {
            road(x, ROW_A, KIND_A);
        }
        rail(X1.0, X1.1);
        rail(X2.0, X2.1);
        step(2, ROW_A, road_type);
        step(X1.0, X1.1, rail_type);
        step(X2.0, X2.1, road_type);
        // Route B: road cells (2..=5, 3), road steps between (2, 3) and (5, 3).
        for x in 2..=5 {
            road(x, ROW_B, KIND_B);
        }
        for x in 2..=4 {
            step(x, ROW_B, road_type);
        }
        *sim.traffic_grids.borrow_mut() = (0..6).map(|_| grid::<f32>(0.0)).collect();
        let switches = grid::<u32>(0);
        for (id, (x, z)) in SWITCH_IDS.into_iter().zip([X1, X2]) {
            switches.get_grid_data()[x.wrap::<usize>()][z.wrap::<usize>()].set(id);
            let ts = TransitSwitch { entry_cost_factor: 1.0, capacity: 100.0, ..TransitSwitch::default() };
            sim.transit_switches.borrow_mut().insert(id, ts);
        }
        *sim.transit_switch_key_grid.borrow_mut() = Some(switches);
        *sim.trip_length_map.borrow_mut() = Some(grid::<u8>(0));
        for edge in &sim.neighbor_edges {
            *edge.borrow_mut() = (0..SIDE)
                .map(|_| NeighborEdgeEntry { capacity_bits: 1.0f32.to_bits(), ..NeighborEdgeEntry::default() })
                .collect();
        }
        THREAD_STATE.with(|tls| {
            let mut speeds = tls.inverse_maximum_speed.borrow_mut();
            speeds[road_type.wrap::<usize>()][usize::from(KIND_A)] = TRUCK_A_COST;
            speeds[road_type.wrap::<usize>()][usize::from(KIND_B)] = TRUCK_B_COST;
            speeds[rail_type.wrap::<usize>()][0] = RAIL_COST;
            let mut affected = tls.travel_type_affected_by_traffic.borrow_mut();
            affected[road_type.wrap::<usize>()] = false;
            affected[rail_type.wrap::<usize>()] = false;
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
        sim.put_trip_scale(10_000.0);
        sim.put_transit_switch_entry_cost_value(0.5);
        *sim.mode_stats_590.borrow_mut() = vec![0; 9];
        *sim.mode_stats_5a8.borrow_mut() = vec![0; 9];

        let holder: Rc<dyn PropertyHolderInterface> = PropertyHolder::new().into_rc();
        set_trip_capacity(&*holder, u32::from(purpose), 400);
        let mut flags = vec![vec![0u8; side + 2]; side + 2];
        let (x1, z1, x2, z2) = LOT;
        for x in x1..=x2 {
            for z in z1..=z2 {
                flags[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()] = 1 << purpose;
            }
        }
        lots.0.borrow_mut().push(Rc::new(Lot { rect: GridRect { x1, y1: z1, x2, y2: z2 }, holder }));
        *sim.commute_bits_grid.borrow_mut() = flags;
        for kind in 0..4 {
            PathFinderTrafficSim::set_destination_count(&*sim, kind, u32::from(kind == usize::from(purpose)));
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
        let waiting = Rc::new(TripData {
            value_30: 1,
            byte_34: purpose,
            byte_37: TRIP_REROUTE,
            short_38: LOT.2.wrap::<i16>(),
            short_3a: LOT.3.wrap::<i16>(),
            ..TripData::default()
        });
        let (x1, z1, x2, z2) = SOURCE;
        let rect = GridRect { x1, y1: z1, x2, y2: z2 };
        let sources = vec![Rc::new(Source { rect, trips: Rc::new(RefCell::new(vec![waiting])) })];
        let it = TrafficSourceIterator::default();
        it.lots_done.set(1);
        *it.connections.borrow_mut() =
            sources.iter().map(|s| Rc::new(Feed(s.clone())) as Rc<dyn NeighborConnectionInterface>).collect();
        *sim.traffic_source_iterator.borrow_mut() = Some(Box::new(it));
        sim.put_need_next_source(1);
        sim.put_path_search_state(0);
        if !deterministic {
            sim.force_trip_worker(Some(true));
        }
        ProofCity { sim, lots, sources, _mode: mode, _world: world }
    }

    /// The simulator.
    pub fn sim(&self) -> &TrafficSimulator {
        &self.sim
    }

    /// Runs a re-route pass from the first source to its end, with work calls of `ms` each. The bound provider (or the
    /// one the app offered, which the first call binds) answers its eligible legs.
    ///
    /// # Panics
    /// When the pass does not end within 60 s.
    pub fn reroute(&self, ms: f32) {
        self.sim.traffic_source_iterator.borrow().as_ref().expect("an iterator").connection_index.set(0);
        self.sim.put_need_next_source(1);
        self.sim.put_path_search_state(0);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let timer = LimitTimer::start_ms(ms);
            if self.sim.work_on_re_route_trips(&timer) {
                return;
            }
            assert!(Instant::now() < deadline, "the re-route pass does not end");
            std::thread::yield_now();
        }
    }

    /// Puts every trip back to waiting for a re-route, keeping what the network and the lot got.
    pub fn mark_all_for_reroute(&self) {
        for s in &self.sources {
            for t in s.trips.borrow_mut().iter_mut() {
                Rc::make_mut(t).byte_37 = TRIP_REROUTE;
            }
        }
    }

    /// The outward and return routes of every trip, as compressed routes, in source order.
    pub fn routes(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.sources
            .iter()
            .flat_map(|s| s.trips.borrow().iter().map(|t| (t.vec_0.clone(), t.vec_18.clone())).collect::<Vec<_>>())
            .collect()
    }

    /// The state of every trip (`trip_engine::TRIP_*`), in source order.
    pub fn trip_states(&self) -> Vec<u8> {
        self.sources.iter().flat_map(|s| s.trips.borrow().iter().map(|t| t.byte_37).collect::<Vec<_>>()).collect()
    }

    /// The traffic the passes put on transit network `network` at cell `(x, z)`.
    pub fn traffic(&self, network: usize, x: i32, z: i32) -> f32 {
        self.sim.traffic_grids.borrow()[network].get_grid_data()[x.wrap::<usize>()][z.wrap::<usize>()].get()
    }

    /// The route link bound to the simulator, if any.
    pub fn link(&self) -> Option<LinkReport> {
        let link = self.sim.route_seam()?;
        let mut l = route_seam::lock(&link);
        let system = l.system();
        let paused = l.paused().map(str::to_owned);
        let revision = l.projection().map(projection::pages::Projection::revision);
        let s = *l.stats_mut();
        Some(LinkReport {
            system,
            requests: s.requests,
            delegated: s.delegated,
            invalid: s.invalid,
            native_searches: s.native_searches,
            stale: s.stale,
            reconciled_applies: s.reconciled_applies,
            paused_legs: s.paused_legs,
            publishes: s.publishes,
            paused,
            revision,
        })
    }

    /// Unbinds the route link and stops the trip worker, as the city closing does.
    pub fn close(&self) {
        self.sim.stop_trip_worker();
        self.sim.bind_route_seam(None);
    }

    /// Everything the passes wrote.
    pub fn digest(&self) -> CityDigest {
        let s = &*self.sim;
        let cells = |g: &Rc<dyn SimGridInterface<f32>>| -> Vec<u32> {
            g.get_grid_data().iter().flat_map(|row| row.iter().map(|c| c.get().to_bits())).collect()
        };
        let mut edge_densities: Vec<(u32, String)> =
            s.edge_densities.borrow().iter().map(|(k, v)| (*k, format!("{k}: {v:?}"))).collect();
        edge_densities.sort_unstable_by_key(|e| e.0);
        let lots = self.lots.0.borrow();
        CityDigest {
            trips: self
                .sources
                .iter()
                .flat_map(|src| src.trips.borrow().iter().map(|t| format!("{t:?}")).collect::<Vec<_>>())
                .collect(),
            traffic: s.traffic_grids.borrow().iter().map(cells).collect(),
            edge_densities: edge_densities.into_iter().map(|e| e.1).collect(),
            capacities: lots
                .iter()
                .map(|l| std::array::from_fn(|k| get_trip_capacity(&*l.holder, 4 + k.wrap::<u32>())))
                .collect(),
            destinations: s.commute_bits_grid.borrow().clone(),
            statistics: vec![
                u64::from(s.trip_length_sum().to_bits()),
                u64::from(s.trip_length_count()),
                u64::from(s.sum_878_f32().to_bits()),
                u64::from(s.count_87c()),
                s.route_cost_sum().to_bits(),
            ],
            counters: (0..24).map(|i| s.trip_counter(i)).collect(),
        }
    }
}

/// The cells of a compressed route of the proof city and the travel type it leaves each with (the arrival cell repeats
/// the last type), in travel order. The proof city's routes are runs of adjacent steps.
///
/// # Panics
/// On a route that is not a start cell followed by direction runs.
#[must_use]
pub fn route_cells(route: &[u8]) -> Vec<(i32, i32, u8)> {
    let (mut ty, mut x, mut z) = (route[0] & 0x3f, i32::from(route[1]), i32::from(route[2]));
    let mut cells = vec![(x, z, ty)];
    let mut i = 3;
    while i < route.len() {
        assert_eq!(route[i] & 0xc0, 0x40, "a direction run");
        ty = route[i] & 0x3f;
        let run = route[i + 1];
        for step in 0..run {
            let dir = usize::from(route[i + 2 + usize::from(step >> 2)] >> ((step & 3) * 2) & 3);
            x += crate::path_finder::K_DX[dir];
            z += crate::path_finder::K_DZ[dir];
            cells.push((x, z, ty));
        }
        i += 2 + usize::from(run >> 2) + usize::from(run & 3 != 0);
    }
    cells
}

/// Whether a route port the app offered waits for the next pass to bind it (taken at the start of a work call).
pub fn offered_port_waits() -> bool {
    let port = av_mods::provider::take_route_port();
    let waits = port.is_some();
    av_mods::provider::offer_route_port(port);
    waits
}
