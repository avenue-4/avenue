//! The node pool's key lookup hands out the same node for every key as the original's chained
//! table: 3079 buckets, a missing key gets the next free node and goes on the head of its bucket.
//! `hash_order` lists the nodes in that table's walk order (bucket by bucket, head first), which
//! the nearest-node fallback of `find_path` keeps because it picks the first of equally near nodes.
use super::*;

/// The original's table, as plain lists: each bucket's `(key, node)` pairs from head to tail.
struct Chained {
    buckets: Vec<Vec<(u32, NodeId)>>,
    next: NodeId,
}

impl Chained {
    fn new() -> Self {
        Self { buckets: vec![Vec::new(); TRIP_NODE_BUCKETS], next: 0 }
    }

    fn get(&mut self, key: u32) -> NodeId {
        let b = TripNodeHashMap::bucket_of(key);
        if let Some(&(_, id)) = self.buckets[b].iter().find(|(k, _)| *k == key) {
            return id;
        }
        let id = self.next;
        self.next += 1;
        self.buckets[b].insert(0, (key, id));
        id
    }

    fn walk(&self) -> Vec<NodeId> {
        self.buckets.iter().flatten().map(|&(_, id)| id).collect()
    }
}

/// Keys shaped like the path finder's (cell z and x, travel type, edge, parent edge, the
/// "between" bit) over a small area, so that a search asks for many keys more than once.
fn keys(count: usize, seed: u32, area: u32) -> Vec<u32> {
    let mut s = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let mut next = |m: u32| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 8) % m
    };
    (0..count)
        .map(|_| next(area) | next(area) << 8 | next(9) << 16 | next(4) << 24 | next(4) << 26 | next(2) << 31)
        .collect()
}

/// A long search (past three blocks and many times the bucket count), then short ones, each
/// after a clear: every lookup returns the reference node, the node holds its parsed key, and the
/// walk order matches after every search.
#[test]
fn lookups_and_walk_order_match_the_chained_table() {
    let mut m = TripNodeHashMap::new();
    let trips = [(60_000, 120), (5, 3), (0, 8), (9_000, 40), (1, 1), (4_500, 255), (300, 16)];
    for (trip, &(count, area)) in trips.iter().enumerate() {
        let mut r = Chained::new();
        for key in keys(count, trip.trunc::<u32>(), area) {
            let id = m.get_node(key);
            assert_eq!(id, r.get(key), "trip {trip}: key {key:#x}");
            let n = m.nodes[id as usize];
            let (mut t, mut x, mut z) = (0u8, 0i16, 0i16);
            parse_trip_location(key, &mut t, &mut x, &mut z);
            assert_eq!((n.key, n.travel_type, n.x, n.z), (key, t, x, z), "trip {trip}: node {id}");
        }
        assert_eq!(m.next, r.next as usize, "trip {trip}: nodes handed out");
        assert_eq!(m.hash_order(), r.walk(), "trip {trip}: walk order");
        m.clear();
        assert!(m.hash_order().is_empty());
    }
}
