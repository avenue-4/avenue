//! The path finder's node table, priority queue and packed path encoding.
use super::*;

/// Behaviour: asking for a cell twice gives the same search node. Why: the table looks the key up
/// before taking a new node.
#[test]
fn same_key_gives_same_node() {
    let mut m = WaterNodeHashMap::new();
    let a = m.get_node(0x0102);
    assert_eq!(m.get_node(0x0102), a);
    assert_ne!(m.get_node(0x0201), a);
    assert_eq!(m.node(a).key, 0x0102);
}

/// Behaviour: a new node is neither open nor closed. Why: both flags are cleared when it is taken.
#[test]
fn new_node_is_unvisited() {
    let mut m = WaterNodeHashMap::new();
    let a = m.get_node(7);
    assert_eq!((m.node(a).open, m.node(a).closed, m.node(a).parent), (0, 0, None));
}

/// Behaviour: keys that share a bucket stay distinct. Why: each bucket is a chain of nodes.
#[test]
fn colliding_keys_stay_distinct() {
    let mut m = WaterNodeHashMap::new();
    let bucket = |k: u32| u64::from(k) * HASH_MULTIPLIER % 3079;
    let other = (1..u32::from(u16::MAX)).find(|&k| bucket(k) == bucket(0)).expect("a collision");
    let a = m.get_node(0);
    let b = m.get_node(other);
    assert_ne!(a, b);
    assert_eq!((m.get_node(0), m.get_node(other)), (a, b));
}

/// Behaviour: a very long search keeps every node. Why: a new block of 4096 nodes is added when
/// one is used up.
#[test]
fn table_grows_past_one_block() {
    let mut m = WaterNodeHashMap::new();
    let ids: Vec<NodeId> = (0..9000u32).map(|k| m.get_node(k)).collect();
    assert_eq!(m.blocks.len(), 3);
    for (k, id) in ids.iter().enumerate() {
        assert_eq!(m.node(*id).key as usize, k);
    }
}

/// Behaviour: clearing forgets every cell but keeps the memory. Why: blocks are zeroed and the
/// cursor goes back to the start.
#[test]
fn clear_restarts_the_table() {
    let mut m = WaterNodeHashMap::new();
    let first = m.get_node(1);
    for k in 2..5000u32 {
        m.get_node(k);
    }
    m.node_mut(first).closed = 1;
    m.clear();
    let again = m.get_node(900);
    assert_eq!(again, first);
    assert_eq!(m.node(again).closed, 0);
    assert_eq!(m.blocks.len(), 2);
}

/// The keys of a copy of the queue, in pop order.
fn order(m: &WaterNodeHashMap, mut q: WaterNodePriorityQueue) -> Vec<u32> {
    std::iter::from_fn(|| q.pop(m)).map(|id| m.node(id).key).collect()
}

fn queued(m: &mut WaterNodeHashMap, q: &mut WaterNodePriorityQueue, key: u32, f: f32) -> NodeId {
    let id = m.get_node(key);
    m.node_mut(id).f = f;
    q.push(m, id);
    id
}

/// Behaviour: the cheapest cell is searched first, and equal estimates in arrival order. Why: a
/// node goes before the first node with a strictly greater estimate.
#[test]
fn queue_orders_by_estimate_and_arrival() {
    let (mut m, mut q) = (WaterNodeHashMap::new(), WaterNodePriorityQueue::default());
    for (k, f) in [(1, 5.0), (2, 3.0), (3, 5.0), (4, 9.0), (5, 4.0), (6, 3.0)] {
        queued(&mut m, &mut q, k, f);
    }
    assert_eq!(order(&m, q.clone()), vec![2, 6, 5, 1, 3, 4]);
}

/// Behaviour: a cell reached more cheaply moves up the queue, also from the head. Why: the node is
/// unlinked and pushed again.
#[test]
fn queue_update_moves_a_node() {
    let (mut m, mut q) = (WaterNodeHashMap::new(), WaterNodePriorityQueue::default());
    let a = queued(&mut m, &mut q, 1, 1.0);
    queued(&mut m, &mut q, 2, 2.0);
    let c = queued(&mut m, &mut q, 3, 3.0);
    m.node_mut(c).f = 0.5;
    q.update_node(&mut m, c);
    assert_eq!(order(&m, q.clone()), vec![3, 1, 2]);
    m.node_mut(c).f = 7.0;
    q.update_node(&mut m, c);
    assert_eq!(order(&m, q.clone()), vec![1, 2, 3]);
    m.node_mut(a).f = 2.5;
    q.update_node(&mut m, a);
    assert_eq!(order(&m, q.clone()), vec![2, 1, 3]);
}

