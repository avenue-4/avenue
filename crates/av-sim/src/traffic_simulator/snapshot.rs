//! The plain-data copy of the traffic network that the trip worker searches in.
//!
//! [`NetworkMirror`] holds everything [`TripWorld`](super::trip_engine::TripWorld) reads, copied from the
//! live simulator by the gather pass ([`super::gather`]) into arrays indexed by cell key. [`SnapshotWorld`]
//! runs the trip engine over it on the worker thread and records every write in a [`ChunkRecorder`]; the
//! main thread replays the finished [`TripChunk`]s ([`super::apply`]). Nothing here holds an `Rc` or a
//! `RefCell`, so all of it may cross threads; the checks at the end of this file prove it at compile time.
//!
//! The worker keeps two `PathFinderState<SnapshotWorld>` searches (outward and return). Both read the
//! same mirror, so the world moves between them as each search runs (the search owns its world while it
//! runs); the engine only ever drives one search at a time.

use std::cell::Cell;
use std::collections::HashMap;

use av_iface::{GridRect, PathFinder_TripDestinationFilter, TripData};
use av_lib::response_curve::{CurveControlPoint, ResponseCurve};
use avenue_mod_api::provider::graph::Edge;
use avenue_mod_api::types::SystemId;
use avenue_mod_api::{CommuteTripEvent, RouteCommittedEvent, TripGoalCostEvent};
use framework::cast::*;

use super::prior_groups::PriorPolicy;
use super::projection::costs::{self, CostAnswer};
use super::projection::pages::{Projection, entry_cost};
use super::route_seam::encode::encode_compressed;
use super::route_seam::validate::{ValidPath, validate};
use super::route_seam::{self, RoutePass, SeamLink, SeamMode};
use super::trip_engine::{
    FILTER_DESTINATION_FLAGS, FILTER_END_RECT, FREIGHT_TRAVEL_TYPES, Leg, PERSON_TRAVEL_TYPES, SETTING_CONTINUE,
    SETTING_ONE_WAY, SETTING_TRANSFER, TRIP_REROUTE, TripCounter, TripGoal, TripScalars, TripSearchSetup, TripTravel,
    TripWorld,
};
use super::{
    CellPathRecord, FerryTerminal, K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS,
    K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE, NeighborEdgeEntry, TransitSwitch, TunnelInfo,
    divss_x86,
};
use crate::extension;
use crate::path_finder::{
    K_TRAVEL_MODE_TO_TRANSIT_NETWORK, PathFerryLink, PathFerryNeighborLink, PathFerryTerminal,
    PathFinderNeighborConnection, PathFinderNetworkInfo, PathFinderState, PathWorld, StepCostTable, network_step_cost,
};
use avenue_mod_api::provider::schema::{MAX_PATH_EDGES, ResultKind, RouteRect, RouteRequest, RouteResult};
use framework::extension::rules::RuleSet;
use std::collections::VecDeque;
use std::sync::Arc;

/// Most sources one chunk carries.
pub const CHUNK_MAX_SOURCES: usize = 64;
/// Most trips one chunk carries.
pub const CHUNK_MAX_TRIPS: usize = 512;

/// Which pass of the trip phase a batch runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripPhase {
    /// Re-routing trips back to their known destinations (state 17).
    ReRoute,
    /// Routing the waiting trips (state 18).
    Full,
}

/// The tunables, rule values and settings a search and the trip phase read, resolved on the main
/// thread once per batch.
#[derive(Clone, Debug, Default)]
pub struct TrafficTables {
    /// The inverse of each travel type's top speed per network kind.
    pub inverse_maximum_speed: [[f32; 13]; 9],
    /// Whether congestion slows each travel type.
    pub travel_type_affected_by_traffic: [bool; 9],
    /// The congestion to inverse speed curve, as its points.
    pub congestion_curve: Vec<(f32, f32)>,
    /// The cost per traveller of each travel type.
    pub travel_type_costs: [f32; 9],
    /// Whether each travel type's traffic is added to its network.
    pub network_traffic_enabled: [bool; 9],
    /// Whether each travel type's trips end in the destination cell.
    pub travel_type_ends_in_cell: [bool; 9],
    /// The start costs a trip without its own uses.
    pub default_starting_costs: [f32; 9],
    /// The start costs of each wealth.
    pub initial_costs: [[f32; 9]; 3],
    pub start_ring_count: u32,
    /// The transit strike state.
    pub strike_state: u32,
    pub path_heuristic_weight: f32,
    /// The longest trip a search accepts.
    pub trip_scale: f32,
    /// The cost per traveller of a ferry crossing.
    pub ferry_use_factor: f32,
    /// Whether the Carpool Incentive is enacted.
    pub carpool_ordinance_on: bool,
    /// The rule values the searches read ([`TrafficRules`]).
    pub rules: TrafficRules,
    /// The road driving side of the language settings.
    pub road_driving_side: bool,
    /// The simulator's own factor of a transit switch's entry cost. `None` until the gather sets it; a
    /// search that needs it before then panics instead of pricing every switch at zero.
    pub transit_switch_entry_cost: Option<f32>,
    /// Whether a mod listens to the commute events: the searches then record them in the chunk.
    pub mods_listen_commute: bool,
}

/// The rule values a batch's searches read, resolved on the simulation thread when the batch is gathered
/// ([`crate::extension`]): the worker thread reads no rule snapshot and no switch of its own. [`Default`] is the
/// original game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrafficRules {
    /// Per start edge (west, north, east, south), the destination edges a neighbour commute may use.
    pub neighbor_commute_edges: [u8; 4],
    /// The previous-connection policy: the travel types checked and their groups, the simulator's revision of it
    /// when the batch was gathered.
    pub prior: PriorPolicy,
    /// Whether an enacted Carpool Incentive cuts car volume.
    pub carpool_cuts_car_volume: bool,
}

impl Default for TrafficRules {
    fn default() -> Self {
        TrafficRules::resolve(&RuleSet::default(), PriorPolicy::ORIGINAL)
    }
}

impl TrafficRules {
    /// The values `rules` give, with the original's where no mod set the rule, and the simulator's resolved
    /// previous-connection policy `prior`.
    #[must_use]
    pub fn resolve(rules: &RuleSet, prior: PriorPolicy) -> Self {
        TrafficRules {
            neighbor_commute_edges: extension::neighbor_commute_edges(rules),
            prior,
            carpool_cuts_car_volume: extension::carpool_cuts_car_volume(rules),
        }
    }
}

/// A transit switch as the trip phase sees it: its load so far and its fare.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SwitchLite {
    /// The traffic load.
    pub load: f32,
    /// The entry cost a search adds.
    pub entry_cost: f32,
    /// The fare per traveller.
    pub fare: f32,
}

/// A destination: a lot, a neighbor pool or a neighbor connection, with the trip capacities its
/// property holder had when the batch was gathered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DestLite {
    /// The lot's bounding rectangle (the cell for a pool or a connection).
    pub rect: GridRect<i32>,
    /// Whether this is a lot.
    pub is_lot: bool,
    /// Whether it has a property holder (where capacities live).
    pub has_holder: bool,
    /// The max trip capacity of each purpose.
    pub max_capacity: [u32; 4],
    /// The used trip capacity of each purpose.
    pub used_capacity: [u32; 4],
}

/// A copy of everything the trip phase reads from the live simulator.
#[derive(Clone, Debug, Default)]
pub struct NetworkMirror {
    /// Bits per cell axis of the cell keys.
    pub cell_shift: u32,
    /// The city's cells: first column and row to last column and row.
    pub map_rect: GridRect<i32>,
    /// The last column and row the highway return tile is measured against.
    pub highway_return_bounds: (i32, i32),
    /// The cell records, by cell key.
    pub cells: Box<[CellPathRecord]>,
    /// The rail travel types' previous-trip-connection words, by cell key (none before the first
    /// connection rebuild).
    pub rail_prior: Option<Box<[[[u16; 4]; 3]]>>,
    /// The network records of cell key `k` are `networks[network_start[k]..network_start[k + 1]]`.
    pub network_start: Box<[u32]>,
    /// Each network record: its transit network and what a search reads of it.
    pub networks: Box<[(u8, PathFinderNetworkInfo)]>,
    /// The traffic of each transit network, by cell key.
    pub traffic: [Box<[f32]>; 6],
    /// The transit switch at each cell key (0: none).
    pub transit_switch_keys: Box<[u32]>,
    /// The transit switches, sorted by id.
    pub switches: Vec<(u32, SwitchLite)>,
    /// The capacity of each transit switch, in the order of `switches` (a switch's congestion is its
    /// load over this). [`SwitchLite::entry_cost`] is the switch's own entry cost factor.
    pub switch_capacities: Vec<f32>,
    /// The tunnels, sorted by key.
    pub tunnels: Vec<(u32, TunnelInfo)>,
    /// The ferry terminals in list order, without their links' routes.
    pub ferries: Vec<FerryTerminal>,
    /// The ferry terminal of each first-end and second-end key, sorted by key.
    pub ferry_by_first_end: Vec<(u32, usize)>,
    pub ferry_by_second_end: Vec<(u32, usize)>,
    /// The map edge entries (west, north, east, south).
    pub neighbor_edges: [Vec<NeighborEdgeEntry>; 4],
    /// The destinations; [`super::gather::PendingBatch::dests`] holds the live lot of each lot entry.
    pub dests: Vec<DestLite>,
    /// The destination of each neighbor pool, by the pool key of the map edge entries (sorted by key).
    pub pool_dests: Vec<(u16, u32)>,
    /// The destination of the pool shared by every edge entry without a pool of its own.
    pub common_pool_dest: Option<u32>,
    /// The destination of each neighbor connection, by off-map cell and connection type 0..=12 (sorted by
    /// that key). Its `has_holder` tells whether the connection keeps trip counts.
    pub connection_dests: Vec<((i32, i32, u8), u32)>,
    /// The lot destination at each cell key, plus one (0: no lot).
    pub cell_dest: Box<[u32]>,
    /// The destination flags, indexed like the live grid (`[x + 1][z + 1]`), row-major.
    pub destination_flags: Box<[u8]>,
    /// The row length of `destination_flags`.
    pub destination_flags_stride: usize,
    /// The destination counts of the four purposes.
    pub destination_counts: [u32; 4],
    /// The trip length map, by cell key.
    pub trip_length: Box<[u8]>,
    pub tables: TrafficTables,
    /// The route provider link of the pass, with the journal marks since the last one; `None` without a bound
    /// provider (every vanilla pass).
    pub(crate) route: Option<RoutePass>,
    /// The running mods' cost adjustment lists (`RouteCostTransform`) the game thread gathered for a pass with no
    /// provider bound, in load order; `None` with no listener (every vanilla pass).
    pub(crate) native_costs: Option<Vec<CostAnswer>>,
}

/// One traffic source of a batch: its index in the batch's pending list, its cells and a copy of its
/// trips.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceLite {
    /// The source's index in [`super::gather::PendingBatch::sources`].
    pub index: u32,
    pub cells: GridRect<i32>,
    pub trips: Vec<TripData>,
}

/// What the worker needs to start a pass: the mirror and the phase's starting state. The sources follow
/// as they are gathered.
#[derive(Debug)]
pub struct TripBatch {
    /// The network epoch when the gather began.
    pub epoch: u64,
    pub phase: TripPhase,
    pub mirror: Box<NetworkMirror>,
    /// The statistics the pass starts from.
    pub stats: TripStats,
}

/// The trip phase's statistics, as the live simulator keeps them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TripStats {
    pub attempted: [u32; 3],
    pub routed: [u32; 3],
    pub routed_length_sum: f32,
    pub routed_length_count: u32,
    pub freight_length_sum: f32,
    pub freight_length_count: u32,
    pub mode_trips: [u32; 9],
    pub route_cost: f64,
    pub transit_switch_cost: f64,
    /// How many times each trip counter advanced.
    pub counters: [u32; 24],
}

/// One trip after the pass: its scalars, and its routes when they changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TripResult {
    pub scalars: TripScalars,
    /// The outward route, when the pass wrote it.
    pub outward: Option<Vec<u8>>,
    /// The return route, when the pass wrote it.
    pub back: Option<Vec<u8>>,
}

/// One source after the pass: its whole trip list (trips may split and merge).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceResult {
    /// The source's index in [`super::gather::PendingBatch::sources`].
    pub source: u32,
    pub trips: Vec<TripResult>,
}

/// One use of a ferry: the terminal's count, or a link's forward and back counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FerryUse {
    Terminal { terminal: u32, amount: u16 },
    NeighborLink { terminal: u32, link: u32, forward: u16, back: u16 },
    TerminalLink { terminal: u32, link: u32, forward: u16, back: u16 },
}

/// The results of up to [`CHUNK_MAX_SOURCES`] sources or [`CHUNK_MAX_TRIPS`] trips, in the order the
/// worker made them. Each source is whole: a chunk never ends inside one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TripChunk {
    /// The network epoch of the batch.
    pub epoch: u64,
    pub sources: Vec<SourceResult>,
    /// The final traffic of each written (transit network, cell key).
    pub traffic: Vec<(u8, u32, f32)>,
    /// The load added to each transit switch, in order.
    pub switch_loads: Vec<(u32, f32)>,
    /// The edge density additions (key, from, to, amount), in order.
    pub edge_densities: Vec<(u32, u8, u8, u32)>,
    pub ferry_uses: Vec<FerryUse>,
    /// The final used capacity of each written (destination, purpose).
    pub capacities: Vec<(u32, u8, u32)>,
    /// The trips added to neighbor connections (destination, purpose, travel type, count), in order.
    pub neighbor_trips: Vec<(u32, u8, u8, u32)>,
    /// The final destination flags of each written cell (`[x + 1][z + 1]` index).
    pub destination_flags: Vec<(u32, u8)>,
    pub destination_counts: [u32; 4],
    /// The trip length map writes, in order.
    pub trip_length_fills: Vec<(GridRect<i32>, u8)>,
    /// The average trip lengths stored on neighbor connections (cell, length), in order.
    pub neighbor_trip_lengths: Vec<(i32, i32, f32)>,
    /// The statistics after the chunk.
    pub stats: TripStats,
    /// The commute events the mods get, replayed in order on the main thread.
    pub commute_events: Vec<CommuteTripEvent>,
    /// Whether the route seam lets the main thread apply the chunk.
    pub(crate) seam: ChunkSeam,
    /// The notices of the provider routes the chunk's trips took (`RouteCommitted`), in the order the trips took
    /// them; the main thread queues them for observers once the chunk is committed.
    pub(crate) routes: Vec<RouteCommittedEvent>,
}

