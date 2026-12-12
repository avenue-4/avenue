//! Trip location keys, edge helpers and the open queue of the path finder.
use super::*;

fn parse(key: u32) -> (u8, i16, i16) {
    let (mut t, mut x, mut z) = (0u8, 0i16, 0i16);
    parse_trip_location(key, &mut t, &mut x, &mut z);
    (t, x, z)
}

/// A pool with `scores.len()` nodes whose scores are the given ones; returns the pool and the ids.
fn pool_with_scores(scores: &[f32]) -> (TripNodeHashMap, Vec<NodeId>) {
    let mut m = TripNodeHashMap::new();
    let mut ids = Vec::new();
    for (i, s) in scores.iter().enumerate() {
        let id = m.get_node(0x0001_0000 + u32::try_from(i).unwrap());
        m.scores[id as usize] = *s;
        ids.push(id);
    }
    (m, ids)
}

fn drain(q: &mut TripNodePriorityQueue, m: &mut TripNodeHashMap) -> Vec<NodeId> {
    let mut out = Vec::new();
    while q.count > 0 {
        out.push(q.pop(m).unwrap());
    }
    out
}

/// Behaviour: a key without bit 31 splits into travel type, column and row. Why: the original reads type from bits 16 and up, the column from byte 1 and the row from byte 0.
#[test]
fn parse_plain_key_splits_type_column_row() {
    assert_eq!(parse(0x0003_0A14), (3, 0x0A, 0x14));
}

/// Behaviour: a zero key parses to all zeros. Why: nothing is added when bit 31 is clear.
#[test]
fn parse_zero_key() {
    assert_eq!(parse(0), (0, 0, 0));
}

/// Behaviour: the edge bits (24-25) are ignored while bit 31 is clear. Why: the original returns before the step when the key is not negative.
#[test]
fn parse_edge_bits_ignored_without_bit31() {
    assert_eq!(parse(0x0300_0A14), (0, 0x0A, 0x14));
    assert_eq!(parse(0x4200_0A14), (0, 0x0A, 0x14));
}

/// Behaviour: with bit 31 and edge 0 the cell moves one column west. Why: the original adds the step of the edge at index (key >> 24) & 3 to the column and row.
#[test]
fn parse_edge_zero_moves_west() {
    assert_eq!(parse(0x8002_0A14), (2, 0x09, 0x14));
}

/// Behaviour: edge 1 moves the cell one row north. Why: same step table, index 1.
#[test]
fn parse_edge_one_moves_north() {
    assert_eq!(parse(0x8102_0A14), (2, 0x0A, 0x13));
}

/// Behaviour: edge 2 moves the cell one column east. Why: same step table, index 2.
#[test]
fn parse_edge_two_moves_east() {
    assert_eq!(parse(0x8202_0A14), (2, 0x0B, 0x14));
}

/// Behaviour: edge 3 moves the cell one row south. Why: same step table, index 3.
#[test]
fn parse_edge_three_moves_south() {
    assert_eq!(parse(0x8302_0A14), (2, 0x0A, 0x15));
}

/// Behaviour: only the two low edge bits pick the step. Why: the original masks with 3 after shifting by 24, so bits 26-30 are ignored.
#[test]
fn parse_edge_index_masks_to_two_bits() {
    assert_eq!(parse(0xFF02_0A14), parse(0x8302_0A14));
    assert_eq!(parse(0xFC02_0A14), parse(0x8002_0A14));
}

/// Behaviour: stepping west from column 0 gives -1, and north from row 0 gives -1. Why: the add is done on 16-bit values, so the neighbour cells outside the map wrap to 0xFFFF, which is -1 as a signed short.
#[test]
fn parse_step_off_the_map_wraps_to_minus_one() {
    assert_eq!(parse(0x8000_0000), (0, -1, 0));
    assert_eq!(parse(0x8100_0000), (0, 0, -1));
}

/// Behaviour: stepping east from column 255 gives 256. Why: the column starts as an unsigned byte and the step is added in 16 bits, so it does not wrap at 255.
#[test]
fn parse_step_past_byte_range_does_not_wrap() {
    assert_eq!(parse(0x8200_FF00), (0, 256, 0));
    assert_eq!(parse(0x8300_00FF), (0, 0, 256));
}

/// Behaviour: the travel type is the low byte of key >> 16 even with bit 31 set. Why: the original stores only the byte of the shifted key.
#[test]
fn parse_type_truncates_to_a_byte() {
    assert_eq!(parse(0x80FF_0000).0, 0xFF);
    assert_eq!(parse(0x8001_0000).0, 1);
}

/// Behaviour: moving to a lower column gives edge 0, higher gives edge 2. Why: the edge compares the columns first.
#[test]
fn edge_to_compares_columns_first() {
    assert_eq!(edge_to(5, 5, 4, 5), 0);
    assert_eq!(edge_to(5, 5, 6, 5), 2);
    assert_eq!(edge_to(5, 5, 4, 9), 0);
    assert_eq!(edge_to(5, 5, 6, 0), 2);
}

