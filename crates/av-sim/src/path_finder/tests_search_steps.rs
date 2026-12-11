//! Original-derived tests of the path finder's steps around the search loop: the distance tables,
//! the distance to a rectangle, adding and rescoring trip nodes, the destination capacity check, the
//! reversibility walk, the start nodes of a trip entering from off the map, and the bookkeeping of a
//! successful trip. Every expected value is worked out by hand from the original's functions.
use super::*;
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};

const CX: i32 = 6;
const CZ: i32 = 5;

/// A simulator holding only what these steps read.
#[derive(Default)]
struct Sim {
    /// (max, used) trip capacity of every destination.
    capacity: Cell<(u32, u32)>,
    /// Cell words by (cell, word); absent words are 0.
    words: HashMap<(usize, usize), u16>,
    /// Cells whose flags have bit 1 set.
    flagged: Vec<usize>,
    starting_costs: [f32; 9],
    rings: u32,
    connections: Vec<PathFinderNeighborConnection>,
    /// The trip length of the neighbor connection at any off-map cell.
    neighbor_cost: Option<f32>,
}

impl PathFinderTrafficSim for Sim {
    unused_sim_methods!(
        destination_count destination_flags rail_prior_word trip_scale_for_display
        get_neighbor_pool_property_holder set_destination_flags set_destination_count transit_switch_at
        add_transit_switch_traffic network_traffic_enabled network_traffic set_network_traffic
        with_edge_density travel_type_cost trip_cost_total set_trip_cost_total transit_switch_entry_cost
        get_neighbor_connection_inner_cell f96c travel_type_ends_in_cell path_heuristic_weight tunnel_at
        ferry_terminal_at
    );
    fn get_max_trip_capacity(&self, _: Option<&Rc<dyn PropertyHolderInterface>>, _: u32) -> u32 {
        self.capacity.get().0
    }
    fn get_used_trip_capacity(&self, _: Option<&Rc<dyn PropertyHolderInterface>>, _: u32) -> u32 {
        self.capacity.get().1
    }
    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        self.words.get(&(cell, word)).copied().unwrap_or(0)
    }
    fn cell_flags(&self, cell: usize) -> u8 {
        if self.flagged.contains(&cell) { 2 } else { 0 }
    }
    /// Network 0 runs through every cell of the map.
    fn get_network_info(&self, net: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        (net == 0 && (0..CX).contains(&x) && (0..CZ).contains(&z)).then_some(PathFinderNetworkInfo {
            congestion_scale: 1.0,
            kind: 0,
            extra_step_cost: 1.0,
        })
    }
    fn default_starting_costs(&self) -> [f32; 9] {
        self.starting_costs
    }
    fn start_ring_count(&self) -> u32 {
        self.rings
    }
    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        self.connections.clone()
    }
    fn get_traffic_neighbor_connection(&self, _: i32, _: i32) -> Option<f32> {
        self.neighbor_cost
    }
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

/// A path finder of a 6 x 5 map bound to `sim`, with its distance tables sized.
fn state(sim: &Rc<dyn PathFinderTrafficSim>) -> PathFinderState {
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(sim));
    s.init_tables(CX, CZ);
    s
}

/// A path finder whose end and goal rect is the single cell (`x`, `z`), its tables filled.
fn aimed_at(sim: &Rc<dyn PathFinderTrafficSim>, x: i32, z: i32) -> PathFinderState {
    let mut s = state(sim);
    s.end_rect = rect(x, z, x, z);
    s.goal_rect = s.end_rect;
    s.setup_distance_tables();
    s
}

fn plain_sim() -> Rc<dyn PathFinderTrafficSim> {
    Rc::new(Sim::default())
}

/// The plain trip location key of cell (`x`, `z`) for travel type `t`.
fn key(x: i32, z: i32, t: u32) -> u32 {
    (x.cast_unsigned() & 0xff) << 8 | (z.cast_unsigned() & 0xff) | t << 16
}