/// What the route seam says of a chunk. Under a bound provider every chunk holds one source, so dropping a chunk
/// drops exactly the source it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ChunkSeam {
    /// Apply it.
    #[default]
    Clean,
    /// The source has an eligible leg while the provider is paused: required work waits, nothing is applied.
    Paused,
    /// The provider faulted inside the source (the diagnostic): nothing is applied and the pass ends.
    Fault(String),
}

/// Collects the writes of a [`SnapshotWorld`] into the chunk being built. Writes of absolute values
/// (traffic, capacities, destination flags) keep one entry per written place with its last value.
#[derive(Debug, Default)]
pub struct ChunkRecorder {
    pub chunk: TripChunk,
    /// Trips recorded in the chunk so far.
    pub trips: usize,
    /// One bit per (cell key, transit network) whose traffic was written since the chunk began:
    /// bit `key * 6 + network`.
    pub dirty_cells: Vec<u64>,
    /// Where each written place sits in the chunk's lists.
    traffic_at: HashMap<u32, u32>,
    capacity_at: HashMap<(u32, u8), u32>,
    flags_at: HashMap<u32, u32>,
}

impl ChunkRecorder {
    /// Counts one advance of `counter`.
    pub fn count(&mut self, counter: TripCounter) {
        let c = &mut self.chunk.stats.counters[counter.index()];
        *c = c.wrapping_add(1);
    }

    /// Whether the chunk is full and must be sent before the next source.
    pub fn full(&self) -> bool {
        self.chunk.sources.len() >= CHUNK_MAX_SOURCES || self.trips >= CHUNK_MAX_TRIPS
    }

    /// Hands out the finished chunk and starts the next one of the same epoch. The statistics and the
    /// destination counts carry over: they are absolute values.
    pub fn take(&mut self) -> TripChunk {
        let epoch = self.chunk.epoch;
        let stats = self.chunk.stats;
        let destination_counts = self.chunk.destination_counts;
        self.trips = 0;
        for &(net, key, _) in &self.chunk.traffic {
            let bit = Self::traffic_bit(net, key);
            self.dirty_cells[bit / 64] &= !(1u64 << (bit % 64));
        }
        self.traffic_at.clear();
        self.capacity_at.clear();
        self.flags_at.clear();
        std::mem::replace(&mut self.chunk, TripChunk { epoch, stats, destination_counts, ..TripChunk::default() })
    }

    /// The bit of the traffic of `net` at cell `key` in [`Self::dirty_cells`].
    fn traffic_bit(net: u8, key: u32) -> usize {
        key as usize * 6 + usize::from(net)
    }

    /// Records the traffic of transit network `net` at cell `key` as `value`.
    pub fn write_traffic(&mut self, net: u8, key: u32, value: f32) {
        let bit = Self::traffic_bit(net, key);
        let (word, mask) = (bit / 64, 1u64 << (bit % 64));
        if word >= self.dirty_cells.len() {
            self.dirty_cells.resize(word + 1, 0);
        }
        let slot = key.wrapping_mul(6).wrapping_add(u32::from(net));
        if self.dirty_cells[word] & mask != 0
            && let Some(&at) = self.traffic_at.get(&slot)
        {
            self.chunk.traffic[at as usize].2 = value;
            return;
        }
        self.dirty_cells[word] |= mask;
        self.traffic_at.insert(slot, self.chunk.traffic.len().trunc::<u32>());
        self.chunk.traffic.push((net, key, value));
    }

    /// Records the used capacity of `purpose` on destination `dest` as `used`.
    pub fn write_capacity(&mut self, dest: u32, purpose: u8, used: u32) {
        match self.capacity_at.get(&(dest, purpose)) {
            Some(&at) => self.chunk.capacities[at as usize].2 = used,
            None => {
                self.capacity_at.insert((dest, purpose), self.chunk.capacities.len().trunc::<u32>());
                self.chunk.capacities.push((dest, purpose, used));
            }
        }
    }

    /// Records the destination flags of the grid entry `index` as `value`.
    pub fn write_destination_flags(&mut self, index: u32, value: u8) {
        match self.flags_at.get(&index) {
            Some(&at) => self.chunk.destination_flags[at as usize].1 = value,
            None => {
                self.flags_at.insert(index, self.chunk.destination_flags.len().trunc::<u32>());
                self.chunk.destination_flags.push((index, value));
            }
        }
    }
}

/// What a successful search left that the engine reads after the search has returned: the route, the
/// travel types it uses, and whether it can be driven back. Taken while the world is lent to the search.
#[derive(Debug, Default)]
struct FoundPath {
    route: Vec<u8>,
    travel_types: u32,
    reversible: bool,
    /// The travel type a provider path arrives with (a native search keeps it in its goal node).
    goal_travel_type: Option<u8>,
    /// The committed-route notice of a provider path, until a trip takes the route.
    notice: Cell<Option<RouteCommittedEvent>>,
}

/// The index of `leg` in the world's per-leg tables.
const fn leg_index(leg: Leg) -> usize {
    match leg {
        Leg::Outward => 0,
        Leg::Return => 1,
    }
}

/// The world the trip engine runs in on the worker thread: the mirror, the open source and the phase's
/// own state, with every write recorded.
///
/// The two path searches (outward and return) are [`PathFinderState`]s over a hollow `SnapshotWorld`. A
/// search borrows the real world's mirror, recorder, curve and clock history for the length of one
/// [`TripWorld::find_path`] by swapping them in (`SnapshotWorld::lend`) and swaps them back when the
/// search returns, so both searches read and write the same mirror without sharing a handle.
///
/// A trip engine pass over one source works like this: the worker stages the source with
/// [`SnapshotWorld::load_source`], runs the engine's work function (which takes the staged source through
/// [`TripWorld::next_source`] and returns once it is done), and between sources checks
/// [`ChunkRecorder::full`] and hands the chunk out with [`SnapshotWorld::take_chunk`].
pub struct SnapshotWorld {
    pub mirror: Box<NetworkMirror>,
    pub phase: TripPhase,
    pub recorder: ChunkRecorder,
    /// The source being worked on.
    pub source: Option<SourceLite>,
    pub need_next_source: bool,
    pub search_progress: i32,
    pub round_trip: bool,
    pub trip_split: bool,
    pub max_work_time_ms: i32,
    /// Set when the engine ran out of sources (the main thread then publishes the travel type
    /// statistics of a finished full pass); cleared by the next [`SnapshotWorld::load_source`].
    pub phase_finished: bool,
    /// The source staged for the next [`TripWorld::next_source`].
    staged: Option<SourceLite>,
    /// The routes of the open source's trips as they were sent, to tell which the pass changed.
    source_routes: Vec<(Vec<u8>, Vec<u8>)>,
    /// Both searches must be reset before the next source.
    search_reset: bool,
    /// The outward and return searches; absent while one of them runs.
    finders: [Option<Box<PathFinderState<SnapshotWorld>>>; 2],
    /// What the last successful search of each leg found.
    found: [Option<FoundPath>; 2],
    /// The congestion to inverse speed curve of the mirror's tables.
    curve: ResponseCurve,
    /// The limit timer history of the searches: the step added per closed node, and the running average.
    timer_history: [i32; 2],
    /// The commute events a search reported, until they move into the chunk.
    events: Cell<Vec<CommuteTripEvent>>,
    /// The notices of the provider routes trips took, until they move into the chunk.
    route_notices: Cell<Vec<RouteCommittedEvent>>,
    /// The provider's answers to the predicted questions of the open source's later legs, in trip order: each request
    /// as it was sent, its answer and the sequence of the solve that carried it.
    answers: VecDeque<(RouteRequest, RouteResult, u64)>,
}

impl std::fmt::Debug for SnapshotWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotWorld")
            .field("phase", &self.phase)
            .field("source", &self.source.as_ref().map(|s| s.index))
            .field("need_next_source", &self.need_next_source)
            .field("recorder", &self.recorder)
            .finish_non_exhaustive()
    }
}

impl SnapshotWorld {
    /// A world over `batch`'s mirror, before its first source.
    pub fn new(batch: TripBatch) -> Self {
        let mut world = Self::hollow();
        world.recorder.chunk.epoch = batch.epoch;
        world.recorder.chunk.stats = batch.stats;
        world.recorder.chunk.destination_counts = batch.mirror.destination_counts;
        world.phase = batch.phase;
        let (cells_x, cells_z) = (batch.mirror.highway_return_bounds.0 + 1, batch.mirror.highway_return_bounds.1 + 1);
        world.mirror = batch.mirror;
        world.rebuild_curve();
        world.finders = [(); 2].map(|()| {
            let mut state = PathFinderState::with_world(Self::hollow());
            state.initialized = true;
            state.init_tables(cells_x, cells_z);
            debug_assert_eq!(state.cell_shift(), world.mirror.cell_shift, "the mirror's cell shift fits its map");
            Some(Box::new(state))
        });
        // With no provider bound, the mods' cost transforms reach the game's own searches.
        if let Some(answers) = world.mirror.native_costs.take() {
            let table = world.native_step_cost_table(&answers);
            for finder in world.finders.iter_mut().flatten() {
                finder.step_costs.clone_from(&table);
            }
        }
        // A bound provider gets what changed before the pass's first search.
        if let Some(pass) = world.mirror.route.as_mut() {
            let (link, city, marks) = (Arc::clone(&pass.link), pass.city, std::mem::take(&mut pass.marks));
            route_seam::lock(&link).begin_pass(city, &world, &marks);
        }
        world
    }

    /// Composes `answers` in load order against this pass's costs (as a provider publication does) into the step cost
    /// adjustments of the game's searches: per moved `(cell, travel type)`, the composed cost minus the game's, in
    /// search cost units. A refused list is reported and changes nothing; `None` when nothing moved.
    fn native_step_cost_table(&self, answers: &[CostAnswer]) -> Option<Arc<StepCostTable>> {
        let composed = costs::compose(self, answers);
        for why in &composed.refused {
            eprintln!("[traffic] {why}");
        }
        let low_bits = (1u32 << self.mirror.cell_shift) - 1;
        let entries: Vec<((u32, u8), f32)> = composed
            .costs
            .iter()
            .filter_map(|(&(key, travel), &cost)| {
                let (x, z) = ((key >> self.mirror.cell_shift).cast_signed(), (key & low_bits).cast_signed());
                let base = entry_cost(self, x, z, usize::from(travel))?;
                let delta = i64::from(cost) - i64::from(base);
                (delta != 0).then(|| ((key, travel), (delta as f64 / 1000.0) as f32))
            })
            .collect();
        (!entries.is_empty()).then(|| Arc::new(StepCostTable::new(entries)))
    }

    /// The step cost tables of the outward and return searches.
    #[cfg(test)]
    pub(crate) fn native_step_costs(&self) -> [Option<&StepCostTable>; 2] {
        [0, 1].map(|i| self.finders[i].as_ref().and_then(|f| f.step_costs.as_deref()))
    }

    /// An empty world: what a search holds until the real world lends it the mirror.
    fn hollow() -> Self {
        Self {
            mirror: Box::default(),
            phase: TripPhase::Full,
            recorder: ChunkRecorder::default(),
            source: None,
            need_next_source: true,
            search_progress: 0,
            round_trip: false,
            trip_split: false,
            max_work_time_ms: 0,
            phase_finished: false,
            staged: None,
            source_routes: Vec::new(),
            search_reset: false,
            finders: [None, None],
            found: [None, None],
            curve: ResponseCurve::new(),
            timer_history: [0x400, 0],
            events: Cell::new(Vec::new()),
            route_notices: Cell::new(Vec::new()),
            answers: VecDeque::new(),
        }
    }

    /// Rebuilds the congestion curve from the mirror's tables; call it after changing
    /// `mirror.tables.congestion_curve`.
    pub fn rebuild_curve(&mut self) {
        let points: Vec<CurveControlPoint> =
            self.mirror.tables.congestion_curve.iter().map(|&(x, y)| CurveControlPoint { x, y }).collect();
        let mut curve = ResponseCurve::new();
        curve.set_data(&points);
        self.curve = curve;
    }

    /// Swaps the parts a search shares with the real world; calling it twice puts everything back.
    fn lend(&mut self, other: &mut SnapshotWorld) {
        std::mem::swap(&mut self.mirror, &mut other.mirror);
        std::mem::swap(&mut self.recorder, &mut other.recorder);
        std::mem::swap(&mut self.curve, &mut other.curve);
        std::mem::swap(&mut self.timer_history, &mut other.timer_history);
        std::mem::swap(&mut self.events, &mut other.events);
    }

    /// Stages `source` as the next one [`TripWorld::next_source`] hands to the engine.
    pub fn load_source(&mut self, source: SourceLite) {
        self.phase_finished = false;
        self.staged = Some(source);
    }

    /// Asks for both searches to be reset before the next source.
    pub fn request_search_reset(&mut self) {
        self.search_reset = true;
    }

    /// Whether the chunk being built is full and must be handed out before the next source. Under a bound route
    /// provider every source is a chunk of its own, so a source the provider faults in can be dropped whole.
    pub fn chunk_full(&self) -> bool {
        self.recorder.full() || (self.mirror.route.is_some() && !self.recorder.chunk.sources.is_empty())
    }

    /// Hands out the chunk being built and starts the next one.
    pub fn take_chunk(&mut self) -> TripChunk {
        self.recorder.chunk.routes.extend(self.route_notices.take());
        self.recorder.take()
    }

    /// Hands out the chunk being built, if any source finished in it (the end of a pass).
    pub fn flush_chunk(&mut self) -> Option<TripChunk> {
        (!self.recorder.chunk.sources.is_empty()).then(|| self.take_chunk())
    }

    /// Moves the commute events the searches reported since the last call into the chunk being built.
    fn move_events_to_chunk(&mut self) {
        let events = self.events.take();
        self.recorder.chunk.commute_events.extend(events);
    }

