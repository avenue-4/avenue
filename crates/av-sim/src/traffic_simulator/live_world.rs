//! The live traffic simulator as a [`TripWorld`]: the trip phase reads and writes the simulator's own
//! fields, the traffic sources' trip lists, the lots' and neighbor connections' properties, and the path
//! finders the simulator owns, in the same order as before the engine existed.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::*;
use avenue_mod_api::{CommuteTripEvent, TripGoalCostEvent};
use framework::cast::*;

use super::trip_engine::{
    FILTER_DESTINATION_FLAGS, FILTER_END_RECT, FREIGHT_TRAVEL_TYPES, Leg, PERSON_TRAVEL_TYPES, SETTING_CONTINUE,
    SETTING_ONE_WAY, TripClock, TripCounter, TripGoal, TripScalars, TripSearchSetup, TripTravel, TripWorld,
};
use super::{
    PROP_NEIGHBOR_CONNECTION_CAPACITY, PROP_NEIGHBOR_TRIPS, TimedLoop, TrafficSimulator, TransitSwitch, TunnelInfo,
    get_trip_capacity, prop_u32s, remaining_work_ms, set_trip_capacity,
};
use crate::land_value_simulator::TimerHistory;
use crate::path_finder::{
    LiveWorld, PathFerryTerminal, PathFinderNeighborConnection, PathFinderNetworkInfo, PathFinderTrafficSim, PathWorld,
};

/// A destination handed out by [`LiveTripWorld`]: an index into the lots, pools and neighbor
/// connections it looked up since its last [`PathWorld::enter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveTripDest(u32);

/// One destination [`LiveTripWorld`] looked up: the lot (none for a pool or a connection) and its
/// property holder.
struct DestEntry {
    lot: Option<Rc<dyn LotInterface>>,
    holder: Option<Rc<dyn PropertyHolderInterface>>,
}

/// A trip list of a traffic source.
type TripList = Rc<RefCell<Vec<Rc<TripData>>>>;

/// The live simulator as the trip phase sees it.
pub struct LiveTripWorld<'a> {
    sim: &'a TrafficSimulator,
    /// What does not depend on the simulator (tunables, community fixes, ordinances, clock, mods).
    globals: LiveWorld,
    /// The destinations handed out since the last [`PathWorld::enter`], indexed by [`LiveTripDest`].
    dests: RefCell<Vec<DestEntry>>,
    /// The source the source iterator handed out last, held until the next one.
    iterated: Option<Rc<dyn TrafficSource>>,
    /// The source a single-source call works on, instead of the trip parameters' source.
    given: Option<&'a dyn TrafficSource>,
    /// The open source and its trip list.
    open: Option<Rc<dyn TrafficSource>>,
    trips: Option<TripList>,
}

impl<'a> LiveTripWorld<'a> {
    /// The world of `sim`, working on the trip parameters' source.
    pub fn new(sim: &'a TrafficSimulator) -> Self {
        Self {
            sim,
            globals: LiveWorld::new(),
            dests: RefCell::new(Vec::new()),
            iterated: None,
            given: None,
            open: None,
            trips: None,
        }
    }

    /// The world of `sim`, working on `source` (its trip list is open).
    pub fn for_source(sim: &'a TrafficSimulator, source: &'a dyn TrafficSource) -> Self {
        let trips = Some(source.get_trip_data_list());
        Self { given: Some(source), trips, ..Self::new(sim) }
    }

    fn register(
        &self,
        lot: Option<Rc<dyn LotInterface>>,
        holder: Option<Rc<dyn PropertyHolderInterface>>,
    ) -> LiveTripDest {
        let mut dests = self.dests.borrow_mut();
        let id = u32::try_from(dests.len()).expect("trip world: destination table overflow");
        dests.push(DestEntry { lot, holder });
        LiveTripDest(id)
    }