/// The node of `key` with this cost, edge and parent, as a search leaves it.
fn node(s: &mut PathFinderState, key: u32, cost: f32, edge: u8, parent: Option<NodeId>) -> NodeId {
    let n = s.nodes.get_node(key);
    let node = &mut s.nodes.nodes[n as usize];
    node.cost = cost;
    node.edge = edge;
    node.parent = parent;
    n
}

/// The cell record index of (`x`, `z`).
fn cell(x: i32, z: i32) -> usize {
    usize::try_from(x << 8 | z).expect("a cell in the map")
}

/// Behaviour: with the end rect on columns 2..=3 and row 1 of a 6 x 5 map, the x table (columns
/// -1..=6) is 3 2 1 0 0 1 2 3 and the z table (rows -1..=5) is 2 1 0 1 2 3 4.
/// Why: `PathFinder::SetupDistanceTables` writes per axis lo+1 down to 1 before the rect, 0
/// across it, then 1, 2, ... after it up to the cell count.
#[test]
fn distance_tables_count_cells_to_the_end_rect() {
    let sim = plain_sim();
    let mut s = state(&sim);
    s.end_rect = rect(2, 1, 3, 1);
    s.setup_distance_tables();
    assert_eq!(s.dist_x, [3, 2, 1, 0, 0, 1, 2, 3]);
    assert_eq!(s.dist_z, [2, 1, 0, 1, 2, 3, 4]);
    assert_eq!((s.dist_x_at(-1), s.dist_x_at(6), s.dist_z_at(1)), (3, 3, 0));
}

/// Behaviour: an end rect on the West neighbor column (-1) gives the x table 0 1 ... 7, one on the
/// East neighbor column (6) gives 7 6 ... 0, and one on the North neighbor row (-1) gives the z
/// table 0 1 ... 6.
/// Why: `PathFinder::SetupDistanceTables` starts the zero run at -1 when lo is negative and
/// stops after the rect when it ends on the cell count.
#[test]
fn distance_tables_for_an_end_rect_off_the_map() {
    let sim = plain_sim();
    let mut s = state(&sim);
    s.end_rect = rect(-1, -1, -1, -1);
    s.setup_distance_tables();
    assert_eq!(s.dist_x, [0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(s.dist_z, [0, 1, 2, 3, 4, 5, 6]);
    s.end_rect = rect(6, 5, 6, 5);
    s.setup_distance_tables();
    assert_eq!(s.dist_x, [7, 6, 5, 4, 3, 2, 1, 0]);
    assert_eq!(s.dist_z, [6, 5, 4, 3, 2, 1, 0]);
}

/// Behaviour: the distance from a cell to the rect (2,1)-(3,2) is 0 inside, the straight gap when
/// the cell faces a side, and the line to the nearest corner otherwise.
/// Why: `PathFinder::DistanceToRectangle` returns the integer gap for a facing cell and
/// `GeometryUtilities::LengthOfLine` from (x, 0, z) to the corner otherwise.
#[test]
fn distance_to_rectangle_by_side_and_corner() {
    let sim = plain_sim();
    let s = state(&sim);
    let r = rect(2, 1, 3, 2);
    let d = |x, z| s.distance_to_rectangle(x, z, r).to_bits();
    assert_eq!(d(2, 1), 0.0f32.to_bits());
    assert_eq!(d(3, 2), 0.0f32.to_bits());
    assert_eq!(d(2, 5), 3.0f32.to_bits(), "below");
    assert_eq!(d(3, -1), 2.0f32.to_bits(), "above");
    assert_eq!(d(0, 1), 2.0f32.to_bits(), "left");
    assert_eq!(d(6, 2), 3.0f32.to_bits(), "right");
    assert_eq!(d(0, 4), 8.0f32.sqrt().to_bits(), "to the corner (2, 2)");
    assert_eq!(d(5, 0), 5.0f32.sqrt().to_bits(), "to the corner (3, 1)");
}

/// Behaviour: a step from the root at (1,1) (cost 5, edge 2) to (2,1) over edge 2 with step cost 1.5
/// makes node key 0x0a000201 with cost 6.5, the root as parent, edge 2, queued, and score
/// 6.5 + 2 * (2 + 2) = 14.5 for weight 2 and the end at (4,3).
/// Why: `PathFinder::AddTripNode` keys x << 8 | z | edge << 24 | type << 16 | parent edge << 26
/// and scores cost + (x table + z table) * weight.
#[test]
fn add_trip_node_keys_costs_and_scores_a_new_node() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    s.heuristic_weight = 2.0;
    let root = node(&mut s, key(1, 1, 0), 5.0, 2, None);
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 100.0, false);
    assert_eq!(s.nodes.next, 2);
    let n = s.nodes.get_node(0x0a00_0201);
    assert_eq!(n, 1, "a new node, not the root's");
    let node = s.nodes.nodes[n as usize];
    assert_eq!((node.parent, node.cost, node.edge, node.queued, node.closed), (Some(root), 6.5, 2, 1, 0));
    assert_eq!(s.nodes.scores[n as usize], 14.5);
    assert_eq!(s.queue.count, 1);
}

