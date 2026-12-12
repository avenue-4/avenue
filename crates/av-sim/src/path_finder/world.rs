//! The world a path search runs in.
//!
//! [`PathWorld`] is every read and write the search makes outside its own node pool and queue: the
//! traffic simulator's cell records, network grids, transit switches, tunnels, ferries, neighbor
//! connections, destination bits and counters, the destinations' trip capacities, the tunables, the
//! congestion curve, the community fix switches, the limit timer's clock and history, and the mod hooks.
//! [`super::PathFinderState`] reaches none of these any other way, so the same search code runs over the
//! live game ([`LiveWorld`]) or over a plain-data copy of it that may live on another thread.
//!
//! Destinations are typed handles ([`PathWorld::Dest`]) instead of shared property holders: the live
//! world hands out indices into a short-lived table of the lots and pools it looked up, and a copied
//! world can use plain indices into its own arrays.

use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};

use av_iface::prelude::ctx;
use av_iface::*;
use avenue_mod_api::{CommuteTripEvent, TripGoalCostEvent};
use framework::cast::*;

use super::{APPLY_TRAFFIC_ORDINANCE, PathFinderNeighborConnection, PathFinderNetworkInfo, PathFinderTrafficSim};
use crate::thread_state::THREAD_STATE;
use crate::traffic_simulator::TunnelInfo;
use crate::traffic_simulator::prior_groups::PriorPolicy;

/// What a ferry terminal offers the search: the travel types it carries and its links, without the
/// links' routes and use counters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathFerryTerminal {
    /// The travel types (bits 0..8) the ferry carries.
    pub transit_networks: u32,
    /// Links to the other terminals, in list order.
    pub terminal_links: Vec<PathFerryLink>,
    /// Links to neighbor cities, in list order.
    pub neighbor_links: Vec<PathFerryNeighborLink>,
}

/// A ferry link to another terminal of the city.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathFerryLink {
    /// The cell where a trip leaves the other terminal.
    pub other_exit_x: i16,
    pub other_exit_z: i16,
    /// The cost of the crossing.
    pub length: f32,
}

/// A ferry link to a neighbor city.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathFerryNeighborLink {
    /// The neighbor connection cell, just off the map.
    pub conn_x: i16,
    pub conn_z: i16,
    /// The map-edge cell the crossing ends at.
    pub edge_x: i16,
    pub edge_z: i16,
    /// The cost of the crossing.
    pub length: f32,
}

/// Everything a path search reads and writes outside its node pool and queue.
///
/// Reads take `&self` and writes `&mut self`, except the mod hooks: their events are built from the
/// search state while the world is borrowed, so they take `&self` too.
pub trait PathWorld {
    /// A destination the search may end at: a lot, or the pool of a neighbor connection. Only valid
    /// until the world's next [`PathWorld::leave`].
    type Dest: Copy;

    /// Called before a burst of queries (one path search, or one traffic application). A world backed
    /// by shared handles can resolve them here once. Calls do not nest.
    fn enter(&mut self) {}
    /// Called after that burst: handles resolved by [`PathWorld::enter`] and destinations handed out
    /// since are released.
    fn leave(&mut self) {}

    // Cell records.

    /// The u16 word `word` of cell record `cell`: words 0..=8 are the per travel type connection masks,
    /// 9..=17 the per travel type edge transitions, 18..=21 the previous-trip-connection words of the four
    /// entry sides, and 22 the flags byte with the byte after it.
    fn cell_word(&self, cell: usize, word: usize) -> u16;
    /// The previous-trip-connection word of entry side `edge` that the grouped travel type `travel_type`
    /// checks, from its group's own words ([`PathWorld::prior_policy`]).
    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16;
    /// The flags byte of cell record `cell`: 1 = a walk/subway switch, 2 = a tunnel end, 4 = a ferry
    /// terminal.
    fn cell_flags(&self, cell: usize) -> u8;

    // Networks and step costs.

