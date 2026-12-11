//! `FindPath` outcomes on a one-way road (row 2, columns 0..=5, East only) entered from the West
//! neighbor: the goal it finds, the trip length, how many nodes it closes, and what is left in the
//! queue, for an end beside the road, an end off the map, an unreachable end with and without the
//! nearest-node fallback, a length limit, and searches that never start. Every expected value is
//! worked out by hand from the original's `FindPath`, `AddTripNode`, `AtGoal` and
//! `DoSuccessfulTrip`: each road step costs the type's inverse speed 2 plus the record's extra cost
//! 1, and every trip starts at cost 0.5.
use super::*;
use crate::thread_state::THREAD_STATE;
use std::collections::VecDeque;

const CX: i32 = 6;
const CZ: i32 = 5;

fn road(x: i32, z: i32) -> bool {
    z == 2 && (0..CX).contains(&x)
}

/// The road: a walk (type 0) record on every road cell whose entry from the West edge leads only
/// East, with no type changes and no flags.
struct Sim;

impl PathFinderTrafficSim for Sim {
    unused_sim_methods!(
        destination_count destination_flags rail_prior_word trip_scale_for_display get_max_trip_capacity
        get_used_trip_capacity get_neighbor_pool_property_holder get_traffic_neighbor_connection
        set_destination_flags set_destination_count add_transit_switch_traffic network_traffic_enabled
        set_network_traffic with_edge_density travel_type_cost trip_cost_total set_trip_cost_total
        transit_switch_entry_cost get_neighbor_connection_inner_cell tunnel_at ferry_terminal_at
    );
    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        let (x, z) = (i32::try_from(cell >> 8).expect("x"), i32::try_from(cell & 0xff).expect("z"));
        match word {
            0 if road(x, z) => 0x0004,
            9 => 0xffff,
            _ => 0,
        }
    }
    fn cell_flags(&self, _: usize) -> u8 {
        0
    }
    fn get_network_info(&self, net: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        (net == 0 && road(x, z)).then_some(PathFinderNetworkInfo {
            congestion_scale: 1.0,
            kind: 0,
            extra_step_cost: 1.0,
        })
    }
    fn default_starting_costs(&self) -> [f32; 9] {
        [0.5; 9]
    }
    fn start_ring_count(&self) -> u32 {
        1
    }
    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        Vec::new()
    }
    fn transit_switch_at(&self, _: i32, _: i32) -> u32 {
        0
    }
    fn network_traffic(&self, _: u32, _: i32, _: i32) -> f32 {
        0.0
    }
    fn f96c(&self) -> u32 {
        0
    }
    fn travel_type_ends_in_cell(&self, _: usize) -> bool {
        true
    }
    fn path_heuristic_weight(&self) -> f32 {
        1.0
    }
}

/// What a search left behind.
struct Search {
    result: i32,
    s: PathFinderState,
    /// Keeps the simulator the state points to alive.
    _sim: Rc<dyn PathFinderTrafficSim>,
}

impl Search {
    /// The goal node's cell.
    fn goal_cell(&self) -> Option<(i16, i16)> {
        self.s.goal.map(|g| (self.s.nodes.nodes[g as usize].x, self.s.nodes.nodes[g as usize].z))
    }
    /// How many nodes the search closed (every popped node but a goal).
    fn closed(&self) -> usize {
        self.s.nodes.nodes[..self.s.nodes.next].iter().filter(|n| n.closed != 0).count()
    }
    fn route(&self) -> Vec<[u16; 3]> {
        self.s.route.as_ref().expect("a route").iter().map(|d| [d.x, d.z, u16::from(d.travel_type)]).collect()
    }
}

