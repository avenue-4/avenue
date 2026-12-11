//! A* search over the city cells on a depth map (one byte per cell, 0 = not navigable), kept by the surface-water system. The traffic simulator owns one and asks it for boat paths.
//! Nodes live in blocks of 4096 (`0x30000 / 0x30`). Links between them (parent, queue, hash chain) are indices rather than pointers, which is the only difference in memory layout.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::rc::{Rc, Weak};

use ::av_lib::cell_key::CellKey;
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::cast::*;
use framework::math::Rect;
use framework::message2::{Message2 as Msg2, MessageRef, MessageServer2Interface, TargetRef};

/// The six notifications that `init` adds and `shutdown` removes, in this order.
pub const MSG_FULL_UPDATE: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_RECT_CHANGED_A: u32 = <msg::TerrainEditA as MessageId>::ID;
pub const MSG_RECT_CHANGED_B: u32 = <msg::RectChangedB as MessageId>::ID;
pub const MSG_UPDATE_IF_DIRTY: u32 = <msg::SeaportRebuildWaterMap as MessageId>::ID;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const NOTIFICATIONS: Subscriptions = subscriptions![
    msg::CityPostInit,
    msg::TerrainEditA,
    msg::RectChangedB,
    msg::SeaportRebuildWaterMap,
    msg::OccupantInserted,
    msg::OccupantRemoved
];
/// `GetData3` value of the occupant messages that count.
pub const OCCUPANT_MESSAGE_DATA3: u64 = 0xc772_bf98;
/// Instance ID set on the depth map.
pub const DEPTH_MAP_INSTANCE_ID: u32 = 0xcbdf_6bf8;
/// The four neighbour offsets (x, z), in this order.
pub const K_DX: [i32; 4] = [-1, 0, 1, 0];
pub const K_DZ: [i32; 4] = [0, -1, 0, 1];
/// Nodes per block; each node is 0x30 bytes.
pub const NODES_PER_BLOCK: usize = 0x30000 / 0x30;
/// Number of buckets in the hash map (one 8-byte slot each).
pub const HASH_BUCKETS: usize = 3079;
/// Multiplier used by the hash.
pub const HASH_MULTIPLIER: u64 = 0x9e37_79b1;

/// Index of a node: block * `NODES_PER_BLOCK` + slot (the original's `WaterNode`*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(pub u32);

/// A search node, 0x30 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterNode {
    /// The cell key: `x << 8 | z`, or `x << 9 | z` in a city wider than 256 cells.
    pub key: u32,
    pub parent: Option<NodeId>,
    /// Cost so far.
    pub g: f32,
    /// g + distance to the goal (the queue's order).
    pub f: f32,
    pub open: u8,
    pub closed: u8,
    /// Next in the priority queue, while it is a list (see `QueueStorage::List`).
    pub next: Option<NodeId>,
    /// Next in the hash bucket.
    pub next_hash: Option<NodeId>,
}

fn new_block() -> Box<[WaterNode]> {
    vec![WaterNode::default(); NODES_PER_BLOCK].into_boxed_slice()
}

/// Upper bound on keys stored in the direct generation-stamped lookup table (`2048 * 1024`).
/// Covers every vanilla and giant city cell key in O(1) without hash chains; larger keys use `overflow`.
const DIRECT_KEY_LIMIT: usize = 1 << 21;

/// Hash map of search nodes, stored in the finder (0x6068 bytes).
pub struct WaterNodeHashMap {
    /// Kept for struct layout documentation; lookups use the O(1) generation-stamped table below.
    pub buckets: Vec<Option<NodeId>>,
    /// Direct generation-stamped `(generation, node_id)` lookup for dense cell keys `< DIRECT_KEY_LIMIT`.
    direct: Vec<(u32, u32)>,
    /// Fallback O(1) map for arbitrary test keys `>= DIRECT_KEY_LIMIT`.
    overflow: HashMap<u32, NodeId>,
    /// Monotonic search generation; incremented in O(1) by [`Self::clear`] instead of zeroing all blocks/buckets.
    generation: u32,
    /// A list of the node blocks.
    pub blocks: Vec<Box<[WaterNode]>>,
    /// Next free node of the current block. The block's end is `NODES_PER_BLOCK`.
    pub cursor: usize,
    /// The current block.
    pub block_index: i32,
}