    /// The record of transit network `network` at (x, z), if that network is there.
    fn network_info(&self, network: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo>;
    /// The traffic of transit network `network` at (x, z).
    fn network_traffic(&self, network: u32, x: i32, z: i32) -> f32;
    /// Writes the traffic of transit network `network` at (x, z).
    fn set_network_traffic(&mut self, network: u32, x: i32, z: i32, value: f32);
    /// Whether traffic of `travel_type` is added to its network's traffic grid.
    fn network_traffic_enabled(&self, travel_type: usize) -> bool;
    /// The inverse of the maximum speed of `travel_type` on a network piece of kind `kind`.
    fn inverse_maximum_speed(&self, travel_type: usize, kind: usize) -> f32;
    /// Whether congestion slows `travel_type` down.
    fn travel_type_affected_by_traffic(&self, travel_type: usize) -> bool;
    /// The congestion-to-inverse-speed curve evaluated at `congestion`.
    fn congestion_to_inverse_speed(&self, congestion: f32) -> f32;
    /// The cost per commuter of `travel_type`, summed into the route cost total.
    fn travel_type_cost(&self, travel_type: usize) -> f32;
    /// Adds a trip's route cost to the simulator's double-precision total.
    fn add_route_cost(&mut self, cost: f32);

    // Transit switches, tunnels, ferries and neighbor connections.

    /// The transit switch id at map cell (x, z), or 0 when there is none.
    fn transit_switch_at(&self, x: i32, z: i32) -> u32;
    /// The step cost of entering the transit switch `id`.
    fn transit_switch_entry_cost(&self, id: u32) -> f32;
    /// Adds `amount` to the traffic load of the transit switch `id`, creating its entry if missing.
    fn add_transit_switch_traffic(&mut self, id: u32, amount: f32);
    /// The tunnel whose end is the cell of table key `key`.
    fn tunnel_at(&self, key: u32) -> Option<TunnelInfo>;
    /// The ferry terminal whose first end is the cell of table key `key`.
    fn ferry_terminal_at(&self, key: u32) -> Option<PathFerryTerminal>;
    /// The ferry neighbor connections a trip starting off the map can seed from, in list order.
    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection>;
    /// The extra trip length of the neighbor connection at the off-map cell (x, z), if there is one.
    fn neighbor_connection_cost(&self, x: i32, z: i32) -> Option<f32>;
    /// Writes the map cell inside the neighbor connection at the off-map cell (x, z) into `ox` and `oz`.
    /// Returns -1 (outputs untouched) when there is none.
    fn neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32;
    /// Adds `amount` to entry `[from][to]` of the edge density table of `key` (a zeroed table is
    /// created if missing), saturating at 65535.
    fn add_edge_density(&mut self, key: u32, from: usize, to: usize, amount: u32);

    // Destinations.

    /// How many destinations carry destination bit `kind` (0..=3).
    fn destination_count(&self, kind: usize) -> u32;
    /// Writes that count.
    fn set_destination_count(&mut self, kind: usize, value: u32);
    /// The destination bits of the cell (xi - 1, zi - 1): the grid has a one-cell border.
    fn destination_flags(&self, xi: usize, zi: usize) -> u8;
    /// Writes those bits.
    fn set_destination_flags(&mut self, xi: usize, zi: usize, value: u8);
    /// The lot on map cell (x, z), hidden lots excluded.
    fn lot_at(&self, x: i32, z: i32) -> Option<Self::Dest>;
    /// Writes the cell rect of the lot `lot` (a destination from [`PathWorld::lot_at`]) into `rect`.
    fn lot_bounding_rect(&self, lot: Self::Dest, rect: &mut GridRect<i32>);
    /// The destination pool of the neighbor connection at the off-map cell (x, z) for `travel_type`.
    fn neighbor_pool(&self, travel_type: i32, x: i32, z: i32) -> Option<Self::Dest>;
    /// The trip capacity of `dest` for destination kind `kind`.
    fn max_trip_capacity(&self, dest: Self::Dest, kind: u32) -> u32;
    /// The trip capacity of `dest` already used for destination kind `kind`.
    fn used_trip_capacity(&self, dest: Self::Dest, kind: u32) -> u32;
    /// Whether any occupant on the cells from `lo` to `hi` (inclusive) passes the path finder's occupant
    /// filter (goal mode 2). Every occupant is offered to the filter, even after a match.
    fn occupant_filter_matches(&self, lo: [i32; 2], hi: [i32; 2]) -> bool;

    // Tunables and switches.

    /// The start cost of each travel type when the trip sets none.
    fn default_starting_costs(&self) -> [f32; 9];
    /// How many rings around the start rect the start nodes are taken from (0: none).
    fn start_ring_count(&self) -> u32;
    /// The transit strike state: at 1 only the travel types of mask 0x33 run, and travel type changes and
    /// ferries are off.
    fn strike_state(&self) -> u32;
    /// Whether a trip of `travel_type` may end at a map cell.
    fn travel_type_ends_in_cell(&self, travel_type: usize) -> bool;
    /// The weight of the distance estimate for the end-rect and standard-destination goal modes.
    fn path_heuristic_weight(&self) -> f32;
    /// Whether the ordinance [`APPLY_TRAFFIC_ORDINANCE`] is on: cars then carry 80% of a trip's commuters
    /// (carpooling).
    fn carpool_ordinance_on(&self) -> bool;
    /// Per start edge (west, north, east, south), the destination edges a neighbour commute may use: the rule in
    /// force ([`crate::extension::neighbor_commute_edges`]).
    fn neighbor_commute_edges(&self) -> [u8; 4] {
        crate::extension::with_rules(crate::extension::neighbor_commute_edges)
    }
    /// The previous-connection policy: the travel types checked and the group of words each reads. A world
    /// backed by the simulator reads the simulator's one revision; the default resolves the rules in force.
    fn prior_policy(&self) -> PriorPolicy {
        crate::extension::with_rules(PriorPolicy::resolve)
    }
    /// Whether an enacted Carpool Incentive cuts car volume: the rule in force, or not with community fix B0422
    /// ([`crate::extension::carpool_cuts_car_volume`]).
    fn carpool_cuts_car_volume(&self) -> bool {
        crate::extension::with_rules(|rules| crate::extension::carpool_cuts_car_volume(rules, false))
    }

    // The limit timer.

    /// One read of the limit timer's clock.
    fn clock_now(&self) -> u64;
    /// The limit timer's milliseconds-to-clock-units coefficient.
    fn millisecs_to_cycles_coeff(&self) -> f32;
    /// The path finder's limit timer history: the step added per closed node, and the running average.
    fn timer_history(&self) -> [i32; 2];
    /// Writes that history.
    fn set_timer_history(&mut self, history: [i32; 2]);

    // Mod hooks.

    /// Whether a mod is loaded.
    fn mods_active(&self) -> bool;
    /// A mod's cost for a found trip, if one answers. `event` is only built when a mod listens.
    fn trip_goal_cost(&self, event: impl FnOnce() -> TripGoalCostEvent) -> Option<f32>;
    /// Reports a finished search to the mods. `event` is only built when a mod listens.
    fn commute_trip(&self, event: impl FnOnce() -> CommuteTripEvent);

    // Search tracing (`SC4DBG_PF`).

    /// The simulation day a traced search is stamped with; tracing only covers a fixed window of days.
    fn trace_day(&self) -> i32 {
        0
    }
    /// How many clock reads the world made so far, for the trace.
    fn trace_clock_reads(&self) -> u64 {
        0
    }
}

/// A destination handed out by [`LiveWorld`]: an index into the lots and pools it looked up since its
/// last [`PathWorld::enter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveDest(u32);

/// One destination [`LiveWorld`] looked up: the lot (none for a neighbor pool) and its property holder.
struct LiveDestEntry {
    lot: Option<Rc<dyn LotInterface>>,
    holder: Option<Rc<dyn PropertyHolderInterface>>,
}

/// The traffic simulator as a [`LiveWorld`] reaches it: held for the length of a search, or looked up
/// for one query.
enum SimRef<'a> {
    Pinned(&'a (dyn PathFinderTrafficSim + 'static)),
    Upgraded(Rc<dyn PathFinderTrafficSim>),
}

