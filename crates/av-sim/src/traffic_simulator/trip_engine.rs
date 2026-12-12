//! The trip phase of the traffic simulator, written once over the world it runs in.
//!
//! Re-routing trips (state 17) and routing full trips (state 18) take the traffic sources one at a
//! time, search a route for each of their trips, add the routes' traffic to the network, and book the
//! results. Every read and write outside the trip logic itself goes through [`TripWorld`], so the same
//! code runs over the live simulator ([`super::live_world::LiveTripWorld`]) or over a plain-data copy of
//! it that lives on another thread.
//!
//! The work loops call [`PathWorld::enter`] and [`PathWorld::leave`] around each trip they handle, so
//! the destinations a world hands out never outlive one trip. The other entry points expect their
//! caller to do the same.

use av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
use av_iface::{GridRect, TripData};
use framework::cast::*;

use crate::path_finder::{K_TRAVEL_MODE_TO_TRANSIT_NETWORK, PathWorld, trip_key_shifted};

/// Trip flag: the return route is the outward route reversed.
pub const TRIP_REVERSIBLE: u8 = 1;
/// Trip flag: the trip's routes are searched but not added to the network; a commute with it accepts
/// any kind of job.
pub const TRIP_UNAPPLIED: u8 = 2;
/// Trip flag: the trip starts with one fixed travel type (its wealth byte holds the travel type).
pub const TRIP_FIXED_TRAVEL_TYPE: u8 = 4;
/// Trip flag: the trip was booked into the source's statistics.
pub const TRIP_BOOKED: u8 = 8;

/// Trip state: waiting for a full search.
pub const TRIP_FULL: u8 = 0;
/// Trip state: waiting for a search back to its known destination.
pub const TRIP_REROUTE: u8 = 1;
/// Trip state: routed.
pub const TRIP_ROUTED: u8 = 3;
/// Trip state: the search found no route.
pub const TRIP_FAILED: u8 = 5;

/// Search result: no route.
pub const SEARCH_FAILED: i32 = 0;
/// Search result: out of time; the search resumes on the next call.
pub const SEARCH_PAUSED: i32 = 2;

/// Search progress: no search running.
const PROGRESS_IDLE: i32 = 0;
/// Search progress: the outward search ran out of time.
const PROGRESS_OUTWARD: i32 = 1;
/// Search progress: the return search is running.
const PROGRESS_RETURN: i32 = 2;

/// Route application style: the outward route of a round trip.
pub const STYLE_OUTWARD: u32 = 0;
/// Route application style: the return route of a round trip.
pub const STYLE_RETURN: u32 = 1;
/// Route application style: a reversible route, applied in both directions.
pub const STYLE_BOTH_WAYS: u32 = 2;

/// Edge connection bits of the highway travel types: a trip leaving or entering the map on one of
/// them starts or ends on the highway's return tile.
const HIGHWAY_EDGE_BITS: u16 = 0x1108;
/// Travel types every person trip may switch to.
pub const PERSON_TRAVEL_TYPES: u32 = 0x1cf;
/// Travel types a person trip starts with when its travel type is not fixed: walking and car.
const PERSON_START_TRAVEL_TYPES: u32 = 3;
/// Travel types of freight trips: freight trucks only.
pub const FREIGHT_TRAVEL_TYPES: u32 = 0x30;
/// Trip setting: continue the search of the trip's previous part.
pub const SETTING_CONTINUE: u32 = 4;
/// Trip setting: a one-way trip.
pub const SETTING_ONE_WAY: u32 = 1;
/// Trip setting: the search may change travel type at a transfer cell.
pub const SETTING_TRANSFER: u32 = 8;
/// Destination filter: any destination with a matching destination flag.
pub const FILTER_DESTINATION_FLAGS: u32 = 0;
/// Destination filter: the end rectangle.
pub const FILTER_END_RECT: u32 = 3;
/// A transfer cell column that means "no transfer cell".
const NO_TRANSFER_CELL: u16 = 0xfffe;

/// One of the two path searches of a trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    /// The search from the source to the destination.
    Outward,
    /// The search from the destination back to the source.
    Return,
}

/// The trip counters the trip phase advances. The live simulator keeps them in one array; the other
/// phases (trip confirmation) advance them too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripCounter {
    /// A trip finished its search.
    Searched,
    /// A trip was split because fewer people arrived than set out.
    Split,
    /// A trip was walked by the source's final bookkeeping.
    Tallied,
    /// A trip went back to waiting for a full search.
    Unrouted,
    /// A re-routed trip found its route.
    Rerouted,
    /// A re-routed trip lost its destination's capacity.
    CapacityLost,
    /// The rest of a split trip was queued.
    SplitQueued,
}

impl TripCounter {
    /// The counter's index in the simulator's counter array.
    pub const fn index(self) -> usize {
        match self {
            Self::Searched => 0,
            Self::Split => 2,
            Self::Tallied => 11,
            Self::Unrouted => 13,
            Self::Rerouted => 15,
            Self::CapacityLost => 18,
            Self::SplitQueued => 23,
        }
    }
}

/// The scalar fields of a trip record, without its routes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TripScalars {
    /// How many people or freight units travel (`f30`).
    pub count: u32,
    /// The purpose: 0..=2 person trips by kind, 3 freight (`f34`).
    pub purpose: u8,
    /// The wealth of the travellers, or their travel type for a fixed travel type trip (`f35`).
    pub wealth: u8,
    /// The `TRIP_*` flags (`f36`).
    pub flags: u8,
    /// The `TRIP_*` state (`f37`).
    pub state: u8,
    /// The destination cell (`f38`, `f3a`).
    pub dest_x: i16,
    pub dest_z: i16,
    /// The trip length the search found (`f3c`).
    pub length: f32,
    /// The travel types the routes use, one bit each (`version_2_extra`).
    pub travel_types: u32,
}

impl TripScalars {
    /// The scalars of `trip`.
    pub fn of(trip: &TripData) -> Self {
        Self {
            count: trip.value_30,
            purpose: trip.byte_34,
            wealth: trip.byte_35,
            flags: trip.byte_36,
            state: trip.byte_37,
            dest_x: trip.short_38,
            dest_z: trip.short_3a,
            length: trip.float_3c,
            travel_types: trip.version_2_extra,
        }
    }
}

