//! Tests of the crew's edge arithmetic: which cell side two neighbouring network pieces share, and which exit edge a piece's paths allow.
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{NetworkOccupantInterface, PathInfoInterface, PathInfoPath};

use super::NetworkConstructionCrew;
use crate::fakes::{FakeNetworkOccupantInterface, FakePathInfoInterface, Val};

type PathKey = (u32, u8, u8, u8);

/// A network occupant whose path info answers a path only for the allowed keys (type, from, to, third byte), and logs every query.
fn occupant_with_paths(allowed: Vec<PathKey>) -> (Rc<FakeNetworkOccupantInterface>, Rc<RefCell<Vec<PathKey>>>) {
    let calls: Rc<RefCell<Vec<PathKey>>> = Rc::default();
    let log = calls.clone();
    let info = FakePathInfoInterface::new("info");
    info.on("GetPath", move |c| {
        let key = (
            u32::try_from(c.int(0)).unwrap(),
            u8::try_from(c.int(1)).unwrap(),
            u8::try_from(c.int(2)).unwrap(),
            u8::try_from(c.int(3)).unwrap(),
        );
        log.borrow_mut().push(key);
        if allowed.contains(&key) {
            c.ret = Val::obj(PathInfoPath::default());
        }
    });
    let occ = FakeNetworkOccupantInterface::new("occ");
    occ.ret("GetPathInfo", Val::obj(info as Rc<dyn PathInfoInterface>));
    (occ, calls)
}

fn cell_occupant(x: u32, z: u32) -> Rc<FakeNetworkOccupantInterface> {
    let o = FakeNetworkOccupantInterface::new("cell");
    o.on("GetOccupiedCell", move |c| {
        c.out(0, u64::from(x));
        c.out(1, u64::from(z));
    });
    o
}

/// Behaviour: the piece one cell to the west shares edge 0. Why: the original gives `((dx >> 31) + 2) & ~1`, which is 0 for a negative x step.
#[test]
fn edge_to_the_west_neighbour_is_zero() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(10, 10, 9, 10), 0);
}

/// Behaviour: the piece one cell to the east shares edge 2. Why: the original gives `((dx >> 31) + 2) & ~1`, which is 2 for a positive x step.
#[test]
fn edge_to_the_east_neighbour_is_two() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(10, 10, 11, 10), 2);
}

/// Behaviour: the piece one cell towards smaller z shares edge 1. Why: the original returns 1 whenever the z difference is negative.
#[test]
fn edge_to_the_smaller_z_neighbour_is_one() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(10, 10, 10, 9), 1);
}

/// Behaviour: the piece one cell towards larger z shares edge 3. Why: the original returns 3 for a positive z difference.
#[test]
fn edge_to_the_larger_z_neighbour_is_three() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(10, 10, 10, 11), 3);
}

/// Behaviour: a diagonal neighbour has no shared edge. Why: the original requires the taxicab distance to be exactly 1 and answers -1 otherwise.
#[test]
fn diagonal_neighbours_share_no_edge() {
    for (bx, bz) in [(11, 11), (9, 9), (11, 9), (9, 11)] {
        assert_eq!(NetworkConstructionCrew::edge_between_cells(10, 10, bx, bz), -1);
    }
}

/// Behaviour: the same cell has no shared edge. Why: the taxicab distance is 0, not 1, so the original answers -1.
#[test]
fn the_same_cell_shares_no_edge() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(5, 5, 5, 5), -1);
}

/// Behaviour: pieces two or more cells apart share no edge. Why: only a taxicab distance of exactly 1 qualifies in the original.
#[test]
fn distant_cells_share_no_edge() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(5, 5, 7, 5), -1);
    assert_eq!(NetworkConstructionCrew::edge_between_cells(5, 5, 5, 8), -1);
    assert_eq!(NetworkConstructionCrew::edge_between_cells(0, 0, 255, 255), -1);
}

/// Behaviour: the edge at the map border (cell 0 to cell 1 and back) is still found. Why: the differences are signed 32-bit values in the original, so small unsigned cells subtract correctly.
#[test]
fn edges_work_at_the_map_origin() {
    assert_eq!(NetworkConstructionCrew::edge_between_cells(0, 0, 1, 0), 2);
    assert_eq!(NetworkConstructionCrew::edge_between_cells(1, 0, 0, 0), 0);
    assert_eq!(NetworkConstructionCrew::edge_between_cells(0, 0, 0, 1), 3);
    assert_eq!(NetworkConstructionCrew::edge_between_cells(0, 1, 0, 0), 1);
}

/// Behaviour: the edge from A to B and from B to A are opposite sides (differ by 2 modulo 4). Why: the shared border is seen from both pieces, and the original's four answers pair up as 0/2 and 1/3.
#[test]
fn the_edge_seen_from_the_other_piece_is_the_opposite_side() {
    for (bx, bz) in [(4, 5), (6, 5), (5, 4), (5, 6)] {
        let there = NetworkConstructionCrew::edge_between_cells(5, 5, bx, bz);
        let back = NetworkConstructionCrew::edge_between_cells(bx, bz, 5, 5);
        assert_eq!((there + 2) % 4, back);
    }
}