impl Default for WaterNodeHashMap {
    fn default() -> Self {
        Self::new()
    }
}

impl WaterNodeHashMap {
    /// `new`: starts with one zeroed block, cursor at its start, current block 0, buckets zeroed.
    pub fn new() -> Self {
        Self {
            buckets: Vec::new(),
            direct: Vec::new(),
            overflow: HashMap::new(),
            generation: 1,
            blocks: vec![new_block()],
            cursor: 0,
            block_index: 0,
        }
    }

    pub fn node(&self, id: NodeId) -> &WaterNode {
        let i = id.0 as usize;
        &self.blocks[i / NODES_PER_BLOCK][i % NODES_PER_BLOCK]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut WaterNode {
        let i = id.0 as usize;
        &mut self.blocks[i / NODES_PER_BLOCK][i % NODES_PER_BLOCK]
    }

    /// `clear`: resets the cursor to the start of block 0 and advances the lookup generation in O(1), keeping the
    /// allocated blocks and lookup table for the next search. Each newly handed-out node is zeroed on allocation.
    pub fn clear(&mut self) {
        self.cursor = 0;
        self.block_index = 0;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.direct.fill((0, 0));
            self.generation = 1;
        }
        if !self.overflow.is_empty() {
            self.overflow.clear();
        }
    }

    /// `destroy`: frees each block, then the block vector's buffer.
    pub fn destroy(&mut self) {
        self.blocks = Vec::new();
        self.direct = Vec::new();
        self.overflow = HashMap::new();
    }

    /// `get_node`: returns the node for `key` in O(1). If it is missing, the next free node is taken (a new zeroed
    /// block is added when the last one is used up) with all fields zeroed except `key`. Never fails, so callers
    /// need no null check.
    pub fn get_node(&mut self, key: u32) -> NodeId {
        #[cfg(test)]
        tests_guardrail::probed();
        let k = key as usize;
        if k < DIRECT_KEY_LIMIT {
            if let Some(&(stamp, raw)) = self.direct.get(k)
                && stamp == self.generation
            {
                return NodeId(raw);
            }
        } else if let Some(&id) = self.overflow.get(&key) {
            return id;
        }
        if self.cursor == NODES_PER_BLOCK {
            self.block_index = self.block_index.wrapping_add(1);
            let idx = (self.block_index as isize).cast_unsigned();
            if self.blocks.len() == idx {
                self.blocks.push(new_block());
            }
            self.cursor = 0;
        }
        let id =
            NodeId((self.block_index.cast_unsigned()) * NODES_PER_BLOCK.trunc::<u32>() + self.cursor.trunc::<u32>());
        self.cursor += 1;
        if k < DIRECT_KEY_LIMIT {
            if k >= self.direct.len() {
                let new_len = (k + 1).next_power_of_two().min(DIRECT_KEY_LIMIT);
                self.direct.resize(new_len, (0, 0));
            }
            self.direct[k] = (self.generation, id.0);
        } else {
            self.overflow.insert(key, id);
        }
        let n = self.node_mut(id);
        *n = WaterNode { key, ..WaterNode::default() };
        id
    }
}

/// One queued estimate in the heap: ordered by `f`, then by arrival.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), derive(PartialOrd, Ord))]
struct QueueEntry {
    /// `f` as an integer with the same order as `>` (see [`order_key`]).
    key: u32,
    /// Arrival number; unique, so equal estimates leave in arrival order.
    seq: u64,
    /// The node index ([`NodeId`]).
    id: u32,
}

/// The derived field order (estimate, arrival, node), with each comparison counted for the complexity
/// guardrail.
#[cfg(test)]
impl Ord for QueueEntry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        tests_guardrail::compared();
        (self.key, self.seq, self.id).cmp(&(other.key, other.seq, other.id))
    }
}

#[cfg(test)]
impl PartialOrd for QueueEntry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Maps a number to an integer that orders the same way `>` does, so `-0.0` and `0.0` tie and the
/// infinities sit at the ends. Not defined for NaN, which never reaches the heap.
fn order_key(f: f32) -> u32 {
    let f = if f == 0.0 { 0.0 } else { f };
    let bits = f.to_bits();
    if bits >> 31 == 1 { !bits } else { bits | 0x8000_0000 }
}