/// Where an outward search may end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TripGoal {
    /// A known place (a re-routed trip): the rectangle of the lot at the trip's destination, or the
    /// destination cell.
    Place(GridRect<i32>),
    /// Any destination whose cell has one of these destination flag bits.
    Destinations(u32),
}

/// The travel types and start costs an outward search uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TripTravel {
    /// A person trip: it may switch to the person travel types and starts with `start_types`, at the
    /// start costs `costs` if any. `split` continues the search of the trip's previous part.
    Person { split: bool, start_types: u32, costs: Option<[f32; 9]> },
    /// A freight trip: freight trucks only, one way.
    Freight,
    /// Any other purpose: no travel types at all.
    Other,
}

/// Everything [`setup_trip`] gives the outward search (the return search only gets its work time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TripSearchSetup {
    /// The trip's count.
    pub density: u32,
    /// Where the search may end.
    pub goal: TripGoal,
    /// The work time of both searches, in milliseconds.
    pub max_work_time_ms: u32,
    /// The source's cells.
    pub start_rect: GridRect<i32>,
    /// The longest trip the search accepts.
    pub max_trip_length: f32,
    /// The travel types.
    pub travel: TripTravel,
}

/// The time budget of one work call.
pub trait TripClock {
    /// The check at the head of each loop: true when the call's time is up.
    fn time_up(&mut self) -> bool;
    /// The milliseconds left in the call, at least 1.
    fn remaining_ms(&mut self) -> i32;
}

/// Everything the trip phase reads and writes beyond what a path search does ([`PathWorld`]).
///
/// Destinations are the [`PathWorld::Dest`] handles; ferry terminals and their links are indices into
/// the world's terminal list and each terminal's link lists.
pub trait TripWorld: PathWorld {
    // The map.

    /// The city's cells: first column and row to last column and row.
    fn map_rect(&self) -> GridRect<i32>;
    /// Bits per cell axis of the city's cell keys.
    fn cell_shift(&self) -> u32;
    /// The last column and row the highway return tile is measured against.
    fn highway_return_bounds(&self) -> (i32, i32);
    /// The driving side of the city's roads (true when the language settings give none).
    fn road_driving_side(&self) -> bool;
    /// The connection bits of the map-edge entry next to the off-map cell (x, z); `None` when that
    /// edge has no entries at all. A cell past the edge's entries is a bug of the caller.
    fn neighbor_edge_mask(&self, x: i32, z: i32) -> Option<u16>;

    // Destinations.

    /// Whether `dest` has a property holder (where its capacities live).
    fn dest_has_holder(&self, dest: Self::Dest) -> bool;
    /// Writes the used trip capacity of `kind` on `dest`.
    fn set_used_trip_capacity(&mut self, dest: Self::Dest, kind: u32, value: u32);
    /// The neighbor connection at the off-map cell (x, z) that `travel_type` may use, as a destination
    /// (it may have no property holder).
    fn neighbor_connection(&self, travel_type: i32, x: i32, z: i32) -> Option<Self::Dest>;
    /// Adds `count` trips of `purpose` and `travel_type` to the neighbor connection's daily trip
    /// counts. A connection without a property holder is a bug of the caller.
    fn add_neighbor_trips(&mut self, connection: Self::Dest, purpose: u8, travel_type: u8, count: u32);
    /// Stores the average trip length of an off-map source on the first neighbor connection at
    /// (x, z), if any.
    fn set_neighbor_trip_length(&mut self, x: i32, z: i32, length: f32);
    /// Writes `value` into the trip length map over `rect`.
    fn fill_trip_length(&mut self, rect: GridRect<i32>, value: u8);

    // Transit switches and ferries.