/// Behaviour: `get_edge` reads each piece's occupied cell and applies the same arithmetic. Why: the original asks both occupants for their cell and runs the taxicab test on the difference.
#[test]
fn get_edge_uses_the_occupied_cells() {
    let crew = NetworkConstructionCrew::new();
    let a = cell_occupant(20, 30);
    let b = cell_occupant(21, 30);
    assert_eq!(crew.get_edge(&*a as &dyn NetworkOccupantInterface, &*b as &dyn NetworkOccupantInterface), 2);
    assert_eq!(crew.get_edge(&*b as &dyn NetworkOccupantInterface, &*a as &dyn NetworkOccupantInterface), 0);
}

/// Behaviour: `get_edge` answers -1 for pieces that are not neighbours. Why: the original returns -1 unless the cells are one step apart.
#[test]
fn get_edge_is_minus_one_for_non_neighbours() {
    let crew = NetworkConstructionCrew::new();
    let a = cell_occupant(20, 30);
    let b = cell_occupant(22, 31);
    assert_eq!(crew.get_edge(&*a as &dyn NetworkOccupantInterface, &*b as &dyn NetworkOccupantInterface), -1);
}

/// Behaviour: a piece without path info has no usable exit edge. Why: the original returns -1 at once when the path info is null.
#[test]
fn search_for_edge_without_path_info_is_minus_one() {
    let crew = NetworkConstructionCrew::new();
    let occ = FakeNetworkOccupantInterface::new("bare");
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, false), -1);
}

/// Behaviour: with no path anywhere, every candidate is tried and the answer is -1. Why: the original walks four candidates, two path types and two third-byte values each, then gives up.
#[test]
fn search_for_edge_tries_sixteen_queries_then_gives_up() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 4;
    let (occ, calls) = occupant_with_paths(vec![]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, false), -1);
    assert_eq!(calls.borrow().len(), 16);
}

/// Behaviour: candidates are tried as edge+2, edge+3, edge+5, edge+0 (modulo 4), and within one candidate path type 1 comes before the crew's own type, third byte 0 before 1. Why: the original loops the four offsets outermost, then the two types, then the byte.
#[test]
fn search_for_edge_query_order() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 4;
    let (occ, calls) = occupant_with_paths(vec![]);
    crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 1, false);
    let got = calls.borrow().clone();
    let want: Vec<PathKey> = [3u8, 0, 2, 1]
        .into_iter()
        .flat_map(|cand| [(1u32, 0u8), (1, 1), (4, 0), (4, 1)].map(|(t, third)| (t, 1u8, cand, third)))
        .collect();
    assert_eq!(got, want);
}

/// Behaviour: the first candidate with any path wins and no further queries are made. Why: the original returns the candidate as soon as one path query answers.
#[test]
fn search_for_edge_returns_the_first_candidate_with_a_path() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 4;
    let (occ, calls) = occupant_with_paths(vec![(1, 0, 2, 0)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, false), 2);
    assert_eq!(calls.borrow().len(), 1);
}

/// Behaviour: the candidate is the edge plus the offset modulo 4, so an edge of 3 wraps around. Why: the original takes `(offset + edge) % 4`.
#[test]
fn search_for_edge_wraps_modulo_four() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 1;
    let (occ, _) = occupant_with_paths(vec![(1, 3, 1, 0)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 3, false), 1);
}

/// Behaviour: a path that only exists for the crew's own path type is still found. Why: the original queries path type 1 and then the crew's configured type for every candidate.
#[test]
fn search_for_edge_accepts_the_crews_own_path_type() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 6;
    let (occ, _) = occupant_with_paths(vec![(6, 0, 3, 0)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, false), 3);
}

/// Behaviour: a path stored under third byte 1 is found too. Why: the original queries both 0 and 1 for the byte before moving on.
#[test]
fn search_for_edge_accepts_the_second_third_byte() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 1;
    let (occ, _) = occupant_with_paths(vec![(1, 2, 0, 1)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 2, false), 0);
}

/// Behaviour: an earlier candidate beats a later one even if the later one has a path under an earlier type. Why: the candidate loop is outermost in the original.
#[test]
fn search_for_edge_candidate_order_beats_type_order() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 4;
    let (occ, _) = occupant_with_paths(vec![(1, 0, 3, 0), (4, 0, 2, 1)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, false), 2);
}

/// Behaviour: in reverse mode the path is asked from the candidate back to the edge. Why: the original swaps the two edge arguments when the reverse flag is set.
#[test]
fn search_for_edge_reverse_swaps_the_endpoints() {
    let crew = NetworkConstructionCrew::new();
    crew.st.borrow_mut().path_type = 1;
    let (occ, calls) = occupant_with_paths(vec![(1, 2, 0, 0)]);
    assert_eq!(crew.search_for_edge(&*occ as &dyn NetworkOccupantInterface, 0, true), 2);
    assert_eq!(calls.borrow()[0], (1, 2, 0, 0));
    let (forward, _) = occupant_with_paths(vec![(1, 2, 0, 0)]);
    assert_eq!(crew.search_for_edge(&*forward as &dyn NetworkOccupantInterface, 0, false), -1);
}