/// A walk search to `end` with trip `flags`, a length limit of `max_len` and travel types `types`,
/// set up but not run.
fn prepare(end: GridRect<i32>, flags: u32, max_len: f32, types: u16) -> Search {
    THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow_mut()[0][0] = 2.0);
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(&sim));
    s.init_tables(CX, CZ);
    s.travel_types = types;
    s.travel_types_2 = types;
    s.trip_destination_filter = PathFinder_TripDestinationFilter(3);
    s.start_rect = GridRect { x1: -1, y1: 2, x2: -1, y2: 2 };
    s.end_rect = end;
    s.flags = flags;
    s.max_trip_length = max_len;
    s.traffic_density = 4;
    s.route = Some(VecDeque::new());
    Search { result: -1, s, _sim: sim }
}

/// The same search, run once.
fn search(end: GridRect<i32>, flags: u32, max_len: f32, types: u16) -> Search {
    let mut r = prepare(end, flags, max_len, types);
    r.result = r.s.find_path();
    r
}

fn cell(x: i32, z: i32) -> GridRect<i32> {
    GridRect { x1: x, y1: z, x2: x, y2: z }
}

/// Behaviour: with the end at (5,2), the search pops (0,2) .. (4,2) and stops at (4,2), whose East
/// neighbor is the end: result 1, end cell (5,2), length 4 * 3 = 12, arrived = density 4, four
/// nodes closed, the goal pushed back (queue 1), and the route (0,2) .. (4,2) on type 0.
/// Why: `PathFinder::AtGoal` (filter 3) accepts a neighbor in an end rect inside the map;
/// `FindPath` then pushes the goal again and `DoSuccessfulTrip` sets length goal - root cost.
#[test]
fn an_end_beside_the_road_is_reached_from_its_neighbor() {
    let r = search(cell(5, 2), 0, 100.0, 1);
    assert_eq!(r.result, 1);
    assert_eq!(r.goal_cell(), Some((4, 2)));
    assert_eq!((r.s.end_cell_x, r.s.end_cell_z, r.s.traffic_arrived), (5, 2, 4));
    assert_eq!(r.s.max_trip_length, 12.0);
    assert_eq!((r.closed(), r.s.queue.count), (4, 1));
    assert_eq!(r.route(), [[0, 2, 0], [1, 2, 0], [2, 2, 0], [3, 2, 0], [4, 2, 0]]);
    assert_eq!((r.s.transfer_cell_x, r.s.transfer_cell_z), (0xfffe, 0xfffe));
    assert_eq!(r.s.max_costs, [100.5; 9]);
    assert_eq!(r.s.goal_rect, GridRect { x1: -5, y1: -2, x2: 3, y2: 6 });
}

/// Behaviour: with the end on the East neighbor (6,2), the walk leaves the map from (5,2) at a step
/// cost equal to that node's distance estimate (1): length 15 + 1 = 16, end cell (6,2), six nodes
/// closed before the goal.
/// Why: `FindPath` adds the off-map neighbor as a "between" node whose step cost is the node's
/// score minus its cost, and an end rect outside the map is only met inside it.
#[test]
fn an_end_off_the_map_costs_the_last_distance_estimate() {
    let r = search(cell(6, 2), 0, 100.0, 1);
    assert_eq!(r.result, 1);
    assert_eq!(r.goal_cell(), Some((6, 2)));
    assert_eq!((r.s.end_cell_x, r.s.end_cell_z), (6, 2));
    assert_eq!(r.s.max_trip_length, 16.0);
    assert_eq!((r.closed(), r.s.queue.count), (6, 1));
    assert_eq!(r.route().len(), 7);
}

/// Behaviour: an end off the road at (5,4) is never met: every node (the six road cells and the
/// East exit) is closed, the result is 0, no goal, nothing arrived and the length is kept.
/// Why: `FindPath` returns 0 when the queue runs dry without trip setting bit 1.
#[test]
fn an_unreachable_end_fails_after_closing_every_node() {
    let r = search(cell(5, 4), 0, 100.0, 1);
    assert_eq!((r.result, r.s.goal, r.s.traffic_arrived), (0, None, 0));
    assert_eq!((r.closed(), r.s.queue.count), (7, 0));
    assert_eq!(r.s.max_trip_length, 100.0);
    assert!(r.route().is_empty());
}