    /// The transit switch `id`, created when missing: adds `load` to its traffic when given, and
    /// returns its cost per traveller.
    fn route_transit_switch(&mut self, id: u32, load: Option<f32>) -> f32;
    /// Adds `cost` to the day's transit switch income.
    fn add_transit_switch_cost(&mut self, cost: f32);
    /// The cost per traveller of a ferry crossing.
    fn ferry_use_factor(&self) -> f32;
    /// The ferry terminal whose first end has the cell key `key`.
    fn ferry_at_first_end(&self, key: u32) -> Option<usize>;
    /// The ferry terminal whose second end has the cell key `key`.
    fn ferry_at_second_end(&self, key: u32) -> Option<usize>;
    /// The cell key of `terminal`'s first end.
    fn ferry_first_end_key(&self, terminal: usize) -> u32;
    /// The link of `terminal` to a neighbor city whose connection cell or edge cell is (x, z).
    fn ferry_neighbor_link(&self, terminal: usize, x: i16, z: i16) -> Option<usize>;
    /// The link of `terminal` to the terminal whose first end has the key `other_key`.
    fn ferry_terminal_link(&self, terminal: usize, other_key: u32) -> Option<usize>;
    /// Adds `amount` to `terminal`'s use count.
    fn add_ferry_use(&mut self, terminal: usize, amount: u16);
    /// Adds to the forward and back use counts of a neighbor link of `terminal`.
    fn add_ferry_neighbor_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16);
    /// Adds to the forward and back use counts of a terminal link of `terminal`.
    fn add_ferry_terminal_link_use(&mut self, terminal: usize, link: usize, forward: u16, back: u16);

    // The two path searches.

    /// Prepares the outward search of a trip ([`setup_trip`]); also gives the return search its work
    /// time.
    fn configure_trip_search(&mut self, setup: &TripSearchSetup);
    /// Runs (or resumes) the search: 0 no route, 1 found, 2 out of time.
    fn find_path(&mut self, leg: Leg) -> i32;
    /// The cell the search ended at.
    fn end_cell(&self, leg: Leg) -> (i32, i32);
    /// The route the search found, and the travel types it uses.
    fn compressed_route(&self, leg: Leg, route: &mut Vec<u8>, travel_types: &mut u32);
    /// Whether the found route can be driven back the same way.
    fn was_trip_reversible(&self, leg: Leg) -> bool;
    /// How many of the trip's travellers reached the destination.
    fn traffic_arrived(&self, leg: Leg) -> u32;
    /// The length of the found route.
    fn trip_length(&self, leg: Leg) -> f32;
    /// The search's start rectangle.
    fn start_rect(&self, leg: Leg) -> GridRect<i32>;
    fn set_start_rect(&mut self, leg: Leg, rect: GridRect<i32>);
    fn set_end_rect(&mut self, leg: Leg, rect: GridRect<i32>);
    /// Clears every trip setting.
    fn clear_all_flags(&mut self, leg: Leg);
    /// Sets one trip setting (`SETTING_*`).
    fn set_flag(&mut self, leg: Leg, setting: u32);
    fn set_traffic_density(&mut self, leg: Leg, density: u32);
    /// Sets the destination filter (`FILTER_*`).
    fn set_destination_filter(&mut self, leg: Leg, filter: u32);
    /// The travel type the found route arrives with.
    fn goal_travel_type(&self, leg: Leg) -> u8;
    /// The travel types the search may use and the ones it may start with.
    fn travel_types(&self, leg: Leg) -> (u16, u16);
    fn set_travel_types(&mut self, leg: Leg, allowed: u16, start: u16);
    /// The start cost table, if the trip set one.
    fn starting_costs(&self, leg: Leg) -> Option<[f32; 9]>;
    fn set_starting_costs(&mut self, leg: Leg, costs: Option<&[f32; 9]>);
    /// The cell where the route changed travel type (column, row, travel type).
    fn transfer_cell(&self, leg: Leg) -> (u16, u16, u8);
    fn set_transfer_cell(&mut self, leg: Leg, cell: (u16, u16, u8));
    fn set_max_work_time(&mut self, leg: Leg, ms: u32);
    /// Drops the search's state.
    fn reset_search(&mut self, leg: Leg);

    // Phase state.

    /// Whether the current source is done and the next one is due.
    fn need_next_source(&self) -> bool;
    fn set_need_next_source(&mut self, value: bool);
    /// Moves to the next traffic source and makes it the current one (false when none is left). Clears
    /// the need-next-source and split flags.
    fn next_source(&mut self) -> bool;
    /// Opens the current source's trip list.
    fn open_source(&mut self);
    /// Closes it.
    fn close_source(&mut self);
    /// The current source's cells.
    fn source_cells(&self) -> GridRect<i32>;
    /// Whether both searches must be reset before the next source.
    fn search_reset_requested(&self) -> bool;
    fn clear_search_reset(&mut self);
    /// Where the current trip's search stands (idle, outward out of time, return running).
    fn search_progress(&self) -> i32;
    fn set_search_progress(&mut self, value: i32);
    /// Whether the current trip is a round trip.
    fn round_trip(&self) -> bool;
    /// Marks the current trip as freight (one way) or as a person trip (round trip).
    fn set_freight_trip(&mut self, freight: bool);
    /// Whether the current trip continues a split trip.
    fn trip_split(&self) -> bool;
    fn set_trip_split(&mut self, value: bool);
    /// The work time of the current search, in milliseconds.
    fn max_work_time_ms(&self) -> i32;
    fn set_max_work_time_ms(&mut self, ms: i32);
    /// The longest trip a search accepts.
    fn trip_scale(&self) -> f32;
    /// The start cost table of the travellers of `wealth` (0..=2).
    fn initial_costs(&self, wealth: u8) -> [f32; 9];

    // The open source's trip list.

    fn source_trip_len(&self) -> usize;
    /// A copy of trip `i`.
    fn trip(&self, i: usize) -> TripData;
    fn trip_scalars(&self, i: usize) -> TripScalars;
    fn set_trip(&mut self, i: usize, trip: TripData);
    fn insert_trip(&mut self, i: usize, trip: TripData);
    fn remove_trip(&mut self, i: usize);
    fn set_trip_count_of(&mut self, i: usize, count: u32);
    fn set_trip_flags(&mut self, i: usize, flags: u8);

    // Statistics.

    fn count_trip(&mut self, counter: TripCounter);
    /// Adds to the trips of `purpose` that searched, routed or not.
    fn add_attempted_trips(&mut self, purpose: usize, count: u32);
    /// Adds to the trips of `purpose` that found a route.
    fn add_routed_trips(&mut self, purpose: usize, count: u32);
    /// The sum of the routed person trips' lengths, weighted by their counts.
    fn routed_length_sum(&self) -> f32;
    fn set_routed_length_sum(&mut self, value: f32);
    fn add_routed_length_count(&mut self, count: u32);
    /// The sum of the freight trips' lengths, weighted by their counts.
    fn freight_length_sum(&self) -> f32;
    fn set_freight_length_sum(&mut self, value: f32);
    fn add_freight_length_count(&mut self, count: u32);
    /// Adds to the trips that used `travel_type`.
    fn add_mode_trips(&mut self, travel_type: usize, count: u32);
    /// Publishes the travel type statistics of the finished pass.
    fn finish_full_trips(&mut self);
}

/// Whether (x, z) lies inside `map`.
fn in_map(map: GridRect<i32>, x: i32, z: i32) -> bool {
    map.x1 <= x && map.y1 <= z && map.x2 >= x && map.y2 >= z
}

/// The key of cell (x, z) in the ferry tables: the cell index kept to the bits a city of this size uses.
fn cell_key(shift: u32, x: i32, z: i32) -> u32 {
    (x << shift | z).cast_unsigned() & ((1 << (2 * shift)) - 1)
}

/// Rounds to nearest, ties to even, with the float magic-number trick (add 1.5 * 2^23 and keep the
/// low mantissa bits).
fn round_bits(v: f32) -> u32 {
    (v + 12582912.0f32).to_bits().wrapping_add(0xb4c0_0000)
}

/// Moves an off-map cell onto its highway return tile, by the road driving side. Same side as
/// `toward`: x < 0 moves z down, x past the last column moves z up, z < 0 moves x up, z past the last
/// row moves x down; the other side moves the other way. A cell on the map stays.
pub fn highway_return_tile(driving_side: bool, last: (i32, i32), x: &mut i32, z: &mut i32, toward: bool) {
    let xv = *x;
    let (d_out, d_in) = if driving_side == toward { (-1i32, 1i32) } else { (1, -1) };
    if xv < 0 {
        *z = z.wrapping_add(d_out);
    } else if xv > last.0 {
        *z = z.wrapping_add(d_in);
    } else if *z < 0 {
        *x = xv.wrapping_add(d_in);
    } else if *z > last.1 {
        *x = xv.wrapping_add(d_out);
    }
}

