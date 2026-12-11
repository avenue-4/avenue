//! Street connection checks and the street extension pass over a parcellized zone.
use super::tests_support::*;
use super::*;
use std::cell::RefCell;

/// A cell with an optional network and the two street tools' answers.
#[derive(Default)]
struct FakeConnection {
    /// Neighbour indexes the network at the cell connects to.
    connects: Vec<i32>,
    has_network: bool,
    /// The "not highlighting" byte.
    flag: u8,
    /// Flag word answered by the street tool, when it has an occupant.
    street: Option<u32>,
    /// Flag word answered by the dirt road tool, when it has an occupant.
    dirt: Option<u32>,
    /// Masks the street tool was asked about.
    street_masks: RefCell<Vec<u32>>,
}

impl ConnectionHost for FakeConnection {
    fn network_connects(&self, _x: i32, _z: i32, _mask: u32, neighbor: i32, _ty: u32) -> Option<bool> {
        self.has_network.then(|| self.connects.contains(&neighbor))
    }
    fn flag_12d(&self) -> u8 {
        self.flag
    }
    fn tool_occupant_exists(&self, street: bool, _x: i32, _z: i32, mask: u32) -> Option<u32> {
        if street {
            self.street_masks.borrow_mut().push(mask);
            self.street
        } else {
            self.dirt
        }
    }
}

/// Behaviour: an edge counts as connected when the network at the cell connects to the matching neighbour.
/// Why: edges 0 to 3 map to neighbours 1, 2, 3 and 0, so edge 0 asks about neighbour 1 and edge 3 about neighbour 0.
#[test]
fn network_connection_uses_the_edge_to_neighbour_map() {
    let host = FakeConnection { has_network: true, connects: vec![1], ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 1, 0, 3));
    assert!(!exists_connection_of_type_in(&host, 0, 0, 1, 1, 3));
    let host = FakeConnection { has_network: true, connects: vec![0], ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 1, 3, 3));
    assert!(!exists_connection_of_type_in(&host, 0, 0, 1, 0, 3));
}

/// Behaviour: an edge outside 0 to 3 asks about neighbour -1.
/// Why: the original's table lookup is only done for edges up to 3; anything else uses -1.
#[test]
fn edge_outside_the_table_asks_neighbour_minus_one() {
    let host = FakeConnection { has_network: true, connects: vec![-1], ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 1, 7, 3));
    assert!(exists_connection_of_type_in(&host, 0, 0, 1, -1, 3));
    assert!(!exists_connection_of_type_in(&host, 0, 0, 1, 0, 3));
}

/// Behaviour: with no street or dirt road in the mask, a network that does not connect means no connection.
/// Why: the tool drafts are only consulted for masks that include street or dirt road.
#[test]
fn other_masks_never_use_the_tools() {
    let host = FakeConnection { has_network: true, street: Some(u32::MAX), dirt: Some(u32::MAX), ..Default::default() };
    assert!(!exists_connection_of_type_in(&host, 0, 0, 0x4, 0, 3));
    assert!(host.street_masks.borrow().is_empty());
}

/// Behaviour: with no network and no tool occupant there is no connection.
/// Why: nothing exists at the cell to connect.
#[test]
fn empty_cell_has_no_connection() {
    assert!(!exists_connection_of_type_in(&FakeConnection::default(), 0, 0, 0x808, 0, 3));
}

/// Behaviour: the street tool's pending street answers per edge, one byte per neighbour.
/// Why: the original reads the byte of the tool's flag word that belongs to the neighbour index, so edge 0 (neighbour 1) reads the second byte.
#[test]
fn street_tool_flags_are_read_per_neighbour_byte() {
    let host = FakeConnection { street: Some(0x0000_0100), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 0, 3));
    assert!(!exists_connection_of_type_in(&host, 0, 0, 0x808, 1, 3));
    let host = FakeConnection { street: Some(0x0000_0001), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 3, 3));
    let host = FakeConnection { street: Some(0x0001_0000), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 1, 3));
    let host = FakeConnection { street: Some(0x0100_0000), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 2, 3));
}

/// Behaviour: an edge that maps to neighbour -1 reads the top byte of the flag word.
/// Why: the original's shift count is masked to five bits, so -1 gives a shift of 24.
#[test]
fn unknown_edge_reads_the_top_flag_byte() {
    let host = FakeConnection { street: Some(0x0100_0000), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 9, 3));
    let host = FakeConnection { street: Some(0x0000_0100), ..Default::default() };
    assert!(!exists_connection_of_type_in(&host, 0, 0, 0x808, 9, 3));
}