impl Deref for SimRef<'_> {
    type Target = dyn PathFinderTrafficSim;

    fn deref(&self) -> &Self::Target {
        match self {
            SimRef::Pinned(sim) => *sim,
            SimRef::Upgraded(sim) => &**sim,
        }
    }
}

/// The live game as a path search sees it: the traffic simulator the path finder belongs to, the
/// city's lot and occupant managers and ordinances, this thread's tunables and community fix switches,
/// the platform clock, and the loaded mods.
#[derive(Default)]
pub struct LiveWorld {
    /// The traffic simulator (not owned: it owns the path finder).
    sim: Option<Weak<dyn PathFinderTrafficSim>>,
    /// The traffic simulator, held from [`PathWorld::enter`] to [`PathWorld::leave`] so a search looks
    /// it up once.
    pinned: Option<Rc<dyn PathFinderTrafficSim>>,
    /// The occupant filter of goal mode 2. None from the constructor, and nothing sets it.
    pub occupant_filter: Option<Rc<dyn OccupantFilterInterface>>,
    /// The destinations handed out since the last [`PathWorld::enter`], indexed by [`LiveDest`].
    dests: RefCell<Vec<LiveDestEntry>>,
}

impl LiveWorld {
    /// A world with no traffic simulator yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A world bound to the traffic simulator `sim`.
    pub fn with_sim(sim: Weak<dyn PathFinderTrafficSim>) -> Self {
        Self { sim: Some(sim), ..Self::default() }
    }