/// [`highway_return_tile`] with the world's driving side and bounds.
fn world_highway_return_tile<W: TripWorld>(w: &W, x: &mut i32, z: &mut i32, toward: bool) {
    highway_return_tile(w.road_driving_side(), w.highway_return_bounds(), x, z, toward);
}

/// The traffic `volume` travellers make in a car: the Carpool Incentive (`carpool`) cuts it to
/// ceil(0.8 * volume).
pub fn carpool_cut(volume: f32, carpool: bool) -> f32 {
    if carpool { (f32::from_bits(0x3f4c_cccd) * volume).ceil() } else { volume }
}

/// Whether a trip still has room at its destination: the lot at the destination cell, or off the map
/// the neighbor pool any travel type reaches. Without one (or without its property holder) only an
/// empty trip has room; otherwise the room is the destination's max capacity of the trip's purpose
/// minus what is used.
pub fn capacity_still_available<W: TripWorld>(w: &mut W, trip: &TripScalars) -> bool {
    let (x, z) = (i32::from(trip.dest_x), i32::from(trip.dest_z));
    let dest = if in_map(w.map_rect(), x, z) { w.lot_at(x, z) } else { w.neighbor_pool(-1, x, z) };
    let Some(dest) = dest else { return trip.count == 0 };
    if !w.dest_has_holder(dest) {
        return trip.count == 0;
    }
    let kind = u32::from(trip.purpose);
    let max = w.max_trip_capacity(dest, kind);
    let used = w.used_trip_capacity(dest, kind);
    max.wrapping_sub(used) >= trip.count
}

/// Adds `n` arrived travellers of `purpose` to the destination at (x, z). On the map that is the lot
/// there (nothing without one); off the map the neighbor pool of `travel_type`, and the neighbor
/// connection there, whose daily trip counts of person purposes grow by `n`. Without a property holder
/// nothing more happens. Otherwise the used capacity grows by `n` on the destination and the connection;
/// once it reaches the max capacity (read beforehand), the destination's cells lose the purpose's
/// destination flag and the purpose's destination count drops by one.
pub fn apply_traffic_to_destination<W: TripWorld>(w: &mut W, n: u32, x: i16, z: i16, travel_type: u8, purpose: u8) {
    let (cx, cz) = (i32::from(x), i32::from(z));
    let mut connection = None;
    let (dest, rect) = if in_map(w.map_rect(), cx, cz) {
        let Some(lot) = w.lot_at(cx, cz) else { return };
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        w.lot_bounding_rect(lot, &mut r);
        (Some(lot), r)
    } else {
        let pool = w.neighbor_pool(i32::from(travel_type), cx, cz);
        if let Some(c) = w.neighbor_connection(i32::from(travel_type), cx, cz) {
            if purpose <= 2 {
                w.add_neighbor_trips(c, purpose, travel_type, n);
            }
            connection = Some(c);
        }
        (pool, GridRect { x1: cx, y1: cz, x2: cx, y2: cz })
    };
    let Some(dest) = dest.filter(|&d| w.dest_has_holder(d)) else { return };
    let kind = u32::from(purpose);
    let cap = w.max_trip_capacity(dest, kind);
    let total = w.used_trip_capacity(dest, kind).wrapping_add(n);
    w.set_used_trip_capacity(dest, kind, total);
    if let Some(c) = connection
        && w.dest_has_holder(c)
    {
        w.set_used_trip_capacity(c, kind, total);
    }
    if total < cap {
        return;
    }
    let keep = (1u32.wrapping_shl(u32::from(purpose)) ^ 0xff).trunc::<u8>();
    for fx in rect.x1..=rect.x2 {
        for fz in rect.y1..=rect.y2 {
            let (xi, zi) = ((fx + 1).wrap::<usize>(), (fz + 1).wrap::<usize>());
            let v = w.destination_flags(xi, zi);
            w.set_destination_flags(xi, zi, v & keep);
        }
    }
    // Purposes past the third share the fourth count.
    let slot = usize::from(purpose).min(3);
    let count = w.destination_count(slot).wrapping_sub(1);
    w.set_destination_count(slot, count);
}

/// The forward and back amounts a ferry link gains for a route applied in `style`.
fn link_use(style: u32, amount: u16) -> Option<(u16, u16)> {
    match style {
        STYLE_OUTWARD => Some((amount, 0)),
        STYLE_BOTH_WAYS => Some((amount, amount)),
        STYLE_RETURN => Some((0, amount)),
        _ => None,
    }
}