/// Where the queue keeps its nodes.
#[derive(Clone, Debug, Default)]
enum QueueStorage {
    /// A binary min-heap, used while every estimate is a number.
    #[default]
    Heap,
    /// The list through `WaterNode::next` starting at this head, sorted by `f` and walked from the
    /// head on every insert. Used from the first NaN estimate until `clear`: a NaN compares false
    /// with everything, so where it ends up depends on the node just ahead of it, which no fixed
    /// order can reproduce.
    List(Option<NodeId>),
}

/// The open set of the search: pops the node with the smallest `f`. Equal estimates leave in the
/// order they were queued, and a node passed to `update_node` goes behind every node already queued
/// with its new `f`. That is the order of a list sorted by `f` where each insert goes before the
/// first node with a greater `f`, kept in O(log n) per operation by a binary heap of
/// (`f`, arrival) entries.
#[derive(Clone, Debug, Default)]
pub struct WaterNodePriorityQueue {
    /// Queued entries, smallest first. `update_node` leaves the node's old entry behind as stale.
    heap: BinaryHeap<Reverse<QueueEntry>>,
    /// Arrival number of each node's current entry, indexed by node; 0 when the node is not queued.
    live: Vec<u64>,
    /// Last arrival number handed out.
    seq: u64,
    /// Number of queued nodes (stale entries excluded).
    len: usize,
    storage: QueueStorage,
}

impl WaterNodePriorityQueue {
    /// Queues a node with its current `f`: after every queued node with a smaller or equal `f`, before the first with a greater one.
    pub fn push(&mut self, map: &mut WaterNodeHashMap, n: NodeId) {
        let f = map.node(n).f;
        self.leave_heap_for_nan(map, f);
        match &mut self.storage {
            QueueStorage::Heap => self.heap_insert(n, f),
            QueueStorage::List(head) => list_push(head, map, n),
        }
    }

    /// Requeues a node whose `f` changed: it is taken out (when queued) and pushed again, so it goes behind the nodes already queued with the same `f`.
    /// Panics on an empty queue, as the search only updates nodes it has queued.
    pub fn update_node(&mut self, map: &mut WaterNodeHashMap, n: NodeId) {
        let f = map.node(n).f;
        self.leave_heap_for_nan(map, f);
        match &mut self.storage {
            QueueStorage::Heap => {
                assert!(self.len > 0, "UpdateNode: empty queue");
                self.heap_insert(n, f);
            }
            QueueStorage::List(head) => list_update(head, map, n),
        }
    }

    /// Takes the node with the smallest `f` (the earliest queued among equals), or `None` when empty.
    pub fn pop(&mut self, map: &WaterNodeHashMap) -> Option<NodeId> {
        match &mut self.storage {
            QueueStorage::Heap => self.heap_take(),
            QueueStorage::List(head) => {
                let n = (*head)?;
                *head = map.node(n).next;
                Some(n)
            }
        }
    }

    /// Empties the queue, keeping its memory for the next search.
    pub fn clear(&mut self) {
        self.heap.clear();
        self.live.clear();
        self.seq = 0;
        self.len = 0;
        self.storage = QueueStorage::Heap;
    }

    /// Adds an entry for `n` with a fresh arrival number; any older entry of `n` becomes stale.
    fn heap_insert(&mut self, n: NodeId, f: f32) {
        let slot = n.0 as usize;
        if self.live.len() <= slot {
            self.live.resize(slot + 1, 0);
        }
        if self.live[slot] == 0 {
            self.len += 1;
        }
        self.seq += 1;
        self.live[slot] = self.seq;
        self.heap.push(Reverse(QueueEntry { key: order_key(f), seq: self.seq, id: n.0 }));
    }

    /// Pops the smallest current entry, dropping stale ones on the way.
    fn heap_take(&mut self) -> Option<NodeId> {
        while let Some(Reverse(e)) = self.heap.pop() {
            let slot = e.id as usize;
            if self.live[slot] == e.seq {
                self.live[slot] = 0;
                self.len -= 1;
                return Some(NodeId(e.id));
            }
        }
        None
    }

