//! Clearing the pool zeroes only the nodes handed out since the last clear, rather than every block.
//! These tests check that the pool ends up bit-for-bit identical to a full zeroing of every block, across block boundaries and repeated uses.
use super::*;

/// The original's Clear: every node of every kept block zeroed, the index emptied, back to block 0.
fn full_clear(m: &mut TripNodeHashMap) {
    m.nodes.fill(TripNode::default());
    m.scores.fill(0.0);
    m.heap_slots.fill(0);
    m.next = 0;
    m.end = TRIP_NODES_PER_BLOCK;
    m.block = 0;
    m.index.fill(FREE_SLOT);
    m.taken.clear();
}

/// Hands out `n` nodes with distinct keys and dirties every field a search writes.
fn fill(m: &mut TripNodeHashMap, n: u32, salt: u32) {
    for k in 0..n {
        let key = k.wrapping_mul(2_654_435_761) ^ salt;
        let i = m.get_node(key) as usize;
        m.scores[i] = 1.0 / (k.to_f32_lossy() + 1.0);
        m.heap_slots[i] = k + 7;
        let node = &mut m.nodes[i];
        node.parent = Some(k ^ 1);
        node.cost = k.to_f32_lossy() + 0.5;
        node.queued = 1;
        node.closed = 1;
        node.edge = 3;
    }
}

fn same_pool(a: &TripNodeHashMap, b: &TripNodeHashMap) -> bool {
    a.nodes.len() == b.nodes.len()
        && a.nodes.iter().zip(&b.nodes).all(|(x, y)| x == y && x.cost.to_bits() == y.cost.to_bits())
        && a.scores.iter().map(|v| v.to_bits()).eq(b.scores.iter().map(|v| v.to_bits()))
        && a.heap_slots == b.heap_slots
        && a.index == b.index
        && a.taken == b.taken
        && (a.next, a.end, a.block) == (b.next, b.end, b.block)
}

/// A long search (3 blocks), then short trips: after every clear the lazy pool equals the fully
/// memset one, and the same keys then land on the same nodes with the same contents.
#[test]
fn lazy_clear_matches_full_memset() {
    let mut lazy = TripNodeHashMap::new();
    let mut full = TripNodeHashMap::new();
    let sizes = [(2 * TRIP_NODES_PER_BLOCK + 17).trunc::<u32>(), 5, 0, TRIP_NODES_PER_BLOCK.trunc::<u32>(), 1, 300];
    for (trip, &n) in sizes.iter().enumerate() {
        fill(&mut lazy, n, trip.trunc::<u32>());
        fill(&mut full, n, trip.trunc::<u32>());
        assert!(same_pool(&lazy, &full), "trip {trip}: pools differ before clear");
        lazy.clear();
        full_clear(&mut full);
        assert!(same_pool(&lazy, &full), "trip {trip}: pools differ after clear");
        assert!(lazy.nodes.iter().all(|x| *x == TripNode::default()));
    }
    assert_eq!(lazy.block_count(), 3, "blocks are kept, as in the original");
}

/// Speed: one big search then many small trips. The full memset pays every kept block per trip;
/// the lazy clear only the nodes used. Prints the timings (`cargo test -- --nocapture`).
#[test]
fn lazy_clear_is_cheaper_after_a_long_search() {
    use std::time::Instant;
    let mut lazy = TripNodeHashMap::new();
    let mut full = TripNodeHashMap::new();
    fill(&mut lazy, (8 * TRIP_NODES_PER_BLOCK).trunc::<u32>(), 0);
    fill(&mut full, (8 * TRIP_NODES_PER_BLOCK).trunc::<u32>(), 0);
    lazy.clear();
    full_clear(&mut full);
    let trips = 200;
    let t0 = Instant::now();
    for i in 0..trips {
        fill(&mut full, 64, i);
        full_clear(&mut full);
    }
    let t_full = t0.elapsed();
    let t1 = Instant::now();
    for i in 0..trips {
        fill(&mut lazy, 64, i);
        lazy.clear();
    }
    let t_lazy = t1.elapsed();
    assert!(same_pool(&lazy, &full));
    println!("node pool clear, {trips} short trips after a 8-block search: full {t_full:?}, lazy {t_lazy:?}");
}