/// Applies a compressed route of `n` travellers. Car points carry the Carpool Incentive's cut volume
/// ([`carpool_cut`], unless a mod's car volume rule turns the cut off). A return route (`STYLE_RETURN`) measures its
/// first point against the lot at (x, z) instead of `rect`. A first point next to the rectangle on
/// exactly one axis skips the ferry check; otherwise a ferry terminal there counts the crossing on its
/// link to the rectangle's neighbor city. The first point's entry edge is the step back into the
/// rectangle. Each point on the map adds the volume to its network's traffic (twice for both ways), the
/// transit switch's load, the edge density (saturating; both ways also the reverse table) and the ferry
/// counts of a crossing; every point adds volume times its travel type's cost. An invalid edge before the
/// last point stops the route with nothing more applied. At the end, except for a return route, the
/// destination gets the travellers ([`apply_traffic_to_destination`]); the costs go to the day's totals.
#[allow(clippy::too_many_arguments)]
pub fn apply_route<W: TripWorld>(
    w: &mut W,
    route: &[u8],
    n: u32,
    rect: GridRect<i32>,
    x: i16,
    z: i16,
    style: u32,
    purpose: u8,
) {
    let mut rd = CompressedRouteReader::default();
    rd.set_data(route);
    let vol = n.to_f32_lossy();
    let car = carpool_cut(vol, w.carpool_ordinance_on() && w.carpool_cuts_car_volume());
    let mut cur = UncompressedData::default();
    if !rd.get_next(&mut cur) {
        return;
    }
    let map = w.map_rect();
    let shift = w.cell_shift();
    let mut r = rect;
    if style == STYLE_RETURN {
        let (ax, az) = (i32::from(x), i32::from(z));
        r = GridRect { x1: ax, y1: az, x2: ax, y2: az };
        if in_map(map, ax, az)
            && let Some(lot) = w.lot_at(ax, az)
        {
            w.lot_bounding_rect(lot, &mut r);
        }
    }
    let (cx, cz) = (i32::from(cur.x), i32::from(cur.z));
    let adj_x = r.x1.wrapping_sub(1) == cx || r.x2.wrapping_add(1) == cx;
    let adj_z = r.y1.wrapping_sub(1) == cz || r.y2.wrapping_add(1) == cz;
    let mut sum = 0.0f32;
    // The next point. A failing read leaves it as it is, so its column keeps the first point's key
    // bits written below.
    let mut next = UncompressedData::default();
    if !(adj_x || adj_z) || (adj_x && adj_z) {
        let key = cell_key(shift, i32::from(cur.x), i32::from(cur.z));
        next.x = key.trunc::<u16>().cast_signed();
        if let Some(ti) = w.ferry_at_second_end(key) {
            let (rx, rz) = (r.x1.trunc::<i16>(), r.y1.trunc::<i16>());
            if let Some(l) = w.ferry_neighbor_link(ti, rx, rz) {
                let amt = if cur.flags == 1 { car } else { vol };
                sum = 0.0f32 + w.ferry_use_factor() * amt;
                let add = round_bits(amt).trunc::<u16>();
                if let Some((fwd, back)) = link_use(style, add) {
                    w.add_ferry_neighbor_link_use(ti, l, fwd, back);
                }
            }
        }
    }
    // The step back into the rectangle gives the first point's entry edge.
    let (mut px, mut pz) = (cx, cz);
    if r.x1 > cx {
        px = cx.wrapping_add(1);
    } else if r.x2 < cx {
        px = cx.wrapping_sub(1);
    } else if r.y1 > cz {
        pz = cz.wrapping_add(1);
    } else {
        pz = cz.wrapping_sub(1);
    }
    let dx = (px.trunc::<u16>()).wrapping_sub(cur.x.cast_unsigned());
    let dz = (pz.trunc::<u16>()).wrapping_sub(cur.z.cast_unsigned());
    cur.prev_direction = if dx == 0 {
        match dz {
            1 => 3,
            0xffff => 1,
            _ => 0xff,
        }
    } else if dz == 0 {
        match dx {
            1 => 2,
            0xffff => 0,
            _ => 0xff,
        }
    } else {
        0xff
    };
    let style_bit = u32::from(style == STYLE_RETURN) << 24;
    let mut last_ts = 0u32;
    let mut ts_sum = 0.0f32;
    let mut mode;
    loop {
        mode = cur.flags as usize;
        let amt = if mode == 1 { car } else { vol };
        let (cx, cz) = (i32::from(cur.x), i32::from(cur.z));
        let cost = w.travel_type_cost(mode);
        if !(map.x1 <= cx && map.y1 <= cz && map.x2 >= cx) {
            let has = rd.get_next(&mut next);
            sum += amt * cost;
            if !has {
                break;
            }
            cur = next;
            continue;
        }
        let has = rd.get_next(&mut next);
        let last = !has;
        if map.y2 < cz {
            sum += amt * cost;
            if !has {
                break;
            }
            cur = next;
            continue;
        }
        let net = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[mode];
        if w.network_info(net, cx, cz).is_some() && w.network_traffic_enabled(mode) {
            let mut v = w.network_traffic(net, cx, cz) + amt;
            if style == STYLE_BOTH_WAYS {
                v += amt;
            }
            w.set_network_traffic(net, cx, cz, v);
        }
        let id = w.transit_switch_at(cx, cz);
        if id != last_ts && id != 0 {
            // A ferry ride between two ferry points pays no switch.
            let load = !(mode == 6 && next.flags == 6);
            let fare = w.route_transit_switch(id, load.then_some(amt));
            if load {
                ts_sum += fare * amt;
            }
        }
        last_ts = id;
        let in_e = i32::from(cur.prev_direction);
        let out_e: i32 = if has {
            i32::from(cur.next_direction)
        } else if style != STYLE_RETURN {
            let ddz = (z.cast_unsigned()).wrapping_sub(cz.trunc::<u16>());
            let ddx = (x.cast_unsigned()).wrapping_sub(cx.trunc::<u16>());
            if ddx == 0 {
                match ddz {
                    1 => 3,
                    0xffff => 1,
                    _ => -1,
                }
            } else if ddz != 0 {
                -1
            } else {
                match ddx {
                    1 => 2,
                    0xffff => 0,
                    _ => -1,
                }
            }
        } else if cx < rect.x1 {
            2
        } else if cx > rect.x2 {
            0
        } else {
            1 + 2 * i32::from(cz < rect.y1)
        };
        let valid = out_e != -1 && in_e != 0xff && out_e != 0xff;
        if !(valid || last) {
            return;
        }
        let add = round_bits(amt);
        if valid {
            let base = trip_key_shifted(mode.trunc::<u32>(), cx, cz, shift);
            let (ie, oe) = (in_e.wrap::<usize>(), out_e.wrap::<usize>());
            w.add_edge_density(base | style_bit, ie, oe, add);
            if style == STYLE_BOTH_WAYS {
                w.add_edge_density(base | 0x0100_0000, oe, ie, add);
            }
        }
        if has && next.flag_bit7 != 0 {
            let k1 = cell_key(shift, cx, cz);
            if let Some(t1) = w.ferry_at_first_end(k1) {
                let add16 = add.trunc::<u16>();
                w.add_ferry_use(t1, add16);
                if style == STYLE_BOTH_WAYS {
                    w.add_ferry_use(t1, add16);
                }
                sum += w.ferry_use_factor() * amt;
                let k2 = cell_key(shift, i32::from(next.x), i32::from(next.z));
                if let Some(t2) = w.ferry_at_second_end(k2) {
                    let key_t2 = w.ferry_first_end_key(t2);
                    if let Some(l) = w.ferry_terminal_link(t1, key_t2) {
                        let (fwd, back) = if style == STYLE_RETURN { (0, add16) } else { (add16, 0) };
                        w.add_ferry_terminal_link_use(t1, l, fwd, back);
                    }
                    if style == STYLE_BOTH_WAYS
                        && let Some(l) = w.ferry_terminal_link(t2, k1)
                    {
                        w.add_ferry_terminal_link_use(t2, l, 0, add16);
                    }
                } else if let Some(l) = w.ferry_neighbor_link(t1, next.x, next.z)
                    && let Some((fwd, back)) = link_use(style, add16)
                {
                    w.add_ferry_neighbor_link_use(t1, l, fwd, back);
                }
            }
        }
        sum += amt * cost;
        if !has {
            break;
        }
        cur = next;
    }
    if style != STYLE_RETURN {
        apply_traffic_to_destination(w, n, x, z, mode.trunc::<u8>(), purpose);
    }
    w.add_route_cost(sum);
    w.add_transit_switch_cost(ts_sum);
}