/// Behaviour: when the street tool has no occupant the dirt road tool is asked next.
/// Why: the original tries the street tool with mask 8 and then the dirt road tool with mask 0x800.
#[test]
fn dirt_road_tool_is_the_fallback() {
    let host = FakeConnection { dirt: Some(0x0002_0000), ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x800, 1, 11));
    assert_eq!(*host.street_masks.borrow(), vec![8]);
}

/// Behaviour: once the street tool answers, the dirt road tool is not used.
/// Why: the original only asks the second tool when the first reports nothing, so its flags win even if they say no.
#[test]
fn street_tool_answer_wins_over_the_dirt_road_tool() {
    let host = FakeConnection { street: Some(0), dirt: Some(u32::MAX), ..Default::default() };
    assert!(!exists_connection_of_type_in(&host, 0, 0, 0x808, 0, 3));
}

/// Behaviour: while the not-highlighting byte is set the tools are not consulted.
/// Why: the original returns false for street masks whenever that byte is non-zero.
#[test]
fn tools_are_ignored_when_the_flag_is_set() {
    let host = FakeConnection { flag: 1, street: Some(u32::MAX), dirt: Some(u32::MAX), ..Default::default() };
    assert!(!exists_connection_of_type_in(&host, 0, 0, 0x808, 0, 3));
    assert!(host.street_masks.borrow().is_empty());
}

/// Behaviour: a real network connection is found before the tools are asked.
/// Why: the original returns true as soon as the network answers yes.
#[test]
fn network_answer_comes_first() {
    let host = FakeConnection { has_network: true, connects: vec![2], ..Default::default() };
    assert!(exists_connection_of_type_in(&host, 0, 0, 0x808, 1, 3));
    assert!(host.street_masks.borrow().is_empty());
}

/// A city of network cells with connections (`x`, `z`, edge, type) and a record of drawn streets.
/// One street request: the two corners and whether it is drawn.
type StreetDraw = (i32, i32, i32, i32, bool);

#[derive(Default)]
struct FakeStreets {
    network: Vec<(i32, i32)>,
    connections: Vec<(i32, i32, i32, u32)>,
    draws: RefCell<Vec<StreetDraw>>,
}

impl StreetHost for FakeStreets {
    fn street_exists_network(&self, x: i32, z: i32, mask: u32) -> bool {
        assert_eq!(mask, 8, "streets are network type 3, flag 8");
        self.network.contains(&(x, z))
    }
    fn street_exists_connection(&self, x: i32, z: i32, _mask: u32, edge: i32, ty: u32) -> bool {
        self.connections.contains(&(x, z, edge, ty))
    }
    fn street_draw(&self, x1: i32, z1: i32, x2: i32, z2: i32, singles: bool) {
        self.draws.borrow_mut().push((x1, z1, x2, z2, singles));
    }
    fn street_city_cell_count_x(&self) -> i32 {
        64
    }
    fn street_city_cell_count_z(&self) -> i32 {
        64
    }
}

fn extend(host: &FakeStreets, r: GridRect<i32>) -> Vec<(i32, i32, i32, i32, bool)> {
    extend_as_streets_in(host, &r, 3);
    host.draws.borrow().clone()
}

/// Behaviour: a street cell with exactly one connection, on edge 0, is extended to the last row of the rect.
/// Why: edge 0 leads toward z2; the original draws a street from the cell to the far side.
#[test]
fn extend_edge_0_runs_to_the_last_row() {
    let host = FakeStreets { network: vec![(1, 0)], connections: vec![(1, 0, 0, 3)], ..Default::default() };
    assert_eq!(extend(&host, rect(0, 0, 2, 4)), vec![(1, 0, 1, 4, false)]);
}

/// Behaviour: a single connection on edge 1 extends to the rect's first column.
/// Why: edge 1 leads toward x1.
#[test]
fn extend_edge_1_runs_to_the_first_column() {
    let host = FakeStreets { network: vec![(3, 2)], connections: vec![(3, 2, 1, 3)], ..Default::default() };
    assert_eq!(extend(&host, rect(1, 1, 4, 3)), vec![(3, 2, 1, 2, false)]);
}

/// Behaviour: a single connection on edge 2 extends to the rect's first row.
/// Why: edge 2 leads toward z1.
#[test]
fn extend_edge_2_runs_to_the_first_row() {
    let host = FakeStreets { network: vec![(2, 3)], connections: vec![(2, 3, 2, 3)], ..Default::default() };
    assert_eq!(extend(&host, rect(0, 1, 4, 3)), vec![(2, 3, 2, 1, false)]);
}