/// Behaviour: with trip setting bit 1 and a route, the same dry search takes the node nearest to
/// (5,4), the road cell (5,2) at distance 2, as its goal: result 1, length 15, route (0,2) ..
/// (5,2), nothing arrived.
/// Why: `FindPath` with bit 1, filter 3 and a route walks the node table for the smallest
/// `DistanceToRectangle` and runs `DoSuccessfulTrip` on it.
#[test]
fn a_dry_search_with_setting_bit_1_ends_at_the_nearest_node() {
    let r = search(cell(5, 4), 2, 100.0, 1);
    assert_eq!(r.result, 1);
    assert_eq!(r.goal_cell(), Some((5, 2)));
    assert_eq!((r.s.max_trip_length, r.s.traffic_arrived), (15.0, 0));
    assert_eq!(r.route().len(), 6);
    assert_eq!(r.route()[5], [5, 2, 0]);
}

/// Behaviour: a length limit of 7 (max cost 7.5) stops the walk at (2,2) (cost 6.5): the step to
/// (3,2) (cost 9.5) counts one over-length step, three nodes are closed and the result is 0.
/// Why: `FindPath` sets max cost = length + start cost per type, and `AddTripNode` counts a step
/// over it instead of adding the node.
#[test]
fn a_length_limit_stops_the_walk() {
    let r = search(cell(5, 2), 0, 7.0, 1);
    assert_eq!(r.result, 0);
    assert_eq!((r.closed(), r.s.over_length[0], r.s.dropped_types), (3, 1, 0));
    assert_eq!(r.s.max_costs[0], 7.5);
}

/// Behaviour: with no travel types, or with no road type the start ring can use (type 1 only),
/// nothing is searched: result 0 and no node.
/// Why: `FindPath` returns 0 when the second travel type mask is 0 and when `CreateStartNodes`
/// finds nothing.
#[test]
fn a_search_without_a_start_returns_0() {
    for types in [0, 2] {
        let r = search(cell(5, 2), 0, 100.0, types);
        assert_eq!((r.result, r.s.nodes.next, r.s.queue.count), (0, 0, 0), "types {types}");
    }
}

/// Runs the search to (5,2) with a 1 ms budget on a clock that jumps far past any deadline on every
/// read, starting from timer history `history`; calls `find_path` until it stops returning 2.
/// Returns the result of every call, the search, and the timer history after each call.
fn timed_search(history: [i32; 2]) -> (Vec<i32>, Search, Vec<[i32; 2]>) {
    framework::clock::install_virtual(0);
    framework::clock::set_read_hook(Some(Rc::new(|| 1u64 << 40)));
    THREAD_STATE.with(|tls| tls.timer_history_path_finder.set(history));
    let mut r = prepare(cell(5, 2), 0, 100.0, 1);
    r.s.max_work_time = 1;
    let (mut results, mut histories) = (Vec::new(), Vec::new());
    loop {
        let v = r.s.find_path();
        results.push(v);
        histories.push(THREAD_STATE.with(|tls| tls.timer_history_path_finder.get()));
        if v != 2 || results.len() > 20 {
            break;
        }
    }
    framework::clock::uninstall_virtual();
    r.result = *results.last().expect("one call");
    (results, r, histories)
}

/// Behaviour: with a work time and the default timer step 1024, the clock is checked after every
/// popped node; out of time, the search returns 2 with the resume flag set, and each later call
/// goes on from the open queue (no new start nodes) for one more node. The fifth call reaches the
/// goal: the same trip as an untimed search (length 12, four nodes closed, route (0,2) .. (4,2)).
/// Each timed-out call counted 1024, one step under the timer's 1024..=5119 band, so the history's
/// second word goes down to -4 and is reset to 0 while the step (already 1024) stays.
/// Why: `PathFinder::FindPath` adds the history's step to the count after closing each node,
/// reads the clock when the count's low 10 bits are 0, sets the resume field and returns 2 when the
/// deadline passed; the resume field skips the start setup. `~DynamicLimitTimer` lowers the
/// second word for a count in 1024..=5119 and only doubles a step below 1024 at -4.
#[test]
fn an_out_of_time_search_resumes_node_by_node() {
    let (results, r, histories) = timed_search([0x400, 0]);
    assert_eq!(results, [2, 2, 2, 2, 1]);
    assert_eq!(histories, [[0x400, -1], [0x400, -2], [0x400, -3], [0x400, 0], [0x400, 0]]);
    assert_eq!((r.s.resume_search, r.goal_cell(), r.s.max_trip_length), (0, Some((4, 2)), 12.0));
    assert_eq!((r.closed(), r.s.queue.count), (4, 1));
    assert_eq!(r.route(), [[0, 2, 0], [1, 2, 0], [2, 2, 0], [3, 2, 0], [4, 2, 0]]);
}