/// Prepares the outward search for `trip`. A re-routed trip searches back to its destination (the lot's
/// rectangle, or the cell); any other trip searches destinations with its purpose's flag (all three job
/// kinds for an unapplied commute). The search starts at the source's cells with the simulator's work
/// time and the trip scale as max length. Person trips are round trips: they may switch to the person
/// travel types, start walking or by car at their wealth's start costs (or with their one fixed travel
/// type), and continue the previous search when the trip was split. Freight trips are one way, by
/// freight truck.
pub fn setup_trip<W: TripWorld>(w: &mut W, trip: &TripData) {
    let goal = if trip.byte_37 == TRIP_REROUTE {
        let (x, z) = (i32::from(trip.short_38), i32::from(trip.short_3a));
        let mut rect = GridRect { x1: x, y1: z, x2: x, y2: z };
        if in_map(w.map_rect(), x, z)
            && let Some(lot) = w.lot_at(x, z)
        {
            w.lot_bounding_rect(lot, &mut rect);
        }
        TripGoal::Place(rect)
    } else if trip.byte_36 & TRIP_UNAPPLIED != 0 && trip.byte_34 == 0 {
        TripGoal::Destinations(7)
    } else {
        TripGoal::Destinations(1u32.wrapping_shl(u32::from(trip.byte_34)))
    };
    let travel = if trip.byte_34 < 3 {
        w.set_freight_trip(false);
        let (start_types, costs) = if trip.byte_36 & TRIP_FIXED_TRAVEL_TYPE != 0 {
            (1u32.wrapping_shl(u32::from(trip.byte_35)), None)
        } else {
            (PERSON_START_TRAVEL_TYPES, (trip.byte_35 <= 2).then(|| w.initial_costs(trip.byte_35)))
        };
        TripTravel::Person { split: w.trip_split(), start_types, costs }
    } else if trip.byte_34 == 3 {
        w.set_freight_trip(true);
        TripTravel::Freight
    } else {
        TripTravel::Other
    };
    let setup = TripSearchSetup {
        density: trip.value_30,
        goal,
        max_work_time_ms: w.max_work_time_ms().cast_unsigned(),
        start_rect: w.source_cells(),
        max_trip_length: w.trip_scale(),
        travel,
    };
    w.configure_trip_search(&setup);
}

/// Runs the trip's search and returns its result: 0 failed, 1 found, 2 out of time. Unless the return
/// search is running, runs the outward search; when it finds a route, records the end cell and the route.
/// A one-way trip applies it; a round trip whose route is not reversible prepares and runs the return
/// search (possibly continued on the next call); a reversible one applies its route both ways. Unapplied
/// trips keep their routes off the network.
pub fn perform_path_search<W: TripWorld>(w: &mut W, trip: &mut TripData) -> i32 {
    let trip_flags = trip.byte_36;
    if w.search_progress() == PROGRESS_RETURN {
        return perform_return_search(w, trip, trip_flags);
    }
    let status = w.find_path(Leg::Outward);
    if status == SEARCH_PAUSED {
        w.set_search_progress(PROGRESS_OUTWARD);
        return SEARCH_PAUSED;
    }
    if status == SEARCH_FAILED {
        w.set_search_progress(PROGRESS_IDLE);
        return SEARCH_FAILED;
    }
    let (ex, ez) = w.end_cell(Leg::Outward);
    trip.short_38 = ex.trunc::<i16>();
    trip.short_3a = ez.trunc::<i16>();
    let style = if !w.round_trip() {
        w.compressed_route(Leg::Outward, &mut trip.vec_0, &mut trip.version_2_extra);
        if trip_flags & TRIP_UNAPPLIED != 0 {
            w.set_search_progress(PROGRESS_IDLE);
            return status;
        }
        STYLE_OUTWARD
    } else if !w.was_trip_reversible(Leg::Outward) {
        trip.byte_36 &= !TRIP_REVERSIBLE;
        setup_return_search(w);
        w.set_search_progress(PROGRESS_RETURN);
        return perform_return_search(w, trip, trip_flags);
    } else {
        trip.byte_36 |= TRIP_REVERSIBLE;
        w.compressed_route(Leg::Outward, &mut trip.vec_0, &mut trip.version_2_extra);
        if trip_flags & TRIP_UNAPPLIED != 0 {
            w.set_search_progress(PROGRESS_IDLE);
            return status;
        }
        STYLE_BOTH_WAYS
    };
    let arrived = w.traffic_arrived(Leg::Outward);
    let start = w.start_rect(Leg::Outward);
    let route = std::mem::take(&mut trip.vec_0);
    apply_route(w, &route, arrived, start, trip.short_38, trip.short_3a, style, trip.byte_34);
    trip.vec_0 = route;
    w.set_search_progress(PROGRESS_IDLE);
    status
}