    /// Binds the world to the traffic simulator `sim`.
    pub fn set_sim(&mut self, sim: Weak<dyn PathFinderTrafficSim>) {
        self.sim = Some(sim);
    }

    /// The traffic simulator. Searching without one is a bug of the caller.
    fn sim(&self) -> SimRef<'_> {
        match &self.pinned {
            Some(sim) => SimRef::Pinned(&**sim),
            None => SimRef::Upgraded(
                self.sim.as_ref().and_then(Weak::upgrade).expect("path finder: no traffic simulator bound"),
            ),
        }
    }

    /// The trip length scale the traffic simulator displays trips with.
    pub fn trip_scale_for_display(&self) -> f32 {
        self.sim().trip_scale_for_display()
    }

    /// Hands out a destination for `holder`, with the lot it belongs to (none for a neighbor pool).
    /// The test helpers use it to build destinations of their own.
    pub fn register_dest(
        &self,
        lot: Option<Rc<dyn LotInterface>>,
        holder: Option<Rc<dyn PropertyHolderInterface>>,
    ) -> LiveDest {
        let mut dests = self.dests.borrow_mut();
        let id = u32::try_from(dests.len()).expect("path finder: destination table overflow");
        dests.push(LiveDestEntry { lot, holder });
        LiveDest(id)
    }

    /// The property holder of `dest`, if it has one.
    fn holder(&self, dest: LiveDest) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.dests.borrow()[dest.0 as usize].holder.clone()
    }
}

impl PathWorld for LiveWorld {
    type Dest = LiveDest;

    fn enter(&mut self) {
        self.pinned = self.sim.as_ref().and_then(Weak::upgrade);
        self.dests.get_mut().clear();
    }