/// Behaviour: a step between two cells sets key bit 31, so the node's cell is moved one cell along
/// the edge (x 3), but the score still uses the cell passed in (2, 1): 14.5.
/// Why: `PathFinder::AddTripNode` estimates from its x and z arguments while `GetNode` parses
/// the node's cell from the key.
#[test]
fn add_trip_node_between_cells_scores_the_cell_passed_in() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    s.heuristic_weight = 2.0;
    let root = node(&mut s, key(1, 1, 0), 5.0, 2, None);
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 100.0, true);
    assert_eq!(s.nodes.next, 2);
    let n = s.nodes.get_node(0x8a00_0201);
    assert_eq!(n, 1);
    assert_eq!((s.nodes.nodes[1].x, s.nodes.nodes[1].z), (3, 1));
    assert_eq!(s.nodes.scores[n as usize], 14.5);
}

/// Behaviour: a node in the goal rect scores its cost alone (6.5).
/// Why: `PathFinder::AddTripNode` uses an estimate of 0 inside the goal rect (signed tests).
#[test]
fn add_trip_node_scores_the_goal_rect_by_cost() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    s.heuristic_weight = 2.0;
    let root = node(&mut s, key(4, 2, 0), 5.0, 3, None);
    s.add_trip_node(4, 3, 3, 0, 1.5, root, 100.0, false);
    assert_eq!(s.nodes.scores[1], 6.5);
}

/// Behaviour: from a child of the root, a step whose key equals the root's key adds nothing; the
/// same cell over another edge makes a new node.
/// Why: `PathFinder::AddTripNode` returns when the new key equals the parent's parent's key.
#[test]
fn add_trip_node_never_steps_back_to_the_grandparent() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    let root = node(&mut s, 0x0a00_0101, 5.0, 2, None);
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 100.0, false);
    let child = s.nodes.get_node(0x0a00_0201);
    s.add_trip_node(1, 1, 2, 0, 1.5, child, 100.0, false);
    assert_eq!((s.nodes.next, s.queue.count), (2, 1));
    assert_eq!(s.nodes.nodes[root as usize].cost, 5.0);
    s.add_trip_node(1, 1, 0, 0, 1.5, child, 100.0, false);
    assert_eq!((s.nodes.next, s.queue.count), (3, 2));
}