/// Prepares the return search from the outward one: it starts at the lot (or cell) the outward search
/// ended at, ends at the outward start, and arrives with the outward route's travel type. A highway end
/// off the map moves onto its return tile, and so does a highway start.
fn setup_return_search<W: TripWorld>(w: &mut W) {
    let (mut end_x, mut end_z) = w.end_cell(Leg::Outward);
    let map = w.map_rect();
    if in_map(map, end_x, end_z) {
        if let Some(lot) = w.lot_at(end_x, end_z) {
            let mut r = w.start_rect(Leg::Return);
            w.lot_bounding_rect(lot, &mut r);
            w.set_start_rect(Leg::Return, r);
        }
    } else {
        let (mut x, mut z) = (end_x, end_z);
        if w.goal_travel_type(Leg::Outward).wrapping_sub(1) <= 1
            && w.neighbor_edge_mask(end_x, end_z).expect("the map edge has no entries") & HIGHWAY_EDGE_BITS != 0
        {
            world_highway_return_tile(w, &mut x, &mut z, false);
            end_x = x;
            end_z = z;
        }
        w.set_start_rect(Leg::Return, GridRect { x1: end_x, y1: end_z, x2: end_x, y2: end_z });
    }
    let s = w.start_rect(Leg::Outward);
    let (start_x, start_z) = (s.x1, s.y1);
    if in_map(map, start_x, start_z) {
        w.set_end_rect(Leg::Return, s);
    } else if w.neighbor_edge_mask(start_x, start_z).is_some_and(|f| f & HIGHWAY_EDGE_BITS != 0) {
        let (mut x, mut z) = (start_x, start_z);
        world_highway_return_tile(w, &mut x, &mut z, true);
        w.set_end_rect(Leg::Return, GridRect { x1: x, y1: z, x2: x, y2: z });
    } else {
        w.set_end_rect(Leg::Return, s);
    }
    w.clear_all_flags(Leg::Return);
    w.set_flag(Leg::Return, SETTING_ONE_WAY);
    let arrived = w.traffic_arrived(Leg::Outward);
    w.set_traffic_density(Leg::Return, arrived);
    w.set_destination_filter(Leg::Return, FILTER_END_RECT);
    let goal = w.goal_travel_type(Leg::Outward);
    let allowed = w.travel_types(Leg::Outward).0;
    w.set_travel_types(Leg::Return, allowed, (1u32.wrapping_shl(u32::from(goal))).trunc::<u16>());
    let costs = w.starting_costs(Leg::Outward);
    w.set_starting_costs(Leg::Return, costs.as_ref());
    let transfer = w.transfer_cell(Leg::Outward);
    if transfer.0 != NO_TRANSFER_CELL {
        w.set_transfer_cell(Leg::Return, transfer);
        w.set_flag(Leg::Return, SETTING_TRANSFER);
    }
}

/// Runs the return search. When it finds a route, the trip keeps both routes (their travel types
/// joined) and, unless unapplied, the outward and the return routes are applied with the outward
/// search's arrivals and start rectangle.
fn perform_return_search<W: TripWorld>(w: &mut W, trip: &mut TripData, flags: u8) -> i32 {
    let status = w.find_path(Leg::Return);
    if status == SEARCH_PAUSED {
        return SEARCH_PAUSED;
    }
    w.set_search_progress(PROGRESS_IDLE);
    if status == SEARCH_FAILED {
        return SEARCH_FAILED;
    }
    w.compressed_route(Leg::Outward, &mut trip.vec_0, &mut trip.version_2_extra);
    let mut back_types = 0u32;
    w.compressed_route(Leg::Return, &mut trip.vec_18, &mut back_types);
    trip.version_2_extra |= back_types;
    if flags & TRIP_UNAPPLIED != 0 {
        return status;
    }
    let (arrived, start) = (w.traffic_arrived(Leg::Outward), w.start_rect(Leg::Outward));
    let route = std::mem::take(&mut trip.vec_0);
    apply_route(w, &route, arrived, start, trip.short_38, trip.short_3a, STYLE_OUTWARD, trip.byte_34);
    trip.vec_0 = route;
    let (arrived, start) = (w.traffic_arrived(Leg::Outward), w.start_rect(Leg::Outward));
    let route = std::mem::take(&mut trip.vec_18);
    apply_route(w, &route, arrived, start, trip.short_38, trip.short_3a, STYLE_RETURN, trip.byte_34);
    trip.vec_18 = route;
    status
}

/// Resets both searches when a reset was requested.
fn reset_searches<W: TripWorld>(w: &mut W) {
    if w.search_reset_requested() {
        w.reset_search(Leg::Outward);
        w.reset_search(Leg::Return);
        w.set_search_progress(PROGRESS_IDLE);
        w.clear_search_reset();
    }
}

/// Books the open source's trips. Routed trips are marked booked and add count times length to the
/// source's total; applied ones also add to the per-purpose counts, the length sums and the travel
/// type counts. Failed trips count as max length, without booking. With some travellers, the
/// average length is stored: off the map on the first neighbor connection there; on the map over the
/// source's cells, as 0 when some trip failed, else the average over the max length scaled to 1..=255.
pub fn complete_trip_source_calculations<W: TripWorld>(w: &mut W) {
    let n_trips = w.source_trip_len();
    if n_trips == 0 {
        return;
    }
    let max_length = w.trip_scale();
    let mut total = 0.0f32;
    let mut cnt = 0u32;
    let mut failed = false;
    for i in 0..n_trips {
        w.count_trip(TripCounter::Tallied);
        let t = w.trip_scalars(i);
        let d = t.flags;
        if t.state == TRIP_ROUTED {
            w.set_trip_flags(i, d | TRIP_BOOKED);
            let n = t.count;
            let v = n.to_f32_lossy() * t.length;
            total += v;
            cnt = cnt.wrapping_add(n);
            if d & TRIP_UNAPPLIED == 0 {
                let purpose = t.purpose as usize;
                if purpose <= 2 {
                    w.add_attempted_trips(purpose, n);
                    w.add_routed_trips(purpose, t.count);
                    let s = t.count.to_f32_lossy() * t.length + w.routed_length_sum();
                    w.set_routed_length_sum(s);
                    w.add_routed_length_count(t.count);
                } else if purpose == 3 {
                    let s = w.freight_length_sum() + v;
                    w.set_freight_length_sum(s);
                    w.add_freight_length_count(t.count);
                }
                for b in 0..9usize {
                    if (t.travel_types >> b) & 1 != 0 {
                        w.add_mode_trips(b, t.count);
                    }
                }
            }
        } else {
            w.set_trip_flags(i, d & !TRIP_BOOKED);
            if t.state == TRIP_FAILED {
                let n = t.count;
                let v = n.to_f32_lossy() * max_length;
                if d & TRIP_UNAPPLIED == 0 && t.purpose <= 2 {
                    w.add_attempted_trips(t.purpose as usize, n);
                }
                total += v;
                cnt = cnt.wrapping_add(n);
                failed = true;
                if t.purpose == 3 {
                    let s = t.count.to_f32_lossy() * max_length + w.freight_length_sum();
                    w.set_freight_length_sum(s);
                    w.add_freight_length_count(t.count);
                }
            }
        }
    }
    if cnt == 0 {
        return;
    }
    let avg = total / cnt.cast_signed().to_f32_lossy();
    let r = w.source_cells();
    if !in_map(w.map_rect(), r.x1, r.y1) {
        w.set_neighbor_trip_length(r.x1, r.y1, avg);
        return;
    }
    let b: u8 = if failed {
        0
    } else {
        let v = round_bits(avg / max_length * 255.0f32);
        if v > 255 {
            255
        } else if v == 0 {
            1
        } else {
            v.trunc::<u8>()
        }
    };
    w.fill_trip_length(r, b);
}