    fn holder(&self, dest: LiveTripDest) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.dests.borrow()[dest.0 as usize].holder.clone()
    }

    /// The path finder of `leg`.
    fn path_finder(&self, leg: Leg) -> Rc<dyn PathFinderInterface> {
        let slot = match leg {
            Leg::Outward => &self.sim.path_finder_outward,
            Leg::Return => &self.sim.path_finder_return,
        };
        slot.borrow().clone().expect("the traffic simulator has no trip path finder")
    }

    /// The trip parameters' path finders, which a trip setup configures.
    fn standard_path_finders(&self) -> (Rc<dyn PathFinderInterface>, Rc<dyn PathFinderInterface>) {
        let p = self.sim.standard_trip_params.borrow();
        let up = |w: &Option<std::rc::Weak<dyn PathFinderInterface>>| {
            w.as_ref().and_then(std::rc::Weak::upgrade).expect("the trip parameters have no path finder")
        };
        (up(&p.path_finder_a), up(&p.path_finder_b))
    }

    fn trip_list(&self) -> &TripList {
        self.trips.as_ref().expect("trip world: no traffic source is open")
    }
}

impl PathWorld for LiveTripWorld<'_> {
    type Dest = LiveTripDest;

    fn enter(&mut self) {
        self.dests.get_mut().clear();
    }

    fn leave(&mut self) {
        self.dests.get_mut().clear();
    }

    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        PathFinderTrafficSim::cell_word(self.sim, cell, word)
    }

    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16 {
        PathFinderTrafficSim::rail_prior_word(self.sim, cell, travel_type, edge)
    }

    fn prior_policy(&self) -> super::prior_groups::PriorPolicy {
        self.sim.prior_policy.get()
    }

    fn cell_flags(&self, cell: usize) -> u8 {
        PathFinderTrafficSim::cell_flags(self.sim, cell)
    }

    fn network_info(&self, network: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        PathFinderTrafficSim::get_network_info(self.sim, network, x, z)
    }

    fn network_traffic(&self, network: u32, x: i32, z: i32) -> f32 {
        PathFinderTrafficSim::network_traffic(self.sim, network, x, z)
    }

    fn set_network_traffic(&mut self, network: u32, x: i32, z: i32, value: f32) {
        PathFinderTrafficSim::set_network_traffic(self.sim, network, x, z, value);
    }

    fn network_traffic_enabled(&self, travel_type: usize) -> bool {
        PathFinderTrafficSim::network_traffic_enabled(self.sim, travel_type)
    }

    fn inverse_maximum_speed(&self, travel_type: usize, kind: usize) -> f32 {
        self.globals.inverse_maximum_speed(travel_type, kind)
    }

    fn travel_type_affected_by_traffic(&self, travel_type: usize) -> bool {
        self.globals.travel_type_affected_by_traffic(travel_type)
    }

    fn congestion_to_inverse_speed(&self, congestion: f32) -> f32 {
        self.globals.congestion_to_inverse_speed(congestion)
    }

    fn travel_type_cost(&self, travel_type: usize) -> f32 {
        PathFinderTrafficSim::travel_type_cost(self.sim, travel_type)
    }

    fn add_route_cost(&mut self, cost: f32) {
        self.sim.put_route_cost_sum(f64::from(cost) + self.sim.route_cost_sum());
    }

    fn transit_switch_at(&self, x: i32, z: i32) -> u32 {
        PathFinderTrafficSim::transit_switch_at(self.sim, x, z)
    }

    fn transit_switch_entry_cost(&self, id: u32) -> f32 {
        PathFinderTrafficSim::transit_switch_entry_cost(self.sim, id)
    }

    fn add_transit_switch_traffic(&mut self, id: u32, amount: f32) {
        PathFinderTrafficSim::add_transit_switch_traffic(self.sim, id, amount);
    }

    fn tunnel_at(&self, key: u32) -> Option<TunnelInfo> {
        PathFinderTrafficSim::tunnel_at(self.sim, key)
    }

    fn ferry_terminal_at(&self, key: u32) -> Option<PathFerryTerminal> {
        PathFinderTrafficSim::ferry_terminal_at(self.sim, key)
    }

    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        PathFinderTrafficSim::neighbor_connections(self.sim)
    }

    fn neighbor_connection_cost(&self, x: i32, z: i32) -> Option<f32> {
        PathFinderTrafficSim::get_traffic_neighbor_connection(self.sim, x, z)
    }

    fn neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32 {
        PathFinderTrafficSim::get_neighbor_connection_inner_cell(self.sim, x, z, ox, oz)
    }

    fn add_edge_density(&mut self, key: u32, from: usize, to: usize, amount: u32) {
        PathFinderTrafficSim::with_edge_density(self.sim, key, &mut |d: &mut [[u16; 4]; 4]| {
            let v = u32::from(d[from][to]).wrapping_add(amount);
            d[from][to] = if v >= 0xffff { 0xffff } else { v.trunc::<u16>() };
        });
    }

    fn destination_count(&self, kind: usize) -> u32 {
        PathFinderTrafficSim::destination_count(self.sim, kind)
    }

    fn set_destination_count(&mut self, kind: usize, value: u32) {
        PathFinderTrafficSim::set_destination_count(self.sim, kind, value);
    }

    fn destination_flags(&self, xi: usize, zi: usize) -> u8 {
        PathFinderTrafficSim::destination_flags(self.sim, xi, zi)
    }

    fn set_destination_flags(&mut self, xi: usize, zi: usize, value: u8) {
        PathFinderTrafficSim::set_destination_flags(self.sim, xi, zi, value);
    }

    fn lot_at(&self, x: i32, z: i32) -> Option<LiveTripDest> {
        let lot = ctx().lot_manager().get_lot(x, z, false)?;
        let holder = lot.as_property_holder();
        Some(self.register(Some(lot), holder))
    }

    fn lot_bounding_rect(&self, lot: LiveTripDest, rect: &mut GridRect<i32>) {
        let dests = self.dests.borrow();
        let lot = dests[lot.0 as usize].lot.as_ref().expect("trip world: the destination is not a lot");
        lot.get_bounding_rect(rect);
    }

    fn neighbor_pool(&self, travel_type: i32, x: i32, z: i32) -> Option<LiveTripDest> {
        let holder = TrafficSimulator::get_neighbor_pool_property_holder(self.sim, travel_type, x, z)?;
        Some(self.register(None, Some(holder)))
    }

    fn max_trip_capacity(&self, dest: LiveTripDest, kind: u32) -> u32 {
        <TrafficSimulator as TrafficSimulatorInterface>::get_max_trip_capacity(
            self.sim,
            self.holder(dest).as_ref(),
            kind,
        )
        .cast_unsigned()
    }

    fn used_trip_capacity(&self, dest: LiveTripDest, kind: u32) -> u32 {
        let holder = self.holder(dest).expect("trip world: the destination has no property holder");
        get_trip_capacity(&*holder, kind.wrapping_add(4)).cast_unsigned()
    }

    fn occupant_filter_matches(&self, lo: [i32; 2], hi: [i32; 2]) -> bool {
        self.globals.occupant_filter_matches(lo, hi)
    }

    fn default_starting_costs(&self) -> [f32; 9] {
        PathFinderTrafficSim::default_starting_costs(self.sim)
    }

    fn start_ring_count(&self) -> u32 {
        PathFinderTrafficSim::start_ring_count(self.sim)
    }

    fn strike_state(&self) -> u32 {
        PathFinderTrafficSim::f96c(self.sim)
    }

    fn travel_type_ends_in_cell(&self, travel_type: usize) -> bool {
        PathFinderTrafficSim::travel_type_ends_in_cell(self.sim, travel_type)
    }

    fn path_heuristic_weight(&self) -> f32 {
        PathFinderTrafficSim::path_heuristic_weight(self.sim)
    }

    fn carpool_ordinance_on(&self) -> bool {
        self.globals.carpool_ordinance_on()
    }

    fn clock_now(&self) -> u64 {
        self.globals.clock_now()
    }

    fn millisecs_to_cycles_coeff(&self) -> f32 {
        self.globals.millisecs_to_cycles_coeff()
    }

    fn timer_history(&self) -> [i32; 2] {
        self.globals.timer_history()
    }

    fn set_timer_history(&mut self, history: [i32; 2]) {
        self.globals.set_timer_history(history);
    }

    fn mods_active(&self) -> bool {
        self.globals.mods_active()
    }

    fn trip_goal_cost(&self, event: impl FnOnce() -> TripGoalCostEvent) -> Option<f32> {
        self.globals.trip_goal_cost(event)
    }

    fn commute_trip(&self, event: impl FnOnce() -> CommuteTripEvent) {
        self.globals.commute_trip(event);
    }

    fn trace_day(&self) -> i32 {
        self.globals.trace_day()
    }

    fn trace_clock_reads(&self) -> u64 {
        self.globals.trace_clock_reads()
    }
}