    fn leave(&mut self) {
        self.pinned = None;
        self.dests.get_mut().clear();
    }

    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        self.sim().cell_word(cell, word)
    }

    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16 {
        self.sim().rail_prior_word(cell, travel_type, edge)
    }

    fn prior_policy(&self) -> PriorPolicy {
        self.sim().prior_policy()
    }

    fn cell_flags(&self, cell: usize) -> u8 {
        self.sim().cell_flags(cell)
    }

    fn network_info(&self, network: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        self.sim().get_network_info(network, x, z)
    }

    fn network_traffic(&self, network: u32, x: i32, z: i32) -> f32 {
        self.sim().network_traffic(network, x, z)
    }

    fn set_network_traffic(&mut self, network: u32, x: i32, z: i32, value: f32) {
        self.sim().set_network_traffic(network, x, z, value);
    }

    fn network_traffic_enabled(&self, travel_type: usize) -> bool {
        self.sim().network_traffic_enabled(travel_type)
    }

    fn inverse_maximum_speed(&self, travel_type: usize, kind: usize) -> f32 {
        THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow()[travel_type][kind])
    }

    fn travel_type_affected_by_traffic(&self, travel_type: usize) -> bool {
        THREAD_STATE.with(|tls| tls.travel_type_affected_by_traffic.borrow()[travel_type])
    }

    fn congestion_to_inverse_speed(&self, congestion: f32) -> f32 {
        super::congestion_to_inverse_speed(congestion)
    }

    fn travel_type_cost(&self, travel_type: usize) -> f32 {
        self.sim().travel_type_cost(travel_type)
    }

    fn add_route_cost(&mut self, cost: f32) {
        let sim = self.sim();
        let total = f64::from(cost) + sim.trip_cost_total();
        sim.set_trip_cost_total(total);
    }

    fn transit_switch_at(&self, x: i32, z: i32) -> u32 {
        self.sim().transit_switch_at(x, z)
    }

    fn transit_switch_entry_cost(&self, id: u32) -> f32 {
        self.sim().transit_switch_entry_cost(id)
    }

    fn add_transit_switch_traffic(&mut self, id: u32, amount: f32) {
        self.sim().add_transit_switch_traffic(id, amount);
    }

    fn tunnel_at(&self, key: u32) -> Option<TunnelInfo> {
        self.sim().tunnel_at(key)
    }

    fn ferry_terminal_at(&self, key: u32) -> Option<PathFerryTerminal> {
        self.sim().ferry_terminal_at(key)
    }

    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        self.sim().neighbor_connections()
    }

    fn neighbor_connection_cost(&self, x: i32, z: i32) -> Option<f32> {
        self.sim().get_traffic_neighbor_connection(x, z)
    }

    fn neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32 {
        self.sim().get_neighbor_connection_inner_cell(x, z, ox, oz)
    }

    fn add_edge_density(&mut self, key: u32, from: usize, to: usize, amount: u32) {
        self.sim().with_edge_density(key, &mut |d: &mut [[u16; 4]; 4]| {
            let v = u32::from(d[from][to]).wrapping_add(amount);
            d[from][to] = if v >= 65535 { 65535 } else { v.trunc::<u16>() };
        });
    }

    fn destination_count(&self, kind: usize) -> u32 {
        self.sim().destination_count(kind)
    }

    fn set_destination_count(&mut self, kind: usize, value: u32) {
        self.sim().set_destination_count(kind, value);
    }

    fn destination_flags(&self, xi: usize, zi: usize) -> u8 {
        self.sim().destination_flags(xi, zi)
    }

    fn set_destination_flags(&mut self, xi: usize, zi: usize, value: u8) {
        self.sim().set_destination_flags(xi, zi, value);
    }

    fn lot_at(&self, x: i32, z: i32) -> Option<LiveDest> {
        let lot = ctx().lot_manager().get_lot(x, z, false)?;
        let holder = lot.as_property_holder();
        Some(self.register_dest(Some(lot), holder))
    }

    fn lot_bounding_rect(&self, lot: LiveDest, rect: &mut GridRect<i32>) {
        let dests = self.dests.borrow();
        let lot = dests[lot.0 as usize].lot.as_ref().expect("path finder: the destination is not a lot");
        lot.get_bounding_rect(rect);
    }

    fn neighbor_pool(&self, travel_type: i32, x: i32, z: i32) -> Option<LiveDest> {
        let holder = self.sim().get_neighbor_pool_property_holder(travel_type, x, z)?;
        Some(self.register_dest(None, Some(holder)))
    }

    fn max_trip_capacity(&self, dest: LiveDest, kind: u32) -> u32 {
        self.sim().get_max_trip_capacity(self.holder(dest).as_ref(), kind)
    }

    fn used_trip_capacity(&self, dest: LiveDest, kind: u32) -> u32 {
        self.sim().get_used_trip_capacity(self.holder(dest).as_ref(), kind)
    }

    fn occupant_filter_matches(&self, lo: [i32; 2], hi: [i32; 2]) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let om = ctx().occupant_manager();
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), None, 0xffff_ffff);
        let mut hit = false;
        for occ in &list {
            let filter = self.occupant_filter.as_ref().expect("path finder: goal mode 2 needs an occupant filter");
            if filter.is_occupant_included(Some(occ)) {
                hit = true;
            }
        }
        hit
    }

    fn default_starting_costs(&self) -> [f32; 9] {
        self.sim().default_starting_costs()
    }

    fn start_ring_count(&self) -> u32 {
        self.sim().start_ring_count()
    }

    fn strike_state(&self) -> u32 {
        self.sim().f96c()
    }

    fn travel_type_ends_in_cell(&self, travel_type: usize) -> bool {
        self.sim().travel_type_ends_in_cell(travel_type)
    }

    fn path_heuristic_weight(&self) -> f32 {
        self.sim().path_heuristic_weight()
    }

    fn carpool_ordinance_on(&self) -> bool {
        ctx().ordinance_sim().is_ordinance_on(APPLY_TRAFFIC_ORDINANCE)
    }

    fn clock_now(&self) -> u64 {
        framework::clock::mach_absolute_time()
    }

    fn millisecs_to_cycles_coeff(&self) -> f32 {
        ::av_lib::limit_timer::limit_timer_coeffs().1
    }

    fn timer_history(&self) -> [i32; 2] {
        THREAD_STATE.with(|tls| tls.timer_history_path_finder.get())
    }

    fn set_timer_history(&mut self, history: [i32; 2]) {
        THREAD_STATE.with(|tls| tls.timer_history_path_finder.set(history));
    }

    fn mods_active(&self) -> bool {
        av_mods::site::active()
    }

    fn trip_goal_cost(&self, event: impl FnOnce() -> TripGoalCostEvent) -> Option<f32> {
        av_mods::site::trip_goal_cost(event)
    }

    fn commute_trip(&self, event: impl FnOnce() -> CommuteTripEvent) {
        av_mods::site::commute_trip(event);
    }

    fn trace_day(&self) -> i32 {
        ctx().try_city().and_then(|c| c.get_simulator()).map_or(0, |s| s.get_sim_date_number())
    }

    fn trace_clock_reads(&self) -> u64 {
        framework::clock::step_reads()
    }
}