    /// When a NaN estimate arrives while the queue is a heap, rebuilds it as the sorted list (the heap's pop order is exactly that list) so the NaN is placed as the list walk places it.
    fn leave_heap_for_nan(&mut self, map: &mut WaterNodeHashMap, f: f32) {
        if !f.is_nan() || !matches!(self.storage, QueueStorage::Heap) {
            return;
        }
        let mut head = None;
        let mut tail: Option<NodeId> = None;
        while let Some(n) = self.heap_take() {
            map.node_mut(n).next = None;
            match tail {
                Some(t) => map.node_mut(t).next = Some(n),
                None => head = Some(n),
            }
            tail = Some(n);
        }
        self.storage = QueueStorage::List(head);
    }
}

/// List insert: goes before the first node whose `f` is greater; otherwise appends at the end. Equal `f` goes after the nodes already there.
fn list_push(head: &mut Option<NodeId>, map: &mut WaterNodeHashMap, n: NodeId) {
    let Some(mut prev) = *head else {
        *head = Some(n);
        map.node_mut(n).next = None;
        return;
    };
    let f = map.node(n).f;
    if map.node(prev).f > f {
        map.node_mut(n).next = Some(prev);
        *head = Some(n);
        return;
    }
    let mut cur = map.node(prev).next;
    while let Some(c) = cur {
        #[cfg(test)]
        tests_guardrail::list_step();
        if map.node(c).f > f {
            map.node_mut(n).next = Some(c);
            map.node_mut(prev).next = Some(n);
            return;
        }
        prev = c;
        cur = map.node(c).next;
    }
    map.node_mut(prev).next = Some(n);
    map.node_mut(n).next = None;
}

/// List update: unlinks the node (from the head, or from the link of the node before it) and inserts it again.
fn list_update(head: &mut Option<NodeId>, map: &mut WaterNodeHashMap, n: NodeId) {
    if *head == Some(n) {
        *head = map.node(n).next;
    } else {
        let mut prev = head.expect("UpdateNode: empty queue");
        let mut next_node;
        loop {
            #[cfg(test)]
            tests_guardrail::list_step();
            next_node = map.node(prev).next;
            if next_node == Some(n) || next_node.is_none() {
                break;
            }
            prev = next_node.unwrap();
        }
        if next_node.is_some() {
            let nn = map.node(n).next;
            map.node_mut(prev).next = nn;
        }
    }
    list_push(head, map, n);
}

/// `make_finished_path`: the receiver is unused. Clears the path and sets `count` to 0.
/// Given a node, `count` is the number of nodes up the parent chain. The path then holds the bytes `0, x, z` of the first node (the start, or the goal when `reverse`), followed by the moves packed 2 bits each from the low bits (0 = -x, 1 = -z, 2 = +x, 3 = +z).
/// Moves are written in chunks of `64, n, ceil(n/4) bytes`, at most 255 moves per chunk. A step that is not to a 4-neighbour ends the loop without writing the pending chunk.
pub fn make_finished_path(
    map: &WaterNodeHashMap,
    node: Option<NodeId>,
    path: &mut Vec<u8>,
    count: &mut i32,
    reverse: bool,
) {
    make_finished_path_shifted(map, node, path, count, reverse, 8);
}

/// Reads the first cell of a path built by [`make_finished_path_shifted`]: the narrow `0, x, z` header or the wide `0x3f, x_lo, x_hi, z_lo, z_hi` one (also accepts legacy `1, ...`). Returns the cell and the header length.
pub fn route_start_cell(path: &[u8]) -> Option<((u16, u16), usize)> {
    match path {
        [0, x, z, ..] => Some(((u16::from(*x), u16::from(*z)), 3)),
        [0x3f | 1, xl, xh, zl, zh, ..] => Some(((u16::from_le_bytes([*xl, *xh]), u16::from_le_bytes([*zl, *zh])), 5)),
        _ => None,
    }
}