/// Behaviour: with a timer step of 512 the clock is read every second node, so the same search
/// takes three calls (2, 2, 1); the two timed-out calls count 1024 each and the step stays 512.
/// Why: `FindPath` reads the clock only when the count's low 10 bits are 0.
#[test]
fn a_halved_timer_step_checks_the_clock_every_second_node() {
    let (results, r, histories) = timed_search([0x200, 0]);
    assert_eq!(results, [2, 2, 1]);
    assert_eq!(histories, [[0x200, -1], [0x200, -2], [0x200, -2]]);
    assert_eq!((r.closed(), r.s.max_trip_length), (4, 12.0));
}

/// Behaviour: without a work time the same clock never stops the search: one call, result 1.
/// Why: `FindPath` skips the count and the clock when the work time is 0.
#[test]
fn a_search_without_a_work_time_ignores_the_clock() {
    framework::clock::install_virtual(0);
    framework::clock::set_read_hook(Some(Rc::new(|| 1u64 << 40)));
    let r = search(cell(5, 2), 0, 100.0, 1);
    framework::clock::uninstall_virtual();
    assert_eq!((r.result, r.closed(), r.s.resume_search), (1, 4, 0));
}

/// Behaviour: through the component, a found trip's route replaces the contents of the deque the
/// caller shared with `set_route_info`; a search that finds nothing leaves that deque as it was; and
/// with the route info cleared the state fills no route at all.
/// Why: the original's `DoSuccessfulTrip` clears and refills the caller's route deque, and only a
/// successful search runs it; with a null route pointer it writes no route.
#[test]
fn the_component_hands_a_found_route_to_the_shared_deque() {
    THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow_mut()[0][0] = 2.0);
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let pf = PathFinder::new();
    pf.set_traffic_sim(Rc::downgrade(&sim));
    pf.s.borrow_mut().init_tables(CX, CZ);
    pf.set_raw_travel_types(1, 1);
    pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
    pf.set_start_rect(GridRect { x1: -1, y1: 2, x2: -1, y2: 2 });
    pf.set_max_trip_length(100.0);
    pf.set_traffic_density(4);
    let shared = Rc::new(std::cell::RefCell::new(VecDeque::from([PathFinder_RouteData::new(9, 9, 9)])));
    let cells = |d: &std::cell::RefCell<VecDeque<PathFinder_RouteData>>| -> Vec<[u16; 3]> {
        d.borrow().iter().map(|r| [r.x, r.z, u16::from(r.travel_type)]).collect()
    };
    pf.set_route_info(Some(shared.clone()));

    pf.set_end_rect(cell(5, 2));
    assert_eq!(PathFinderInterface::find_path(&*pf), 1);
    let found = [[0, 2, 0], [1, 2, 0], [2, 2, 0], [3, 2, 0], [4, 2, 0]];
    assert_eq!(cells(&shared), found);

    pf.set_end_rect(cell(5, 4));
    assert_eq!(PathFinderInterface::find_path(&*pf), 0);
    assert_eq!(cells(&shared), found, "a failed search keeps the last route");

    pf.set_route_info(None);
    pf.set_end_rect(cell(5, 2));
    assert_eq!(PathFinderInterface::find_path(&*pf), 1);
    assert!(pf.s.borrow().route.is_none());
    assert_eq!(cells(&shared), found, "a detached deque is never written");
}
