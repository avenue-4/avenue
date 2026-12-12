//! The neighbour commute matrix ([`crate::extension::neighbor_commute_edges`]) at the search boundary
//! ([`narrow_to_edges`]) and at the destination check ([`commute_edge_blocked`]), with a third, asymmetric matrix
//! that is neither the original nor the split matrix (west with east, north with south).

use framework::extension::rules::RuleSet;

use super::*;
use crate::extension::{self, test_support};
use crate::traffic_simulator::snapshot::TrafficRules;

const CX: i32 = 6;
const CZ: i32 = 5;
const WEST: GridRect<i32> = GridRect { x1: -1, y1: 1, x2: -1, y2: 1 };
const NORTH: GridRect<i32> = GridRect { x1: 2, y1: -1, x2: 2, y2: -1 };
const EAST: GridRect<i32> = GridRect { x1: CX, y1: 1, x2: CX, y2: 1 };
const SOUTH: GridRect<i32> = GridRect { x1: 2, y1: CZ, x2: 2, y2: CZ };
/// The starts in matrix row order.
const STARTS: [GridRect<i32>; 4] = [WEST, NORTH, EAST, SOUTH];
/// One neighbour cell on each edge, in matrix column order.
const EDGE_CELLS: [(i32, i32); 4] = [(-1, 2), (2, -1), (CX, 2), (2, CZ)];

/// West ends east only; north ends west or south; east ends west or north; south ends north only.
const M3: [u8; 4] = [0b0100, 0b1001, 0b0011, 0b0010];
/// The split matrix (west and east starts end west or east, north and south starts end north or south), for
/// comparison only.
const SPLIT: [u8; 4] = [0b0101, 0b1010, 0b0101, 0b1010];

fn allowed(matrix: &[u8; 4], start: &GridRect<i32>, (x, z): (i32, i32)) -> bool {
    !commute_edge_blocked(matrix, start, CX, CZ, x, z)
}

/// The search bounds of each start edge as `find_nearest_standard_dest` narrows them.
fn bounds(matrix: &[u8; 4]) -> [(i32, i32, i32, i32); 4] {
    [
        narrow_to_edges(matrix[0], (0, -1, CX, CZ), CX, CZ),
        narrow_to_edges(matrix[1], (-1, 0, CX, CZ), CX, CZ),
        narrow_to_edges(matrix[2], (-1, -1, CX - 1, CZ), CX, CZ),
        narrow_to_edges(matrix[3], (-1, -1, CX, CZ - 1), CX, CZ),
    ]
}

/// Behaviour: each start edge reads its own row of the matrix, both for the neighbour cell it may end on and for
/// the rows and columns its search covers.
/// Why: a matrix read through the wrong row (or one row for all) would route commuters to the wrong cities.
#[test]
fn each_start_edge_reads_its_own_row_of_the_matrix() {
    for (row, start) in STARTS.iter().enumerate() {
        for (edge, cell) in EDGE_CELLS.into_iter().enumerate() {
            assert_eq!(allowed(&M3, start, cell), M3[row] >> edge & 1 != 0, "start {row} to edge {edge}");
        }
    }
    assert_eq!(
        bounds(&M3),
        [(0, 0, CX, CZ - 1), (-1, 0, CX - 1, CZ), (-1, -1, CX - 1, CZ - 1), (0, -1, CX - 1, CZ - 1)]
    );
    assert_eq!(bounds(&[0b1111; 4]), [(0, -1, CX, CZ), (-1, 0, CX, CZ), (-1, -1, CX - 1, CZ), (-1, -1, CX, CZ - 1)]);
}

/// Behaviour: a corner cell lies on two edges and is allowed only when the start's row allows both.
/// Why: the corners are where commuters loop between cities; one allowed edge must not open them.
#[test]
fn corner_cells_need_both_edges_allowed() {
    let north_west = (-1, -1);
    let south_west = (-1, CZ);
    let south_east = (CX, CZ);
    assert!(allowed(&M3, &EAST, north_west), "east allows west and north");
    assert!(!allowed(&M3, &NORTH, north_west), "north allows west but not north");
    assert!(!allowed(&M3, &WEST, north_west));
    assert!(allowed(&M3, &NORTH, south_west), "north allows west and south");
    assert!(STARTS.iter().all(|start| !allowed(&M3, start, south_east)), "no row allows east and south");
}

/// Behaviour: under the third matrix a north start may end west (the split matrix forbids it), a west start may not end
/// north (the original allows it), and an east start may end north.
/// Why: a resolver that turns any matrix into the split one (an on/off switch in disguise) must be caught.
#[test]
fn an_asymmetric_third_matrix_is_neither_original_nor_split() {
    let west = EDGE_CELLS[0];
    let north = EDGE_CELLS[1];
    assert!(allowed(&M3, &NORTH, west) && !allowed(&SPLIT, &NORTH, west));
    assert!(!allowed(&M3, &WEST, north) && allowed(&[0b1111; 4], &WEST, north));
    assert!(allowed(&M3, &EAST, north));
    let _rules = test_support::rules(RuleSet { neighbor_commute_edges: M3, ..RuleSet::default() });
    assert_eq!(extension::with_rules(extension::neighbor_commute_edges), M3, "the rule is read as published");
}

/// Behaviour: the snapshot's resolved rules and the live read give the same matrix.
/// Why: the worker and the main thread must route the same commute.
#[test]
fn live_and_snapshot_read_the_same_matrix() {
    let rules = RuleSet { neighbor_commute_edges: M3, ..RuleSet::default() };
    let _rules = test_support::rules(rules.clone());
    let snapshot = TrafficRules::resolve(&rules, crate::traffic_simulator::prior_groups::PriorPolicy::ORIGINAL);
    assert_eq!(snapshot.neighbor_commute_edges, M3);
    assert_eq!(extension::with_rules(extension::neighbor_commute_edges), snapshot.neighbor_commute_edges);
}