/// The queue exactly as the original keeps it: a singly linked list sorted by `f`, walked from the
/// head on every insert. It is the reference the faster queue must match pop for pop.
#[derive(Default)]
struct ReferenceList {
    head: Option<usize>,
    next: Vec<Option<usize>>,
}

impl ReferenceList {
    fn f(m: &WaterNodeHashMap, i: usize) -> f32 {
        m.node(NodeId(i.trunc::<u32>())).f
    }

    fn link(&mut self, i: usize, next: Option<usize>) {
        if self.next.len() <= i {
            self.next.resize(i + 1, None);
        }
        self.next[i] = next;
    }

    /// Inserts before the first node whose `f` is greater, or at the end.
    fn push(&mut self, m: &WaterNodeHashMap, n: usize) {
        let f = Self::f(m, n);
        let Some(mut prev) = self.head else {
            self.head = Some(n);
            self.link(n, None);
            return;
        };
        if Self::f(m, prev) > f {
            self.link(n, Some(prev));
            self.head = Some(n);
            return;
        }
        while let Some(c) = self.next[prev] {
            if Self::f(m, c) > f {
                self.link(n, Some(c));
                self.next[prev] = Some(n);
                return;
            }
            prev = c;
        }
        self.next[prev] = Some(n);
        self.link(n, None);
    }

    /// Unlinks the node when it is queued, then pushes it again.
    fn update(&mut self, m: &WaterNodeHashMap, n: usize) {
        if self.head == Some(n) {
            self.head = self.next[n];
        } else {
            let mut prev = self.head.expect("update on an empty queue");
            while let Some(c) = self.next[prev] {
                if c == n {
                    self.next[prev] = self.next[n];
                    break;
                }
                prev = c;
            }
        }
        self.push(m, n);
    }

    fn pop(&mut self) -> Option<usize> {
        let n = self.head?;
        self.head = self.next[n];
        Some(n)
    }
}

/// Small deterministic generator (xorshift64) so every run replays the same sequences.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64).wrap::<usize>()
    }

    /// Mostly a handful of values so equal estimates are common, plus signed zeros, infinities and,
    /// when `nan` is set, the occasional NaN.
    fn estimate(&mut self, nan: bool) -> f32 {
        const TIES: [f32; 6] = [0.0, 0.5, 1.0, 1.5, 2.0, 3.0];
        match self.below(40) {
            0 => -0.0,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 if nan => f32::NAN,
            4..=9 => self.below(1000).to_f32_lossy() * 0.01,
            _ => TIES[self.below(TIES.len())],
        }
    }
}

/// Behaviour: for random mixes of push, update and pop, full of equal estimates, signed zeros,
/// infinities and NaN, the queue pops the same nodes in the same order as the sorted list the
/// original walks. Why: the search's results (which route a ferry takes) depend on that order, so a
/// faster queue must break every tie the same way: smaller `f` first, equal `f` in arrival order,
/// an updated node behind its new equals, and a NaN placed where the `>` walk leaves it.
#[test]
fn queue_pops_in_the_original_list_order() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for seq in 0..1000 {
        let nan = seq % 4 == 3;
        let (mut m, mut q, mut r) =
            (WaterNodeHashMap::new(), WaterNodePriorityQueue::default(), ReferenceList::default());
        let ids: Vec<NodeId> = (0..=rng.below(64)).map(|k| m.get_node(k.trunc::<u32>())).collect();
        let mut queued = vec![false; ids.len()];
        let mut log = Vec::new();
        for _ in 0..rng.below(300) {
            let i = rng.below(ids.len());
            let id = ids[i];
            let slot = id.0 as usize;
            match rng.below(3) {
                0 if !queued[i] => {
                    m.node_mut(id).f = rng.estimate(nan);
                    q.push(&mut m, id);
                    r.push(&m, slot);
                    queued[i] = true;
                }
                1 if queued.iter().any(|&b| b) => {
                    m.node_mut(id).f = rng.estimate(nan);
                    q.update_node(&mut m, id);
                    r.update(&m, slot);
                    queued[i] = true;
                }
                _ => {
                    let (got, want) = (q.pop(&m), r.pop());
                    assert_eq!(got.map(|n| n.0 as usize), want, "sequence {seq}, after pops {log:?}");
                    if let Some(n) = want {
                        queued[ids.iter().position(|x| x.0 as usize == n).expect("a pool node")] = false;
                        log.push(n);
                    }
                }
            }
        }
        let rest: Vec<usize> = std::iter::from_fn(|| q.pop(&m)).map(|n| n.0 as usize).collect();
        let want: Vec<usize> = std::iter::from_fn(|| r.pop()).collect();
        assert_eq!(rest, want, "sequence {seq}, drain after pops {log:?}");
    }
}