/// Behaviour: a single connection on edge 3 extends to the rect's last column.
/// Why: edge 3 leads toward x2.
#[test]
fn extend_edge_3_runs_to_the_last_column() {
    let host = FakeStreets { network: vec![(0, 0)], connections: vec![(0, 0, 3, 3)], ..Default::default() };
    assert_eq!(extend(&host, rect(0, 0, 3, 0)), vec![(0, 0, 3, 0, false)]);
}

/// Behaviour: a cell with two connections is not extended.
/// Why: only dead ends (exactly one connection) are extended.
#[test]
fn extend_skips_cells_with_two_connections() {
    let host =
        FakeStreets { network: vec![(1, 1)], connections: vec![(1, 1, 0, 3), (1, 1, 2, 3)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 3, 3)).is_empty());
}

/// Behaviour: a cell with no connections is not extended.
/// Why: an isolated street piece has no direction to extend.
#[test]
fn extend_skips_isolated_cells() {
    let host = FakeStreets { network: vec![(1, 1)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 3, 3)).is_empty());
}

/// Behaviour: connections on cells without a network are ignored.
/// Why: the original only examines cells where the network of the type exists.
#[test]
fn extend_ignores_cells_without_network() {
    let host = FakeStreets { connections: vec![(1, 1, 0, 3)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 3, 3)).is_empty());
}

/// Behaviour: a dead end that already sits on the far side draws nothing.
/// Why: the original skips the draw when the target is the cell itself.
#[test]
fn extend_to_itself_draws_nothing() {
    let host = FakeStreets { network: vec![(1, 4)], connections: vec![(1, 4, 0, 3)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 2, 4)).is_empty());
}

/// Behaviour: roads (0), one-way roads (10), streets (3) and dirt roads (11) all count as connections.
/// Why: the original checks those four connection types on each edge.
#[test]
fn extend_counts_road_street_oneway_and_dirt() {
    for ty in [0u32, 10, 3, 11] {
        let host = FakeStreets { network: vec![(1, 0)], connections: vec![(1, 0, 0, ty)], ..Default::default() };
        assert_eq!(extend(&host, rect(0, 0, 2, 4)), vec![(1, 0, 1, 4, false)], "type {ty}");
    }
}

/// Behaviour: other connection types, such as rail, do not count.
/// Why: the original does not ask about them.
#[test]
fn extend_ignores_other_connection_types() {
    let host = FakeStreets { network: vec![(1, 0)], connections: vec![(1, 0, 0, 1)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 2, 4)).is_empty());
}

/// Behaviour: two connections of different types on different edges also mean two connections.
/// Why: the count is across edges and types together.
#[test]
fn extend_counts_across_types() {
    let host =
        FakeStreets { network: vec![(1, 0)], connections: vec![(1, 0, 0, 3), (1, 0, 3, 11)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 2, 4)).is_empty());
}

/// Behaviour: avenue connections count only on cells whose x + z is odd.
/// Why: the original adds the avenue check only for odd cells (avenues are two cells wide).
#[test]
fn extend_counts_avenues_on_odd_cells_only() {
    let host = FakeStreets {
        network: vec![(0, 0), (1, 0)],
        connections: vec![(0, 0, 3, 6), (1, 0, 3, 6)],
        ..Default::default()
    };
    assert_eq!(extend(&host, rect(0, 0, 3, 0)), vec![(1, 0, 3, 0, false)]);
}

/// Behaviour: cells outside the rect are not examined.
/// Why: the pass loops only over the rect.
#[test]
fn extend_stays_inside_the_rect() {
    let host = FakeStreets { network: vec![(9, 9)], connections: vec![(9, 9, 0, 3)], ..Default::default() };
    assert!(extend(&host, rect(0, 0, 3, 3)).is_empty());
}

/// Behaviour: several dead ends are extended column by column, top to bottom.
/// Why: the original loops x outer and z inner.
#[test]
fn extend_visits_cells_in_column_order() {
    let host = FakeStreets {
        network: vec![(0, 1), (0, 0)],
        connections: vec![(0, 0, 3, 3), (0, 1, 3, 3)],
        ..Default::default()
    };
    assert_eq!(extend(&host, rect(0, 0, 3, 1)), vec![(0, 0, 3, 0, false), (0, 1, 3, 1, false)]);
}

/// Behaviour: a rect whose first column is after its last does nothing.
/// Why: the original returns when x1 > x2.
#[test]
fn extend_inverted_rect_does_nothing() {
    let host = FakeStreets { network: vec![(1, 1)], connections: vec![(1, 1, 3, 3)], ..Default::default() };
    assert!(extend(&host, rect(3, 0, 0, 3)).is_empty());
}