/// Behaviour: a step over the max cost adds no node and counts one over-length step for its type;
/// the 65th marks the type dropped, and later steps of that type, even short ones, add nothing and
/// count nothing. Other types still add nodes.
/// Why: `PathFinder::AddTripNode` increments the type's counter when cost > max (unless trip
/// setting bit 0) and sets the type's dropped bit at 65; a dropped type returns first.
#[test]
fn add_trip_node_drops_a_type_after_65_over_length_steps() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    let root = node(&mut s, key(1, 1, 0), 5.0, 2, None);
    for _ in 0..64 {
        s.add_trip_node(2, 1, 2, 0, 1.5, root, 6.0, false);
    }
    assert_eq!((s.over_length[0], s.dropped_types, s.nodes.next), (64, 0, 1));
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 6.0, false);
    assert_eq!((s.over_length[0], s.dropped_types), (65, 1));
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 100.0, false);
    assert_eq!((s.over_length[0], s.nodes.next), (65, 1));
    s.add_trip_node(2, 1, 2, 1, 1.5, root, 100.0, false);
    assert_eq!(s.nodes.next, 2);
}

/// Behaviour: with trip setting bit 0 a step over the max cost still adds its node and counts
/// nothing.
/// Why: `PathFinder::AddTripNode` skips the length limit when bit 0 of the trip settings is set.
#[test]
fn add_trip_node_ignores_the_length_limit_with_setting_bit_0() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    s.flags = 1;
    let root = node(&mut s, key(1, 1, 0), 5.0, 2, None);
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 6.0, false);
    assert_eq!((s.over_length[0], s.nodes.next, s.nodes.nodes[1].cost), (0, 2, 6.5));
}

/// Behaviour: a queued node keeps a cost that is not higher than the new one; a cheaper step
/// rewrites its cost and score without a second push. A closed node also keeps a lower cost, and a
/// cheaper step reopens it and pushes it again.
/// Why: `PathFinder::AddTripNode` returns when queued or closed with cost <= new, clears the
/// closed flag, and pushes when not queued or updates the queue slot otherwise.
#[test]
fn add_trip_node_keeps_the_cheaper_node_and_reopens_a_closed_one() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    let root = node(&mut s, key(1, 1, 0), 5.0, 2, None);
    s.add_trip_node(2, 1, 2, 0, 1.5, root, 100.0, false);
    s.add_trip_node(2, 1, 2, 0, 3.0, root, 100.0, false);
    assert_eq!((s.nodes.nodes[1].cost, s.queue.count), (6.5, 1));
    s.add_trip_node(2, 1, 2, 0, 0.5, root, 100.0, false);
    assert_eq!((s.nodes.nodes[1].cost, s.nodes.scores[1], s.queue.count), (5.5, 9.5, 1));
    s.nodes.nodes[1].queued = 0;
    s.nodes.nodes[1].closed = 1;
    s.add_trip_node(2, 1, 2, 0, 3.0, root, 100.0, false);
    assert_eq!((s.nodes.nodes[1].cost, s.nodes.nodes[1].closed, s.queue.count), (5.5, 1, 1));
    s.add_trip_node(2, 1, 2, 0, 0.25, root, 100.0, false);
    let n = s.nodes.nodes[1];
    assert_eq!((n.cost, n.closed, n.queued, s.queue.count), (5.25, 0, 1, 2));
}

/// Behaviour: rescoring with weight 2 and the end at (4,3) gives (4,3) cost 3 the score 3, (5,4)
/// cost 1 the score 1 + 2 * (1 + 1) = 5, and an unqueued (0,0) cost 2 the score 16. The queue is
/// only sifted up: (5,4), on top with its old score 1, stays on top over (4,3) and pops first.
/// Why: `PathFinder::RecalculateNodeScores` walks the pool in order and calls
/// `TripNodePriorityQueue::UpdateNode`, which only moves a node up.
#[test]
fn recalculate_node_scores_rescores_in_pool_order_and_only_sifts_up() {
    let sim = plain_sim();
    let mut s = aimed_at(&sim, 4, 3);
    let near = node(&mut s, key(4, 3, 0), 3.0, 0, None);
    let far = node(&mut s, key(5, 4, 0), 1.0, 0, None);
    let idle = node(&mut s, key(0, 0, 0), 2.0, 0, None);
    for (n, score) in [(near, 3.0), (far, 1.0)] {
        s.nodes.scores[n as usize] = score;
        s.queue.push(&mut s.nodes, n);
        s.nodes.nodes[n as usize].queued = 1;
    }
    s.heuristic_weight = 2.0;
    s.recalculate_node_scores();
    assert_eq!([near, far, idle].map(|n| s.nodes.scores[n as usize]), [3.0, 5.0, 16.0]);
    assert_eq!(s.queue.count, 2);
    assert_eq!(s.queue.pop(&mut s.nodes), Some(far));
    assert_eq!(s.queue.pop(&mut s.nodes), Some(near));
}