    fn finder(&self, leg: Leg) -> &PathFinderState<SnapshotWorld> {
        self.finders[leg_index(leg)].as_deref().expect("trip world: the search is running")
    }

    fn finder_mut(&mut self, leg: Leg) -> &mut PathFinderState<SnapshotWorld> {
        self.finders[leg_index(leg)].as_deref_mut().expect("trip world: the search is running")
    }

    /// The index of cell (x, z) in the cell-keyed arrays.
    fn cell_index(&self, x: i32, z: i32) -> usize {
        (x << self.mirror.cell_shift | z).wrap::<usize>()
    }

    /// Whether (x, z) lies on the map.
    fn on_map(&self, x: i32, z: i32) -> bool {
        let m = self.mirror.map_rect;
        m.x1 <= x && m.y1 <= z && m.x2 >= x && m.y2 >= z
    }

    /// The map edge list and the position in it of an off-map cell.
    fn neighbor_edge(&self, x: i32, z: i32) -> (usize, i32) {
        if x < 0 {
            (0, z)
        } else if self.mirror.map_rect.x2 < x {
            (2, z)
        } else if z < 0 {
            (1, x)
        } else {
            (3, x)
        }
    }

    /// The connection bits of the map edge entry next to an off-map cell.
    fn neighbor_edge_bits(&self, x: i32, z: i32) -> u32 {
        let (edge, idx) = self.neighbor_edge(x, z);
        let e = &self.mirror.neighbor_edges[edge][idx.wrap::<usize>()];
        u32::from(e.connection_mask_lo) | u32::from(e.connection_mask_hi) << 8
    }

    /// The slot of transit switch `id`, created with the default switch's values when missing.
    fn switch_slot(&mut self, id: u32) -> (usize, bool) {
        match self.mirror.switches.binary_search_by_key(&id, |s| s.0) {
            Ok(i) => (i, false),
            Err(i) => {
                let d = TransitSwitch::default();
                let lite = SwitchLite {
                    load: f32::from_bits(d.traffic_load_bits),
                    entry_cost: d.entry_cost_factor,
                    fare: d.value_3c,
                };
                if self.mirror.switch_capacities.len() == self.mirror.switches.len() {
                    self.mirror.switch_capacities.insert(i, d.capacity);
                }
                self.mirror.switches.insert(i, (id, lite));
                (i, true)
            }
        }
    }

    /// Writes the used capacity of `kind` on `dest` and records it.
    fn write_used_capacity(&mut self, dest: u32, kind: u32, value: u32) {
        let Some(slot) = self.mirror.dests[dest as usize].used_capacity.get_mut(kind as usize) else { return };
        *slot = value;
        self.recorder.write_capacity(dest, kind.trunc::<u8>(), value);
    }

    /// The trips of the open source.
    fn open_trips(&self) -> &Vec<TripData> {
        &self.source.as_ref().expect("trip world: no traffic source is open").trips
    }

    fn open_trips_mut(&mut self) -> &mut Vec<TripData> {
        &mut self.source.as_mut().expect("trip world: no traffic source is open").trips
    }
}

impl SnapshotWorld {
    /// Runs the search over the mirror, lent to it for the call. A found route is kept for the reads that
    /// follow (the route, whether it can be driven back), which cannot reach the mirror once it is back.
    fn native_find_path(&mut self, leg: Leg) -> i32 {
        let i = leg_index(leg);
        let mut search = self.finders[i].take().expect("trip world: the search is running");
        search.world.lend(self);
        let status = search.find_path();
        self.found[i] = None;
        if status == 1 {
            let mut found = FoundPath { reversible: search.was_trip_reversible(), ..FoundPath::default() };
            search.get_compressed_route(&mut found.route, &mut found.travel_types);
            self.found[i] = Some(found);
        }
        search.world.lend(self);
        self.finders[i] = Some(search);
        self.move_events_to_chunk();
        status
    }

    /// The leg's search with a provider bound. An ineligible leg (anything but a leg to a place with both rectangles on
    /// the map, or a continued or resumed search) is searched natively and counted. An eligible leg:
    /// - **Shadow:** the native search decides; the provider's answer is validated, compared and dropped.
    /// - **Authoritative:** the provider decides. A path is validated and re-encoded before it becomes the leg's
    ///   route; `Unreachable` fails the leg; `Delegate` runs the native search once. A fault pauses the link and marks
    ///   the source's chunk for dropping; a paused link refuses the leg without a call or a search.
    fn seam_find_path(&mut self, link: &route_seam::SeamHandle, leg: Leg) -> i32 {
        let i = leg_index(leg);
        let round_trips = route_seam::lock(link).round_trips();
        let Some(mut request) = self.route_request(leg, round_trips) else {
            route_seam::lock(link).stats_mut().native_searches += 1;
            return self.native_find_path(leg);
        };
        let mode = route_seam::lock(link).mode();
        if mode == SeamMode::Shadow {
            let status = self.native_find_path(leg);
            let mut l = route_seam::lock(link);
            if status == 2 || l.paused().is_some() {
                return status;
            }
            let answer = self.answer(&mut l, leg, &mut request).map(|(result, _)| result);
            let native = self.found[i].as_ref().filter(|_| status == 1).map(|f| f.route.as_slice());
            let stats = l.stats_mut();
            match answer {
                Err(why) => {
                    stats.invalid += 1;
                    stats.asked += 1;
                    l.pause(why);
                }
                Ok(result) if result.kind == ResultKind::Delegate => stats.delegated += 1,
                Ok(result) => {
                    stats.asked += 1;
                    let agreed = match result.kind {
                        ResultKind::Path => match validate(&self.mirror, &request, &result.edges) {
                            Ok(path) => {
                                let (mut route, mut types) = (Vec::new(), 0);
                                encode_compressed(&path, &self.mirror, &mut route, &mut types);
                                Some(native == Some(route.as_slice()))
                            }
                            Err(_) => None,
                        },
                        _ => Some(native.is_none()),
                    };
                    match agreed {
                        Some(true) => stats.agreed += 1,
                        Some(false) => stats.differed += 1,
                        None => stats.invalid += 1,
                    }
                }
            }
            return status;
        }
        let mut l = route_seam::lock(link);
        if l.paused().is_some() {
            l.stats_mut().paused_legs += 1;
            self.mark_chunk(ChunkSeam::Paused);
            self.found[i] = None;
            return 0;
        }
        let answer = self.answer(&mut l, leg, &mut request);
        self.found[i] = None;
        let fault = match answer {
            Err(why) => why,
            Ok((result, sequence)) => match result.kind {
                ResultKind::Path => match validate(&self.mirror, &request, &result.edges) {
                    Ok(path) => {
                        let notice = RouteCommittedEvent {
                            city: l.projection().map_or(0, Projection::city),
                            sequence,
                            request: request.id,
                            system: SystemId(l.system()),
                            edges: result.edges.len().trunc::<u32>(),
                            cost_ms: self.published_cost_ms(&result.edges, l.projection()),
                            transfers: path.nodes.windows(2).filter(|w| w[0].travel != w[1].travel).count().trunc(),
                        };
                        drop(l);
                        self.take_provider_path(leg, &path, request.travellers, notice);
                        return 1;
                    }
                    Err(fault) => {
                        l.stats_mut().invalid += 1;
                        format!("request {}: {fault:?}", request.id)
                    }
                },
                ResultKind::Unreachable => {
                    self.finder_mut(leg).traffic_arrived = 0;
                    return 0;
                }
                ResultKind::Delegate => {
                    let stats = l.stats_mut();
                    stats.delegated += 1;
                    stats.native_searches += 1;
                    drop(l);
                    return self.native_find_path(leg);
                }
            },
        };
        let revision = l.projection().map(|p| p.revision());
        let diagnostic = format!("{fault} (graph/inputs {revision:?})");
        l.pause(diagnostic.clone());
        self.mark_chunk(ChunkSeam::Fault(diagnostic));
        0
    }

    /// The provider request of `leg`, when the leg is eligible: the outward leg of a one-way trip; with `round_trips`
    /// (always on outside tests), both legs of a round trip too, the return leg only once the outward one was found,
    /// with or without a preset transfer cell.
    fn route_request(&self, leg: Leg, round_trips: bool) -> Option<RouteRequest> {
        if self.round_trip && !round_trips || leg == Leg::Return && !self.round_trip {
            return None;
        }
        let f = self.finder(leg);
        // A continued search (a split trip's rest) grows the previous part's open set, and a resumed one is a delegated
        // search that ran out of time: both stay with the game's search. A preset transfer cell (a multimodal round
        // trip's return leg) is a hint of the game's search the projection's switch rule already covers: the leg is
        // sent like any other.
        if f.trip_destination_filter.0 != FILTER_END_RECT || f.flags & SETTING_CONTINUE != 0 || f.resume_search != 0 {
            return None;
        }
        let (start, end) = (f.start_rect, f.end_rect);
        let on = |r: &GridRect<i32>| self.on_map(r.x1, r.y1) && self.on_map(r.x2, r.y2);
        if !on(&start) || !on(&end) {
            return None;
        }
        Some(leg_request(leg, &start, &end, f.travel_types_2, f.travel_types, f.traffic_density))
    }

    /// The provider's answer to `request`, the question of `leg`, with the sequence of the solve that carried it; the
    /// request takes the id it was sent with.
    ///
    /// An answer a batch already brought for the same question is taken (the predicted questions before it were never
    /// asked: their trips lost their destination first, and their answers are dropped). Otherwise the question is
    /// sent; when no answer is waiting, an outward leg's `Solve` also carries the predicted questions of the open
    /// source's later trips, up to the link's batch limit, in trip order. All of them are pinned to the pass's
    /// revision and none depends on another's result, so grouping never changes an answer the host takes.
    fn answer(
        &mut self,
        link: &mut SeamLink,
        leg: Leg,
        request: &mut RouteRequest,
    ) -> Result<(RouteResult, u64), String> {
        if let Some(k) = self.answers.iter().position(|(asked, ..)| same_question(asked, request)) {
            self.answers.drain(..k);
            let (asked, result, sequence) = self.answers.pop_front().expect("found above");
            request.id = asked.id;
            return Ok((result, sequence));
        }
        let mut batch = vec![request.clone()];
        if self.answers.is_empty() && leg == Leg::Outward {
            batch.extend(self.predicted_requests(link.batch_limit() - 1));
        }
        let (results, sequence) = link.solve_batch(&mut batch)?;
        request.id = batch[0].id;
        let mut answers = batch.into_iter().zip(results);
        let (_, first) = answers.next().expect("one answer per request");
        if answers.len() > 0 {
            self.answers = answers.map(|(asked, result)| (asked, result, sequence)).collect();
        }
        Ok((first, sequence))
    }

    /// The questions the open source's later trips will ask, at most `n`, in trip order: the outward leg of each freight
    /// trip still waiting for its re-route after the one being searched (the first waiting one), one way to its known
    /// place as `setup_trip` prepares it. Only a re-route pass predicts. A wrong prediction costs a wasted answer, never
    /// a wrong route: an answer is only taken for the very question asked.
    fn predicted_requests(&self, n: usize) -> Vec<RouteRequest> {
        if n == 0 || self.phase != TripPhase::ReRoute {
            return Vec::new();
        }
        let Some(source) = self.source.as_ref() else { return Vec::new() };
        let waiting = source.trips.iter().filter(|t| t.byte_37 == TRIP_REROUTE).skip(1);
        waiting.filter_map(|t| self.freight_request(source.cells, t)).take(n).collect()
    }

    /// The outward question of a freight `trip` re-routed from `start`: one way, by freight truck, to the lot holding
    /// its destination cell (or the cell itself); none for another purpose or off the map.
    fn freight_request(&self, start: GridRect<i32>, trip: &TripData) -> Option<RouteRequest> {
        if trip.byte_34 != 3 {
            return None;
        }
        let (x, z) = (i32::from(trip.short_38), i32::from(trip.short_3a));
        let mut end = GridRect { x1: x, y1: z, x2: x, y2: z };
        if self.on_map(x, z)
            && let Some(lot) = self.lot_at(x, z)
        {
            self.lot_bounding_rect(lot, &mut end);
        }
        let on = |r: &GridRect<i32>| self.on_map(r.x1, r.y1) && self.on_map(r.x2, r.y2);
        let types = FREIGHT_TRAVEL_TYPES.trunc::<u16>();
        (on(&start) && on(&end)).then(|| leg_request(Leg::Outward, &start, &end, types, types, trip.value_30))
    }

    /// Makes a validated provider path the leg's found route, as a native success leaves it: the compressed route,
    /// reversible for a one-way trip (a round trip's return leg is a request of its own), the arrival travel type,
    /// the end cell (the cell of the end rectangle nearest the arrival: the arrival itself
    /// inside it, the neighbour toward it next to it), every traveller arrived, and the trip length summed from the
    /// step costs of the cells entered.
    fn take_provider_path(&mut self, leg: Leg, path: &ValidPath, travellers: u32, notice: RouteCommittedEvent) {
        // A round trip's outward route is never driven back as is: its return leg is a request of its own.
        let reversible = leg == Leg::Return || !self.round_trip;
        let goal_travel_type = path.nodes.last().map(|n| n.travel);
        let notice = Cell::new(Some(notice));
        let mut found = FoundPath { reversible, goal_travel_type, notice, ..FoundPath::default() };
        encode_compressed(path, &self.mirror, &mut found.route, &mut found.travel_types);
        let length = self.path_length(path);
        let (ax, az) = path.arrival();
        let er = self.finder(leg).end_rect;
        let end = (ax.clamp(er.x1, er.x2), az.clamp(er.y1, er.y2));
        let f = self.finder_mut(leg);
        (f.end_cell_x, f.end_cell_z) = end;
        record_transfer_cell(f, path);
        f.traffic_arrived = travellers.cast_signed();
        f.max_trip_length = length;
        self.found[leg_index(leg)] = Some(found);
    }

    /// The cost a provider read for `edges`: the published cost of each step edge, adjusted by the cost transforms in
    /// force in `projection`, in integer milli-cost. Jumps have no published cost.
    fn published_cost_ms(&self, edges: &[u32], projection: Option<&Projection>) -> u64 {
        let shift = self.mirror.cell_shift;
        let step_cost = |id: u32| match Edge::of(id) {
            Edge::Step { key, travel, .. } => projection.and_then(|p| p.adjusted_cost(key, travel)).or_else(|| {
                let (x, z) = ((key >> shift).cast_signed(), (key & ((1 << shift) - 1)).cast_signed());
                entry_cost(self, x, z, usize::from(travel))
            }),
            Edge::Jump { .. } => None,
        };
        edges.iter().filter_map(|&id| step_cost(id)).map(u64::from).sum()
    }

