//! The step cost adjustments of the running mods' cost transforms in the game's own search
//! ([`PathFinderState::step_costs`]): a walk from the West neighbour of (0,2) to (6,2) over two routes. Route A runs
//! along row 2 (5 steps from (0,2) to the goal (5,2)); route B leaves it at (1,2), runs down to row 4, along it and back
//! up to (5,2) (9 steps). Each step costs the walk's inverse speed 2 plus the record's extra cost 1.
use super::*;
use crate::thread_state::THREAD_STATE;
use std::collections::VecDeque;
use std::sync::Arc;

const CX: i32 = 7;
const CZ: i32 = 5;

/// The walk word of each road cell: per entry edge (4 bits each: West, North, East, South), the directions it may
/// leave by (bit d: West, North, East, South).
fn walk_word(x: i32, z: i32) -> Option<u16> {
    Some(match (x, z) {
        (0, 2) | (2, 2) | (3, 2) | (4, 2) | (6, 2) | (2, 4) | (3, 4) | (4, 4) => 0x0004,
        (1, 2) => 0x000c,
        (5, 2) => 0x4004,
        (1, 3) => 0x0080,
        (1, 4) => 0x0040,
        (5, 4) => 0x0002,
        (5, 3) => 0x2000,
        _ => return None,
    })
}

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
            0 => walk_word(x, z).unwrap_or(0),
            9 => 0xffff,
            _ => 0,
        }
    }
    fn cell_flags(&self, _: usize) -> u8 {
        0
    }
    fn get_network_info(&self, net: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        (net == 0 && walk_word(x, z).is_some()).then_some(PathFinderNetworkInfo {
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

/// What one search found: its result, its route `(x, z, type)`, its trip length, the nodes it used and what it left
/// queued.
#[derive(Debug, PartialEq)]
struct Outcome {
    result: i32,
    route: Vec<[u16; 3]>,
    length: f32,
    nodes: usize,
    queued: u32,
}

/// A walk to (6,2) with `costs` in force, over a state that may have searched before.
fn walk(s: &mut PathFinderState, costs: Option<Arc<StepCostTable>>) -> Outcome {
    s.release_path_nodes();
    s.step_costs = costs;
    s.travel_types = 1;
    s.travel_types_2 = 1;
    s.trip_destination_filter = PathFinder_TripDestinationFilter(3);
    s.start_rect = GridRect { x1: -1, y1: 2, x2: -1, y2: 2 };
    s.end_rect = GridRect { x1: 6, y1: 2, x2: 6, y2: 2 };
    s.flags = 0;
    s.max_trip_length = 100.0;
    s.traffic_density = 4;
    s.route = Some(VecDeque::new());
    let result = s.find_path();
    let route = s.route.as_ref().expect("a route").iter().map(|d| [d.x, d.z, u16::from(d.travel_type)]).collect();
    Outcome { result, route, length: s.max_trip_length, nodes: s.nodes.next, queued: s.queue.count }
}

fn state(sim: &Rc<dyn PathFinderTrafficSim>) -> PathFinderState {
    THREAD_STATE.with(|tls| tls.inverse_maximum_speed.borrow_mut()[0][0] = 2.0);
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(sim));
    s.init_tables(CX, CZ);
    s
}

/// The cell index of (x, z) in this 7 x 5 city (cell shift 8).
fn key(x: i32, z: i32) -> u32 {
    (x << 8 | z).cast_unsigned()
}

const ROUTE_A: [[u16; 3]; 6] = [[0, 2, 0], [1, 2, 0], [2, 2, 0], [3, 2, 0], [4, 2, 0], [5, 2, 0]];
const ROUTE_B: [[u16; 3]; 10] =
    [[0, 2, 0], [1, 2, 0], [1, 3, 0], [1, 4, 0], [2, 4, 0], [3, 4, 0], [4, 4, 0], [5, 4, 0], [5, 3, 0], [5, 2, 0]];

/// Behaviour: the walk takes route A (length 5 x 3 = 15); +5 min (300,000 ms, a step cost of 300) on entering (3,2)
/// makes it take route B, whose trip length is the game's own 9 x 3 = 27 (pricing moves the objective, not the trip
/// length); with the table gone the walk is route A again, node for node.
#[test]
fn a_priced_step_sends_the_search_down_the_other_route_and_unpricing_restores_it() {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let mut s = state(&sim);
    let plain = walk(&mut s, None);
    assert_eq!((plain.result, plain.route.as_slice(), plain.length), (1, &ROUTE_A[..], 15.0));

    let toll = Arc::new(StepCostTable::new(vec![((key(3, 2), 0), 300.0)]));
    let priced = walk(&mut s, Some(toll));
    assert_eq!((priced.result, priced.route.as_slice(), priced.length), (1, &ROUTE_B[..], 27.0));

    assert_eq!(walk(&mut s, None), plain, "removing the transform restores route A exactly");
}

/// Behaviour: a toll on another travel type, or on a cell off both routes, changes nothing: same route, same length,
/// same nodes, same queue as the search with no table.
#[test]
fn a_toll_the_walk_never_reads_changes_nothing() {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let mut s = state(&sim);
    let plain = walk(&mut s, None);
    let elsewhere = Arc::new(StepCostTable::new(vec![((key(3, 2), 1), 300.0), ((key(3, 0), 0), 300.0)]));
    assert_eq!(walk(&mut s, Some(elsewhere)), plain);
}

/// Behaviour: a toll big enough to push route A past the trip length limit does not drop the trip: the length limit
/// reads the game's own cost, so the walk still ends, on route B, at 27.
#[test]
fn the_length_limit_reads_the_game_cost_not_the_price() {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let mut s = state(&sim);
    let toll = Arc::new(StepCostTable::new(vec![((key(3, 2), 0), 300.0), ((key(3, 4), 0), 200.0)]));
    let priced = walk(&mut s, Some(toll));
    assert_eq!((priced.result, priced.route.as_slice(), priced.length), (1, &ROUTE_B[..], 27.0));
}

/// Behaviour: with no table the search allocates nothing for pricing.
#[test]
fn no_table_allocates_no_pricing() {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(Sim);
    let mut s = state(&sim);
    walk(&mut s, None);
    assert_eq!(s.game_costs.capacity(), 0);
}