/// [`make_finished_path`] for node keys packed with `shift` bits per axis: 8 up to 256 cells, 9+ above (see `CellKey::shift_for`).
/// With `shift == 8` the first cell is written as `0, x, z`, byte-identical to a vanilla city. With a wider shift it is written as `0x3f, x_lo, x_hi, z_lo, z_hi` so cells past 255 survive in both [`route_start_cell`] and `CompressedRouteReader`.
pub fn make_finished_path_shifted(
    map: &WaterNodeHashMap,
    node: Option<NodeId>,
    path: &mut Vec<u8>,
    count: &mut i32,
    reverse: bool,
    shift: u32,
) {
    let axis = (1i32 << shift) - 1;
    path.clear();
    *count = 0;
    let Some(node) = node else { return };
    let mut n = 0i32;
    let mut p = Some(node);
    while let Some(id) = p {
        n += 1;
        p = map.node(id).parent;
    }
    *count = n;
    let len = (n as isize).cast_unsigned();
    let mut nodes = vec![node; len];
    let mut p = Some(node);
    let mut i = 0usize;
    while let Some(id) = p {
        if reverse {
            nodes[i] = id;
        } else {
            nodes[len - 1 - i] = id;
        }
        i += 1;
        p = map.node(id).parent;
    }
    let first = map.node(nodes[0]).key.cast_signed();
    if shift <= 8 {
        path.push(0);
        path.push((first >> shift).trunc::<u8>());
        path.push(first.trunc::<u8>());
    } else {
        path.push(av_automata::compressed_route_reader::WIDE_START_HEADER);
        path.extend_from_slice(&(first >> shift).trunc::<u16>().to_le_bytes());
        path.extend_from_slice(&(first & axis).trunc::<u16>().to_le_bytes());
    }
    if nodes.len() < 2 {
        return;
    }
    let flush = |path: &mut Vec<u8>, chunk: &[u8; 256], k: u8| {
        path.push(64);
        path.push(k);
        let bytes = (k >> 2) as usize + 1 - usize::from(k.trailing_zeros() >= 2);
        path.extend_from_slice(&chunk[..bytes]);
    };
    let mut chunk = [0u8; 256];
    let mut k: u8 = 0;
    let mut prev_x = first >> shift;
    let mut prev_z = first & axis;
    for &id in &nodes[1..] {
        let key = map.node(id).key.cast_signed();
        let x = key >> shift;
        let dz = (key & axis) - prev_z;
        let dx = x - prev_x;
        let dir = if dx == 0 {
            let mut d = if dz == 1 { 3 } else { -1 };
            if dz == -1 {
                d = 1;
            }
            d
        } else {
            if dz != 0 {
                return;
            }
            let mut d = if dx == 1 { 2 } else { -1 };
            if dx == -1 {
                d = 0;
            }
            d
        };
        if dir == -1 {
            return;
        }
        if k == 255 {
            flush(path, &chunk, k);
            k = 0;
        }
        let shift = (u32::from(k) << 1) & 6;
        if shift == 0 {
            chunk[(k >> 2) as usize] = dir.trunc::<u8>();
        } else {
            chunk[(k >> 2) as usize] |= (dir << shift).trunc::<u8>();
        }
        k += 1;
        prev_x = x;
        prev_z = key & axis;
    }
    flush(path, &chunk, k);
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The occupant of the occupant messages.
fn msg_occupant(msg: &dyn Msg2) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(msg)
}

/// Bounding union of two integer rects: the smallest rect covering both.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    let u = Rect::new(a.x1, a.y1, a.x2, a.y2).union_rect(&Rect::new(b.x1, b.y1, b.x2, b.y2));
    GridRect { x1: u.left, y1: u.top, x2: u.right, y2: u.bottom }
}

/// The water pathfinder object (0x60a0 bytes), exposing the message-target and unknown interfaces.
pub struct WaterPathFinder {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// Init done.
    pub initialized: Cell<bool>,
    pub ref_count: framework::refcount::RefCount,
    pub map: RefCell<WaterNodeHashMap>,
    pub queue: RefCell<WaterNodePriorityQueue>,
    /// The depth map, a sim grid of u8 values.
    pub depth_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// Cells to refresh.
    pub dirty_rect: Cell<GridRect<i32>>,
    /// `dirty_rect` is pending.
    pub dirty: Cell<bool>,
}