/// Behaviour: max 0 or max <= used refuses the destination and leaves arrived and kind alone;
/// otherwise arrived is the smaller of the free capacity and the trip density, and the kind is kept.
/// Why: `PathFinder::CheckDestinationCapacity` compares the simulator's max and used capacity
/// unsigned and stores min(max - used, density).
#[test]
fn check_destination_capacity_limits_arrivals_to_the_free_capacity() {
    let sim = Rc::new(Sim::default());
    let dyn_sim: Rc<dyn PathFinderTrafficSim> = sim.clone();
    let mut s = state(&dyn_sim);
    s.traffic_density = 10;
    s.traffic_arrived = -7;
    s.destination_kind = 9;
    let dest = s.world.register_dest(None, None);
    for (max, used) in [(0, 0), (5, 5), (5, 7)] {
        sim.capacity.set((max, used));
        assert!(!s.check_destination_capacity(dest, 2), "max {max} used {used}");
        assert_eq!((s.traffic_arrived, s.destination_kind), (-7, 9));
    }
    sim.capacity.set((5, 2));
    assert!(s.check_destination_capacity(dest, 2));
    assert_eq!((s.traffic_arrived, s.destination_kind), (3, 2));
    sim.capacity.set((50, 2));
    assert!(s.check_destination_capacity(dest, 1));
    assert_eq!((s.traffic_arrived, s.destination_kind), (10, 1));
}

/// A goal (3,2) <- (2,2) (edge 1) <- root (1,2) on `sim`, travel types goal/middle/root.
fn reversible(sim: Sim, types: [u32; 3], goal_x: i32) -> bool {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(sim);
    let mut s = state(&sim);
    let root = node(&mut s, key(1, 2, types[2]), 0.0, 0, None);
    let mid = node(&mut s, key(2, 2, types[1]), 1.0, 1, Some(root));
    s.goal = Some(node(&mut s, key(goal_x, 2, types[0]), 2.0, 2, Some(mid)));
    s.was_trip_reversible()
}

fn words(w: &[((usize, usize), u16)]) -> Sim {
    Sim { words: w.iter().copied().collect(), ..Sim::default() }
}

/// Behaviour: on one travel type, the trip back through the middle cell needs bit 1 + 4 * 2 (the
/// middle node's edge, entered from edge 2) of the middle cell's word: set it is reversible, clear
/// it is not.
/// Why: `PathFinder::WasTripReversible` tests word[type] >> (edge + 4 * previous edge) & 1 when
/// the type does not change.
#[test]
fn was_trip_reversible_reads_the_cell_word_on_one_type() {
    assert!(reversible(words(&[((cell(2, 2), 0), 0x0200)]), [0, 0, 0], 3));
    assert!(!reversible(words(&[((cell(2, 2), 0), 0xfdff)]), [0, 0, 0], 3));
}

/// Behaviour: when the type changes at the middle cell, the nibble of the previous edge (2) in word
/// type + 9 blocks the trip when it is 15.
/// Why: `PathFinder::WasTripReversible` reads word[type + 9] >> (4 * edge) & 15 on a type change.
#[test]
fn was_trip_reversible_reads_the_transfer_word_on_a_type_change() {
    assert!(!reversible(words(&[((cell(2, 2), 9), 0x0f00)]), [1, 0, 0], 3));
    assert!(reversible(words(&[((cell(2, 2), 9), 0x0e00)]), [1, 0, 0], 3));
}