/// Behaviour: in the same column, a lower row gives edge 1 and a higher row gives edge 3. Why: the original falls back to the rows when the columns match.
#[test]
fn edge_to_same_column_uses_rows() {
    assert_eq!(edge_to(5, 5, 5, 4), 1);
    assert_eq!(edge_to(5, 5, 5, 6), 3);
}

/// Behaviour: the same cell gives edge 3. Why: the row test is "to row below from row", so equal rows fall into the last case.
#[test]
fn edge_to_same_cell_is_south() {
    assert_eq!(edge_to(7, 7, 7, 7), 3);
}

/// Behaviour: the edge to the cell that a step lands on is the step's own index. Why: the edge table and the step table describe the same four directions.
#[test]
fn edge_to_matches_step_tables() {
    for e in 0..4usize {
        assert_eq!(usize::from(edge_to(10, 10, 10 + K_DX[e], 10 + K_DZ[e])), e);
    }
}

/// Behaviour: the opposite edge of 0 is 2 and of 1 is 3, and back. Why: a trip leaving a cell by an edge enters the next cell by the facing edge.
#[test]
fn opposite_edge_pairs_up() {
    assert_eq!(opposite_edge(0), 2);
    assert_eq!(opposite_edge(2), 0);
    assert_eq!(opposite_edge(1), 3);
    assert_eq!(opposite_edge(3), 1);
}

/// Behaviour: the opposite of the opposite is the same edge. Why: facing edges pair up.
#[test]
fn opposite_edge_is_an_involution() {
    for d in 0..4usize {
        assert_eq!(usize::from(opposite_edge(usize::from(opposite_edge(d)))), d);
    }
}

/// Behaviour: the old-contract mask `0x1be` (`PriorPolicy::from_legacy_mask`, legacy guests only) checks road
/// types 1, 2, 4 and rail types 3, 5, 7, 8 only, and groups
/// only the rail types. Why: walking (0) and subway (6) have no previous-connection words of their own.
#[test]
fn prior_check_set_has_the_expected_travel_types() {
    let policy = crate::traffic_simulator::prior_groups::PriorPolicy::from_legacy_mask(0x1be);
    for t in 0..9usize {
        let expected = matches!(t, 1 | 2 | 3 | 4 | 5 | 7 | 8);
        assert_eq!(policy.checks(t), expected, "travel type {t}");
        assert_eq!(policy.group_of(t).is_some(), matches!(t, 3 | 5 | 7 | 8), "travel type {t}");
    }
}

/// Behaviour: a new queue has 100 slots, capacity 99 and no nodes. Why: the original resizes the list to 100 and sets capacity to the size minus 1.
#[test]
fn new_queue_has_hundred_slots() {
    let q = TripNodePriorityQueue::new();
    assert_eq!(q.heap.len(), 100);
    assert_eq!(q.capacity, 99);
    assert_eq!(q.count, 0);
    assert!(q.heap[0].is_none());
}

/// Behaviour: nodes pop in ascending score order. Why: the open list is a min-heap on the score (cost plus estimate).
#[test]
fn pop_returns_ascending_scores() {
    let scores = [5.0, 1.0, 4.0, 2.0, 3.0, 9.0, 0.5];
    let (mut m, ids) = pool_with_scores(&scores);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    assert_eq!(q.count, 7);
    let order = drain(&mut q, &mut m);
    let popped: Vec<f32> = order.iter().map(|id| m.scores[*id as usize]).collect();
    assert_eq!(popped, vec![0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 9.0]);
}

/// Behaviour: pushing in descending order still pops the smallest first. Why: each push sifts the new node up past parents with a greater score.
#[test]
fn push_descending_sifts_to_top() {
    let (mut m, ids) = pool_with_scores(&[9.0, 8.0, 7.0, 6.0, 5.0]);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    assert_eq!(q.heap[1], Some(ids[4]));
    assert_eq!(q.pop(&mut m), Some(ids[4]));
}

/// Behaviour: popping a one-node queue returns it and leaves the count at 0. Why: the original has a special case for a single node.
#[test]
fn pop_single_node_empties_queue() {
    let (mut m, ids) = pool_with_scores(&[3.0]);
    let mut q = TripNodePriorityQueue::new();
    q.push(&mut m, ids[0]);
    assert_eq!(q.pop(&mut m), Some(ids[0]));
    assert_eq!(q.count, 0);
}

/// Behaviour: the queue keeps working after being emptied and refilled. Why: the search reuses the same queue for every trip.
#[test]
fn queue_reusable_after_empty() {
    let (mut m, ids) = pool_with_scores(&[2.0, 1.0, 3.0]);
    let mut q = TripNodePriorityQueue::new();
    q.push(&mut m, ids[0]);
    assert_eq!(q.pop(&mut m), Some(ids[0]));
    q.push(&mut m, ids[2]);
    q.push(&mut m, ids[1]);
    assert_eq!(q.pop(&mut m), Some(ids[1]));
    assert_eq!(q.pop(&mut m), Some(ids[2]));
}