/// Behaviour: a NaN estimate stays where the list walk leaves it: behind everything queued, yet a
/// later node goes in front of it only when it is cheaper than the node just ahead of the NaN. Why:
/// `c.f > NaN` and `NaN > f` are both false, so inserts step over the NaN node.
#[test]
fn nan_estimate_keeps_the_list_walk_order() {
    let (mut m, mut q) = (WaterNodeHashMap::new(), WaterNodePriorityQueue::default());
    queued(&mut m, &mut q, 1, 1.0);
    queued(&mut m, &mut q, 2, f32::NAN);
    queued(&mut m, &mut q, 3, 0.5);
    queued(&mut m, &mut q, 4, 2.0);
    queued(&mut m, &mut q, 5, 1.5);
    queued(&mut m, &mut q, 6, 1.0);
    assert_eq!(order(&m, q.clone()), vec![3, 1, 2, 6, 5, 4]);
    // With the node ahead of the NaN popped, a cheaper estimate no longer passes it.
    assert_eq!(m.node(q.pop(&m).expect("head")).key, 3);
    assert_eq!(m.node(q.pop(&m).expect("head")).key, 1);
    queued(&mut m, &mut q, 7, 0.25);
    assert_eq!(order(&m, q.clone()), vec![2, 7, 6, 5, 4]);
}

/// Behaviour: a search that keeps tens of thousands of cells queued still finishes at once, in
/// order. Why: on a large ocean map the list walk on every insert froze the game when a ferry
/// terminal looked for its route; the queue must stay logarithmic per operation. The list took
/// about 18 s here in a debug build and the heap about 30 ms, so the bound leaves room for a busy
/// machine while still catching any quadratic queue.
#[test]
fn large_search_queue_stays_fast() {
    const N: u32 = 50_000;
    let (mut m, mut q) = (WaterNodeHashMap::new(), WaterNodePriorityQueue::default());
    let ids: Vec<NodeId> = (0..N).map(|k| m.get_node(k)).collect();
    let start = std::time::Instant::now();
    // Rising estimates, the list's worst case: every insert walks to the end.
    for (k, &id) in (0..N).zip(&ids) {
        m.node_mut(id).f = k.to_f32_lossy() * 0.25;
        q.push(&mut m, id);
    }
    for &id in ids.iter().step_by(5) {
        let f = m.node(id).f;
        m.node_mut(id).f = f * 0.5;
        q.update_node(&mut m, id);
    }
    let mut last = f32::NEG_INFINITY;
    let mut popped = 0;
    while let Some(id) = q.pop(&m) {
        let f = m.node(id).f;
        assert!(f >= last, "popped {f} after {last}");
        last = f;
        popped += 1;
    }
    let elapsed = start.elapsed();
    assert_eq!(popped, N);
    assert!(elapsed.as_millis() < 500, "{N} cells took {elapsed:?}");
}

/// Builds a parent chain through the cells and returns its last node.
fn chain(m: &mut WaterNodeHashMap, cells: &[(u32, u32)]) -> NodeId {
    let mut prev = None;
    for &(x, z) in cells {
        let id = m.get_node(x << 8 | z);
        m.node_mut(id).parent = prev;
        prev = Some(id);
    }
    prev.expect("cells")
}

fn path_of(cells: &[(u32, u32)], reverse: bool) -> (Vec<u8>, i32) {
    let mut m = WaterNodeHashMap::new();
    let end = chain(&mut m, cells);
    let (mut path, mut count) = (vec![99], -1);
    make_finished_path(&m, Some(end), &mut path, &mut count, reverse);
    (path, count)
}

/// Behaviour: no goal node gives an empty path. Why: the path is cleared and the count zeroed.
#[test]
fn no_node_gives_empty_path() {
    let m = WaterNodeHashMap::new();
    let (mut path, mut count) = (vec![1, 2, 3], 9);
    make_finished_path(&m, None, &mut path, &mut count, false);
    assert_eq!((path.len(), count), (0, 0));
}

/// Behaviour: a path of one cell is just its position. Why: there are no moves to pack.
#[test]
fn single_cell_path() {
    assert_eq!(path_of(&[(12, 200)], false), (vec![0, 12, 200], 1));
}