impl TripWorld for LiveTripWorld<'_> {
    fn map_rect(&self) -> GridRect<i32> {
        let s = self.sim;
        GridRect { x1: s.min_cell_x(), y1: s.min_cell_z(), x2: s.max_cell_x_2f0.get(), y2: s.max_cell_z_2f4.get() }
    }

    fn cell_shift(&self) -> u32 {
        self.sim.cell_shift()
    }

    fn highway_return_bounds(&self) -> (i32, i32) {
        (self.sim.max_cell_x(), self.sim.max_cell_z())
    }

    fn road_driving_side(&self) -> bool {
        match ::av_win::controls::value_support::language_utility() {
            Some(u) => u.get_language_road_driving_side(),
            None => true,
        }
    }

    fn neighbor_edge_mask(&self, x: i32, z: i32) -> Option<u16> {
        let (side, idx) = if x < 0 {
            (0, z)
        } else if self.sim.max_cell_x_2f0.get() < x {
            (2, z)
        } else if z < 0 {
            (1, x)
        } else {
            (3, x)
        };
        let v = self.sim.neighbor_edges[side].borrow();
        if v.is_empty() {
            return None;
        }
        let e = v.get(idx.wrap::<usize>()).expect("trip world: a cell past the map edge's entries");
        Some(u16::from(e.connection_mask_lo) | u16::from(e.connection_mask_hi) << 8)
    }

    fn dest_has_holder(&self, dest: LiveTripDest) -> bool {
        self.dests.borrow()[dest.0 as usize].holder.is_some()
    }

    fn set_used_trip_capacity(&mut self, dest: LiveTripDest, kind: u32, value: u32) {
        let holder = self.holder(dest).expect("trip world: the destination has no property holder");
        set_trip_capacity(&*holder, kind.wrapping_add(4), value);
    }

    fn neighbor_connection(&self, travel_type: i32, x: i32, z: i32) -> Option<LiveTripDest> {
        let connection = self.sim.get_neighbor_connection(travel_type, x, z)?;
        Some(self.register(None, connection.as_isc_property_holder()))
    }

    fn add_neighbor_trips(&mut self, connection: LiveTripDest, purpose: u8, travel_type: u8, count: u32) {
        let holder = self.holder(connection).expect("trip world: the neighbor connection has no property holder");
        let id = PROP_NEIGHBOR_TRIPS.wrapping_add(u32::from(purpose));
        let mut v = Vec::new();
        if !prop_u32s(&*holder, id, &mut v) {
            v.resize(9, 0);
        }
        let i = usize::from(travel_type);
        v[i] = v[i].wrapping_add(count);
        ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&*holder, id, &v);
    }

    fn set_neighbor_trip_length(&mut self, x: i32, z: i32, length: f32) {
        let ns = ctx().neighbors_sim();
        for t in 0..=12u32 {
            if let Some(c) = ns.find_connection(NeighborsSimulator_ConnectionType(t), x, z) {
                let h = c.as_isc_property_holder().expect("trip world: the neighbor connection has no property holder");
                ::av_lib::property::PropertyHelp::set_property_value_float32(
                    &*h,
                    PROP_NEIGHBOR_CONNECTION_CAPACITY,
                    length,
                );
                return;
            }
        }
    }

    fn fill_trip_length(&mut self, rect: GridRect<i32>, value: u8) {
        let grid = self.sim.trip_length_map.borrow().clone().expect("the traffic simulator has no trip length map");
        let rows = grid.get_grid_data();
        let mut x = rect.x1;
        while x <= rect.x2 {
            let mut z = rect.y1;
            while z <= rect.y2 {
                rows[x.wrap::<usize>()][z.wrap::<usize>()].set(value);
                z += 1;
            }
            x += 1;
        }
    }

    fn route_transit_switch(&mut self, id: u32, load: Option<f32>) -> f32 {
        let mut m = self.sim.transit_switches.borrow_mut();
        let ts = m.get_or_insert_with(id, TransitSwitch::default);
        if let Some(amount) = load {
            ts.traffic_load_bits = (f32::from_bits(ts.traffic_load_bits) + amount).to_bits();
        }
        ts.value_3c
    }

    fn add_transit_switch_cost(&mut self, cost: f32) {
        self.sim.put_transit_switch_cost_sum(f64::from(cost) + self.sim.transit_switch_cost_sum());
    }

    fn ferry_use_factor(&self) -> f32 {
        self.sim.ferry_use_factor()
    }

    fn ferry_at_first_end(&self, key: u32) -> Option<usize> {
        self.sim.ferry_by_first_end.borrow().get(&key).copied()
    }

    fn ferry_at_second_end(&self, key: u32) -> Option<usize> {
        self.sim.ferry_by_second_end.borrow().get(&key).copied()
    }

    fn ferry_first_end_key(&self, terminal: usize) -> u32 {
        self.sim.end_key(&self.sim.ferry_terminals.borrow()[terminal].end_cells, 0)
    }

    fn ferry_neighbor_link(&self, terminal: usize, x: i16, z: i16) -> Option<usize> {
        self.sim.ferry_terminals.borrow()[terminal]
            .neighbor_links
            .iter()
            .position(|l| (l.conn_x == x && l.conn_z == z) || (l.edge_x == x && l.edge_z == z))
    }

    fn ferry_terminal_link(&self, terminal: usize, other_key: u32) -> Option<usize> {
        self.sim.ferry_terminals.borrow()[terminal].terminal_links.iter().position(|l| l.other_key == other_key)
    }

    fn add_ferry_use(&mut self, terminal: usize, amount: u16) {
        let mut terms = self.sim.ferry_terminals.borrow_mut();
        let t = &mut terms[terminal];
        t.use_count_cur = t.use_count_cur.wrapping_add(amount);
    }

    fn add_ferry_neighbor_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16) {
        let mut terms = self.sim.ferry_terminals.borrow_mut();
        let l = &mut terms[terminal].neighbor_links[link];
        l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
        l.use_back_cur = l.use_back_cur.wrapping_add(back);
    }

    fn add_ferry_terminal_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16) {
        let mut terms = self.sim.ferry_terminals.borrow_mut();
        let l = &mut terms[terminal].terminal_links[link];
        l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
        l.use_back_cur = l.use_back_cur.wrapping_add(back);
    }

    /// Makes the same path finder calls, in the same order, as the trip setup always did.
    fn configure_trip_search(&mut self, setup: &TripSearchSetup) {
        let (pf, back) = self.standard_path_finders();
        pf.set_traffic_density(setup.density);
        match setup.goal {
            TripGoal::Place(rect) => {
                pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(FILTER_END_RECT));
                pf.set_end_rect(rect);
            }
            TripGoal::Destinations(flag) => {
                pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(FILTER_DESTINATION_FLAGS));
                pf.clear_all_destination_flags();
                pf.set_destination_flag(PathFinder_DestinationFlag(flag));
            }
        }
        pf.set_max_work_time(setup.max_work_time_ms);
        back.set_max_work_time(setup.max_work_time_ms);
        pf.set_start_rect(setup.start_rect);
        pf.clear_all_flags();
        pf.clear_all_travel_type_flags();
        pf.set_starting_cost_array(None);
        pf.set_max_trip_length(setup.max_trip_length);
        match setup.travel {
            TripTravel::Person { split, start_types, costs } => {
                if split {
                    pf.set_flag(PathFinder_TripSettings(SETTING_CONTINUE));
                }
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(PERSON_TRAVEL_TYPES), false);
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(start_types), true);
                if let Some(costs) = costs {
                    pf.set_starting_cost_array(Some(&costs));
                }
            }
            TripTravel::Freight => {
                pf.set_flag(PathFinder_TripSettings(SETTING_ONE_WAY));
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(FREIGHT_TRAVEL_TYPES), true);
            }
            TripTravel::Other => {}
        }
    }

    fn find_path(&mut self, leg: Leg) -> i32 {
        self.path_finder(leg).find_path()
    }

    fn end_cell(&self, leg: Leg) -> (i32, i32) {
        let (mut x, mut z) = (0i32, 0i32);
        self.path_finder(leg).get_end_cell(&mut x, &mut z);
        (x, z)
    }

    fn compressed_route(&self, leg: Leg, route: &mut Vec<u8>, travel_types: &mut u32) {
        self.path_finder(leg).get_compressed_route(route, travel_types);
    }

    fn was_trip_reversible(&self, leg: Leg) -> bool {
        self.path_finder(leg).was_trip_reversible()
    }

    fn traffic_arrived(&self, leg: Leg) -> u32 {
        self.path_finder(leg).get_traffic_arrived().cast_unsigned()
    }

    fn trip_length(&self, leg: Leg) -> f32 {
        self.path_finder(leg).get_trip_length()
    }

    fn start_rect(&self, leg: Leg) -> GridRect<i32> {
        self.path_finder(leg).raw_start_rect()
    }

    fn set_start_rect(&mut self, leg: Leg, rect: GridRect<i32>) {
        self.path_finder(leg).set_start_rect(rect);
    }

    fn set_end_rect(&mut self, leg: Leg, rect: GridRect<i32>) {
        self.path_finder(leg).set_end_rect(rect);
    }

    fn clear_all_flags(&mut self, leg: Leg) {
        self.path_finder(leg).clear_all_flags();
    }

    fn set_flag(&mut self, leg: Leg, setting: u32) {
        self.path_finder(leg).set_flag(PathFinder_TripSettings(setting));
    }

    fn set_traffic_density(&mut self, leg: Leg, density: u32) {
        self.path_finder(leg).set_traffic_density(density);
    }

    fn set_destination_filter(&mut self, leg: Leg, filter: u32) {
        self.path_finder(leg).set_trip_destination_filter(PathFinder_TripDestinationFilter(filter));
    }

    fn goal_travel_type(&self, leg: Leg) -> u8 {
        self.path_finder(leg).raw_goal_travel_type()
    }

    fn travel_types(&self, leg: Leg) -> (u16, u16) {
        self.path_finder(leg).raw_travel_types()
    }

    fn set_travel_types(&mut self, leg: Leg, allowed: u16, start: u16) {
        self.path_finder(leg).set_raw_travel_types(allowed, start);
    }

    fn starting_costs(&self, leg: Leg) -> Option<[f32; 9]> {
        self.path_finder(leg).raw_starting_costs()
    }

    fn set_starting_costs(&mut self, leg: Leg, costs: Option<&[f32; 9]>) {
        self.path_finder(leg).set_starting_cost_array(costs);
    }

    fn transfer_cell(&self, leg: Leg) -> (u16, u16, u8) {
        self.path_finder(leg).raw_f112()
    }

    fn set_transfer_cell(&mut self, leg: Leg, cell: (u16, u16, u8)) {
        self.path_finder(leg).set_raw_f112(cell);
    }

    fn set_max_work_time(&mut self, leg: Leg, ms: u32) {
        self.path_finder(leg).set_max_work_time(ms);
    }

    fn reset_search(&mut self, leg: Leg) {
        self.path_finder(leg).reset();
    }

    fn need_next_source(&self) -> bool {
        self.sim.need_next_source() != 0
    }

    fn set_need_next_source(&mut self, value: bool) {
        self.sim.put_need_next_source(u8::from(value));
    }

    fn next_source(&mut self) -> bool {
        self.sim.next_trip_source(&mut self.iterated)
    }

    fn open_source(&mut self) {
        let source = self.sim.trip_source();
        self.trips = Some(source.get_trip_data_list());
        self.open = Some(source);
    }

    fn close_source(&mut self) {
        self.open = None;
        self.trips = None;
    }

    fn source_cells(&self) -> GridRect<i32> {
        match self.given {
            Some(source) => source.get_source_cells(),
            None => {
                let source = self.sim.standard_trip_params.borrow().traffic_source.clone();
                source.expect("the trip parameters have no traffic source").get_source_cells()
            }
        }
    }

    fn search_reset_requested(&self) -> bool {
        self.sim.reset_path_finders() != 0
    }

    fn clear_search_reset(&mut self) {
        self.sim.put_reset_path_finders(0);
    }

    fn search_progress(&self) -> i32 {
        self.sim.path_search_state()
    }

    fn set_search_progress(&mut self, value: i32) {
        self.sim.put_path_search_state(value);
    }

    fn round_trip(&self) -> bool {
        self.sim.round_trip() != 0
    }

    fn set_freight_trip(&mut self, freight: bool) {
        self.sim.put_freight_trip(i32::from(freight));
        self.sim.put_round_trip(u8::from(!freight));
    }

    fn trip_split(&self) -> bool {
        self.sim.trip_split_flag() != 0
    }

    fn set_trip_split(&mut self, value: bool) {
        self.sim.put_trip_split_flag(u8::from(value));
    }

    fn max_work_time_ms(&self) -> i32 {
        self.sim.max_work_time_ms()
    }

    fn set_max_work_time_ms(&mut self, ms: i32) {
        self.sim.put_max_work_time_ms(ms);
    }

    fn trip_scale(&self) -> f32 {
        self.sim.trip_scale()
    }

    fn initial_costs(&self, wealth: u8) -> [f32; 9] {
        match wealth {
            0 => *self.sim.initial_costs_f04.borrow(),
            1 => *self.sim.initial_costs_f28.borrow(),
            _ => *self.sim.initial_costs_ee0.borrow(),
        }
    }

    fn source_trip_len(&self) -> usize {
        self.trip_list().borrow().len()
    }

    fn trip(&self, i: usize) -> TripData {
        (*self.trip_list().borrow()[i]).clone()
    }

    fn trip_scalars(&self, i: usize) -> TripScalars {
        TripScalars::of(&self.trip_list().borrow()[i])
    }

    fn set_trip(&mut self, i: usize, trip: TripData) {
        *Rc::make_mut(&mut self.trip_list().borrow_mut()[i]) = trip;
    }

    fn insert_trip(&mut self, i: usize, trip: TripData) {
        self.trip_list().borrow_mut().insert(i, Rc::new(trip));
    }

    fn remove_trip(&mut self, i: usize) {
        self.trip_list().borrow_mut().remove(i);
    }

    fn set_trip_count_of(&mut self, i: usize, count: u32) {
        Rc::make_mut(&mut self.trip_list().borrow_mut()[i]).value_30 = count;
    }

    fn set_trip_flags(&mut self, i: usize, flags: u8) {
        Rc::make_mut(&mut self.trip_list().borrow_mut()[i]).byte_36 = flags;
    }

    fn count_trip(&mut self, counter: TripCounter) {
        let slot = counter.index();
        self.sim.put_trip_counter(slot, self.sim.trip_counter(slot).wrapping_add(1));
    }

    fn add_attempted_trips(&mut self, purpose: usize, count: u32) {
        let mut w = self.sim.trip_book();
        w[3 + purpose] = w[3 + purpose].wrapping_add(count);
        self.sim.put_trip_book(w);
    }

    fn add_routed_trips(&mut self, purpose: usize, count: u32) {
        let mut w = self.sim.trip_book();
        w[6 + purpose] = w[6 + purpose].wrapping_add(count);
        self.sim.put_trip_book(w);
    }

    fn routed_length_sum(&self) -> f32 {
        self.sim.trip_length_sum()
    }

    fn set_routed_length_sum(&mut self, value: f32) {
        self.sim.put_trip_length_sum(value);
    }

    fn add_routed_length_count(&mut self, count: u32) {
        self.sim.put_trip_length_count(self.sim.trip_length_count().wrapping_add(count));
    }

    fn freight_length_sum(&self) -> f32 {
        self.sim.sum_878_f32()
    }

    fn set_freight_length_sum(&mut self, value: f32) {
        self.sim.put_sum_878_f32(value);
    }

    fn add_freight_length_count(&mut self, count: u32) {
        self.sim.put_count_87c(self.sim.count_87c().wrapping_add(count));
    }

    fn add_mode_trips(&mut self, travel_type: usize, count: u32) {
        let mut v = self.sim.mode_stats_5a8.borrow_mut();
        v[travel_type] = v[travel_type].wrapping_add(count);
    }

    fn finish_full_trips(&mut self) {
        std::mem::swap(&mut *self.sim.mode_stats_590.borrow_mut(), &mut *self.sim.mode_stats_5a8.borrow_mut());
    }
}

/// The time budget of a live work call: the limit timer, read at most every 1024 loop heads, with
/// the adaptive step of `history` (adapted again when the clock is dropped).
pub struct LiveTripClock<'t> {
    timed: TimedLoop,
    timer: &'t ::av_lib::limit_timer::LimitTimer,
}

impl<'t> LiveTripClock<'t> {
    pub fn new(history: &'static TimerHistory, timer: &'t ::av_lib::limit_timer::LimitTimer) -> Self {
        Self { timed: TimedLoop::start(history), timer }
    }
}

impl TripClock for LiveTripClock<'_> {
    fn time_up(&mut self) -> bool {
        self.timed.due() && self.timer.is_time_up()
    }

    fn remaining_ms(&mut self) -> i32 {
        remaining_work_ms(*self.timer)
    }
}