/// Behaviour: a step between two cells that both have flag bit 1 is not checked, a step off the
/// map is not checked either, and a trip with no goal or a goal with no parent is reversible.
/// Why: `PathFinder::WasTripReversible` resets the edge to -1 for flagged pairs and for cells
/// outside the map, and returns true when the goal or its parent is missing.
#[test]
fn was_trip_reversible_skips_flagged_and_off_map_steps() {
    let blocked = || words(&[((cell(2, 2), 0), 0)]);
    assert!(!reversible(blocked(), [0, 0, 0], 3));
    assert!(reversible(Sim { flagged: vec![cell(2, 2), cell(1, 2)], ..blocked() }, [0, 0, 0], 3));
    assert!(!reversible(Sim { flagged: vec![cell(2, 2)], ..blocked() }, [0, 0, 0], 3));
    assert!(reversible(blocked(), [0, 0, 0], CX));
    let sim = plain_sim();
    let mut s = state(&sim);
    assert!(s.was_trip_reversible());
    s.goal = Some(node(&mut s, key(1, 1, 0), 0.0, 0, None));
    assert!(s.was_trip_reversible());
}

/// A trip from the West neighbor at row 2 on type 0, aimed at (5,4), costs 0.5 for type 0; the
/// simulator comes back too, since the path finder only holds a weak link to it.
fn west_start(sim: Sim) -> (Rc<dyn PathFinderTrafficSim>, PathFinderState) {
    let sim: Rc<dyn PathFinderTrafficSim> =
        Rc::new(Sim { starting_costs: [0.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0], ..sim });
    let mut s = aimed_at(&sim, 5, 4);
    s.start_rect = rect(-1, 2, -1, 2);
    s.travel_types_2 = 1;
    (sim, s)
}

/// Behaviour: a West start with one ring and every edge open makes one node at (0,2): key
/// 0x10000002, edge 0, cost 0.5, no parent, score 0.5 + 5 + 2 = 7.5. With two rings the ring
/// pushes (0,2) again and adds (1,2) (score 6.5): three queue entries over two nodes.
/// Why: `PathFinder::CreateStartNodes` walks each ring's border cells that line up with the
/// start rect, and a West start only accepts edge 0 (`sbValidStartingEdge`).
#[test]
fn create_start_nodes_walks_the_rings_from_the_west() {
    let open =
        || Sim { rings: 1, words: [((cell(0, 2), 0), 0xffff), ((cell(1, 2), 0), 0xffff)].into(), ..Sim::default() };
    let (_sim, mut s) = west_start(open());
    assert!(s.create_start_nodes());
    assert_eq!((s.queue.count, s.nodes.next), (1, 1));
    let n = s.nodes.nodes[0];
    assert_eq!((n.key, n.edge, n.cost, n.parent, n.queued), (0x1000_0002, 0, 0.5, None, 1));
    assert_eq!(s.nodes.scores[0], 7.5);
    let (_sim, mut s) = west_start(Sim { rings: 2, ..open() });
    assert!(s.create_start_nodes());
    assert_eq!((s.queue.count, s.nodes.next), (3, 2));
    assert_eq!((s.nodes.nodes[1].key, s.nodes.scores[1]), (0x1000_0102, 6.5));
    assert_eq!(s.queue.pop(&mut s.nodes), Some(1));
}