impl WaterPathFinder {
    /// Starts with the flag and count at 0, a fresh hash map, dirty at 0, and no queue or depth map (both null). The rect is left unwritten.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            map: RefCell::new(WaterNodeHashMap::new()),
            queue: RefCell::new(WaterNodePriorityQueue::default()),
            depth_map: RefCell::new(None),
            dirty_rect: Cell::new(GridRect::default()),
            dirty: Cell::new(false),
        })
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// `drop_d2`: releases the depth map (the field is not cleared, since the object is going away), then destroys the hash map.
    pub fn drop_d2(&self) {
        let g = self.depth_map.borrow_mut().take();
        if let Some(g) = g {
            framework::refcount::release(&*g); // Releases the depth map.
        }
        self.map.borrow_mut().destroy();
    }

    /// `final_release`: runs the destructor work only. The memory belongs to the owning `Rc`.
    pub fn final_release(&self) {
        self.drop_d2();
    }

    /// `init`: returns false if already initialized. Otherwise creates a new depth grid (reference count 1) that replaces the old one, which is released.
    /// Initializes the new grid, sets its tract size to 1 and its instance ID to 0xcbdf6bf8, and registers the six notifications. Sets the initialized flag and returns true.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return false;
        }
        let g: Rc<dyn SimGridInterface<u8>> = SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the depth map.
        let old = self.depth_map.borrow_mut().replace(g.clone());
        if let Some(old) = old {
            framework::refcount::release(&*old); // Releases the old depth map.
        }
        g.init();
        g.set_tract_size(1);
        g.set_instance_id(DEPTH_MAP_INSTANCE_ID);
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = self.as_target().expect("cSC4WaterPathFinder outside an Rc");
        NOTIFICATIONS.add(&*ms2, &t);
        self.initialized.set(true);
        true
    }

    /// `shutdown`: returns false if not initialized. Otherwise clears the queue, clears the hash map, removes the six notifications, then nulls the depth map and releases it.
    /// Clears the initialized flag and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return false;
        }
        self.queue.borrow_mut().clear();
        self.map.borrow_mut().clear();
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = self.as_target().expect("cSC4WaterPathFinder outside an Rc");
        NOTIFICATIONS.remove(&*ms2, &t);
        let g = self.depth_map.borrow_mut().take();
        if let Some(g) = g {
            framework::refcount::release(&*g); // Releases the depth map.
        }
        self.initialized.set(false);
        true
    }

    /// `update_depth_map`: refreshes the depth grid over the dirty area. Queries the city's cell count (result unused).
    /// For z from y1 to max(y1, y2) and x from x1 to max(x1, x2): a navigable cell (per the navigability check with the given arguments) with depth d > 0 stores `q = min(40, d) / 0.2`, rounded up (ceil, except for tiny values). Any other cell stores 0.
    /// Clears `dirty`. The return value is not used.
    pub fn update_depth_map(&self) {
        let sw = ctx().surface_water();
        let grid = self.depth_map.borrow().clone().expect("depth map (+0x6080)");
        let rows = grid.get_grid_data();
        let city = ctx().city();
        let _ = city.cell_count_x();
        let r = self.dirty_rect.get();
        let x_max = if r.x1 >= r.x2 { r.x1 } else { r.x2 };
        let z_max = if r.y2 < r.y1 { r.y1 } else { r.y2 };
        let mut x = r.x1;
        let mut z = r.y1;
        loop {
            let mut v: i32 = 0;
            if sw.is_navigable(x, z, 0, None) {
                let depth = sw.get_water_depth_for_cell(x, z);
                if depth > 0.0f32 {
                    // Clamps the depth to at most 40.
                    let c = if 40.0f32 < depth { 40.0f32 } else { depth };
                    let q = c / 0.2f32;
                    let t = (q + 0.5f32) + 12582912.0f32;
                    let bits = t.to_bits().cast_signed();
                    let cand = bits.wrapping_sub(0x4b40_0001);
                    // ucomiss; cmovne/cmovp: the candidate only when q equals it exactly.
                    v = if q == cand.to_f32_lossy() { cand } else { bits };
                }
            }
            {
                rows[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()].set(v.trunc::<u8>());
            }
            x = x.wrapping_add(1);
            if x > x_max {
                z = z.wrapping_add(1);
                if z > z_max {
                    break;
                }
                x = r.x1;
            }
        }
        self.dirty.set(false);
    }

    /// `do_message_impl`: always returns true.
    /// - `0x99ef1142` / `0x99ef1143`: the message's `GetData3` must be `0xc772bf98`. The occupant's bounding city cells give the rect, kept only when the terrain reports water at (x1, y1).
    /// - `0x278e6003` / `0x678e6e3a`: uses the city's cell counts, then GetData1/GetData2: x1 = hi16(d1) - 1, y1 = hi16(d2) - 1, x2 = lo16(d1), y2 = lo16(d2). A high half of 0 gives 0; a low half >= the count gives count - 1.
    /// - `0x6a3b0afd`: updates the depth map when dirty.
    /// - `0x26d31ec1`: the whole city (0, 0, countX - 1, countZ - 1), marks dirty, updates the depth map.
    ///   A kept rect becomes `dirty_rect` (setting dirty) or is united with it.
    pub fn do_message_impl(&self, msg: &dyn Msg2) -> bool {
        let mut rect = GridRect::<i32>::default();
        match_msg!(msg {
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                if msg.get_data(3) != OCCUPANT_MESSAGE_DATA3 {
                    return true;
                }
                let occ = msg_occupant(msg).expect("GetVoid1: the occupant");
                occ.get_bounding_city_cells(&mut rect);
                let terrain = ctx().terrain();
                if !terrain.cell_has_water(rect.x1.cast_unsigned(), rect.y1.cast_unsigned()) {
                    return true;
                }
            }
            msg::TerrainEditA(_) | msg::RectChangedB(_) => {
                let city = ctx().city();
                let cx = city.cell_count_x();
                let cz = city.cell_count_z();
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                let (hx, hz) = (d1 >> 16, d2 >> 16);
                rect.x1 = (hx.cast_signed()).wrapping_sub(1);
                rect.y1 = (hz.cast_signed()).wrapping_sub(1);
                rect.x2 = (d1 & 0xffff).cast_signed();
                rect.y2 = (d2 & 0xffff).cast_signed();
                if hx == 0 {
                    rect.x1 = 0;
                }
                if rect.x2 >= cx {
                    rect.x2 = cx.wrapping_sub(1);
                }
                if hz == 0 {
                    rect.y1 = 0;
                }
                if rect.y2 >= cz {
                    rect.y2 = cz.wrapping_sub(1);
                }
            }
            msg::SeaportRebuildWaterMap(_) => {
                if self.dirty.get() {
                    self.update_depth_map();
                }
                return true;
            }
            msg::CityPostInit(_) => {
                let city = ctx().city();
                let x2 = city.cell_count_x().wrapping_sub(1);
                let y2 = city.cell_count_z().wrapping_sub(1);
                self.dirty_rect.set(GridRect { x1: 0, y1: 0, x2, y2 });
                self.dirty.set(true);
                self.update_depth_map();
                return true;
            }
            _ => return true,
        });
        if !self.dirty.get() {
            self.dirty_rect.set(rect);
            self.dirty.set(true);
            return true;
        }
        let cur = self.dirty_rect.get();
        self.dirty_rect.set(union_rect(&cur, &rect));
        true
    }

    /// `find_path`: applies any pending depth update first. Both ends must be in the same body of water, and that body value must not be 0.
    /// A* search from (x1, z1): the start gets g 0 and f = the straight-line distance sqrt(dx²+dz²). It is queued without the open flag.
    /// Each popped node: if it is the goal, builds the forward path into `fwd` and the reversed path into `rev` (both setting `count`), then returns true.
    /// Otherwise, each of its 4 neighbours (kDX/kDZ) inside the city is considered if its depth is non-zero or it is the goal, and it is not the parent. Cost = `((depth * -0.2 + 40) * 0.1) + (g + 1)`. It is skipped if it is open, or closed with g <= cost.
    /// Otherwise its closed flag is cleared, and it gets g, f = straight-line distance + cost, and the parent. It is updated in the queue if open, or else pushed and marked open.
    /// The popped node is then marked closed. If the queue is empty, returns false.
    #[allow(clippy::too_many_arguments)]
    pub fn find_path(
        &self,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        count: &mut i32,
        fwd: Option<&mut Vec<u8>>,
        rev: Option<&mut Vec<u8>>,
    ) -> bool {
        if self.dirty.get() {
            self.update_depth_map();
        }
        let sw = ctx().surface_water();
        let id1 = sw.get_body_of_water_map().expect("GetBodyOfWaterMap").get_cell_value(x1, z1);
        let id2 = sw.get_body_of_water_map().expect("GetBodyOfWaterMap").get_cell_value(x2, z2);
        if id1 == 0 || id1 != id2 {
            return false;
        }
        let city = ctx().city();
        let size_x = city.cell_count_x();
        let size_z = city.cell_count_z();
        let shift = CellKey::shift_for(size_x.max(size_z).max(0).cast_unsigned());
        let axis = (1i32 << shift) - 1;
        let grid_rc = self.depth_map.borrow().clone().expect("depth map (+0x6080)");
        let grid = grid_rc.get_grid_data();
        let mut map = self.map.borrow_mut();
        let mut queue = self.queue.borrow_mut();
        queue.clear();
        map.clear();
        let start = map.get_node(CellKey::pack(x1.cast_unsigned(), z1.cast_unsigned(), 1 << shift));
        let dx = x1.wrapping_sub(x2);
        let dz = z1.wrapping_sub(z2);
        let d2 = dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz));
        {
            let n = map.node_mut(start);
            n.g = 0.0;
            n.f = (d2.to_f32_lossy()).sqrt();
            n.parent = None;
        }
        queue.push(&mut map, start);
        loop {
            let Some(cur) = queue.pop(&map) else { return false };
            let key = map.node(cur).key.cast_signed();
            let z = key & axis;
            let x = key >> shift;
            if x == x2 && z == z2 {
                if let Some(v) = fwd {
                    make_finished_path_shifted(&map, Some(cur), v, count, false, shift);
                }
                if let Some(v) = rev {
                    make_finished_path_shifted(&map, Some(cur), v, count, true, shift);
                }
                return true;
            }
            for d in 0..4 {
                let nx = x + K_DX[d];
                if nx < 0 || nx >= size_x {
                    continue;
                }
                let nz = z + K_DZ[d];
                if nz < 0 || nz >= size_z {
                    continue;
                }
                let cell = grid[nx.wrap::<usize>()][nz.wrap::<usize>()].get();
                if cell == 0 && !(nx == x2 && nz == z2) {
                    continue;
                }
                let nkey = CellKey::pack(nx.cast_unsigned(), nz.cast_unsigned(), 1 << shift);
                if let Some(p) = map.node(cur).parent
                    && map.node(p).key == nkey
                {
                    continue;
                }
                let g1 = map.node(cur).g + 1.0f32;
                let cost = (i32::from(cell).to_f32_lossy() * -0.2f32 + 40.0f32) * 0.1f32 + g1;
                let nb = map.get_node(nkey);
                let (open, closed, ng) = {
                    let n = map.node(nb);
                    (n.open, n.closed, n.g)
                };
                if open != 0 && cost >= ng {
                    continue;
                }
                if closed != 0 && cost >= ng {
                    continue;
                }
                let ddx = nx.wrapping_sub(x2);
                let ddz = nz.wrapping_sub(z2);
                let dd = ddx.wrapping_mul(ddx).wrapping_add(ddz.wrapping_mul(ddz));
                {
                    let n = map.node_mut(nb);
                    n.closed = 0;
                    n.g = cost;
                    n.f = (dd.to_f32_lossy()).sqrt() + cost;
                    n.parent = Some(cur);
                }
                if open != 0 {
                    queue.update_node(&mut map, nb);
                } else {
                    queue.push(&mut map, nb);
                    map.node_mut(nb).open = 1;
                }
            }
            let n = map.node_mut(cur);
            n.open = 0;
            n.closed = 1;
        }
    }
}

impl Object for WaterPathFinder {
    // `query_interface`: only interface ID 1 is supported. Any other ID returns false without touching the output.
    // `add_ref` increments the reference count.
    // `release`: if the count is at least 2 it is decremented and returned. Otherwise `final_release` runs and 0 is returned without storing the count.
    framework::interfaces! { WaterPathFinder [ref_count => WaterPathFinder::final_release] {
        dyn Object,
    } }
}

impl framework::message2::MessageTarget2Interface for WaterPathFinder {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

#[cfg(test)]
mod tests_guardrail;
#[cfg(test)]
mod tests_search;
#[cfg(test)]
mod tests_world;