    /// The cost of a validated path as the search sums it: each cell entered costs its network step cost, a switch
    /// cell without a network its entry cost, and a jump the tunnel's travel cost.
    fn path_length(&self, path: &ValidPath) -> f32 {
        let mut length = 0.0f32;
        for pair in path.nodes.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            let t = usize::from(to.travel);
            if (to.x - from.x).abs() + (to.z - from.z).abs() != 1 {
                if let Some(tunnel) = self.tunnel_at(self.cell_index(from.x, from.z).trunc::<u32>()) {
                    length += tunnel.travel_costs[t];
                }
                continue;
            }
            let net = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t];
            if let Some(info) = self.network_info(net, to.x, to.z) {
                length += network_step_cost(self, false, t, net, to.x, to.z, &info);
            } else {
                let switch = self.transit_switch_at(to.x, to.z);
                if switch != 0 {
                    length += self.transit_switch_entry_cost(switch);
                }
            }
        }
        length
    }

    /// Marks the chunk being built; a fault is never downgraded.
    fn mark_chunk(&mut self, seam: ChunkSeam) {
        if !matches!(self.recorder.chunk.seam, ChunkSeam::Fault(_)) {
            self.recorder.chunk.seam = seam;
        }
    }
}

/// The provider request of a leg from `start` to `end` (both on the map). A search starts on a cell sharing a side
/// with its start rectangle and arrives on a cell sharing a side with its end rectangle (or inside them). The request
/// carries each rectangle grown by one cell, not clamped to the map, so its four corner cells are exactly the cells
/// diagonal to the lot, which a path may neither leave from nor arrive on (the validator's rule).
fn leg_request(
    leg: Leg,
    start: &GridRect<i32>,
    end: &GridRect<i32>,
    start_types: u16,
    allowed_types: u16,
    travellers: u32,
) -> RouteRequest {
    let grown = |r: &GridRect<i32>| RouteRect {
        x1: (r.x1 - 1).trunc::<i16>(),
        z1: (r.y1 - 1).trunc::<i16>(),
        x2: (r.x2 + 1).trunc::<i16>(),
        z2: (r.y2 + 1).trunc::<i16>(),
    };
    RouteRequest {
        id: 0,
        leg: u8::from(leg == Leg::Return),
        start: grown(start),
        goal: grown(end),
        start_types,
        allowed_types,
        max_edges: MAX_PATH_EDGES.trunc::<u32>(),
        travellers,
        purpose: 3,
    }
}

/// Whether two requests ask the same question: everything but the id.
fn same_question(a: &RouteRequest, b: &RouteRequest) -> bool {
    RouteRequest { id: b.id, ..a.clone() } == *b
}

/// Records the transfer cell of a validated path as a native success does: a search without a preset transfer starts
/// with none, and the first step from a car (type 1) into another type marks the cell it enters and the side it was
/// entered from.
fn record_transfer_cell(f: &mut PathFinderState<SnapshotWorld>, path: &ValidPath) {
    if f.flags & SETTING_TRANSFER == 0 {
        (f.transfer_cell_x, f.transfer_cell_z) = (0xfffe, 0xfffe);
    }
    for pair in path.nodes.windows(2).rev() {
        let (pn, c) = (pair[0], pair[1]);
        if pn.travel == 1 && c.travel != 1 {
            f.transfer_cell_x = c.x.trunc::<u16>();
            f.transfer_cell_z = c.z.trunc::<u16>();
            f.transfer_edge = if pn.x < c.x {
                0
            } else if pn.x <= c.x {
                if pn.z >= c.z { 3 } else { 1 }
            } else {
                2
            };
        }
    }
}

impl PathWorld for SnapshotWorld {
    type Dest = u32;

    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        let r = &self.mirror.cells[cell];
        match word {
            0..=8 => r.connection_masks[word],
            9..=17 => r.edge_transitions[word - 9],
            18..=21 => {
                let k = 2 * (word - 18);
                u16::from_le_bytes([r.prior_bits[k], r.prior_bits[k + 1]])
            }
            22 => u16::from_le_bytes([r.flags, r.byte_2d]),
            _ => panic!("snapshot world: word {word} past the cell record"),
        }
    }

    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16 {
        let group = self.mirror.tables.rules.prior.group_of(travel_type).expect("a grouped travel type");
        self.mirror.rail_prior.as_ref().expect("rail prior words in the mirror")[cell][group][edge]
    }

    fn cell_flags(&self, cell: usize) -> u8 {
        self.mirror.cells[cell].flags
    }

    fn network_info(&self, network: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        let side = 1i32 << self.mirror.cell_shift;
        if x < 0 || z < 0 || x >= side || z >= side {
            return None;
        }
        let k = self.cell_index(x, z);
        let (from, to) = (*self.mirror.network_start.get(k)?, *self.mirror.network_start.get(k + 1)?);
        let records = self.mirror.networks.get(from as usize..to as usize)?;
        records.iter().find(|(n, _)| u32::from(*n) == network).map(|&(_, info)| info)
    }

    fn network_traffic(&self, network: u32, x: i32, z: i32) -> f32 {
        self.mirror.traffic[network as usize][self.cell_index(x, z)]
    }

    fn set_network_traffic(&mut self, network: u32, x: i32, z: i32, value: f32) {
        let key = self.cell_index(x, z);
        self.mirror.traffic[network as usize][key] = value;
        self.recorder.write_traffic(network.trunc::<u8>(), key.trunc::<u32>(), value);
    }

    fn network_traffic_enabled(&self, travel_type: usize) -> bool {
        self.mirror.tables.network_traffic_enabled[travel_type]
    }

    fn inverse_maximum_speed(&self, travel_type: usize, kind: usize) -> f32 {
        self.mirror.tables.inverse_maximum_speed[travel_type][kind]
    }

    fn travel_type_affected_by_traffic(&self, travel_type: usize) -> bool {
        self.mirror.tables.travel_type_affected_by_traffic[travel_type]
    }

    fn congestion_to_inverse_speed(&self, congestion: f32) -> f32 {
        self.curve.get_output_value(congestion)
    }

    fn travel_type_cost(&self, travel_type: usize) -> f32 {
        self.mirror.tables.travel_type_costs[travel_type]
    }

    fn add_route_cost(&mut self, cost: f32) {
        let stats = &mut self.recorder.chunk.stats;
        stats.route_cost = f64::from(cost) + stats.route_cost;
    }

    fn transit_switch_at(&self, x: i32, z: i32) -> u32 {
        self.mirror.transit_switch_keys[self.cell_index(x, z)]
    }

    fn transit_switch_entry_cost(&self, id: u32) -> f32 {
        let (load, capacity, factor) = match self.mirror.switches.binary_search_by_key(&id, |s| s.0) {
            Ok(i) => {
                let capacity = *self
                    .mirror
                    .switch_capacities
                    .get(i)
                    .expect("snapshot world: the mirror's switch capacities run parallel to its switches");
                (self.mirror.switches[i].1.load, capacity, self.mirror.switches[i].1.entry_cost)
            }
            Err(_) => {
                let d = TransitSwitch::default();
                (f32::from_bits(d.traffic_load_bits), d.capacity, d.entry_cost_factor)
            }
        };
        let congestion = divss_x86(load, capacity);
        if congestion < 5.0 {
            let scale = self
                .mirror
                .tables
                .transit_switch_entry_cost
                .expect("snapshot world: the mirror's tables lack the transit switch entry cost");
            return self.curve.get_output_value(congestion) * factor * scale;
        }
        f32::from_bits(0x7eff_ffff)
    }

    fn add_transit_switch_traffic(&mut self, id: u32, amount: f32) {
        let (i, _) = self.switch_slot(id);
        let switch = &mut self.mirror.switches[i].1;
        switch.load = amount + switch.load;
        self.recorder.chunk.switch_loads.push((id, amount));
    }

    fn tunnel_at(&self, key: u32) -> Option<TunnelInfo> {
        let i = self.mirror.tunnels.binary_search_by_key(&key, |t| t.0).ok()?;
        Some(self.mirror.tunnels[i].1.clone())
    }

    fn ferry_terminal_at(&self, key: u32) -> Option<PathFerryTerminal> {
        let at = self.mirror.ferry_by_first_end.binary_search_by_key(&key, |f| f.0).ok()?;
        let t = &self.mirror.ferries[self.mirror.ferry_by_first_end[at].1];
        Some(PathFerryTerminal {
            transit_networks: t.transit_networks,
            terminal_links: t
                .terminal_links
                .iter()
                .map(|l| PathFerryLink { other_exit_x: l.other_exit_x, other_exit_z: l.other_exit_z, length: l.length })
                .collect(),
            neighbor_links: t
                .neighbor_links
                .iter()
                .map(|l| PathFerryNeighborLink {
                    conn_x: l.conn_x,
                    conn_z: l.conn_z,
                    edge_x: l.edge_x,
                    edge_z: l.edge_z,
                    length: l.length,
                })
                .collect(),
        })
    }

    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        self.mirror
            .ferries
            .iter()
            .map(|t| PathFinderNeighborConnection {
                x: t.end_cells[2],
                z: t.end_cells[3],
                travel_mask: t.transit_networks.trunc::<u16>(),
                entries: t.neighbor_links.iter().map(|l| (l.conn_x, l.conn_z, l.length)).collect(),
            })
            .collect()
    }

    fn neighbor_connection_cost(&self, x: i32, z: i32) -> Option<f32> {
        let (edge, pos) = self.neighbor_edge(x, z);
        let pos = i64::from(pos).wrap::<usize>();
        let v = &self.mirror.neighbor_edges[edge];
        if v.is_empty() && pos == 0 {
            return None;
        }
        let e = v.get(pos).expect("snapshot world: a cell past the map edge's entries");
        Some(f32::from_bits(e.capacity_bits))
    }

    fn neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32 {
        let (max_x, max_z) = self.mirror.highway_return_bounds;
        let x_out = x < 0 || max_x < x;
        if z < 0 {
            if x_out {
                return -1;
            }
            *ox = x;
            *oz = z;
        } else {
            if !((max_z < z) ^ x_out) {
                return -1;
            }
            *ox = x;
            *oz = z;
            if x_out {
                if x < 0 {
                    *ox = 0;
                    return 0;
                }
                *ox = max_x;
                return 2;
            }
        }
        if z < 0 {
            *oz = 0;
            return 1;
        }
        *oz = max_z;
        3
    }

    fn add_edge_density(&mut self, key: u32, from: usize, to: usize, amount: u32) {
        self.recorder.chunk.edge_densities.push((key, from.trunc::<u8>(), to.trunc::<u8>(), amount));
    }

    fn destination_count(&self, kind: usize) -> u32 {
        self.mirror.destination_counts[kind]
    }

    fn set_destination_count(&mut self, kind: usize, value: u32) {
        self.mirror.destination_counts[kind] = value;
        self.recorder.chunk.destination_counts = self.mirror.destination_counts;
    }

    fn destination_flags(&self, xi: usize, zi: usize) -> u8 {
        self.mirror.destination_flags[xi * self.mirror.destination_flags_stride + zi]
    }

    fn set_destination_flags(&mut self, xi: usize, zi: usize, value: u8) {
        let index = xi * self.mirror.destination_flags_stride + zi;
        self.mirror.destination_flags[index] = value;
        self.recorder.write_destination_flags(index.trunc::<u32>(), value);
    }

    fn lot_at(&self, x: i32, z: i32) -> Option<u32> {
        let side = 1i32 << self.mirror.cell_shift;
        if x < 0 || z < 0 || x >= side || z >= side {
            return None;
        }
        let at = *self.mirror.cell_dest.get(self.cell_index(x, z))?;
        at.checked_sub(1)
    }

    fn lot_bounding_rect(&self, lot: u32, rect: &mut GridRect<i32>) {
        *rect = self.mirror.dests[lot as usize].rect;
    }

    fn neighbor_pool(&self, travel_type: i32, x: i32, z: i32) -> Option<u32> {
        let mask = if travel_type == -1 {
            0xffff_ffff
        } else {
            K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE
                [K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS[travel_type.wrap::<usize>()] as usize]
                | 0x200
        };
        if mask & self.neighbor_edge_bits(x, z) == 0 {
            return None;
        }
        let (edge, idx) = self.neighbor_edge(x, z);
        let key = self.mirror.neighbor_edges[edge][idx.wrap::<usize>()].pool_key;
        if key != 0
            && let Ok(at) = self.mirror.pool_dests.binary_search_by_key(&key, |p| p.0)
        {
            return Some(self.mirror.pool_dests[at].1);
        }
        self.mirror.common_pool_dest
    }

    fn max_trip_capacity(&self, dest: u32, kind: u32) -> u32 {
        self.mirror.dests[dest as usize].max_capacity.get(kind as usize).copied().unwrap_or(0)
    }

    fn used_trip_capacity(&self, dest: u32, kind: u32) -> u32 {
        self.mirror.dests[dest as usize].used_capacity.get(kind as usize).copied().unwrap_or(0)
    }

    fn occupant_filter_matches(&self, _lo: [i32; 2], _hi: [i32; 2]) -> bool {
        false
    }

    fn default_starting_costs(&self) -> [f32; 9] {
        self.mirror.tables.default_starting_costs
    }

    fn start_ring_count(&self) -> u32 {
        self.mirror.tables.start_ring_count
    }

    fn strike_state(&self) -> u32 {
        self.mirror.tables.strike_state
    }

    fn travel_type_ends_in_cell(&self, travel_type: usize) -> bool {
        self.mirror.tables.travel_type_ends_in_cell[travel_type]
    }

    fn path_heuristic_weight(&self) -> f32 {
        self.mirror.tables.path_heuristic_weight
    }

    fn carpool_ordinance_on(&self) -> bool {
        self.mirror.tables.carpool_ordinance_on
    }

    fn neighbor_commute_edges(&self) -> [u8; 4] {
        self.mirror.tables.rules.neighbor_commute_edges
    }

    fn prior_policy(&self) -> PriorPolicy {
        self.mirror.tables.rules.prior
    }

    fn carpool_cuts_car_volume(&self) -> bool {
        self.mirror.tables.rules.carpool_cuts_car_volume
    }

    fn clock_now(&self) -> u64 {
        framework::clock::mach_absolute_time()
    }

    fn millisecs_to_cycles_coeff(&self) -> f32 {
        ::av_lib::limit_timer::limit_timer_coeffs().1
    }

    fn timer_history(&self) -> [i32; 2] {
        self.timer_history
    }

    fn set_timer_history(&mut self, history: [i32; 2]) {
        self.timer_history = history;
    }

    /// Mods only matter here to hear the commutes: no mod answers a trip goal cost on the worker.
    fn mods_active(&self) -> bool {
        self.mirror.tables.mods_listen_commute
    }

    fn trip_goal_cost(&self, _event: impl FnOnce() -> TripGoalCostEvent) -> Option<f32> {
        None
    }

    fn commute_trip(&self, event: impl FnOnce() -> CommuteTripEvent) {
        if !self.mirror.tables.mods_listen_commute {
            return;
        }
        let mut events = self.events.take();
        events.push(event());
        self.events.set(events);
    }
}