/// Behaviour: the slot stored on each node matches where the heap holds it. Why: `UpdateNode` starts from that stored slot.
#[test]
fn heap_slots_track_positions() {
    let (mut m, ids) = pool_with_scores(&[6.0, 3.0, 8.0, 1.0, 7.0, 2.0]);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    for i in 1..=q.count as usize {
        let n = q.heap[i].unwrap();
        assert_eq!(m.heap_slots[n as usize] as usize, i);
    }
}

/// Behaviour: lowering a queued node's score and updating moves it to the top and returns its slot. Why: when a cheaper route is found the open node is sifted up from its stored slot.
#[test]
fn update_node_after_lowering_score() {
    let (mut m, ids) = pool_with_scores(&[2.0, 4.0, 6.0, 8.0]);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    m.scores[ids[3] as usize] = 1.0;
    let slot = q.update_node(&mut m, ids[3]);
    assert_eq!(slot, 1);
    assert_eq!(q.pop(&mut m), Some(ids[3]));
}

/// Behaviour: updating a node whose score did not change leaves the heap as it was. Why: a parent is moved down only when its score is strictly greater.
#[test]
fn update_node_unchanged_stays_put() {
    let (mut m, ids) = pool_with_scores(&[1.0, 2.0, 3.0]);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    let before = q.heap.clone();
    let slot = q.update_node(&mut m, ids[2]);
    assert_eq!(slot, m.heap_slots[ids[2] as usize]);
    assert_eq!(q.heap, before);
}

/// Behaviour: a new node with the same score as its parent stays below it. Why: the sift compares with a strict greater-than.
#[test]
fn equal_scores_do_not_swap_on_push() {
    let (mut m, ids) = pool_with_scores(&[1.0, 1.0]);
    let mut q = TripNodePriorityQueue::new();
    q.push(&mut m, ids[0]);
    q.push(&mut m, ids[1]);
    assert_eq!(q.heap[1], Some(ids[0]));
    assert_eq!(q.heap[2], Some(ids[1]));
}

/// Behaviour: the queue grows past its first 99 slots and still pops in order. Why: when the count passes the capacity the original resizes the list to twice the count.
#[test]
fn queue_grows_past_initial_capacity() {
    let scores: Vec<f32> = (0..250u32).map(|i| f32::from(u16::try_from((i * 37) % 251).unwrap())).collect();
    let (mut m, ids) = pool_with_scores(&scores);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids {
        q.push(&mut m, *id);
    }
    assert!(q.capacity > 99);
    assert_eq!(q.heap.len(), q.capacity as usize + 1);
    let order = drain(&mut q, &mut m);
    let popped: Vec<f32> = order.iter().map(|id| m.scores[*id as usize]).collect();
    let mut sorted = scores.clone();
    sorted.sort_by(f32::total_cmp);
    assert_eq!(popped, sorted);
}

/// Behaviour: the first push beyond capacity resizes to twice the count. Why: the original resizes to `count << 1` when the count passes the capacity.
#[test]
fn growth_resizes_to_twice_the_count() {
    let scores = vec![1.0f32; 100];
    let (mut m, ids) = pool_with_scores(&scores);
    let mut q = TripNodePriorityQueue::new();
    for id in &ids[..99] {
        q.push(&mut m, *id);
    }
    assert_eq!(q.heap.len(), 100);
    q.push(&mut m, ids[99]);
    assert_eq!(q.count, 100);
    assert_eq!(q.heap.len(), 200);
    assert_eq!(q.capacity, 199);
}

/// Behaviour: interleaved pushes and pops keep the ascending order of what is popped. Why: the search pushes neighbours between pops.
#[test]
fn interleaved_push_and_pop_stays_ordered() {
    let (mut m, ids) = pool_with_scores(&[5.0, 3.0, 4.0, 1.0, 2.0, 0.0]);
    let mut q = TripNodePriorityQueue::new();
    q.push(&mut m, ids[0]);
    q.push(&mut m, ids[1]);
    assert_eq!(q.pop(&mut m), Some(ids[1]));
    q.push(&mut m, ids[2]);
    q.push(&mut m, ids[3]);
    assert_eq!(q.pop(&mut m), Some(ids[3]));
    q.push(&mut m, ids[4]);
    q.push(&mut m, ids[5]);
    assert_eq!(drain(&mut q, &mut m), vec![ids[5], ids[4], ids[2], ids[0]]);
}

/// Behaviour: a node with a NaN score never moves above its parent on push. Why: the sift moves parents down only when `parent > node` holds, which is false against NaN.
#[test]
fn nan_score_does_not_sift_up() {
    let (mut m, ids) = pool_with_scores(&[1.0, f32::NAN]);
    let mut q = TripNodePriorityQueue::new();
    q.push(&mut m, ids[0]);
    q.push(&mut m, ids[1]);
    assert_eq!(q.heap[1], Some(ids[0]));
}