/// Joins each waiting trip with the later trips of the same purpose and wealth: their counts add up
/// and the later trips leave the list.
fn merge_waiting_trips<W: TripWorld>(w: &mut W) {
    let mut i = 0usize;
    while i < w.source_trip_len() {
        let a = w.trip_scalars(i);
        if a.state == TRIP_FULL {
            let mut j = i + 1;
            while j < w.source_trip_len() {
                let b = w.trip_scalars(j);
                if b.purpose == a.purpose && b.wealth == a.wealth {
                    let count = w.trip_scalars(i).count;
                    w.set_trip_count_of(i, count.wrapping_add(b.count));
                    w.remove_trip(j);
                } else {
                    j += 1;
                }
            }
        }
        i += 1;
    }
}

/// State 17: re-routes trips, checking the clock at the head of each loop (time up: false). Takes the
/// sources one at a time (none left: true), resetting the searches when asked. Each re-route trip that is
/// not resuming a search first checks its destination's capacity (lost: back to waiting) and is set up;
/// its search then gets the remaining time. Out of time stops the call with the trip resuming next time;
/// found makes it routed with its length; otherwise it failed. A source walked to its end joins its
/// waiting trips and asks for the next source.
pub fn work_on_re_route_trips<W: TripWorld, C: TripClock>(w: &mut W, clock: &mut C) -> bool {
    let mut timed_out = false;
    loop {
        if clock.time_up() || timed_out {
            return false;
        }
        if w.need_next_source() && !w.next_source() {
            return true;
        }
        reset_searches(w);
        w.open_source();
        let mut i = 0usize;
        let mut paused = false;
        while i < w.source_trip_len() {
            if clock.time_up() {
                timed_out = true;
                break;
            }
            if w.trip_scalars(i).state != TRIP_REROUTE {
                i += 1;
                continue;
            }
            let mut t = w.trip(i);
            w.enter();
            if w.search_progress() == PROGRESS_IDLE {
                if capacity_still_available(w, &TripScalars::of(&t)) {
                    setup_trip(w, &t);
                } else {
                    t.byte_37 = TRIP_FULL;
                    w.count_trip(TripCounter::Unrouted);
                    w.count_trip(TripCounter::CapacityLost);
                }
                w.set_trip(i, t.clone());
                if t.byte_37 != TRIP_REROUTE {
                    w.leave();
                    i += 1;
                    continue;
                }
            }
            let ms = clock.remaining_ms();
            w.set_max_work_time_ms(ms);
            let r = perform_path_search(w, &mut t);
            if r != SEARCH_PAUSED {
                w.count_trip(TripCounter::Searched);
                if r == 1 {
                    t.byte_37 = TRIP_ROUTED;
                    t.float_3c = w.trip_length(Leg::Outward);
                    w.count_trip(TripCounter::Rerouted);
                } else {
                    t.byte_37 = TRIP_FAILED;
                }
            }
            w.set_trip(i, t);
            w.leave();
            if r == SEARCH_PAUSED {
                paused = true;
                break;
            }
            i += 1;
        }
        if !paused && !timed_out {
            merge_waiting_trips(w);
            w.set_need_next_source(true);
        }
        w.close_source();
        if paused {
            return false;
        }
    }
}

/// State 18: like [`work_on_re_route_trips`], for the waiting trips: each is set up (unless resuming)
/// and both searches get the remaining time. A found trip becomes routed with its length; when fewer
/// travellers arrived than set out, the rest is queued right after it as a new waiting trip that
/// continues the search. A source walked to its end is booked
/// ([`complete_trip_source_calculations`]). With no source left, the pass's travel type statistics
/// are published and the call returns true.
pub fn work_on_full_trips<W: TripWorld, C: TripClock>(w: &mut W, clock: &mut C) -> bool {
    let mut timed_out = false;
    loop {
        if clock.time_up() || timed_out {
            return false;
        }
        if w.need_next_source() && !w.next_source() {
            w.finish_full_trips();
            return true;
        }
        reset_searches(w);
        w.open_source();
        let mut i = 0usize;
        let mut paused = false;
        while i < w.source_trip_len() {
            if clock.time_up() {
                timed_out = true;
                break;
            }
            if w.trip_scalars(i).state != TRIP_FULL {
                i += 1;
                continue;
            }
            let mut t = w.trip(i);
            w.enter();
            if w.search_progress() == PROGRESS_IDLE {
                setup_trip(w, &t);
            }
            let ms = clock.remaining_ms();
            w.set_max_work_time_ms(ms);
            w.set_max_work_time(Leg::Outward, ms.cast_unsigned());
            let back = w.max_work_time_ms().cast_unsigned();
            w.set_max_work_time(Leg::Return, back);
            let r = perform_path_search(w, &mut t);
            if r == SEARCH_PAUSED {
                w.set_trip(i, t);
                w.leave();
                paused = true;
                break;
            }
            w.count_trip(TripCounter::Searched);
            if r == 1 {
                t.byte_37 = TRIP_ROUTED;
                t.float_3c = w.trip_length(Leg::Outward);
                let arrived = w.traffic_arrived(Leg::Outward);
                if arrived < t.value_30 {
                    let mut rest = t.clone();
                    rest.value_30 = t.value_30.wrapping_sub(arrived);
                    rest.byte_37 = TRIP_FULL;
                    t.value_30 = t.value_30.wrapping_sub(rest.value_30);
                    w.set_trip(i, t);
                    w.insert_trip(i + 1, rest);
                    w.count_trip(TripCounter::Unrouted);
                    w.count_trip(TripCounter::Split);
                    w.count_trip(TripCounter::SplitQueued);
                    w.set_trip_split(true);
                    w.leave();
                    i += 1;
                    continue;
                }
            } else {
                t.byte_37 = TRIP_FAILED;
            }
            w.set_trip(i, t);
            w.leave();
            i += 1;
        }
        if !paused && !timed_out {
            w.set_need_next_source(true);
            w.enter();
            complete_trip_source_calculations(w);
            w.leave();
        }
        w.close_source();
        if paused {
            return false;
        }
    }
}