/// Behaviour: the four moves are packed two bits each from the low bits. Why: -x is 0, -z is 1,
/// +x is 2, +z is 3, after a chunk header of 64 and the move count. A route never returns to a
/// cell it left (each cell has one node), so the four moves here are -x, -z, +x, +x.
#[test]
fn moves_are_packed_two_bits_each() {
    let cells = [(5, 5), (4, 5), (4, 4), (5, 4), (6, 4)];
    assert_eq!(path_of(&cells, false), (vec![0, 5, 5, 64, 4, 1 << 2 | 2 << 4 | 2 << 6], 5));
    assert_eq!(path_of(&[(5, 5), (5, 6)], false), (vec![0, 5, 5, 64, 1, 3], 2));
}

/// Behaviour: a fifth move starts a second byte. Why: each byte holds four moves.
#[test]
fn fifth_move_takes_a_second_byte() {
    let cells = [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (4, 1)];
    assert_eq!(path_of(&cells, false), (vec![0, 0, 0, 64, 5, 0xaa, 3], 6));
}

/// Behaviour: the return path starts at the goal. Why: with the reverse flag the nodes are listed
/// from the given node to the root.
#[test]
fn reverse_path_starts_at_the_goal() {
    let cells = [(2, 2), (3, 2), (3, 3)];
    assert_eq!(path_of(&cells, true), (vec![0, 3, 3, 64, 2, 1], 3));
}

/// Behaviour: long routes are split into chunks of at most 255 moves. Why: the move count of a
/// chunk is one byte.
#[test]
fn long_paths_are_chunked() {
    let mut cells: Vec<(u32, u32)> = (0..=200).map(|x| (x, 0)).collect();
    cells.extend((1..=100).map(|z| (200, z)));
    let (path, count) = path_of(&cells, false);
    assert_eq!(count, 301);
    assert_eq!(path.len(), 3 + (2 + 64) + (2 + 12));
    assert_eq!(&path[3..5], &[64, 255]);
    assert_eq!(&path[69..71], &[64, 45]);
}

/// Behaviour: exactly 255 moves fit in one chunk. Why: a chunk is only flushed when a 256th move
/// arrives.
#[test]
fn full_chunk_is_not_followed_by_an_empty_one() {
    let cells: Vec<(u32, u32)> = (0..=255).map(|z| (1, z)).collect();
    let (path, count) = path_of(&cells, false);
    assert_eq!((count, path.len()), (256, 3 + 2 + 64));
}

/// Behaviour: a jump between cells that are not neighbours ends the encoding. Why: the loop stops
/// without writing the pending chunk, while the count stays the chain length.
#[test]
fn non_adjacent_step_drops_the_chunk() {
    for bad in [(3, 1), (4, 0)] {
        let (path, count) = path_of(&[(1, 0), (2, 0), bad], false);
        assert_eq!((path, count), (vec![0, 1, 0], 3), "{bad:?}");
    }
}

/// Behaviour: a ferry route through cells past 255 in a 512-wide city keeps its start cell and
/// moves. Why: the start was written as two bytes, so (300, 310) came back as (44, 54).
#[test]
fn wide_city_route_keeps_cells_past_255() {
    let mut m = WaterNodeHashMap::new();
    let mut prev = None;
    for x in 300..=350u32 {
        let id = m.get_node(x << 9 | 310);
        m.node_mut(id).parent = prev;
        prev = Some(id);
    }
    let (mut path, mut count) = (Vec::new(), 0);
    make_finished_path_shifted(&m, prev, &mut path, &mut count, false, 9);
    assert_eq!(count, 51);
    assert_eq!(route_start_cell(&path), Some(((300, 310), 5)));
    assert_eq!(&path[5..7], &[64, 50]);

    // Round-trip through the real CompressedRouteReader used by watercraft/traffic in production.
    let mut reader = av_automata::compressed_route_reader::CompressedRouteReader::default();
    reader.set_data(&path);
    let mut cell = av_automata::compressed_route_reader::UncompressedData::default();
    let mut seen = Vec::new();
    while reader.get_next(&mut cell) {
        seen.push((cell.x, cell.z));
    }
    let expected: Vec<(i16, i16)> = (300..=350).map(|x| (x, 310)).collect();
    assert_eq!(seen, expected);
}

/// Behaviour: a vanilla (shift 8) route keeps the three-byte header. Why: saves stay byte-identical.
#[test]
fn vanilla_route_header_is_unchanged() {
    let (path, _) = path_of(&[(12, 200)], false);
    assert_eq!(route_start_cell(&path), Some(((12, 200), 3)));
}