impl TripWorld for SnapshotWorld {
    fn map_rect(&self) -> GridRect<i32> {
        self.mirror.map_rect
    }

    fn cell_shift(&self) -> u32 {
        self.mirror.cell_shift
    }

    fn highway_return_bounds(&self) -> (i32, i32) {
        self.mirror.highway_return_bounds
    }

    fn road_driving_side(&self) -> bool {
        self.mirror.tables.road_driving_side
    }

    fn neighbor_edge_mask(&self, x: i32, z: i32) -> Option<u16> {
        let (edge, idx) = self.neighbor_edge(x, z);
        let v = &self.mirror.neighbor_edges[edge];
        if v.is_empty() {
            return None;
        }
        let e = v.get(idx.wrap::<usize>()).expect("snapshot world: a cell past the map edge's entries");
        Some(u16::from(e.connection_mask_lo) | u16::from(e.connection_mask_hi) << 8)
    }

    fn dest_has_holder(&self, dest: u32) -> bool {
        self.mirror.dests[dest as usize].has_holder
    }

    fn set_used_trip_capacity(&mut self, dest: u32, kind: u32, value: u32) {
        self.write_used_capacity(dest, kind, value);
    }

    fn neighbor_connection(&self, travel_type: i32, x: i32, z: i32) -> Option<u32> {
        if self.on_map(x, z) {
            return None;
        }
        let valid = K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE
            [K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS[travel_type.wrap::<usize>()] as usize];
        let bits = self.neighbor_edge_bits(x, z);
        if valid & bits == 0 {
            return None;
        }
        (0..=12u8).filter(|&t| bits & (1u32 << t & valid) != 0).find_map(|t| {
            let at = self.mirror.connection_dests.binary_search_by_key(&(x, z, t), |c| c.0).ok()?;
            Some(self.mirror.connection_dests[at].1)
        })
    }

    fn add_neighbor_trips(&mut self, connection: u32, purpose: u8, travel_type: u8, count: u32) {
        self.recorder.chunk.neighbor_trips.push((connection, purpose, travel_type, count));
    }

    fn set_neighbor_trip_length(&mut self, x: i32, z: i32, length: f32) {
        self.recorder.chunk.neighbor_trip_lengths.push((x, z, length));
    }

    fn fill_trip_length(&mut self, rect: GridRect<i32>, value: u8) {
        for x in rect.x1..=rect.x2 {
            for z in rect.y1..=rect.y2 {
                let at = self.cell_index(x, z);
                if let Some(slot) = self.mirror.trip_length.get_mut(at) {
                    *slot = value;
                }
            }
        }
        self.recorder.chunk.trip_length_fills.push((rect, value));
    }

    fn route_transit_switch(&mut self, id: u32, load: Option<f32>) -> f32 {
        let (i, created) = self.switch_slot(id);
        let switch = &mut self.mirror.switches[i].1;
        match load {
            Some(amount) => {
                switch.load = switch.load + amount;
                self.recorder.chunk.switch_loads.push((id, amount));
            }
            // The switch is created on the live side too, even with nothing added.
            None if created => self.recorder.chunk.switch_loads.push((id, 0.0)),
            None => {}
        }
        self.mirror.switches[i].1.fare
    }

    fn add_transit_switch_cost(&mut self, cost: f32) {
        let stats = &mut self.recorder.chunk.stats;
        stats.transit_switch_cost = f64::from(cost) + stats.transit_switch_cost;
    }

    fn ferry_use_factor(&self) -> f32 {
        self.mirror.tables.ferry_use_factor
    }

    fn ferry_at_first_end(&self, key: u32) -> Option<usize> {
        let at = self.mirror.ferry_by_first_end.binary_search_by_key(&key, |f| f.0).ok()?;
        Some(self.mirror.ferry_by_first_end[at].1)
    }

    fn ferry_at_second_end(&self, key: u32) -> Option<usize> {
        let at = self.mirror.ferry_by_second_end.binary_search_by_key(&key, |f| f.0).ok()?;
        Some(self.mirror.ferry_by_second_end[at].1)
    }

    fn ferry_first_end_key(&self, terminal: usize) -> u32 {
        let cells = &self.mirror.ferries[terminal].end_cells;
        u32::from(cells[0]) << self.mirror.cell_shift | u32::from(cells[1])
    }

    fn ferry_neighbor_link(&self, terminal: usize, x: i16, z: i16) -> Option<usize> {
        self.mirror.ferries[terminal]
            .neighbor_links
            .iter()
            .position(|l| (l.conn_x == x && l.conn_z == z) || (l.edge_x == x && l.edge_z == z))
    }

    fn ferry_terminal_link(&self, terminal: usize, other_key: u32) -> Option<usize> {
        self.mirror.ferries[terminal].terminal_links.iter().position(|l| l.other_key == other_key)
    }

    fn add_ferry_use(&mut self, terminal: usize, amount: u16) {
        let t = &mut self.mirror.ferries[terminal];
        t.use_count_cur = t.use_count_cur.wrapping_add(amount);
        self.recorder.chunk.ferry_uses.push(FerryUse::Terminal { terminal: terminal.trunc::<u32>(), amount });
    }

    fn add_ferry_neighbor_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16) {
        let l = &mut self.mirror.ferries[terminal].neighbor_links[link];
        l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
        l.use_back_cur = l.use_back_cur.wrapping_add(back);
        self.recorder.chunk.ferry_uses.push(FerryUse::NeighborLink {
            terminal: terminal.trunc::<u32>(),
            link: link.trunc::<u32>(),
            forward,
            back,
        });
    }

    fn add_ferry_terminal_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16) {
        let l = &mut self.mirror.ferries[terminal].terminal_links[link];
        l.use_forward_cur = l.use_forward_cur.wrapping_add(forward);
        l.use_back_cur = l.use_back_cur.wrapping_add(back);
        self.recorder.chunk.ferry_uses.push(FerryUse::TerminalLink {
            terminal: terminal.trunc::<u32>(),
            link: link.trunc::<u32>(),
            forward,
            back,
        });
    }

    /// Makes the same changes to the two searches, in the same order, as the live trip setup does.
    fn configure_trip_search(&mut self, setup: &TripSearchSetup) {
        let outward = self.finder_mut(Leg::Outward);
        outward.traffic_density = setup.density;
        match setup.goal {
            TripGoal::Place(rect) => {
                outward.trip_destination_filter = PathFinder_TripDestinationFilter(FILTER_END_RECT);
                outward.end_rect = rect;
            }
            TripGoal::Destinations(flag) => {
                outward.trip_destination_filter = PathFinder_TripDestinationFilter(FILTER_DESTINATION_FLAGS);
                outward.destination_flags = flag.trunc::<u8>();
            }
        }
        outward.max_work_time = setup.max_work_time_ms;
        outward.start_rect = setup.start_rect;
        outward.flags = 0;
        outward.travel_types = 0;
        outward.travel_types_2 = 0;
        outward.starting_costs = None;
        outward.max_trip_length = setup.max_trip_length;
        match setup.travel {
            TripTravel::Person { split, start_types, costs } => {
                if split {
                    outward.flags |= SETTING_CONTINUE;
                }
                outward.travel_types |= PERSON_TRAVEL_TYPES.trunc::<u16>();
                outward.travel_types |= start_types.trunc::<u16>();
                outward.travel_types_2 |= start_types.trunc::<u16>();
                if let Some(costs) = costs {
                    outward.starting_costs = Some(costs);
                }
            }
            TripTravel::Freight => {
                outward.flags |= SETTING_ONE_WAY;
                outward.travel_types |= FREIGHT_TRAVEL_TYPES.trunc::<u16>();
                outward.travel_types_2 |= FREIGHT_TRAVEL_TYPES.trunc::<u16>();
            }
            TripTravel::Other => {}
        }
        self.finder_mut(Leg::Return).max_work_time = setup.max_work_time_ms;
    }

    /// Runs the leg's search: through the route seam when a provider is bound, the game's own search otherwise.
    fn find_path(&mut self, leg: Leg) -> i32 {
        match self.mirror.route.as_ref().map(|pass| Arc::clone(&pass.link)) {
            Some(link) => self.seam_find_path(&link, leg),
            None => self.native_find_path(leg),
        }
    }

    fn end_cell(&self, leg: Leg) -> (i32, i32) {
        let f = self.finder(leg);
        (f.end_cell_x, f.end_cell_z)
    }

    fn compressed_route(&self, leg: Leg, route: &mut Vec<u8>, travel_types: &mut u32) {
        match &self.found[leg_index(leg)] {
            Some(found) => {
                route.clone_from(&found.route);
                *travel_types = found.travel_types;
                // The trip takes the provider's route: its notice goes with the source's chunk, once.
                if let Some(notice) = found.notice.take() {
                    let mut notices = self.route_notices.take();
                    notices.push(notice);
                    self.route_notices.set(notices);
                }
            }
            None => {
                route.clear();
                *travel_types = 0;
            }
        }
    }

    fn was_trip_reversible(&self, leg: Leg) -> bool {
        self.found[leg_index(leg)].as_ref().is_none_or(|f| f.reversible)
    }

    fn traffic_arrived(&self, leg: Leg) -> u32 {
        self.finder(leg).traffic_arrived.cast_unsigned()
    }

    fn trip_length(&self, leg: Leg) -> f32 {
        self.finder(leg).max_trip_length
    }

    fn start_rect(&self, leg: Leg) -> GridRect<i32> {
        self.finder(leg).start_rect
    }

    fn set_start_rect(&mut self, leg: Leg, rect: GridRect<i32>) {
        self.finder_mut(leg).start_rect = rect;
    }

    fn set_end_rect(&mut self, leg: Leg, rect: GridRect<i32>) {
        self.finder_mut(leg).end_rect = rect;
    }

    fn clear_all_flags(&mut self, leg: Leg) {
        self.finder_mut(leg).flags = 0;
    }

    fn set_flag(&mut self, leg: Leg, setting: u32) {
        self.finder_mut(leg).flags |= setting;
    }

    fn set_traffic_density(&mut self, leg: Leg, density: u32) {
        self.finder_mut(leg).traffic_density = density;
    }

    fn set_destination_filter(&mut self, leg: Leg, filter: u32) {
        self.finder_mut(leg).trip_destination_filter = PathFinder_TripDestinationFilter(filter);
    }

    fn goal_travel_type(&self, leg: Leg) -> u8 {
        if let Some(goal) = self.found[leg_index(leg)].as_ref().and_then(|f| f.goal_travel_type) {
            return goal;
        }
        let f = self.finder(leg);
        let goal = f.goal.expect("snapshot world: the search has no goal");
        f.nodes.nodes[goal as usize].travel_type
    }

    fn travel_types(&self, leg: Leg) -> (u16, u16) {
        let f = self.finder(leg);
        (f.travel_types, f.travel_types_2)
    }

    fn set_travel_types(&mut self, leg: Leg, allowed: u16, start: u16) {
        let f = self.finder_mut(leg);
        f.travel_types = allowed;
        f.travel_types_2 = start;
    }

    fn starting_costs(&self, leg: Leg) -> Option<[f32; 9]> {
        self.finder(leg).starting_costs
    }

    fn set_starting_costs(&mut self, leg: Leg, costs: Option<&[f32; 9]>) {
        self.finder_mut(leg).starting_costs = costs.copied();
    }

    fn transfer_cell(&self, leg: Leg) -> (u16, u16, u8) {
        let f = self.finder(leg);
        (f.transfer_cell_x, f.transfer_cell_z, f.transfer_edge)
    }

    fn set_transfer_cell(&mut self, leg: Leg, cell: (u16, u16, u8)) {
        let f = self.finder_mut(leg);
        (f.transfer_cell_x, f.transfer_cell_z, f.transfer_edge) = cell;
    }

    fn set_max_work_time(&mut self, leg: Leg, ms: u32) {
        self.finder_mut(leg).max_work_time = ms;
    }

    fn reset_search(&mut self, leg: Leg) {
        self.finder_mut(leg).resume_search = 0;
    }

    fn need_next_source(&self) -> bool {
        self.need_next_source
    }

    fn set_need_next_source(&mut self, value: bool) {
        self.need_next_source = value;
    }

    /// Takes the staged source (none: the pass has run out of sources).
    fn next_source(&mut self) -> bool {
        let Some(source) = self.staged.take() else { return false };
        self.answers.clear();
        self.source_routes = source.trips.iter().map(|t| (t.vec_0.clone(), t.vec_18.clone())).collect();
        self.source = Some(source);
        self.need_next_source = false;
        self.trip_split = false;
        true
    }

    fn open_source(&mut self) {}

    /// A source the pass is done with joins the chunk; one the pass stopped inside stays open for the
    /// next call. A trip's route is sent only when it differs from the route the trip of the same position
    /// had when the source was sent (every route of a trip added past the sent ones).
    fn close_source(&mut self) {
        if !self.need_next_source {
            return;
        }
        let Some(source) = self.source.take() else { return };
        let sent = std::mem::take(&mut self.source_routes);
        let trips: Vec<TripResult> = source
            .trips
            .iter()
            .enumerate()
            .map(|(i, t)| TripResult {
                scalars: TripScalars::of(t),
                outward: sent.get(i).is_none_or(|r| r.0 != t.vec_0).then(|| t.vec_0.clone()),
                back: sent.get(i).is_none_or(|r| r.1 != t.vec_18).then(|| t.vec_18.clone()),
            })
            .collect();
        self.recorder.trips += trips.len();
        self.recorder.chunk.sources.push(SourceResult { source: source.index, trips });
    }

    fn source_cells(&self) -> GridRect<i32> {
        self.source.as_ref().expect("trip world: no traffic source is open").cells
    }

    fn search_reset_requested(&self) -> bool {
        self.search_reset
    }

    fn clear_search_reset(&mut self) {
        self.search_reset = false;
    }

    fn search_progress(&self) -> i32 {
        self.search_progress
    }

    fn set_search_progress(&mut self, value: i32) {
        self.search_progress = value;
    }

    fn round_trip(&self) -> bool {
        self.round_trip
    }

    fn set_freight_trip(&mut self, freight: bool) {
        self.round_trip = !freight;
    }

    fn trip_split(&self) -> bool {
        self.trip_split
    }

    fn set_trip_split(&mut self, value: bool) {
        self.trip_split = value;
    }

    fn max_work_time_ms(&self) -> i32 {
        self.max_work_time_ms
    }

    fn set_max_work_time_ms(&mut self, ms: i32) {
        self.max_work_time_ms = ms;
    }

    fn trip_scale(&self) -> f32 {
        self.mirror.tables.trip_scale
    }

    fn initial_costs(&self, wealth: u8) -> [f32; 9] {
        self.mirror.tables.initial_costs[usize::from(wealth.min(2))]
    }

    fn source_trip_len(&self) -> usize {
        self.open_trips().len()
    }

    fn trip(&self, i: usize) -> TripData {
        self.open_trips()[i].clone()
    }

    fn trip_scalars(&self, i: usize) -> TripScalars {
        TripScalars::of(&self.open_trips()[i])
    }

    fn set_trip(&mut self, i: usize, trip: TripData) {
        self.open_trips_mut()[i] = trip;
    }

    fn insert_trip(&mut self, i: usize, trip: TripData) {
        self.open_trips_mut().insert(i, trip);
    }

    fn remove_trip(&mut self, i: usize) {
        self.open_trips_mut().remove(i);
    }

    fn set_trip_count_of(&mut self, i: usize, count: u32) {
        self.open_trips_mut()[i].value_30 = count;
    }

    fn set_trip_flags(&mut self, i: usize, flags: u8) {
        self.open_trips_mut()[i].byte_36 = flags;
    }

    fn count_trip(&mut self, counter: TripCounter) {
        self.recorder.count(counter);
    }

    fn add_attempted_trips(&mut self, purpose: usize, count: u32) {
        let c = &mut self.recorder.chunk.stats.attempted[purpose];
        *c = c.wrapping_add(count);
    }

    fn add_routed_trips(&mut self, purpose: usize, count: u32) {
        let c = &mut self.recorder.chunk.stats.routed[purpose];
        *c = c.wrapping_add(count);
    }

    fn routed_length_sum(&self) -> f32 {
        self.recorder.chunk.stats.routed_length_sum
    }

    fn set_routed_length_sum(&mut self, value: f32) {
        self.recorder.chunk.stats.routed_length_sum = value;
    }

    fn add_routed_length_count(&mut self, count: u32) {
        let c = &mut self.recorder.chunk.stats.routed_length_count;
        *c = c.wrapping_add(count);
    }

    fn freight_length_sum(&self) -> f32 {
        self.recorder.chunk.stats.freight_length_sum
    }

    fn set_freight_length_sum(&mut self, value: f32) {
        self.recorder.chunk.stats.freight_length_sum = value;
    }

    fn add_freight_length_count(&mut self, count: u32) {
        let c = &mut self.recorder.chunk.stats.freight_length_count;
        *c = c.wrapping_add(count);
    }

    fn add_mode_trips(&mut self, travel_type: usize, count: u32) {
        let c = &mut self.recorder.chunk.stats.mode_trips[travel_type];
        *c = c.wrapping_add(count);
    }

    /// Nothing to do here: the main thread publishes the travel type statistics when it gets the end of
    /// a full pass (the worker marks it with [`SnapshotWorld::phase_finished`]).
    fn finish_full_trips(&mut self) {
        self.phase_finished = true;
    }
}