/// Behaviour: when the ring finds no open West edge (or there are no rings), an off-map start
/// takes the ferry links whose entry is the start cell: node (0,2) type 0, cost 0.5 + 1.25, edge 0,
/// score 8.75. Links at other cells or without the type add nothing.
/// Why: `PathFinder::CreateStartNodes` falls back to the simulator's neighbor connections when
/// nothing was pushed and the start is off the map.
#[test]
fn create_start_nodes_falls_back_to_the_ferry_links() {
    let links = || {
        vec![
            PathFinderNeighborConnection { x: 0, z: 2, travel_mask: 1, entries: vec![(-1, 3, 9.0), (-1, 2, 1.25)] },
            PathFinderNeighborConnection { x: 1, z: 2, travel_mask: 2, entries: vec![(-1, 2, 1.0)] },
        ]
    };
    for rings in [0, 1] {
        let (_sim, mut s) = west_start(Sim {
            rings,
            words: [((cell(0, 2), 0), 0x00f0)].into(),
            connections: links(),
            ..Sim::default()
        });
        assert!(s.create_start_nodes());
        assert_eq!((s.queue.count, s.nodes.next), (1, 1), "rings {rings}");
        let n = s.nodes.nodes[0];
        assert_eq!((n.key, n.edge, n.cost, s.nodes.scores[0]), (0x1000_0002, 0, 1.75, 8.75));
    }
    let (_sim, mut s) = west_start(Sim { rings: 1, ..Sim::default() });
    assert!(!s.create_start_nodes());
}

/// Behaviour: the start costs set on the path finder replace the simulator's defaults.
/// Why: `PathFinder::CreateStartNodes` reads the costs at its own pointer and only falls back to
/// the simulator's when it is null.
#[test]
fn create_start_nodes_prefers_the_trip_start_costs() {
    let (_sim, mut s) = west_start(Sim { rings: 1, words: [((cell(0, 2), 0), 0x000f)].into(), ..Sim::default() });
    s.starting_costs = Some([2.0; 9]);
    assert!(s.create_start_nodes());
    assert_eq!((s.nodes.nodes[0].cost, s.nodes.scores[0]), (2.0, 9.0));
}

/// A successful trip over `chain` (x, z, type, cost) from the root to the goal; returns its path
/// finder.
fn trip(sim: Sim, chain: &[(i32, i32, u32, f32)], filter: u32, kind: i32) -> PathFinderState {
    let sim: Rc<dyn PathFinderTrafficSim> = Rc::new(sim);
    let mut s = state(&sim);
    let mut parent = None;
    for &(x, z, t, cost) in chain {
        parent = Some(node(&mut s, key(x, z, t), cost, 0, parent));
    }
    s.goal = parent;
    s.trip_destination_filter = PathFinder_TripDestinationFilter(filter);
    s.destination_kind = kind;
    s.do_successful_trip();
    s
}

/// Behaviour: a trip (1,2) type 0 cost 2 -> (2,2) type 1 cost 4 -> (3,2) type 0 cost 9.5 is 7.5
/// long and its transfer is the goal cell (3,2), reached from the West (edge 0). The route becomes
/// root to goal: (1,2,0) (2,2,1) (3,2,0).
/// Why: `PathFinder::DoSuccessfulTrip` sets the length to goal cost - root cost, records the
/// cell where a type-1 parent hands over to another type, and pushes each node at the route's front
/// from the goal down.
#[test]
fn do_successful_trip_sets_length_transfer_and_route() {
    let sim: Rc<dyn PathFinderTrafficSim> = plain_sim();
    let mut s = state(&sim);
    s.route = Some(VecDeque::from([PathFinder_RouteData::new(9, 9, 9)]));
    let root = node(&mut s, key(1, 2, 0), 2.0, 0, None);
    let mid = node(&mut s, key(2, 2, 1), 4.0, 0, Some(root));
    s.goal = Some(node(&mut s, key(3, 2, 0), 9.5, 0, Some(mid)));
    s.do_successful_trip();
    assert_eq!(s.max_trip_length, 7.5);
    assert_eq!((s.transfer_cell_x, s.transfer_cell_z, s.transfer_edge), (3, 2, 0));
    let r: Vec<[u16; 3]> =
        s.route.as_ref().expect("a route").iter().map(|d| [d.x, d.z, u16::from(d.travel_type)]).collect();
    assert_eq!(r, [[1, 2, 0], [2, 2, 1], [3, 2, 0]]);
}

/// Behaviour: with two hand-overs the one nearer the root wins: (1,1) type 1 -> (1,2) type 0 records
/// (1,2) with edge 1 (the type-1 cell is North). A goal cheaper than the root gives length 0.
/// Why: `PathFinder::DoSuccessfulTrip` overwrites the transfer at each hand-over while it walks
/// to the root, and clamps a negative length to 0.
#[test]
fn do_successful_trip_keeps_the_hand_over_nearest_the_root() {
    let chain = [(1, 1, 1, 2.0), (1, 2, 0, 3.0), (2, 2, 1, 4.0), (3, 2, 0, 1.0)];
    let s = trip(Sim::default(), &chain, 3, 0);
    assert_eq!((s.transfer_cell_x, s.transfer_cell_z, s.transfer_edge), (1, 2, 1));
    assert_eq!(s.max_trip_length.to_bits(), 0.0f32.to_bits());
    let s = trip(Sim::default(), &[(2, 3, 1, 0.0), (2, 2, 0, 1.0)], 3, 0);
    assert_eq!((s.transfer_cell_x, s.transfer_cell_z, s.transfer_edge), (2, 2, 3));
    let s = trip(Sim::default(), &[(3, 2, 1, 0.0), (2, 2, 0, 1.0)], 3, 0);
    assert_eq!(s.transfer_edge, 2);
}

/// Behaviour: a standard-destination trip (filter 0, kind not 3) ending off the map adds the
/// neighbor connection's length (4); kind 3, filter 3 or a goal inside the map add nothing.
/// Why: `PathFinder::DoSuccessfulTrip` asks `GetTrafficNeighborConnection` only for filter 0,
/// kind != 3 and a goal outside the cell counts (unsigned).
#[test]
fn do_successful_trip_adds_the_neighbor_connection_length() {
    let sim = || Sim { neighbor_cost: Some(4.0), ..Sim::default() };
    let off_map = [(4, 2, 0, 2.0), (5, 2, 0, 4.0), (CX, 2, 0, 9.5)];
    assert_eq!(trip(sim(), &off_map, 0, 0).max_trip_length, 11.5);
    assert_eq!(trip(sim(), &off_map, 0, 3).max_trip_length, 7.5);
    assert_eq!(trip(sim(), &off_map, 3, 0).max_trip_length, 7.5);
    let in_map = [(3, 2, 0, 2.0), (4, 2, 0, 4.0), (5, 2, 0, 9.5)];
    assert_eq!(trip(sim(), &in_map, 0, 0).max_trip_length, 7.5);
}

/// Behaviour: a trip across a city wider than 256 cells, from (250, 300) through (300, 300) and (320, 405) to
/// (320, 410), becomes a route whose every step keeps its exact 16-bit cell.
/// Why: a route cell stored as a byte wraps columns and rows past 255 (320 -> 64, 410 -> 154), sending the
/// vehicle to the wrong side of the map.
#[test]
fn do_successful_trip_keeps_cells_past_255_in_the_route() {
    let sim: Rc<dyn PathFinderTrafficSim> = plain_sim();
    let mut s = PathFinderState::new();
    s.world.set_sim(Rc::downgrade(&sim));
    s.init_tables(512, 512);
    s.route = Some(VecDeque::new());
    let cells = [(250, 300), (300, 300), (320, 405), (320, 410)];
    let mut parent = None;
    for (i, &(x, z)) in cells.iter().enumerate() {
        let k = s.trip_key(1, x, z);
        parent = Some(node(&mut s, k, i as f32, 0, parent));
    }
    s.goal = parent;
    s.do_successful_trip();
    let r: Vec<[u16; 3]> =
        s.route.as_ref().expect("a route").iter().map(|d| [d.x, d.z, u16::from(d.travel_type)]).collect();
    assert_eq!(r, [[250, 300, 1], [300, 300, 1], [320, 405, 1], [320, 410, 1]]);
}