/// Compile-time proof that the batch, its sources, the chunks and the worker's messages cross threads,
/// and that the worker's world may move to it.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    const fn assert_send<T: Send>() {}
    assert_send_sync::<NetworkMirror>();
    assert_send_sync::<TripBatch>();
    assert_send_sync::<SourceLite>();
    assert_send_sync::<TripChunk>();
    assert_send_sync::<super::worker::WorkerMsg>();
    assert_send_sync::<super::worker::WorkerReply>();
    assert_send::<SnapshotWorld>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traffic_simulator::trip_engine::{
        self, STYLE_OUTWARD, TRIP_FAILED, TRIP_FULL, TripClock, apply_route, work_on_full_trips,
    };

    /// Cell keys of the 256-cell shift: `x << 8 | z`.
    const KEYS: usize = 1 << 16;

    fn key(x: i32, z: i32) -> usize {
        (x << 8 | z) as usize
    }

    fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
        GridRect { x1, y1, x2, y2 }
    }

    /// A six by five city with nothing in it: no networks, no switches, no destinations.
    fn blank_mirror() -> Box<NetworkMirror> {
        let mut m = Box::new(NetworkMirror {
            cell_shift: 8,
            map_rect: rect(0, 0, 5, 4),
            highway_return_bounds: (5, 4),
            cells: vec![CellPathRecord::INIT; KEYS].into_boxed_slice(),
            network_start: vec![0; KEYS + 1].into_boxed_slice(),
            transit_switch_keys: vec![0; KEYS].into_boxed_slice(),
            cell_dest: vec![0; KEYS].into_boxed_slice(),
            destination_flags: vec![0; 8 * 7].into_boxed_slice(),
            destination_flags_stride: 7,
            trip_length: vec![0; KEYS].into_boxed_slice(),
            ..NetworkMirror::default()
        });
        m.traffic = std::array::from_fn(|_| vec![0.0; KEYS].into_boxed_slice());
        m.tables.travel_type_costs = [1.0; 9];
        m.tables.network_traffic_enabled = [true; 9];
        m.tables.travel_type_ends_in_cell = [true; 9];
        m.tables.default_starting_costs = [0.5; 9];
        m.tables.initial_costs = [[0.5; 9]; 3];
        m.tables.start_ring_count = 1;
        m.tables.path_heuristic_weight = 1.0;
        m.tables.trip_scale = 100.0;
        m.tables.inverse_maximum_speed[0][0] = 2.0;
        m.tables.transit_switch_entry_cost = Some(0.5);
        m
    }

    /// Fills the network record table from `(cell key, network, record)` entries sorted by key.
    fn set_networks(m: &mut NetworkMirror, records: &[(usize, u8, PathFinderNetworkInfo)]) {
        let mut start = vec![0u32; KEYS + 1];
        for &(k, _, _) in records {
            start[k + 1] += 1;
        }
        for k in 0..KEYS {
            start[k + 1] += start[k];
        }
        m.network_start = start.into_boxed_slice();
        m.networks = records.iter().map(|&(_, n, i)| (n, i)).collect();
    }

    /// The one-way walking road of the path finder's own tests: row 2, columns 0..=5, East only.
    fn road_mirror() -> Box<NetworkMirror> {
        let mut m = blank_mirror();
        let info = PathFinderNetworkInfo { congestion_scale: 1.0, kind: 0, extra_step_cost: 1.0 };
        let mut records = Vec::new();
        for x in 0..6 {
            m.cells[key(x, 2)].connection_masks[0] = 0x0004;
            records.push((key(x, 2), 0, info));
        }
        set_networks(&mut m, &records);
        m
    }

    fn batch(mirror: Box<NetworkMirror>) -> TripBatch {
        TripBatch { epoch: 7, phase: TripPhase::Full, mirror, stats: TripStats::default() }
    }

    fn world(mirror: Box<NetworkMirror>) -> SnapshotWorld {
        SnapshotWorld::new(batch(mirror))
    }

    /// Never runs out of time and gives searches no work time limit.
    struct NoClock;

    impl TripClock for NoClock {
        fn time_up(&mut self) -> bool {
            false
        }

        fn remaining_ms(&mut self) -> i32 {
            0
        }
    }

    fn trip(count: u32, purpose: u8, state: u8) -> TripData {
        TripData { value_30: count, byte_34: purpose, byte_35: 0, byte_37: state, ..TripData::default() }
    }

    // The cell records and the networks.

    /// Behaviour: the 22 words of a cell record come from the connection masks (0..=8), the edge
    /// transitions (9..=17), the little-endian previous-trip bytes (18..=21) and the flags with the byte
    /// after them (22).
    /// Why: the live simulator reads the same record layout, and the search keys its moves on it.
    #[test]
    fn cell_words_follow_the_record_layout() {
        let mut m = blank_mirror();
        let r = &mut m.cells[key(1, 1)];
        r.connection_masks[3] = 0x1234;
        r.edge_transitions[2] = 0xbeef;
        r.prior_bits = [0, 0, 0x11, 0x22, 0, 0, 0, 0];
        r.flags = 0x05;
        r.byte_2d = 0x07;
        let w = world(m);
        let cell = key(1, 1);
        assert_eq!(w.cell_word(cell, 3), 0x1234);
        assert_eq!(w.cell_word(cell, 9 + 2), 0xbeef);
        assert_eq!(w.cell_word(cell, 18 + 1), 0x2211);
        assert_eq!(w.cell_word(cell, 22), 0x0705);
        assert_eq!(w.cell_flags(cell), 0x05);
    }

    /// Behaviour: a grouped travel type reads its group's previous-trip words from the rail table, the groups of
    /// the batch's policy: under the legacy mapping train 0, light rail 1, monorail 2; under a table that puts
    /// monorail with light rail, monorail reads group 1.
    /// Why: the worker must read the policy the batch was gathered under, never a grouping of its own.
    #[test]
    fn rail_prior_words_come_from_the_travel_types_group() {
        use framework::extension::rules::PriorGroupRow;
        let mask = 0x16 | 1 << 3 | 1 << 5 | 1 << 7 | 1 << 8;
        let alternate = [
            PriorGroupRow { travel_type: 7, group: 1, rebuild_source: true },
            PriorGroupRow { travel_type: 8, group: 1, rebuild_source: false },
        ];
        let policies = [
            (PriorPolicy::from_legacy_mask(mask), [2, 4, 5, 11]),
            (PriorPolicy::from_table(mask, &alternate).expect("valid"), [0, 0, 5, 7]),
        ];
        for (policy, expected) in policies {
            let mut m = blank_mirror();
            let mut rail = vec![[[0xffffu16; 4]; 3]; KEYS].into_boxed_slice();
            rail[key(2, 2)] = [[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12]];
            m.rail_prior = Some(rail);
            m.tables.rules.prior = policy;
            let w = world(m);
            if policy.group_of(3).is_some() {
                assert_eq!(w.rail_prior_word(key(2, 2), 3, 1), expected[0]);
                assert_eq!(w.rail_prior_word(key(2, 2), 5, 3), expected[1]);
            }
            assert_eq!(w.rail_prior_word(key(2, 2), 7, 0), expected[2]);
            assert_eq!(w.rail_prior_word(key(2, 2), 8, 2), expected[3]);
        }
    }

    /// Behaviour: a network record is found by its network in the cell's range, and nowhere outside the
    /// cell keys: negative cells, cells past the key range and cells without records give nothing.
    /// Why: the live lookup walks the cell's chain for the first record of the network, and gives
    /// nothing off the grid.
    #[test]
    fn network_records_are_found_by_network_inside_the_cell_range() {
        let mut m = blank_mirror();
        let a = PathFinderNetworkInfo { congestion_scale: 1.5, kind: 2, extra_step_cost: 0.25 };
        let b = PathFinderNetworkInfo { congestion_scale: 3.0, kind: 4, extra_step_cost: 0.5 };
        set_networks(&mut m, &[(key(2, 3), 1, a), (key(2, 3), 2, b), (key(3, 0), 1, b)]);
        let w = world(m);
        assert_eq!(w.network_info(1, 2, 3), Some(a));
        assert_eq!(w.network_info(2, 2, 3), Some(b));
        assert_eq!(w.network_info(3, 2, 3), None);
        assert_eq!(w.network_info(1, 3, 0), Some(b));
        assert_eq!(w.network_info(1, 2, 2), None);
        assert_eq!(w.network_info(1, -1, 3), None);
        assert_eq!(w.network_info(1, 2, -1), None);
        assert_eq!(w.network_info(1, 256, 3), None);
        assert_eq!(w.network_info(1, 2, 256), None);
    }

    /// Behaviour: traffic writes land in the mirror at once (the next read sees them) and the chunk keeps
    /// one entry per (network, cell) with the last value; the next chunk starts clean.
    /// Why: later trips of the pass must see the congestion earlier ones added, and the main thread
    /// replays absolute values.
    #[test]
    fn traffic_writes_are_read_back_and_recorded_once_per_place() {
        let mut w = world(blank_mirror());
        w.set_network_traffic(1, 2, 3, 4.0);
        w.set_network_traffic(1, 2, 3, 6.5);
        w.set_network_traffic(2, 2, 3, 1.0);
        w.set_network_traffic(1, 4, 4, 2.0);
        assert_eq!(w.network_traffic(1, 2, 3), 6.5);
        assert_eq!(w.network_traffic(2, 2, 3), 1.0);
        assert_eq!(w.network_traffic(0, 2, 3), 0.0);
        let chunk = w.take_chunk();
        let k = key(2, 3) as u32;
        assert_eq!(chunk.traffic, vec![(1, k, 6.5), (2, k, 1.0), (1, key(4, 4) as u32, 2.0)]);
        assert!(w.recorder.chunk.traffic.is_empty());
        w.set_network_traffic(1, 2, 3, 9.0);
        assert_eq!(w.take_chunk().traffic, vec![(1, k, 9.0)]);
        assert_eq!(w.network_traffic(1, 2, 3), 9.0);
    }

    // Transit switches, tunnels, ferries, neighbor edges.

    fn switch_mirror() -> Box<NetworkMirror> {
        let mut m = blank_mirror();
        m.tables.congestion_curve = vec![(0.0, 0.0), (1.0, 2.0)];
        m.switches = vec![
            (3, SwitchLite { load: 2.0, entry_cost: 3.0, fare: 0.75 }),
            (9, SwitchLite { load: 20.0, entry_cost: 3.0, fare: 1.0 }),
        ];
        m.switch_capacities = vec![4.0, 4.0];
        m.transit_switch_keys[key(1, 1)] = 9;
        m
    }

    /// Behaviour: a switch's entry cost is the curve at load over capacity, times its cost factor, times
    /// the simulator's factor; from a congestion of 5 on, or for a switch the mirror does not know (zero
    /// capacity), it is the sentinel that keeps searches out.
    /// Why: `transit_switch_entry_cost` of the live simulator.
    #[test]
    fn switch_entry_cost_follows_the_congestion_curve() {
        let w = world(switch_mirror());
        assert_eq!(w.transit_switch_at(1, 1), 9);
        assert_eq!(w.transit_switch_at(1, 2), 0);
        assert_eq!(w.transit_switch_entry_cost(3), 1.0 * 3.0 * 0.5);
        assert_eq!(w.transit_switch_entry_cost(9), f32::from_bits(0x7eff_ffff));
        assert_eq!(w.transit_switch_entry_cost(77), f32::from_bits(0x7eff_ffff));
    }

    /// Behaviour: adding traffic to a switch raises its load in the mirror (the next entry cost sees it)
    /// and records the amount; a missing switch is created in id order, and routing through a missing
    /// switch without load records a zero load so the live side creates it too.
    /// Why: `add_transit_switch_traffic` and `route_transit_switch` of the live simulator create missing
    /// switches.
    #[test]
    fn switch_loads_are_added_in_the_mirror_and_recorded() {
        let mut w = world(switch_mirror());
        w.add_transit_switch_traffic(3, 2.0);
        assert_eq!(w.mirror.switches[0].1.load, 4.0);
        assert_eq!(w.transit_switch_entry_cost(3), 2.0 * 3.0 * 0.5);
        assert_eq!(w.route_transit_switch(3, Some(1.0)), 0.75);
        assert_eq!(w.mirror.switches[0].1.load, 5.0);
        w.add_transit_switch_traffic(5, 1.5);
        assert_eq!(w.mirror.switches.iter().map(|s| s.0).collect::<Vec<_>>(), vec![3, 5, 9]);
        assert_eq!(w.mirror.switch_capacities.len(), 3);
        assert_eq!(w.mirror.switches[1].1.load, 1.5);
        w.route_transit_switch(6, None);
        w.route_transit_switch(6, None);
        let chunk = w.take_chunk();
        assert_eq!(chunk.switch_loads, vec![(3, 2.0), (3, 1.0), (5, 1.5), (6, 0.0)]);
    }

    /// Behaviour: tunnels are found by their key, and ferry terminals by the key of either end; the
    /// search sees a terminal's links without their routes, and neighbor connections come out in list
    /// order.
    /// Why: the live lookups are map gets over the same keys.
    #[test]
    fn tunnels_and_ferries_are_found_by_key() {
        use super::super::{FerryNeighborLink, FerryTerminalLink};
        let mut m = blank_mirror();
        let tunnel = TunnelInfo { other_x: 4, other_z: 1, travel_type_mask: 3, ..TunnelInfo::default() };
        m.tunnels = vec![(10, TunnelInfo::default()), (20, tunnel.clone())];
        m.ferries = vec![
            FerryTerminal {
                end_cells: [1, 2, 7, 8],
                transit_networks: 0x40,
                terminal_links: vec![FerryTerminalLink {
                    other_key: 99,
                    other_exit_x: 3,
                    other_exit_z: 4,
                    length: 2.5,
                    route: vec![1, 2, 3],
                    ..FerryTerminalLink::default()
                }],
                neighbor_links: vec![FerryNeighborLink {
                    conn_x: -1,
                    conn_z: 2,
                    edge_x: 0,
                    edge_z: 2,
                    length: 4.0,
                    route_forward: vec![9],
                    ..FerryNeighborLink::default()
                }],
                ..FerryTerminal::default()
            },
            FerryTerminal { end_cells: [3, 3, 9, 9], transit_networks: 0x10, ..FerryTerminal::default() },
        ];
        m.ferry_by_first_end = vec![(0x0102, 0), (0x0303, 1)];
        m.ferry_by_second_end = vec![(0x0708, 0), (0x0909, 1)];
        let w = world(m);
        assert_eq!(w.tunnel_at(20), Some(tunnel));
        assert_eq!(w.tunnel_at(15), None);
        let t = w.ferry_terminal_at(0x0102).expect("terminal");
        assert_eq!(t.transit_networks, 0x40);
        assert_eq!(t.terminal_links, vec![PathFerryLink { other_exit_x: 3, other_exit_z: 4, length: 2.5 }]);
        assert_eq!(
            t.neighbor_links,
            vec![PathFerryNeighborLink { conn_x: -1, conn_z: 2, edge_x: 0, edge_z: 2, length: 4.0 }]
        );
        assert_eq!(w.ferry_terminal_at(0x0708), None);
        assert_eq!(
            (w.ferry_at_first_end(0x0303), w.ferry_at_second_end(0x0708), w.ferry_at_first_end(1)),
            (Some(1), Some(0), None)
        );
        assert_eq!(w.ferry_first_end_key(0), 0x0102);
        assert_eq!(
            (w.ferry_neighbor_link(0, -1, 2), w.ferry_neighbor_link(0, 0, 2), w.ferry_neighbor_link(0, 5, 5)),
            (Some(0), Some(0), None)
        );
        assert_eq!((w.ferry_terminal_link(0, 99), w.ferry_terminal_link(0, 1)), (Some(0), None));
        let connections = w.neighbor_connections();
        assert_eq!(connections.len(), 2);
        assert_eq!((connections[0].x, connections[0].z, connections[0].travel_mask), (7, 8, 0x40));
        assert_eq!(connections[0].entries, vec![(-1, 2, 4.0)]);
    }

    /// Behaviour: ferry uses wrap at 16 bits, update the mirror and are recorded one by one.
    /// Why: the live counters are u16 and the main thread replays the deltas.
    #[test]
    fn ferry_uses_are_counted_and_recorded() {
        use super::super::{FerryNeighborLink, FerryTerminalLink};
        let mut m = blank_mirror();
        m.ferries = vec![FerryTerminal {
            terminal_links: vec![FerryTerminalLink::default()],
            neighbor_links: vec![FerryNeighborLink::default()],
            use_count_cur: 0xfffe,
            ..FerryTerminal::default()
        }];
        let mut w = world(m);
        w.add_ferry_use(0, 3);
        w.add_ferry_neighbor_link_use(0, 0, 4, 1);
        w.add_ferry_terminal_link_use(0, 0, 0, 2);
        assert_eq!(w.mirror.ferries[0].use_count_cur, 1);
        assert_eq!(
            (w.mirror.ferries[0].neighbor_links[0].use_forward_cur, w.mirror.ferries[0].neighbor_links[0].use_back_cur),
            (4, 1)
        );
        assert_eq!(w.mirror.ferries[0].terminal_links[0].use_back_cur, 2);
        assert_eq!(
            w.take_chunk().ferry_uses,
            vec![
                FerryUse::Terminal { terminal: 0, amount: 3 },
                FerryUse::NeighborLink { terminal: 0, link: 0, forward: 4, back: 1 },
                FerryUse::TerminalLink { terminal: 0, link: 0, forward: 0, back: 2 },
            ]
        );
    }

    fn edge_mirror() -> Box<NetworkMirror> {
        let mut m = blank_mirror();
        let entry = |lo, hi, pool_key, capacity: f32| NeighborEdgeEntry {
            connection_mask_lo: lo,
            connection_mask_hi: hi,
            pool_key,
            capacity_bits: capacity.to_bits(),
        };
        // West edge: indexed by z (five rows); North and South: by x (six columns).
        m.neighbor_edges[0] = (0..5).map(|z| entry(0x08, 0x02, if z == 2 { 77 } else { 0 }, z as f32 + 0.5)).collect();
        m.neighbor_edges[1] = (0..6).map(|_| entry(0, 0x02, 0, 1.0)).collect();
        m.neighbor_edges[3] = (0..6).map(|_| entry(0, 0, 0, 1.0)).collect();
        m
    }

    /// Behaviour: an off-map cell picks its edge list and position (west by z, east by z, north and south
    /// by x); the edge's extra trip length is the entry's capacity and its mask is the entry's two bytes;
    /// an edge without entries gives nothing.
    /// Why: `get_traffic_neighbor_connection` and the neighbor edge lookups of the live simulator.
    #[test]
    fn neighbor_edges_give_costs_and_masks() {
        let w = world(edge_mirror());
        assert_eq!(w.neighbor_connection_cost(-1, 3), Some(3.5));
        assert_eq!(w.neighbor_connection_cost(2, -1), Some(1.0));
        assert_eq!(w.neighbor_edge_mask(-1, 3), Some(0x0208));
        assert_eq!(w.neighbor_edge_mask(2, -1), Some(0x0200));
        assert_eq!(w.neighbor_edge_mask(6, 3), None);
        assert_eq!(w.neighbor_connection_cost(6, 0), None);
    }

    /// Behaviour: the map cell inside an off-map neighbor connection: a west cell gives column 0, an east
    /// cell the last column, a north cell row 0, a south cell the last row; cells on the map, and corner
    /// cells outside on both axes, give -1 and leave the outputs.
    /// Why: `get_neighbor_connection_inner_cell` of the live simulator.
    #[test]
    fn inner_cells_of_neighbor_connections() {
        let w = world(blank_mirror());
        let inner = |x, z| {
            let (mut ox, mut oz) = (-9, -9);
            let r = w.neighbor_connection_inner_cell(x, z, &mut ox, &mut oz);
            (r, ox, oz)
        };
        assert_eq!(inner(-1, 3), (0, 0, 3));
        assert_eq!(inner(6, 3), (2, 5, 3));
        assert_eq!(inner(2, -1), (1, 2, 0));
        assert_eq!(inner(2, 5), (3, 2, 4));
        assert_eq!(inner(2, 2), (-1, -9, -9));
        assert_eq!(inner(-1, -1), (-1, -9, -9));
        assert_eq!(inner(-1, 5), (-1, -9, -9));
    }

    // Destinations.

    fn dest_mirror() -> Box<NetworkMirror> {
        let mut m = edge_mirror();
        m.dests = vec![
            DestLite {
                rect: rect(3, 3, 4, 3),
                is_lot: true,
                has_holder: true,
                max_capacity: [10, 20, 30, 40],
                used_capacity: [1, 2, 3, 4],
            },
            DestLite {
                rect: rect(0, 0, 0, 0),
                is_lot: false,
                has_holder: true,
                max_capacity: [5; 4],
                used_capacity: [0; 4],
            },
            DestLite {
                rect: rect(0, 0, 0, 0),
                is_lot: false,
                has_holder: true,
                max_capacity: [6; 4],
                used_capacity: [0; 4],
            },
            DestLite { rect: rect(-1, 2, -1, 2), is_lot: false, has_holder: false, ..DestLite::default() },
        ];
        m.cell_dest[key(3, 3)] = 1;
        m.cell_dest[key(4, 3)] = 1;
        m.pool_dests = vec![(77, 1)];
        m.common_pool_dest = Some(2);
        m.connection_dests = vec![((-1, 2, 9), 3)];
        m
    }

    /// Behaviour: a lot is found from any of its cells, with its rectangle and capacities; cells without
    /// a lot, and cells off the key range, have none.
    /// Why: the live lot manager answers `get_lot` per cell.
    #[test]
    fn lots_are_found_from_their_cells() {
        let w = world(dest_mirror());
        assert_eq!(w.lot_at(3, 3), Some(0));
        assert_eq!(w.lot_at(4, 3), Some(0));
        assert_eq!((w.lot_at(2, 3), w.lot_at(-1, 3), w.lot_at(3, 300)), (None, None, None));
        let mut r = rect(0, 0, 0, 0);
        w.lot_bounding_rect(0, &mut r);
        assert_eq!(r, rect(3, 3, 4, 3));
        assert_eq!((w.max_trip_capacity(0, 2), w.used_trip_capacity(0, 2)), (30, 3));
        assert!(w.dest_has_holder(0) && !w.dest_has_holder(3));
    }

    /// Behaviour: the neighbor pool of an off-map cell is its entry's own pool when it has one, the common
    /// pool otherwise, and none when the travel type's connection bits are not in the entry.
    /// Why: `get_neighbor_pool_property_holder` of the live simulator.
    #[test]
    fn neighbor_pools_follow_the_edge_entries() {
        let w = world(dest_mirror());
        // Walking (network 0) accepts bit 9 of the entry; the entry at z = 2 has pool 77.
        assert_eq!(w.neighbor_pool(0, -1, 2), Some(1));
        assert_eq!(w.neighbor_pool(0, -1, 3), Some(2));
        assert_eq!(w.neighbor_pool(-1, -1, 3), Some(2));
        // The south edge has no connection bits at all.
        assert_eq!(w.neighbor_pool(-1, 2, 5), None);
        assert_eq!(w.neighbor_pool(1, 2, -1), Some(2));
    }

    /// Behaviour: the neighbor connection of an off-map cell is the first connection type, in type order,
    /// that both the entry and the travel type accept and that exists; cells on the map have none.
    /// Why: `get_neighbor_connection` asks the neighbors simulator type by type.
    #[test]
    fn neighbor_connections_are_found_in_type_order() {
        let mut m = dest_mirror();
        m.connection_dests = vec![((-1, 2, 9), 3), ((-1, 3, 3), 2), ((-1, 3, 9), 1)];
        let w = world(m);
        assert_eq!(w.neighbor_connection(1, -1, 2), Some(3));
        assert_eq!(w.neighbor_connection(1, -1, 3), Some(2));
        assert_eq!(w.neighbor_connection(0, -1, 3), Some(1));
        assert_eq!(w.neighbor_connection(1, -1, 4), None);
        assert_eq!(w.neighbor_connection(1, 2, 2), None);
    }

    /// Behaviour: used capacities update in the mirror (the next check sees them) and the chunk keeps the
    /// last value per (destination, purpose); a purpose past the four kinds writes nothing.
    /// Why: later trips of a pass must see the capacity earlier ones used.
    #[test]
    fn used_capacities_are_written_and_recorded_once_per_place() {
        let mut w = world(dest_mirror());
        w.set_used_trip_capacity(0, 2, 5);
        w.set_used_trip_capacity(0, 2, 9);
        w.set_used_trip_capacity(1, 0, 4);
        w.set_used_trip_capacity(0, 6, 1);
        assert_eq!(w.used_trip_capacity(0, 2), 9);
        assert_eq!(w.take_chunk().capacities, vec![(0, 2, 9), (1, 0, 4)]);
    }

    /// Behaviour: destination bits and counts write through to the mirror; the chunk keeps the last bits
    /// per grid entry and the final counts, and the counts carry into the next chunk.
    /// Why: a destination that fills up must stop attracting later trips of the pass.
    #[test]
    fn destination_flags_and_counts_are_recorded_as_final_values() {
        let mut m = blank_mirror();
        m.destination_counts = [4, 3, 2, 1];
        let mut w = world(m);
        assert_eq!(w.recorder.chunk.destination_counts, [4, 3, 2, 1]);
        w.set_destination_flags(3, 4, 0x07);
        w.set_destination_flags(3, 4, 0x05);
        w.set_destination_flags(1, 1, 0x01);
        w.set_destination_count(2, 1);
        assert_eq!((w.destination_flags(3, 4), w.destination_count(2)), (0x05, 1));
        let chunk = w.take_chunk();
        assert_eq!(chunk.destination_flags, vec![(3 * 7 + 4, 0x05), (7 + 1, 0x01)]);
        assert_eq!(chunk.destination_counts, [4, 3, 1, 1]);
        assert_eq!(w.recorder.chunk.destination_counts, [4, 3, 1, 1]);
        assert!(w.recorder.chunk.destination_flags.is_empty());
    }

    /// Behaviour: neighbor trips, edge densities and trip length fills are recorded in call order; a
    /// fill also lands in the mirror's trip length map; the statistics are cumulative absolute values.
    /// Why: the main thread replays them in order.
    #[test]
    fn ordered_writes_and_statistics_are_recorded() {
        let mut w = world(blank_mirror());
        w.add_neighbor_trips(3, 1, 4, 10);
        w.add_neighbor_trips(3, 1, 4, 5);
        w.add_edge_density(0x0100_0102, 1, 2, 7);
        w.fill_trip_length(rect(1, 1, 2, 2), 9);
        w.set_neighbor_trip_length(-1, 2, 12.5);
        w.add_route_cost(1.5);
        w.add_route_cost(2.0);
        w.add_transit_switch_cost(0.25);
        w.count_trip(TripCounter::Searched);
        w.count_trip(TripCounter::Searched);
        w.add_attempted_trips(1, 3);
        w.add_routed_trips(1, 2);
        w.add_mode_trips(4, 6);
        w.set_routed_length_sum(8.0);
        assert_eq!(w.routed_length_sum(), 8.0);
        assert_eq!((w.mirror.trip_length[key(2, 1)], w.mirror.trip_length[key(3, 1)]), (9, 0));
        let c = w.take_chunk();
        assert_eq!(c.neighbor_trips, vec![(3, 1, 4, 10), (3, 1, 4, 5)]);
        assert_eq!(c.edge_densities, vec![(0x0100_0102, 1, 2, 7)]);
        assert_eq!(c.trip_length_fills, vec![(rect(1, 1, 2, 2), 9)]);
        assert_eq!(c.neighbor_trip_lengths, vec![(-1, 2, 12.5)]);
        assert_eq!((c.stats.route_cost, c.stats.transit_switch_cost), (3.5, 0.25));
        assert_eq!(c.stats.counters[TripCounter::Searched.index()], 2);
        assert_eq!((c.stats.attempted, c.stats.routed, c.stats.mode_trips[4]), ([0, 3, 0], [0, 2, 0], 6));
        assert_eq!(w.recorder.chunk.stats.route_cost, 3.5);
        assert_eq!(c.epoch, 7);
        assert_eq!(w.recorder.chunk.epoch, 7);
    }

    // The chunks.

    fn finished_source(w: &mut SnapshotWorld, index: u32, trips: usize) {
        w.load_source(SourceLite { index, cells: rect(0, 0, 0, 0), trips: vec![trip(1, 0, 3); trips] });
        assert!(w.next_source());
        w.set_need_next_source(true);
        w.close_source();
    }

    /// Behaviour: a chunk is full at 64 sources or at 512 trips, whichever comes first; handing it out
    /// empties the recorder (the epoch stays) and flushing an empty recorder gives nothing.
    /// Why: the main thread applies a chunk in one slice, so a chunk is bounded.
    #[test]
    fn chunks_fill_by_sources_or_by_trips() {
        let mut w = world(blank_mirror());
        assert!(!w.chunk_full());
        assert!(w.flush_chunk().is_none());
        for i in 0..63 {
            finished_source(&mut w, i, 1);
        }
        assert!(!w.chunk_full());
        finished_source(&mut w, 63, 1);
        assert!(w.chunk_full());
        let chunk = w.take_chunk();
        assert_eq!(chunk.sources.len(), CHUNK_MAX_SOURCES);
        assert_eq!(chunk.sources[5].source, 5);
        assert!(!w.chunk_full());
        finished_source(&mut w, 64, 300);
        assert!(!w.chunk_full());
        finished_source(&mut w, 65, 212);
        assert!(w.chunk_full());
        let chunk = w.flush_chunk().expect("a chunk");
        assert_eq!((chunk.sources.len(), chunk.epoch), (2, 7));
        assert!(w.flush_chunk().is_none());
    }

    /// Behaviour: a source the pass left unfinished stays open (no result yet); once finished it joins the
    /// chunk with its whole trip list, and a trip carries a route only where it differs from the trip of
    /// the same position that was sent, or has none to compare with.
    /// Why: a pass that ran out of time resumes inside the source, and trips may split.
    #[test]
    fn a_closed_source_sends_its_trip_list_and_changed_routes() {
        let mut w = world(blank_mirror());
        let mut kept = trip(2, 0, 3);
        kept.vec_0 = vec![1, 2];
        kept.vec_18 = vec![3];
        let mut changed = trip(4, 0, 0);
        changed.vec_0 = vec![9];
        w.load_source(SourceLite { index: 12, cells: rect(1, 2, 3, 4), trips: vec![kept.clone(), changed.clone()] });
        assert!(w.next_source());
        assert_eq!(w.source_cells(), rect(1, 2, 3, 4));
        assert!(!w.need_next_source() && !w.trip_split());
        w.open_source();
        w.close_source();
        assert!(w.recorder.chunk.sources.is_empty());
        assert!(w.source.is_some());
        let mut routed = w.trip(1);
        routed.byte_37 = 3;
        routed.vec_0 = vec![7, 7, 7];
        routed.vec_18 = vec![8];
        w.set_trip(1, routed.clone());
        let mut rest = routed.clone();
        rest.byte_37 = 0;
        w.insert_trip(2, rest);
        w.set_trip_count_of(0, 5);
        w.set_trip_flags(0, 8);
        w.set_need_next_source(true);
        w.close_source();
        assert!(w.source.is_none());
        let chunk = w.take_chunk();
        assert_eq!(chunk.sources.len(), 1);
        let s = &chunk.sources[0];
        assert_eq!(s.source, 12);
        assert_eq!(s.trips.len(), 3);
        assert_eq!((s.trips[0].scalars.count, s.trips[0].scalars.flags), (5, 8));
        assert_eq!((s.trips[0].outward.clone(), s.trips[0].back.clone()), (None, None));
        assert_eq!(
            (s.trips[1].scalars.state, s.trips[1].outward.clone(), s.trips[1].back.clone()),
            (3, Some(vec![7, 7, 7]), Some(vec![8]))
        );
        assert_eq!((s.trips[2].scalars.state, s.trips[2].outward.clone()), (0, Some(vec![7, 7, 7])));
        assert_eq!(w.recorder.trips, 0);
    }

    /// Behaviour: with no staged source the engine is told the pass is out of sources, and a finished
    /// full pass is marked for the main thread; staging a source clears the mark.
    /// Why: the worker feeds one source at a time and the main thread publishes the pass's statistics.
    #[test]
    fn without_a_staged_source_the_pass_is_over() {
        let mut w = world(blank_mirror());
        assert!(!w.next_source());
        w.finish_full_trips();
        assert!(w.phase_finished);
        w.load_source(SourceLite::default());
        assert!(!w.phase_finished);
        assert!(w.next_source());
        assert!(!w.next_source());
    }

    // The searches.

    /// Behaviour: a walk search over the mirror's one-way road, from the West neighbor to the cell beside
    /// its end, finds the route the path finder's own tests work out by hand: end cell (5,2), length 12,
    /// all four travellers arrived, a route that is kept for the reads after the search; the mirror is
    /// back in the world afterwards, and applying the route writes the four travellers' traffic onto the
    /// five road cells it crosses and the route's cost, both in the mirror and in the chunk.
    /// Why: the search and the route application must give the same result over a mirror as over the
    /// live simulator.
    #[test]
    fn a_walk_search_over_the_mirror_finds_and_applies_the_route() {
        let mut w = world(road_mirror());
        let (start, end) = (rect(-1, 2, -1, 2), rect(5, 2, 5, 2));
        w.set_start_rect(Leg::Outward, start);
        w.set_end_rect(Leg::Outward, end);
        w.set_travel_types(Leg::Outward, 1, 1);
        w.set_traffic_density(Leg::Outward, 4);
        w.set_destination_filter(Leg::Outward, trip_engine::FILTER_END_RECT);
        w.finder_mut(Leg::Outward).max_trip_length = 100.0;
        assert_eq!(w.find_path(Leg::Outward), 1);
        assert_eq!(w.mirror.cells.len(), KEYS);
        assert_eq!(w.end_cell(Leg::Outward), (5, 2));
        assert_eq!((w.trip_length(Leg::Outward), w.traffic_arrived(Leg::Outward)), (12.0, 4));
        assert_eq!(w.goal_travel_type(Leg::Outward), 0);
        let (mut route, mut types) = (Vec::new(), 0);
        w.compressed_route(Leg::Outward, &mut route, &mut types);
        assert!(!route.is_empty());
        assert_eq!(types, 1);
        apply_route(&mut w, &route, 4, start, 5, 2, STYLE_OUTWARD, 0);
        for x in 0..5 {
            assert_eq!(w.network_traffic(0, x, 2), 4.0, "traffic at column {x}");
        }
        assert_eq!(w.network_traffic(0, 5, 2), 0.0);
        let chunk = w.take_chunk();
        let wanted: Vec<(u8, u32, f32)> = (0..5).map(|x| (0, key(x, 2) as u32, 4.0)).collect();
        assert_eq!(chunk.traffic, wanted);
        assert_eq!(chunk.stats.route_cost, 20.0);
        assert!(!chunk.edge_densities.is_empty());
        assert!(chunk.commute_events.is_empty());
    }

    /// Behaviour: when mods listen to commutes, a finished search puts its commute event into the chunk.
    /// Why: mods hear every routed trip, in order, on the main thread.
    #[test]
    fn a_search_records_its_commute_event_when_mods_listen() {
        let mut m = road_mirror();
        m.tables.mods_listen_commute = true;
        let mut w = world(m);
        w.set_start_rect(Leg::Outward, rect(-1, 2, -1, 2));
        w.set_end_rect(Leg::Outward, rect(5, 2, 5, 2));
        w.set_travel_types(Leg::Outward, 1, 1);
        w.set_traffic_density(Leg::Outward, 4);
        w.set_destination_filter(Leg::Outward, trip_engine::FILTER_END_RECT);
        w.finder_mut(Leg::Outward).max_trip_length = 100.0;
        assert_eq!(w.find_path(Leg::Outward), 1);
        let chunk = w.take_chunk();
        assert_eq!(chunk.commute_events.len(), 1);
        let e = &chunk.commute_events[0];
        assert!(e.found);
        assert_eq!(e.commuters, 4);
        assert_eq!(e.route.len(), 5);
    }

    /// Behaviour: a full pass over one source whose trips find no destination (none flagged) fails them:
    /// the trip becomes failed with no route, nothing is applied, the searches are counted, the failed
    /// trips count as the longest trip for the source's average, which an off-map source stores on its
    /// neighbor connection, and the engine reports the pass out of sources afterwards.
    /// Why: this is the trip phase's bookkeeping for a source, run over the mirror end to end.
    #[test]
    fn a_full_pass_fails_trips_without_destinations_and_books_the_source() {
        let mut w = world(road_mirror());
        w.load_source(SourceLite { index: 3, cells: rect(-1, 2, -1, 2), trips: vec![trip(4, 0, 0)] });
        assert!(work_on_full_trips(&mut w, &mut NoClock));
        assert!(w.phase_finished);
        let chunk = w.flush_chunk().expect("a chunk");
        assert_eq!(chunk.sources.len(), 1);
        let t = &chunk.sources[0].trips[0];
        assert_eq!(t.scalars.state, TRIP_FAILED);
        assert_eq!((t.outward.clone(), t.back.clone()), (None, None));
        assert!(chunk.traffic.is_empty());
        assert_eq!(chunk.stats.counters[TripCounter::Searched.index()], 1);
        assert_eq!(chunk.stats.counters[TripCounter::Tallied.index()], 1);
        assert_eq!(chunk.stats.attempted, [4, 0, 0]);
        assert_eq!(chunk.neighbor_trip_lengths, vec![(-1, 2, 100.0)]);
        // The next source starts a new pass.
        w.load_source(SourceLite { index: 4, cells: rect(-1, 2, -1, 2), trips: vec![trip(2, 0, TRIP_FULL)] });
        assert!(work_on_full_trips(&mut w, &mut NoClock));
        assert_eq!(w.flush_chunk().expect("a chunk").sources[0].source, 4);
    }
}
