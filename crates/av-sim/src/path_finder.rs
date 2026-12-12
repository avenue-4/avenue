//! The path finder: port of the original game module (sheet R11-O0-28a).
//!
//! R-O0-02: the class shell (constructor, COM, Init/Shutdown, getters and setters), the node pool
//! (`TripNodeHashMap`), the open queue (`TripNodePriorityQueue`) and the A* helpers (`AddTripNode`,
//! `SetupDistanceTables`, `RecalculateNodeScores`, `FindNearestStandardDest`, `WasTripReversible`...).
//! R-O1-02: `CheckDestinationCapacity`, `AtGoal`, `CreateStartNodes`, `DoSuccessfulTrip` and `ApplyTraffic`;
//! The redo of R-O1-02 adds `FindPath` and `GetCompressedRoute`.
//!
//! The original keeps raw node pointers in the hash chains, the queue and the parent links; the port
//! keeps [`NodeId`] indices into one flat pool where block `k` is nodes `k*4096..(k+1)*4096`, in
//! the same allocation order, so node identity and the pool walk of `RecalculateNodeScores` are the
//! same. Keys are found through an open-addressed index rather than hash chains, and the scores and
//! queue slots sit in arrays beside the pool (see [`TripNodeHashMap`]). Unlike the original game,
//! the fields the constructor leaves uninitialized (rects, cell counts, the per-type counters...)
//! start at 0 here instead of heap garbage.

#![allow(clippy::too_many_arguments)]

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use crate::traffic_simulator::{CellPathRecord, TrafficEdgeDensity, TrafficSimulator, TransitSwitch};
use ::av_lib::cell_key::CellKey;
use ::av_lib::geometry_utilities::GeometryUtilities;
use av_iface::*;
use framework::cast::*;

/// Index of a [`TripNode`] in the pool of [`TripNodeHashMap`] (the original's `TripNode*`).
pub type NodeId = u32;

/// Nodes per pool block: the original's blocks of 0x30000 bytes hold 0x30000 / 0x30 nodes. The
/// blocks keep that node count, so a node's index is its place in the original's pool.
pub const TRIP_NODES_PER_BLOCK: usize = 0x30000 / 0x30;
/// Bucket count of the original's chained node table. Lookups go through the key index; only that
/// table's walk order is still needed ([`TripNodeHashMap::hash_order`]).
pub const TRIP_NODE_BUCKETS: usize = 0xc07;
/// X step for each of a trip location's four edges.
pub const K_DX: [i32; 4] = [-1, 0, 1, 0];
/// Z step for each of a trip location's four edges.
pub const K_DZ: [i32; 4] = [0, -1, 0, 1];

/// Trip search node. Its score and its slot in the open queue are kept apart, in
/// [`TripNodeHashMap::scores`] and [`TripNodeHashMap::heap_slots`], so that the queue's sifting
/// reads small dense arrays instead of whole nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TripNode {
    /// The trip location key (`ParseTripLocation` format).
    pub key: u32,
    /// The node this one was reached from.
    pub parent: Option<NodeId>,
    /// Path cost so far.
    pub cost: f32,
    /// In the open queue.
    pub queued: u8,
    /// Closed (`FindPath` sets it; `AddTripNode` clears it when it reopens the node).
    pub closed: u8,
    /// The edge byte `AddTripNode` stores (key bits 24..).
    pub edge: u8,
    /// Key >> 16; `GetLastTravelType` returns it.
    pub travel_type: u8,
    /// The cell column.
    pub x: i16,
    /// The cell row.
    pub z: i16,
}

/// Splits a packed trip location key: type = key >> 16, x = byte 1, z = byte 0. With bit 31 set, the cell moves by `K_DX`/`K_DZ` at index `(key >> 24) & 3`, using 16-bit adds.
pub fn parse_trip_location(key: u32, p2: &mut u8, p3: &mut i16, p4: &mut i16) {
    parse_trip_location_shifted(key, 8, p2, p3, p4);
}

/// The widest cell shift the trip, path and edge density keys hold: 10 bits per axis (1024 cells a side) leave
/// the travel type in bits 20 to 23 and the edge and direction bits at 24 and up. A wider shift would push the
/// travel type into those bits, so the game refuses wider cities
/// ([`framework::city_limits::ENGINE_MAX_CITY_CELLS`]).
pub const MAX_KEY_SHIFT: u32 = 10;

const _: () = assert!(CellKey::shift_for(framework::city_limits::ENGINE_MAX_CITY_CELLS) <= MAX_KEY_SHIFT);

/// Whether a city whose cells pack with `shift` bits per axis fits the key layout ([`MAX_KEY_SHIFT`]).
#[must_use]
pub const fn key_layout_fits(shift: u32) -> bool {
    shift <= MAX_KEY_SHIFT
}

/// The low `bits` bits set, every bit for 32 or more; never overflows.
#[must_use]
pub const fn low_bits(bits: u32) -> u32 {
    if bits >= u32::BITS { u32::MAX } else { (1 << bits) - 1 }
}

/// The packed key of a trip location in a city whose cells pack with `shift` bits (8 up to 256 cells, 9 above, see
/// [`CellKey::shift_for`]): the cell is `x << shift | z` and the travel type sits above both axes. A coordinate off the map
/// wraps inside its field, exactly as the vanilla key does for the neighbor ring at column or row -1.
pub fn trip_key_shifted(travel_type: u32, x: i32, z: i32, shift: u32) -> u32 {
    let cell = ((x << shift).cast_unsigned() & low_bits(2 * shift)) | (z.cast_unsigned() & low_bits(shift));
    cell | travel_type.checked_shl(2 * shift).unwrap_or(0)
}

/// [`parse_trip_location`] for a key packed with `shift` bits per axis: the travel type is the field above the cell (a byte
/// at shift 8, the four bits below the edge bits at shift 9 and 10; travel types are 0..=8), `x` and `z` are the two axis fields.
pub fn parse_trip_location_shifted(key: u32, shift: u32, p2: &mut u8, p3: &mut i16, p4: &mut i16) {
    let axis = (1u32 << shift) - 1;
    *p2 = if shift == 8 { (key >> 16).trunc::<u8>() } else { ((key >> (2 * shift)) & 0xf).trunc::<u8>() };
    *p3 = ((key >> shift) & axis).trunc::<i16>();
    *p4 = (key & axis).trunc::<i16>();
    if (key.cast_signed()) >= 0 {
        return;
    }
    let e = ((key >> 24) & 3) as usize;
    *p3 = (i32::from((*p3).cast_unsigned()).wrapping_add(K_DX[e]).trunc::<u16>()).cast_signed();
    *p4 = (i32::from((*p4).cast_unsigned()).wrapping_add(K_DZ[e]).trunc::<u16>()).cast_signed();
}

/// Whether (x, z) lies on the cell grid a key of `shift` bits per axis can address (256 x 256, or 512 x 512 in a wider
/// city). Ferry link cells come from the save file, so they are checked before use.
fn cell_in_range(x: i32, z: i32, shift: u32) -> bool {
    (0..1 << shift).contains(&x) && (0..1 << shift).contains(&z)
}

/// Returns the edge index from (a1, a2) to (a3, a4): 0 if a3 < a1, 2 if a3 > a1, otherwise 1 if a4 < a2, else 3.
pub fn edge_to(from_x: i32, from_z: i32, to_x: i32, to_z: i32) -> u8 {
    if to_x < from_x {
        return 0;
    }
    if to_x > from_x {
        return 2;
    }
    if to_z >= from_z {
        return 3;
    }
    1
}

/// One slot of the node pool's key index: a trip location key and its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySlot {
    /// The trip location key.
    pub key: u32,
    /// The key's node, or `NodeId::MAX` when the slot is free.
    pub node: NodeId,
}

/// An empty [`KeySlot`].
pub const FREE_SLOT: KeySlot = KeySlot { key: 0, node: NodeId::MAX };

/// Slots of a new key index: two per node of the first block.
const INDEX_START: usize = 2 * TRIP_NODES_PER_BLOCK;

/// Multiplier of the key index's hash (Fibonacci hashing: the top bits of `key * 2^32 / phi`).
const INDEX_HASH: u32 = 0x9e37_79b9;

/// Trip node pool with its key index. The nodes are handed out in order from blocks that are
/// kept across clears, so a node's index is the same as its place in the original's pool. The
/// original finds a key's node by walking a chained bucket table through the pool; here an
/// open-addressed index of `(key, node)` slots finds it in one or two reads, and
/// [`TripNodeHashMap::hash_order`] still gives that table's walk order where it matters.
#[derive(Clone, Debug)]
pub struct TripNodeHashMap {
    /// The key index: linear probing over a power-of-two table that is kept at most half full.
    pub index: Vec<KeySlot>,
    /// Right shift that turns a key's hash into an index slot: 32 minus log2 of the index size.
    pub shift: u32,
    /// The index slots filled since the last clear, so that a clear frees only those.
    pub taken: Vec<u32>,
    /// The blocks, as a list of nodes, flattened.
    pub nodes: Vec<TripNode>,
    /// Each node's score: its cost plus the weighted distance estimate (the queue's key).
    pub scores: Vec<f32>,
    /// Each node's slot in the queue's heap.
    pub heap_slots: Vec<u32>,
    /// The index of the next free node.
    pub next: usize,
    /// The end of the current block.
    pub end: usize,
    /// The index of the current block.
    pub block: usize,
    /// Bits per cell axis of the keys: 8 up to 256 cells (the vanilla keys), 9 above.
    pub cell_shift: u32,
}

impl Default for TripNodeHashMap {
    fn default() -> Self {
        Self::new()
    }
}

impl TripNodeHashMap {
    /// Starts with one zeroed block, the next free node at its start, block 0, and an empty index.
    pub fn new() -> Self {
        Self {
            index: vec![FREE_SLOT; INDEX_START],
            shift: 32 - INDEX_START.trailing_zeros(),
            taken: Vec::new(),
            nodes: vec![TripNode::default(); TRIP_NODES_PER_BLOCK],
            scores: vec![0.0; TRIP_NODES_PER_BLOCK],
            heap_slots: vec![0; TRIP_NODES_PER_BLOCK],
            next: 0,
            end: TRIP_NODES_PER_BLOCK,
            block: 0,
            cell_shift: 8,
        }
    }

    /// Blocks allocated so far (the size of the nodes vector).
    pub fn block_count(&self) -> usize {
        self.nodes.len() / TRIP_NODES_PER_BLOCK
    }

    /// Bucket of a key in the original's chained table: `key * 2654435761 % 3079`, computed in 64
    /// bits.
    pub fn bucket_of(key: u32) -> usize {
        (u64::from(key).wrapping_mul(2654435761) % TRIP_NODE_BUCKETS as u64).wrap::<usize>()
    }

    /// First index slot to probe for a key.
    fn slot_of(&self, key: u32) -> usize {
        (key.wrapping_mul(INDEX_HASH) >> self.shift) as usize
    }

    /// Resets the map: blocks are kept, the next node is at the start of block 0, and the index is
    /// empty.
    /// Only the nodes handed out since the last clear (`0..next`, handed out in order across blocks) are zeroed; the rest are still zero from that clear or from their block's allocation. Zeroing every block on every later trip would cost 196 KiB per block after one long search, so this avoids that.
    /// Likewise only the index slots taken since the last clear are freed, unless they are many.
    pub fn clear(&mut self) {
        let used = self.next.min(self.nodes.len());
        self.nodes[..used].fill(TripNode::default());
        self.scores[..used].fill(0.0);
        self.heap_slots[..used].fill(0);
        self.next = 0;
        self.end = TRIP_NODES_PER_BLOCK;
        self.block = 0;
        if self.taken.len() * 8 >= self.index.len() {
            self.index.fill(FREE_SLOT);
        } else {
            for &s in &self.taken {
                self.index[s as usize] = FREE_SLOT;
            }
        }
        self.taken.clear();
    }

    /// Finds the node for this key. If it is absent, takes the next free node (moving to the next
    /// block, allocating it if new, when the current one is full), records it in the index, sets
    /// its key, clears its queued and closed flags, and parses its location from the key.
    pub fn get_node(&mut self, key: u32) -> NodeId {
        let mask = self.index.len() - 1;
        let mut s = self.slot_of(key);
        loop {
            let e = self.index[s];
            if e.node == FREE_SLOT.node {
                break;
            }
            if e.key == key {
                return e.node;
            }
            s = (s + 1) & mask;
        }
        let i = self.take_node();
        let id = i.trunc::<NodeId>();
        self.index[s] = KeySlot { key, node: id };
        self.taken.push(s.trunc::<u32>());
        let shift = self.cell_shift;
        let node = &mut self.nodes[i];
        node.key = key;
        node.queued = 0;
        node.closed = 0;
        parse_trip_location_shifted(key, shift, &mut node.travel_type, &mut node.x, &mut node.z);
        if self.next * 2 > self.index.len() {
            self.grow_index();
        }
        id
    }

    /// Hands out the next free node, moving to the next block (allocating it if new) when the
    /// current one is full.
    fn take_node(&mut self) -> usize {
        if self.next == self.end {
            self.block += 1;
            if self.block_count() == self.block {
                let len = self.nodes.len() + TRIP_NODES_PER_BLOCK;
                self.nodes.resize(len, TripNode::default());
                self.scores.resize(len, 0.0);
                self.heap_slots.resize(len, 0);
            }
            self.next = self.block * TRIP_NODES_PER_BLOCK;
            self.end = self.next + TRIP_NODES_PER_BLOCK;
        }
        let i = self.next;
        self.next += 1;
        i
    }

    /// Doubles the index and refills it from the nodes handed out so far.
    fn grow_index(&mut self) {
        let size = self.index.len() * 2;
        self.index.clear();
        self.index.resize(size, FREE_SLOT);
        self.shift -= 1;
        self.taken.clear();
        let mask = size - 1;
        for i in 0..self.next {
            let key = self.nodes[i].key;
            let mut s = self.slot_of(key);
            while self.index[s].node != FREE_SLOT.node {
                s = (s + 1) & mask;
            }
            self.index[s] = KeySlot { key, node: i.trunc::<NodeId>() };
            self.taken.push(s.trunc::<u32>());
        }
    }

    /// The nodes handed out since the last clear, in the walk order of the original's chained
    /// table: by bucket ([`Self::bucket_of`]), and within a bucket newest first, since a new node
    /// went on its bucket's head.
    pub fn hash_order(&self) -> Vec<NodeId> {
        let mut v: Vec<(u32, NodeId)> =
            (0..self.next).map(|i| (Self::bucket_of(self.nodes[i].key).trunc::<u32>(), i.trunc::<NodeId>())).collect();
        v.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        v.into_iter().map(|(_, i)| i).collect()
    }
}

/// Min-heap of trip nodes ordered by score, stored 1-based so slot 0 is unused.
#[derive(Clone, Debug)]
pub struct TripNodePriorityQueue {
    /// A list of node pointers; slot 0 stays null.
    pub heap: Vec<Option<NodeId>>,
    /// The number of nodes in the heap.
    pub count: u32,
    /// `heap.len() - 1`.
    pub capacity: u32,
}

impl Default for TripNodePriorityQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl TripNodePriorityQueue {
    /// Zeroes the 28-byte header, resizes the backing vector to 100 slots, sets capacity to size - 1, and leaves slot 0 empty.
    pub fn new() -> Self {
        let heap = vec![None; 100];
        Self { capacity: (heap.len().trunc::<u32>()).wrapping_sub(1), heap, count: 0 }
    }

    /// The sift-up of Push and `UpdateNode`: parents with a greater score (`>`, so NaN never moves)
    /// go down; returns the node's final slot.
    fn sift_up(&mut self, nodes: &mut TripNodeHashMap, n: NodeId, start: u32) -> u32 {
        let mut pos = start;
        let mut parent = pos >> 1;
        while parent != 0 {
            let p = self.heap[parent as usize].expect("TripNodePriorityQueue: null slot");
            if nodes.scores[p as usize] > nodes.scores[n as usize] {
                self.heap[pos as usize] = Some(p);
                nodes.heap_slots[p as usize] = pos;
                pos = parent;
                parent >>= 1;
            } else {
                break;
            }
        }
        self.heap[pos as usize] = Some(n);
        nodes.heap_slots[n as usize] = pos;
        pos
    }

    /// Adds a node: increments the count (when it passes the capacity, resizes to twice the count), then sifts the new last slot up.
    pub fn push(&mut self, nodes: &mut TripNodeHashMap, n: NodeId) {
        self.count = self.count.wrapping_add(1);
        let c = self.count;
        if c > self.capacity {
            self.heap.resize((c << 1) as usize, None);
            self.capacity = (self.heap.len().trunc::<u32>()).wrapping_sub(1);
        }
        self.sift_up(nodes, n, c);
    }

    /// Sifts the node up from its stored slot and returns its new slot.
    pub fn update_node(&mut self, nodes: &mut TripNodeHashMap, n: NodeId) -> u32 {
        let start = nodes.heap_slots[n as usize];
        self.sift_up(nodes, n, start)
    }

    /// Removes and returns the top node at slot 1. With one node, the count drops to 0 and the slot keeps that node. Otherwise the last node moves to slot 1 and sinks while a child has a smaller score (left first, then right against the smaller). Popping an empty queue panics.
    pub fn pop(&mut self, nodes: &mut TripNodeHashMap) -> Option<NodeId> {
        let top = self.heap[1];
        if self.count == 1 {
            self.count = 0;
            return top;
        }
        let last = self.heap[self.count as usize].expect("TripNodePriorityQueue::Pop on an empty queue");
        self.heap[1] = Some(last);
        nodes.heap_slots[last as usize] = 1;
        self.count = self.count.wrapping_sub(1);
        if self.count < 2 {
            return top;
        }
        let mut i: u32 = 1;
        loop {
            if i << 1 > self.count {
                return top;
            }
            let n = self.count;
            let l = i << 1;
            let vl = self.heap[l as usize].expect("heap slot");
            let vi = self.heap[i as usize].expect("heap slot");
            let mut m = if nodes.scores[vi as usize] > nodes.scores[vl as usize] { l } else { i };
            let r = l | 1;
            if r <= n {
                let vr = self.heap[r as usize].expect("heap slot");
                let vm = self.heap[m as usize].expect("heap slot");
                if nodes.scores[vm as usize] > nodes.scores[vr as usize] {
                    m = r;
                }
            }
            if m == i {
                return top;
            }
            let vm = self.heap[m as usize];
            self.heap[i as usize] = vm;
            nodes.heap_slots[vm.expect("heap slot") as usize] = i;
            self.heap[m as usize] = Some(vi);
            nodes.heap_slots[vi as usize] = m;
            i = m;
            if m >= self.count {
                return top;
            }
        }
    }
}

/// What the path finder reads from the traffic simulator it belongs to. The concrete simulator implements this trait; its methods cover what `find_path` and related code read.
pub trait PathFinderTrafficSim {
    /// Destination count for the given destination-flag bit (four counters in total).
    fn destination_count(&self, kind: usize) -> u32;
    /// Destination flag byte for a cell, with a one-cell border, indexed `[x + 1][z + 1]`.
    fn destination_flags(&self, xi: usize, zi: usize) -> u8;
    /// Per-cell records of 0x2e bytes, indexed by `x << 8 | z`. Returns the u16 at word index `word` (byte offset `2 * word`) of that record.
    fn cell_word(&self, cell: usize, word: usize) -> u16;
    /// The previous-trip-connection word of entry side `edge` that the grouped travel type `travel_type` checks:
    /// its group's own word ([`crate::traffic_simulator::prior_groups::PriorPolicy::group_of`]).
    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16;
    /// The previous-connection policy in force: the simulator's one revision of it. The default resolves the rules
    /// in force (test simulators).
    fn prior_policy(&self) -> crate::traffic_simulator::prior_groups::PriorPolicy {
        crate::extension::with_rules(crate::traffic_simulator::prior_groups::PriorPolicy::resolve)
    }
    /// The flags byte at offset 0x2c of the cell record.
    fn cell_flags(&self, cell: usize) -> u8;
    /// Scale factor used for trip display.
    fn trip_scale_for_display(&self) -> f32;

    // R-O1-02: what CheckDestinationCapacity, AtGoal, CreateStartNodes, DoSuccessfulTrip and
    // ApplyTraffic read and write (TrafficSimulator: the impl at the end of this file).

    /// Maximum trip capacity for the holder and kind, used when checking destination capacity.
    fn get_max_trip_capacity(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>, _kind: u32) -> u32;
    /// Used trip capacity for the holder and kind.
    fn get_used_trip_capacity(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>, _kind: u32) -> u32;
    /// Looks up the property holder of the neighbour pool for the given arguments.
    fn get_neighbor_pool_property_holder(
        &self,
        _travel_type: i32,
        _x: i32,
        _z: i32,
    ) -> Option<Rc<dyn PropertyHolderInterface>>;
    /// Returns the float stored at offset 4 of the neighbour connection at (x, z), or None if there is no connection.
    fn get_traffic_neighbor_connection(&self, _x: i32, _z: i32) -> Option<f32>;
    /// Returns the network info at (network, x, z), or None if there is none.
    fn get_network_info(&self, _network: u32, _x: i32, _z: i32) -> Option<PathFinderNetworkInfo>;
    /// Writes the destination flag byte at `[x + 1][z + 1]`.
    fn set_destination_flags(&self, _xi: usize, _zi: usize, _v: u8);
    /// Writes the destination count for `kind`.
    fn set_destination_count(&self, _kind: usize, _v: u32);
    /// Nine floats: the starting costs used when the cost array is set to null.
    fn default_starting_costs(&self) -> [f32; 9];
    /// How many rings around the start rect `CreateStartNodes` scans (0: none).
    fn start_ring_count(&self) -> u32;
    /// The neighbour connections, in list order.
    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection>;
    /// Transit switch id at (x, z), read from the traffic simulator's 2D grid of unsigned values indexed `[x][z]`.
    fn transit_switch_at(&self, _x: i32, _z: i32) -> u32;
    /// Adds `amount` to the traffic value of the transit switch with this id, found in the switch
    /// map (created if missing) (`ApplyTraffic`).
    fn add_transit_switch_traffic(&self, _id: u32, _amount: f32);
    /// Nine flags, one per travel type (`ApplyTraffic`).
    fn network_traffic_enabled(&self, _travel_type: usize) -> bool;
    /// The traffic of a network at a cell: a grid of floats indexed `[x][z]`.
    fn network_traffic(&self, _network: u32, _x: i32, _z: i32) -> f32;
    /// Writes that cell.
    fn set_network_traffic(&self, _network: u32, _x: i32, _z: i32, _v: f32);
    /// Looks up the edge density entry for `key`, creating a zeroed entry if absent, and passes its 4x4 u16 table to `f`.
    fn with_edge_density(&self, _key: u32, _f: &mut dyn FnMut(&mut [[u16; 4]; 4]));
    /// Nine floats, one per travel type (`ApplyTraffic`).
    fn travel_type_cost(&self, _travel_type: usize) -> f32;
    /// A double-precision value.
    fn trip_cost_total(&self) -> f64;
    /// Writes the trip cost total.
    fn set_trip_cost_total(&self, _v: f64);

    // R-O1-02 (redo): what FindPath and GetCompressedRoute read.

    /// Step cost of entering a cell with the given transit switch id.
    fn transit_switch_entry_cost(&self, _id: u32) -> f32;
    /// Writes the inner cell coordinates into `ox` and `oz`. When it returns -1, the outputs are left unchanged.
    fn get_neighbor_connection_inner_cell(&self, _x: i32, _z: i32, _ox: &mut i32, _oz: &mut i32) -> i32;
    /// Mode flag, 2 from construction. When it is 1, travel types are limited by the mask `& 0x33`, and type switches and ferries are turned off.
    fn f96c(&self) -> u32;
    /// Whether a node of this travel type may end its trip at a map cell. When false, the goal is set to `between`.
    fn travel_type_ends_in_cell(&self, _travel_type: usize) -> bool;
    /// Distance weight for path kinds 0 and 3 in the search heuristic, 0.75 by default.
    fn path_heuristic_weight(&self) -> f32;
    /// Tunnel info for the key, if present.
    fn tunnel_at(&self, _key: u32) -> Option<crate::traffic_simulator::TunnelInfo>;
    /// The ferry terminal whose first end has this key, with its links but without their routes.
    fn ferry_terminal_at(&self, _key: u32) -> Option<PathFerryTerminal>;
}

/// The response curve has no evaluation method yet, so this evaluates its points directly (as `demand_simulator.rs` does).
/// The lib curve is built once per tuning load instead of at every step. The cache keeps the points it was built from and rebuilds only when they differ. Same points give the same evaluation, so the outputs match a fresh build bit for bit.
fn congestion_to_inverse_speed(x: f32) -> f32 {
    use av_iface::types::ResponseCurve_ResponseCurveData as D;
    thread_local! {
        static CACHE: std::cell::RefCell<(Vec<D>, ::av_lib::response_curve::ResponseCurve)> =
            std::cell::RefCell::new((Vec::new(), ::av_lib::response_curve::ResponseCurve::new()));
    }
    crate::traffic_simulator::CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| {
        let c = c.borrow();
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.0 != c.data {
                let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
                    c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
                let mut lc = ::av_lib::response_curve::ResponseCurve::new();
                lc.set_data(&pts);
                *cache = (c.data.clone(), lc);
            }
            cache.1.get_output_value(x)
        })
    })
}

/// The step cost of a network record: the inverse maximum speed of travel type `t` on the record's kind,
/// times the congestion curve of `traffic * congestion_scale` when congestion slows that type down, plus
/// the record's extra step cost. `trace` writes the inputs to the search trace.
pub(crate) fn network_step_cost<W: PathWorld>(
    world: &W,
    trace: bool,
    t: usize,
    net: u32,
    x: i32,
    z: i32,
    info: &PathFinderNetworkInfo,
) -> f32 {
    let mut speed = world.inverse_maximum_speed(t, info.kind as usize);
    if trace {
        pfdbg(&format!(
            "PF cost t={t} net={net} ({x},{z}) kind={} speed={speed} traffic={} cs={} dmg={}",
            info.kind,
            world.network_traffic(net, x, z),
            info.congestion_scale,
            info.extra_step_cost
        ));
    }
    if world.travel_type_affected_by_traffic(t) {
        speed *= world.congestion_to_inverse_speed(world.network_traffic(net, x, z) * info.congestion_scale);
    }
    speed + info.extra_step_cost
}

/// The edge of the cell `d` steps away that faces back: 0 <-> 2, 1 <-> 3.
fn opposite_edge(d: usize) -> u8 {
    match d {
        0 => 2,
        2 => 0,
        3 => 1,
        _ => 3,
    }
}

/// Whether a neighbour commute that started on the edges of `start` may not end on the neighbour cell `(x, z)`:
/// some pair of its start edge and the cell's edge is not in `matrix` (per start edge, the destination edges it may
/// use; see [`crate::extension::neighbor_commute_edges`]).
fn commute_edge_blocked(
    matrix: &[u8; 4],
    start: &GridRect<i32>,
    cell_count_x: i32,
    cell_count_z: i32,
    x: i32,
    z: i32,
) -> bool {
    use crate::extension::{cell_edges, edge_pair_allowed, start_edges};
    let from = start_edges(start.x1, start.y1, start.x2, start.y2, cell_count_x, cell_count_z);
    !edge_pair_allowed(matrix, from, cell_edges(x, z, cell_count_x, cell_count_z))
}

/// The search bounds `(min_x, min_z, max_x, max_z)` of a standard destination narrowed to the destination edges
/// `allowed` (one bit per edge, as [`crate::extension::EDGE_WEST`]): a bound on an edge row or column the start may
/// not end on moves one cell into the map.
fn narrow_to_edges(allowed: u8, bounds: (i32, i32, i32, i32), cx: i32, cz: i32) -> (i32, i32, i32, i32) {
    use crate::extension::{EDGE_EAST, EDGE_NORTH, EDGE_SOUTH, EDGE_WEST};
    let (min_x, min_z, max_x, max_z) = bounds;
    (
        if min_x < 0 && allowed & EDGE_WEST == 0 { 0 } else { min_x },
        if min_z < 0 && allowed & EDGE_NORTH == 0 { 0 } else { min_z },
        if max_x >= cx && allowed & EDGE_EAST == 0 { cx.wrapping_sub(1) } else { max_x },
        if max_z >= cz && allowed & EDGE_SOUTH == 0 { cz.wrapping_sub(1) } else { max_z },
    )
}

/// The dynamic limit timer `find_path` builds on its stack (inline): a deadline, a count, the step
/// (the history's first word), and whether it timed out.
struct PathFinderTimer {
    deadline: u64,
    count: u32,
    step: u32,
    timed_out: bool,
}

impl PathFinderTimer {
    /// deadline = now + `(float)max_work_time * coefficient`, converted from float to u64 the way the
    /// original's compiler does (a signed truncation, and from 2^63 on `trunc(v - 2^63) ^ 1 << 63`). The
    /// clock, the coefficient and the step come from the world.
    fn start<W: PathWorld>(world: &W, max_work_time: u32) -> Self {
        const TWO63: f32 = 9_223_372_036_854_775_808.0;
        fn cvt(v: f32) -> i64 {
            if v.is_nan() || v >= TWO63 || v < -TWO63 { i64::MIN } else { v.trunc_sat::<i64>() }
        }
        let v = max_work_time.cast_signed().to_f32_lossy() * world.millisecs_to_cycles_coeff();
        let budget =
            if v >= TWO63 { (cvt(v - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 } else { cvt(v).cast_unsigned() };
        let deadline = budget.wrapping_add(world.clock_now());
        Self { deadline, count: 0, step: world.timer_history()[0].cast_unsigned(), timed_out: false }
    }

    /// Finishing the timer compares its count against the path finder's timer history.
    /// It is a no-op below a count of 1024, which is always the case without a work time.
    /// Shared implementation with `land_value_simulator.rs`.
    fn finish<W: PathWorld>(self, world: &mut W) {
        let [a, b] = world.timer_history();
        let mut v = [a.cast_unsigned(), b.cast_unsigned()];
        crate::land_value_simulator::dynamic_limit_timer_dtor(self.count, &mut v);
        world.set_timer_history([v[0].cast_signed(), v[1].cast_signed()]);
    }
}

/// The step cost adjustments of the running mods' cost transforms (`RouteCostTransform`) for a search with no route
/// provider bound: per `(cell index, travel type)`, what entering that cell with that type costs on top of the game's
/// own step cost. A search with no table (every vanilla search) never reads one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepCostTable {
    /// Sorted by `(cell index, travel type)`, each once.
    entries: Vec<((u32, u8), f32)>,
}

impl StepCostTable {
    /// A table of `entries`; of two entries for one `(cell index, travel type)` the first is kept.
    #[must_use]
    pub fn new(mut entries: Vec<((u32, u8), f32)>) -> Self {
        entries.sort_by_key(|entry| entry.0);
        entries.dedup_by_key(|entry| entry.0);
        Self { entries }
    }

    /// The adjustment of entering cell `cell` with travel type `travel`; 0 when none.
    #[must_use]
    pub fn delta(&self, cell: u32, travel: u8) -> f32 {
        self.entries.binary_search_by_key(&(cell, travel), |entry| entry.0).map_or(0.0, |i| self.entries[i].1)
    }

    /// Whether the table adjusts nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What `GetNetworkInfo`'s record gives the path finder: a float that scales the congestion, the
/// network kind byte, and a float added to the step cost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathFinderNetworkInfo {
    pub congestion_scale: f32,
    pub kind: u8,
    pub extra_step_cost: f32,
}

/// One node of the simulator's list as `CreateStartNodes` reads it: two cell bytes, a u16 travel
/// type mask, and the inner list of (i16 x, i16 z, float) entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathFinderNeighborConnection {
    pub x: u16,
    pub z: u16,
    pub travel_mask: u16,
    pub entries: Vec<(i16, i16, f32)>,
}

/// Maps each travel type to its transit network.
pub const K_TRAVEL_MODE_TO_TRANSIT_NETWORK: [u32; 9] = [0, 1, 1, 2, 1, 2, 3, 4, 5];
/// Valid starting edges for a start position: inside the map, left of it (x < 0), above (z < 0), right (x >= cells) and below.
pub const VALID_STARTING_EDGE: [[u8; 4]; 5] = [[1, 1, 1, 1], [1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]];
/// `ApplyTraffic` checks whether the ordinance is on via the ordinance simulator's `IsOrdinanceOn`. When it is on, travel type 1 carries `ceilf(0.8f * arrived)`.
pub const APPLY_TRAFFIC_ORDINANCE: u32 = 0xa2bf_1ddc;

/// The path finder's search state: the trip's settings, the node pool, the open queue and the results.
/// Everything outside them (the traffic simulator, the city, the tunables, the clock, the mods) is read
/// and written through the world `W`, so the state holds no shared handle and no thread-bound one: over
/// a world that can move to another thread, the whole search can too.
pub struct PathFinderState<W = LiveWorld> {
    /// Set once Init has run.
    pub initialized: bool,
    /// Everything the search reads and writes outside this state.
    pub world: W,
    /// The last node of the trip (`FindPath`).
    pub goal: Option<NodeId>,
    /// Weight of the distance estimate (1.0 from the constructor).
    pub heuristic_weight: f32,
    /// The rect the search starts from (set by the start rect setter).
    pub start_rect: GridRect<i32>,
    /// The rect the search ends at. `find_nearest_standard_dest` replaces it.
    pub end_rect: GridRect<i32>,
    /// Rect where the distance estimate is 0 (used by `find_path`).
    pub goal_rect: GridRect<i32>,
    /// Cells that `find_nearest_standard_dest` skips.
    pub excluded_rect: GridRect<i32>,
    /// The end cell's x coordinate.
    pub end_cell_x: i32,
    /// The end cell's z coordinate.
    pub end_cell_z: i32,
    /// The trip length.
    pub max_trip_length: f32,
    /// Travel type flags (0x2 from the constructor).
    pub travel_types: u16,
    /// Second travel type mask (0x2 from the constructor). It is set when a travel type flag is
    /// turned on.
    pub travel_types_2: u16,
    pub traffic_density: u32,
    pub traffic_arrived: i32,
    /// Trip settings bits.
    pub flags: u32,
    /// The route a successful trip fills (cleared first), root first; none when no route is wanted.
    /// [`PathFinder`] hands it over to the route deque its caller shares.
    pub route: Option<VecDeque<PathFinder_RouteData>>,
    /// Unused. The constructor zeroes it along with the fields around it.
    pub unused_88: u32,
    pub unused_8c: u32,
    /// The goal mode; 3 from the constructor.
    pub trip_destination_filter: PathFinder_TripDestinationFilter,
    /// A byte of bit flags marking which destinations count.
    pub destination_flags: u8,
    /// The destination kind. Read when checking destination capacity and when a trip succeeds.
    pub destination_kind: i32,
    /// Nine floats, one per travel type. Null selects the simulator's values.
    pub starting_costs: Option<[f32; 9]>,
    /// Per travel type: trip length plus start cost, used as the max cost of the `add_trip_node` calls.
    pub max_costs: [f32; 9],
    /// The city's width in cells, read during Init.
    pub cell_count_x: i32,
    /// The city's height in cells, read during Init.
    pub cell_count_z: i32,
    pub max_work_time: u32,
    /// Cleared on reset. Set by `find_path` when it runs out of work time.
    pub resume_search: u8,
    /// Nine counts, one per travel type: the nodes that `add_trip_node` refused for length.
    pub over_length: [u32; 9],
    /// Travel types that reached 65 of those refusals; `add_trip_node` skips them.
    pub dropped_types: u8,
    /// Set by `do_successful_trip` and `find_path`.
    pub transfer_cell_x: u16,
    pub transfer_cell_z: u16,
    pub transfer_edge: u8,
    /// A list of ints: distance to the end rect per column. The base points at the second element, so x
    /// = -1 is the first.
    pub dist_x: Vec<i32>,
    /// The same per row: a list of ints of distance to the end rect.
    pub dist_z: Vec<i32>,
    /// Set during Init when the distance bases point into the two lists; cleared on shutdown.
    pub dist_bound: bool,
    pub queue: TripNodePriorityQueue,
    pub nodes: TripNodeHashMap,
    /// This search writes the `SC4DBG_PF` trace (set when `find_path` starts).
    pub trace: bool,
    /// The mods' step cost adjustments in force; `None` (every vanilla search) reads nothing and allocates nothing.
    pub step_costs: Option<std::sync::Arc<StepCostTable>>,
    /// With a table: per node, its cost without the adjustments (NaN: not reached by `add_trip_node` in this search,
    /// so its cost is the game's), summed in the order the node costs are, so the trip length and the length limit
    /// read exactly the game's own cost. Empty without a table.
    game_costs: Vec<f32>,
    /// With a table: the game's own cost of the priced step `add_trip_node` is about to add.
    step_game_cost: Option<f32>,
}

impl<W: PathWorld + Default> Default for PathFinderState<W> {
    fn default() -> Self {
        Self::with_world(W::default())
    }
}

impl PathFinderState<LiveWorld> {
    /// A path finder state over a live world that is not bound to a traffic simulator yet; see
    /// [`PathFinderState::with_world`].
    pub fn new() -> Self {
        Self::with_world(LiveWorld::new())
    }
}

impl<W: PathWorld> PathFinderState<W> {
    /// Zeroes the initialized flag, goal, trip length, density, the fields from `flags` through the
    /// unused fields before `trip_destination_filter`, `destination_flags`, `starting_costs`, the field
    /// after `cell_count_z`, `resume_search`, and the two vectors. Sets weight to 1.0f, `travel_types`
    /// to 0x20002 and `trip_destination_filter` to 3. Then constructs the queue and the hash map.
    pub fn with_world(world: W) -> Self {
        Self {
            initialized: false,
            world,
            goal: None,
            heuristic_weight: f32::from_bits(0x3f80_0000),
            start_rect: GridRect::default(),
            end_rect: GridRect::default(),
            goal_rect: GridRect::default(),
            excluded_rect: GridRect::default(),
            end_cell_x: 0,
            end_cell_z: 0,
            max_trip_length: 0.0,
            travel_types: 2,
            travel_types_2: 2,
            traffic_density: 0,
            traffic_arrived: 0,
            flags: 0,
            route: None,
            unused_88: 0,
            unused_8c: 0,
            trip_destination_filter: PathFinder_TripDestinationFilter(3),
            destination_flags: 0,
            destination_kind: 0,
            starting_costs: None,
            max_costs: [0.0; 9],
            cell_count_x: 0,
            cell_count_z: 0,
            max_work_time: 0,
            resume_search: 0,
            over_length: [0; 9],
            dropped_types: 0,
            transfer_cell_x: 0,
            transfer_cell_z: 0,
            transfer_edge: 0,
            dist_x: Vec::new(),
            dist_z: Vec::new(),
            dist_bound: false,
            queue: TripNodePriorityQueue::new(),
            nodes: TripNodeHashMap::new(),
            trace: false,
            step_costs: None,
            game_costs: Vec::new(),
            step_game_cost: None,
        }
    }

    /// Bits per cell axis of this city's keys: 8 up to 256 cells, 9 above.
    pub fn cell_shift(&self) -> u32 {
        CellKey::shift_for(self.cell_count_x.max(self.cell_count_z).max(0).cast_unsigned())
    }

    /// The trip key of travel type `travel_type` at cell (x, z) of this city.
    pub fn trip_key(&self, travel_type: u32, x: i32, z: i32) -> u32 {
        trip_key_shifted(travel_type, x, z, self.cell_shift())
    }

    /// The key of a cell record index in the tunnel and ferry tables: the index kept to the bits of a cell key.
    fn cell_table_key(&self, cell: usize) -> u32 {
        cell.trunc::<u32>() & low_bits(2 * self.cell_shift())
    }

    /// The index of cell (x, z) in the simulator's cell records.
    fn cell_index(&self, x: i32, z: i32) -> usize {
        i64::from(x << self.cell_shift() | z).wrap::<usize>()
    }

    /// Distance to the end rect for column `x`; x starts from -1.
    pub fn dist_x_at(&self, x: i32) -> i32 {
        assert!(self.dist_bound, "cSC4PathFinder: distance tables before Init");
        self.dist_x[(i64::from(x) + 1).wrap::<usize>()]
    }

    /// Distance to the end rect for row `z`; z starts from -1.
    pub fn dist_z_at(&self, z: i32) -> i32 {
        assert!(self.dist_bound, "cSC4PathFinder: distance tables before Init");
        self.dist_z[(i64::from(z) + 1).wrap::<usize>()]
    }

    /// The part of init after the city query: stores the cell counts, sizes both vectors to n + 2 zeroed entries, and sets the bases at `&v[1]`.
    pub fn init_tables(&mut self, cx: i32, cz: i32) {
        self.cell_count_x = cx;
        self.cell_count_z = cz;
        self.nodes.cell_shift = self.cell_shift();
        self.dist_x.clear();
        self.dist_x.resize((i64::from(cx) + 2).wrap::<usize>(), 0);
        self.dist_z.clear();
        self.dist_z.resize((i64::from(cz) + 2).wrap::<usize>(), 0);
        self.dist_bound = true;
    }

    /// With a table: step cost `c` of entering (x, z) with travel type `t` plus its adjustment; the next
    /// `add_trip_node` keeps `c` as the step's own cost. A priced step never costs less than 0.
    fn priced_step(&mut self, c: f32, t: usize, x: i32, z: i32) -> f32 {
        let cell = self.cell_index(x, z).trunc::<u32>();
        let delta = self.step_costs.as_ref().map_or(0.0, |table| table.delta(cell, t.trunc::<u8>()));
        self.step_game_cost = Some(c);
        if delta == 0.0 { c } else { c + delta.max(-c) }
    }

    /// Node `n`'s cost without the adjustments: its cost when no priced search step reached it.
    fn game_cost_at(&self, n: NodeId) -> f32 {
        match self.game_costs.get(n as usize) {
            Some(&cost) if !cost.is_nan() => cost,
            _ => self.nodes.nodes[n as usize].cost,
        }
    }

    /// Clears the hash map, sets the queue count to 0, and nulls the goal.
    pub fn release_path_nodes(&mut self) {
        self.nodes.clear();
        self.game_costs.clear();
        if self.queue.count != 0 {
            self.queue.count = 0;
        }
        self.goal = None;
    }

    /// One axis of `SetupDistanceTables`: `t[i + 1]` is the original's `base[i]`.
    fn fill_distance(t: &mut [i32], lo: i32, hi: i32, n: i32) {
        let mut pos = lo;
        if pos < 0 {
            pos = -1;
        } else {
            let mut remaining = u64::from(lo.cast_unsigned()) + 1;
            let mut idx: i64 = -1;
            loop {
                t[(idx + 1).wrap::<usize>()] = remaining.trunc::<i32>();
                idx += 1;
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        if pos <= hi {
            loop {
                t[(i64::from(pos) + 1).wrap::<usize>()] = 0;
                let more = pos < hi;
                pos = pos.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        if pos <= n {
            let mut j = i64::from(pos) - 1;
            let mut offset = pos.wrapping_sub(hi);
            loop {
                t[(j + 2).wrap::<usize>()] = offset;
                j += 1;
                offset = offset.wrapping_add(1);
                if j >= i64::from(n) {
                    break;
                }
            }
        }
    }

    /// Per axis: `base[-1..lo-1]` = lo+1..1 (if lo < 0, start at -1 instead), `base[lo..=hi]` = 0, and `base[i]` = i - hi up to the cell count.
    pub fn setup_distance_tables(&mut self) {
        assert!(self.dist_bound, "cSC4PathFinder: distance tables before Init");
        let r = self.end_rect;
        Self::fill_distance(&mut self.dist_x, r.x1, r.x2, self.cell_count_x);
        Self::fill_distance(&mut self.dist_z, r.y1, r.y2, self.cell_count_z);
    }

    /// Recalculates the score of every allocated node in pool order. Inside the goal rect (unsigned `x - x1 <= x2 - x1`, same for z) the score is `0.0 + cost`. Otherwise it is `(float)(base_z[z] + base_x[x]) * weight + cost`. Queued nodes go through the update routine.
    pub fn recalculate_node_scores(&mut self) {
        let total = self.nodes.next;
        if total == 0 {
            return;
        }
        let g = self.goal_rect;
        let wx = (g.x2.cast_unsigned()).wrapping_sub(g.x1.cast_unsigned());
        let wz = (g.y2.cast_unsigned()).wrapping_sub(g.y1.cast_unsigned());
        for i in 0..total {
            let n = self.nodes.nodes[i];
            let (x, z) = (i32::from(n.x), i32::from(n.z));
            let h = if (x.cast_unsigned()).wrapping_sub(g.x1.cast_unsigned()) <= wx
                && (z.cast_unsigned()).wrapping_sub(g.y1.cast_unsigned()) <= wz
            {
                0.0f32
            } else {
                self.dist_z_at(z).wrapping_add(self.dist_x_at(x)).to_f32_lossy() * self.heuristic_weight
            };
            self.nodes.scores[i] = h + n.cost;
            if n.queued != 0 {
                self.queue.update_node(&mut self.nodes, i.trunc::<NodeId>());
            }
        }
    }

    /// Skips a dropped travel type and a step back to the grandparent. Over `max_cost` (unless `TripSettings` bit 1) it counts the type, and 65 marks it dropped. Otherwise, for the node of the key: it is kept when queued, or closed with a cost <= the new one. Else it gets parent, cost, and score `cost + h * weight` (h = 0 in the goal rect, signed test), then edge. Then it is pushed (and marked queued) or updated.
    /// Returns no value; no caller uses one. This applies at all call sites in `find_path`.
    pub fn add_trip_node(
        &mut self,
        x: i32,
        z: i32,
        edge: u8,
        travel_type: u8,
        step_cost: f32,
        parent: NodeId,
        max_cost: f32,
        between: bool,
    ) {
        let t = u32::from(travel_type);
        let bit = 1u32 << (t & 31);
        let step_game_cost = if self.step_costs.is_some() { self.step_game_cost.take() } else { None };
        if (u32::from(self.dropped_types) >> (t & 31)) & 1 != 0 {
            return;
        }
        let p = self.nodes.nodes[parent as usize];
        let key0 = self.trip_key(t, x, z) | u32::from(edge) << 24 | u32::from(p.edge) << 26;
        let key = if between { key0 | 0x8000_0000 } else { key0 };
        if let Some(gp) = p.parent
            && self.nodes.nodes[gp as usize].key == key
        {
            return;
        }
        let new_cost = step_cost + p.cost;
        // Under a cost transform the node's cost carries its price; the length limit reads the game's own cost.
        let game_cost = if self.step_costs.is_some() {
            step_game_cost.unwrap_or(step_cost) + self.game_cost_at(parent)
        } else {
            new_cost
        };
        if !(max_cost >= game_cost) && self.flags & 1 == 0 {
            let c = &mut self.over_length[travel_type as usize];
            *c = c.wrapping_add(1);
            if *c >= 0x41 {
                self.dropped_types = (bit | u32::from(self.dropped_types)).trunc::<u8>();
            }
            return;
        }
        let n = self.nodes.get_node(key);
        let node = self.nodes.nodes[n as usize];
        if node.queued != 0 && new_cost >= node.cost {
            return;
        }
        if node.closed != 0 && new_cost >= node.cost {
            return;
        }
        {
            let node = &mut self.nodes.nodes[n as usize];
            node.parent = Some(parent);
            node.closed = 0;
            node.cost = new_cost;
        }
        if self.step_costs.is_some() {
            let i = n as usize;
            if self.game_costs.len() <= i {
                self.game_costs.resize(i + 1, f32::NAN);
            }
            self.game_costs[i] = game_cost;
        }
        let g = self.goal_rect;
        let h = if g.x1 <= x && g.y1 <= z && g.x2 >= x && g.y2 >= z {
            0.0f32
        } else {
            self.dist_z_at(z).wrapping_add(self.dist_x_at(x)).to_f32_lossy()
        };
        let w = self.heuristic_weight;
        self.nodes.scores[n as usize] = new_cost + h * w;
        if self.trace {
            pfdbg(&format!(
                "PF add n={n} x={x} z={z} t={travel_type} e={edge} btw={between} cost={new_cost} h={h} score={} q={}",
                self.nodes.scores[n as usize], self.nodes.nodes[n as usize].queued
            ));
        }
        let node = &mut self.nodes.nodes[n as usize];
        node.edge = edge;
        if node.queued == 0 {
            self.queue.push(&mut self.nodes, n);
            self.nodes.nodes[n as usize].queued = 1;
        } else {
            self.queue.update_node(&mut self.nodes, n);
        }
    }

    /// Distance from a point to a rectangle: 0 inside; the straight gap when the point faces a side; otherwise the length of the line from (x, 0, z) to the nearest corner.
    pub fn distance_to_rectangle(&self, x: i32, z: i32, r: GridRect<i32>) -> f32 {
        if r.x2 >= x && r.x1 <= x && r.y1 <= z && r.y2 >= z {
            return 0.0;
        }
        if r.x1 <= x && r.x2 >= x {
            return if r.y1 > z { r.y1.wrapping_sub(z).to_f32_lossy() } else { z.wrapping_sub(r.y2).to_f32_lossy() };
        }
        let z_in = r.y2 >= z && r.y1 <= z;
        let cx = if r.x2 < x {
            if z_in {
                return x.wrapping_sub(r.x2).to_f32_lossy();
            }
            r.x2.to_f32_lossy()
        } else {
            if z_in {
                return r.x1.wrapping_sub(x).to_f32_lossy();
            }
            r.x1.to_f32_lossy()
        };
        let p = [x.to_f32_lossy(), 0.0, z.to_f32_lossy()];
        let q = [cx, 0.0, if r.y1 > z { r.y1.to_f32_lossy() } else { r.y2.to_f32_lossy() }];
        GeometryUtilities::length_of_line(&p, &q)
    }

    /// Finds the nearest standard destination for the first destination bit (0..3) set in
    /// `destination_flags` whose simulator count is not 0. The start rect grows one cell per side
    /// per round. A start on a map edge only grows inward, and that border line becomes the
    /// excluded rect. Cells whose flags meet `destination_flags` are collected outside the excluded
    /// rect until some are found. If none are found and no side can grow, the result is false.
    /// Cells inside the map win over border ones. The nearest to the start rect (first on ties)
    /// gives the end rect: the bounding rect of the lot at that cell (no lot: false), or the cell
    /// itself outside the map.
    /// Known bug kept ("eternal commuter"): the edge branches clamp only the axis of the
    /// edge they start from. A start on the West edge keeps `min_z = -1`, and a start on the North
    /// edge keeps `min_x = -1`. The search can then reach the (-1,-1) map corner, and a N<->W
    /// neighbor connection can be picked as the nearest destination, so commuters loop forever between
    /// cities.
    /// The world's neighbour commute edges ([`PathWorld::neighbor_commute_edges`]) narrow the bounds: an edge
    /// row or column the start edge may not end on is left out. A matrix pairing West with East and North with South makes a West or East start search only rows `0..cell_count_z`, and a North or South
    /// start only columns `0..cell_count_x`. Neighbor connections on an adjacent edge (the four map corners NW, NE,
    /// SW, SE) are then never the nearest destination. Opposite-edge pairs (N<->S, E<->W) stay allowed. With every
    /// edge allowed (the original), the original bounds above apply.
    pub fn find_nearest_standard_dest(&mut self) -> bool {
        let edges = self.world.neighbor_commute_edges();
        let mask = self.destination_flags;
        for kind in 0..4u32 {
            if (mask >> kind) & 1 == 0 || self.world.destination_count(kind as usize) == 0 {
                continue;
            }
            let sr = self.start_rect;
            let cx = self.cell_count_x;
            let cz = self.cell_count_z;
            let (min_x, min_z, max_x, max_z);
            // The neighbour commute edges keep a start off the edges it may not end on.
            if sr.x1 < 0 {
                (min_x, min_z, max_x, max_z) = narrow_to_edges(edges[0], (0, -1, cx, cz), cx, cz);
                self.excluded_rect = GridRect { x1: -1, y1: -1, x2: -1, y2: cz };
            } else if sr.x2 == cx {
                (min_x, min_z, max_x, max_z) = narrow_to_edges(edges[2], (-1, -1, cx.wrapping_sub(1), cz), cx, cz);
                self.excluded_rect = GridRect { x1: cx, y1: -1, x2: cx, y2: cz };
            } else if sr.y1 < 0 {
                (min_x, min_z, max_x, max_z) = narrow_to_edges(edges[1], (-1, 0, cx, cz), cx, cz);
                self.excluded_rect = GridRect { x1: -1, y1: -1, x2: cx, y2: -1 };
            } else if sr.y2 == cz {
                (min_x, min_z, max_x, max_z) = narrow_to_edges(edges[3], (-1, -1, cx, cz.wrapping_sub(1)), cx, cz);
                self.excluded_rect = GridRect { x1: -1, y1: cz, x2: cx, y2: cz };
            } else {
                (min_x, min_z, max_x, max_z) = (-1, -1, cx, cz);
            }
            let ex = self.excluded_rect;
            let world = &self.world;
            let hit = |x: i32, z: i32| -> bool {
                world.destination_flags((i64::from(x) + 1).wrap::<usize>(), (i64::from(z) + 1).wrap::<usize>()) & mask
                    != 0
                    && (ex.x1 > x || z < ex.y1 || ex.x2 < x || z > ex.y2)
            };
            let (mut x1, mut z1, mut x2, mut z2) = (sr.x1, sr.y1, sr.x2, sr.y2);
            let mut found: Vec<(i16, i16)> = Vec::new();
            let (mut left, mut right, mut up, mut down) = (true, true, true, true);
            loop {
                let l = x1 > min_x;
                if !l {
                    left = false;
                }
                let r = x2 < max_x;
                if !r {
                    right = false;
                }
                let u = z1 > min_z;
                if !u {
                    up = false;
                }
                let d = z2 < max_z;
                if !d {
                    down = false;
                }
                if !(right || down || up || left) {
                    return false;
                }
                x1 = x1.wrapping_sub(i32::from(l));
                z1 = z1.wrapping_sub(i32::from(u));
                z2 = z2.wrapping_add(i32::from(d));
                if z1 <= z2 && left {
                    for z in z1..=z2 {
                        if hit(x1, z) {
                            found.push((x1.trunc::<i16>(), z.trunc::<i16>()));
                        }
                    }
                }
                x2 = x2.wrapping_add(i32::from(r));
                if right && z1 <= z2 {
                    for z in z1..=z2 {
                        if hit(x2, z) {
                            found.push((x2.trunc::<i16>(), z.trunc::<i16>()));
                        }
                    }
                }
                if up && x1 <= x2 {
                    for x in x1..=x2 {
                        if hit(x, z1) {
                            found.push((x.trunc::<i16>(), z1.trunc::<i16>()));
                        }
                    }
                }
                if down && x1 <= x2 {
                    for x in x1..=x2 {
                        if hit(x, z2) {
                            found.push((x.trunc::<i16>(), z2.trunc::<i16>()));
                        }
                    }
                }
                if !found.is_empty() {
                    break;
                }
            }
            let inside: Vec<(i16, i16)> = found
                .iter()
                .copied()
                .filter(|&(x, z)| {
                    (cx.cast_unsigned()) > (i32::from(x).cast_unsigned())
                        && (cz.cast_unsigned()) > (i32::from(z).cast_unsigned())
                })
                .collect();
            let list = if inside.is_empty() { found } else { inside };
            let dist = |x: i32, z: i32| -> i32 {
                let dx =
                    if sr.x1 <= x { if x <= sr.x2 { 0 } else { x.wrapping_sub(sr.x2) } } else { sr.x1.wrapping_sub(x) };
                let dz =
                    if sr.y1 <= z { if z <= sr.y2 { 0 } else { z.wrapping_sub(sr.y2) } } else { sr.y1.wrapping_sub(z) };
                dz.wrapping_add(dx)
            };
            let (mut bx, mut bz) = list[0];
            let mut best = dist(i32::from(bx), i32::from(bz));
            for &(x, z) in &list[1..] {
                let d = dist(i32::from(x), i32::from(z));
                if d < best {
                    bx = x;
                    bz = z;
                    best = d;
                }
            }
            let (x, z) = (i32::from(bx), i32::from(bz));
            if (cx.cast_unsigned()) > x.cast_unsigned() && (cz.cast_unsigned()) > z.cast_unsigned() {
                let Some(lot) = self.world.lot_at(x, z) else { return false };
                let mut r = self.end_rect;
                self.world.lot_bounding_rect(lot, &mut r);
                self.end_rect = r;
            } else {
                self.end_rect = GridRect { x1: x, y1: z, x2: x, y2: z };
            }
            return true;
        }
        false
    }

    /// Walks the trip back from the goal. For each step inside the map between two different cells (not both with record flag 2), after a valid previous edge: the same type in, at and out of the cell needs bit `edge + 4 * last_edge` of the type's word. A type change at the cell must not have the nibble `last_edge` of word `type + 9` set to 0xf. The next edge comes from the mapping (0, 2, 3, 1).
    pub fn was_trip_reversible(&self) -> bool {
        let Some(mut cur) = self.goal else { return true };
        let pool = &self.nodes.nodes;
        let Some(mut par) = pool[cur as usize].parent else { return true };
        let cx = self.cell_count_x.cast_unsigned();
        let cz = self.cell_count_z.cast_unsigned();
        let mut prev_type = pool[cur as usize].travel_type;
        let mut cur_type = prev_type;
        let (mut cur_x, mut cur_z) = (pool[cur as usize].x, pool[cur as usize].z);
        let mut edge: i32 = -1;
        loop {
            let p = pool[par as usize];
            let new_edge;
            if cx > i32::from(cur_x).cast_unsigned()
                && cx > i32::from(p.x).cast_unsigned()
                && cz > i32::from(cur_z).cast_unsigned()
                && cz > i32::from(p.z).cast_unsigned()
                && (cur_x != p.x || cur_z != p.z)
            {
                let world = &self.world;
                let cell = self.cell_index(i32::from(cur_x), i32::from(cur_z));
                let pcell = self.cell_index(i32::from(p.x), i32::from(p.z));
                if world.cell_flags(cell) & 2 != 0 && world.cell_flags(pcell) & 2 != 0 {
                    new_edge = -1;
                } else {
                    if edge != -1 {
                        if prev_type == cur_type {
                            if p.travel_type == cur_type {
                                let bit = u32::from(pool[cur as usize].edge)
                                    .wrapping_add((edge.cast_unsigned()).wrapping_mul(4));
                                let w = u32::from(world.cell_word(cell, cur_type as usize));
                                if (w >> (bit & 31)) & 1 == 0 {
                                    return false;
                                }
                            }
                        } else {
                            let w = u32::from(world.cell_word(cell, cur_type as usize + 9));
                            let sh = u32::from((edge.trunc::<u8>()).wrapping_shl(2) & 31);
                            if (w >> sh) & 0xf == 15 {
                                return false;
                            }
                        }
                    }
                    new_edge = if cur_x < p.x {
                        0
                    } else if cur_x > p.x {
                        2
                    } else if cur_z >= p.z {
                        3
                    } else {
                        1
                    };
                }
            } else {
                new_edge = -1;
            }
            let Some(gp) = p.parent else { return true };
            edge = new_edge;
            prev_type = cur_type;
            cur_type = p.travel_type;
            cur = par;
            cur_x = p.x;
            cur_z = p.z;
            par = gp;
        }
    }
}

impl<W: PathWorld> PathFinderState<W> {
    /// Max is the destination's max trip capacity; if 0, returns false. Used is its used trip capacity. If max <= used (unsigned), returns false. Otherwise arrived = min(max - used, density), the kind is stored, and it returns true.
    pub fn check_destination_capacity(&mut self, dest: W::Dest, kind: u8) -> bool {
        let max = self.world.max_trip_capacity(dest, u32::from(kind));
        if max == 0 {
            return false;
        }
        let used = self.world.used_trip_capacity(dest, u32::from(kind));
        if max <= used {
            if self.trace {
                pfdbg(&format!("PF cap kind={kind} max={max} used={used} FULL"));
            }
            return false;
        }
        if self.trace {
            pfdbg(&format!("PF cap kind={kind} max={max} used={used} dens={}", self.traffic_density));
        }
        let free = max - used;
        let d = self.traffic_density;
        self.traffic_arrived = (if free < d { free } else { d }).cast_signed();
        self.destination_kind = i32::from(kind);
        true
    }

    /// By the goal mode (`trip_destination_filter`):
    /// 0 (standard destinations): a cell in the map, the start rect or the excluded rect looks at its
    /// 4 neighbors (none when `between`) that are in the map and outside the start rect and whose
    /// destination flags meet `destination_flags`. For each flag bit, the lot there must pass
    /// `check_destination_capacity` (end cell = neighbor, true). Otherwise its bit is cleared over the
    /// lot's rect and the bit's count drops. Another cell asks the neighbor-pool property holder for
    /// (type, x, z) and does the same per bit on that cell.
    /// 3 (end rect): in the rect (and not `between` inside the map), or a neighbor in it (same test):
    /// arrived = density, end cell, true.
    /// 2 (filter): the occupants of the cells around, through the occupant filter (its occupant check):
    /// each hit sets arrived = density and returns true.
    /// Other: false. Map tests are unsigned, rect tests signed.
    /// Known bug kept ("eternal commuter"): a cell outside the map, the start rect and the excluded rect takes the
    /// neighbor-connection branch with no filter for the (-1,-1) corner edge. The three conditions above
    /// are exactly that branch test, so a trip that started on a West or North edge can end on the
    /// corner's neighbor connection.
    /// The world's neighbour commute edges ([`PathWorld::neighbor_commute_edges`]) filter the neighbor-connection
    /// branch ([`commute_edge_blocked`]). A matrix pairing West with East and North with South refuses a North or South edge cell for a trip
    /// that started on the West or East edge, and a West or East edge cell for one that started on the North or
    /// South edge. With every edge allowed (the original), nothing is filtered.
    pub fn at_goal(&mut self, cell_x: i32, cell_z: i32, t: i32, between: bool) -> bool {
        let cx = self.cell_count_x;
        let cz = self.cell_count_z;
        let in_map =
            |x: i32, z: i32| (cx.cast_unsigned()) > x.cast_unsigned() && (cz.cast_unsigned()) > z.cast_unsigned();
        let in_rect = |r: &GridRect<i32>, x: i32, z: i32| r.x1 <= x && r.y1 <= z && r.x2 >= x && r.y2 >= z;
        match self.trip_destination_filter.0 {
            0 => {
                if in_map(cell_x, cell_z)
                    || in_rect(&self.start_rect, cell_x, cell_z)
                    || in_rect(&self.excluded_rect, cell_x, cell_z)
                {
                    if between {
                        return false;
                    }
                    for i in 0..4 {
                        let nx = K_DX[i].wrapping_add(cell_x);
                        let nz = K_DZ[i].wrapping_add(cell_z);
                        if !in_map(nx, nz) || in_rect(&self.start_rect, nx, nz) {
                            continue;
                        }
                        let (xi, zi) = ((i64::from(nx) + 1).wrap::<usize>(), (i64::from(nz) + 1).wrap::<usize>());
                        let flags = self.world.destination_flags(xi, zi);
                        if self.trace && flags != 0 {
                            pfdbg(&format!(
                                "PF goal cell=({cell_x},{cell_z}) nb=({nx},{nz}) flags={flags:#x} want={:#x}",
                                self.destination_flags
                            ));
                        }
                        if self.destination_flags & flags == 0 {
                            continue;
                        }
                        let Some(lot) = self.world.lot_at(nx, nz) else { continue };
                        for bit in 0..4u32 {
                            if ((flags & self.destination_flags) >> bit) & 1 == 0 {
                                continue;
                            }
                            if self.check_destination_capacity(lot, bit.trunc::<u8>()) {
                                self.end_cell_x = nx;
                                self.end_cell_z = nz;
                                return true;
                            }
                            let mut r = GridRect::default();
                            self.world.lot_bounding_rect(lot, &mut r);
                            let keep = ((1u32 << bit) ^ 0xff).trunc::<u8>();
                            let mut x = r.x1;
                            if x <= r.x2 {
                                loop {
                                    if r.y1 <= r.y2 {
                                        let mut z = r.y1;
                                        loop {
                                            let (gx, gz) = (
                                                (i64::from(x) + 1).wrap::<usize>(),
                                                (i64::from(z) + 1).wrap::<usize>(),
                                            );
                                            let v = self.world.destination_flags(gx, gz) & keep;
                                            self.world.set_destination_flags(gx, gz, v);
                                            z = z.wrapping_add(1);
                                            if z > r.y2 {
                                                break;
                                            }
                                        }
                                    }
                                    if x >= r.x2 {
                                        break;
                                    }
                                    x = x.wrapping_add(1);
                                }
                            }
                            let c = self.world.destination_count(bit as usize);
                            if c != 0 {
                                self.world.set_destination_count(bit as usize, c - 1);
                            }
                        }
                    }
                    return false;
                }
                // No neighbor-to-neighbor commute between edges the matrix does not pair (the corners).
                let edges = self.world.neighbor_commute_edges();
                if edges != framework::extension::rules::ORIGINAL_NEIGHBOR_COMMUTE_EDGES
                    && commute_edge_blocked(&edges, &self.start_rect, cx, cz, cell_x, cell_z)
                {
                    return false;
                }
                let xi = (i64::from(cell_x) + 1).wrap::<usize>();
                let zi = (i64::from(cell_z) + 1).wrap::<usize>();
                let Some(pool) = self.world.neighbor_pool(t, cell_x, cell_z) else { return false };
                for bit in 0..4u32 {
                    let v = self.world.destination_flags(xi, zi);
                    if ((self.destination_flags & v) >> bit) & 1 == 0 {
                        continue;
                    }
                    if self.check_destination_capacity(pool, bit.trunc::<u8>()) {
                        self.end_cell_x = cell_x;
                        self.end_cell_z = cell_z;
                        return true;
                    }
                    let v = !(1u8 << bit) & self.world.destination_flags(xi, zi);
                    self.world.set_destination_flags(xi, zi, v);
                }
                false
            }
            3 => {
                let er = self.end_rect;
                if in_rect(&er, cell_x, cell_z) && (!between || !in_map(cell_x, cell_z)) {
                    self.traffic_arrived = self.traffic_density.cast_signed();
                    self.end_cell_x = cell_x;
                    self.end_cell_z = cell_z;
                    return true;
                }
                if cx.cast_unsigned() <= er.x1.cast_unsigned() || cz.cast_unsigned() <= er.y1.cast_unsigned() {
                    return false;
                }
                for i in 0..4 {
                    let nx = K_DX[i].wrapping_add(cell_x);
                    let nz = K_DZ[i].wrapping_add(cell_z);
                    if in_rect(&er, nx, nz) && (!in_map(nx, nz) || !between) {
                        self.traffic_arrived = self.traffic_density.cast_signed();
                        self.end_cell_x = nx;
                        self.end_cell_z = nz;
                        return true;
                    }
                }
                false
            }
            2 => {
                let lo = [cell_x.wrapping_sub(1).max(0), cell_z.wrapping_sub(1).max(0)];
                let hi =
                    [cell_x.wrapping_add(1).min(cx.wrapping_sub(1)), cell_z.wrapping_add(1).min(cz.wrapping_sub(1))];
                let hit = self.world.occupant_filter_matches(lo, hi);
                if hit {
                    self.traffic_arrived = self.traffic_density.cast_signed();
                }
                hit
            }
            _ => false,
        }
    }

    /// Start costs: `starting_costs`, or the simulator's value. Start in the map: only the edge in the
    /// valid starting edges table for index 0 is used. A lot there (via the lot lookup) limits the
    /// networks to the kinds of mask 0xfcb. Out of the map, the row for its side is used.
    /// With rings (the simulator's ring count), each ring around the start rect (clamped to the map)
    /// visits its cells in order. The first and last rows are visited whole, and the rows between only
    /// at both ends. Cells outside both the x and the z span of the start rect are skipped. Per network
    /// 0..5 present, and per allowed travel type of that network and valid edge open in the cell word, a
    /// start node is created: cost = start cost, score = cost + h * weight, queued, no parent, with its edge.
    /// If no ring finds anything, a start outside the map seeds from the simulator's neighbor connections
    /// at that cell (cost = start cost + connection cost, edge 0). Returns whether any node was pushed.
    pub fn create_start_nodes(&mut self) -> bool {
        let costs = match self.starting_costs {
            Some(c) => c,
            None => self.world.default_starting_costs(),
        };
        let (sx, sz) = (self.start_rect.x1, self.start_rect.y1);
        let cx = self.cell_count_x;
        let cz = self.cell_count_z;
        let lot_start;
        let valid;
        if (cx.cast_unsigned()) > sx.cast_unsigned() && (cz.cast_unsigned()) > sz.cast_unsigned() {
            lot_start = self.world.lot_at(sx, sz).is_some();
            valid = VALID_STARTING_EDGE[0];
        } else {
            valid = if sx < 0 {
                VALID_STARTING_EDGE[1]
            } else if sx < cx {
                if sz < 0 { VALID_STARTING_EDGE[2] } else { VALID_STARTING_EDGE[4] }
            } else {
                VALID_STARTING_EDGE[3]
            };
            lot_start = false;
        }
        let w = self.heuristic_weight;
        let mut pushed = false;
        let rings = self.world.start_ring_count();
        if rings != 0 {
            let sr = self.start_rect;
            let (mut z2, mut x2, mut x1, mut z1) = (sr.y2, sr.x2, sr.x1, sr.y1);
            let mut ring: u32 = 1;
            loop {
                let nx1 = x1.wrapping_sub(1).max(0);
                z1 = z1.wrapping_sub(1).max(0);
                let px2 = x2.wrapping_add(1);
                x2 = if px2 < cx { px2 } else { cx.wrapping_sub(1) };
                let pz2 = z2.wrapping_add(1);
                z2 = if pz2 < cz { pz2 } else { cz.wrapping_sub(1) };
                let lx = if x2 < nx1 { nx1 } else { x2 };
                let lz = if z2 < z1 { z1 } else { z2 };
                let width = lx.wrapping_sub(nx1);
                x1 = nx1;
                let (mut x, mut z, mut step) = (nx1, z1, 1i32);
                let mut first = true;
                loop {
                    if first {
                        first = false;
                    } else {
                        x = x.wrapping_add(step);
                        if x > lx {
                            if z >= lz {
                                break;
                            }
                            z = z.wrapping_add(1);
                            let w2 = if width > 0 { width } else { 1 };
                            step = if z >= lz { 1 } else { w2 };
                            x = x1;
                        }
                    }
                    if (x < sr.x1 || x > sr.x2) && (z < sr.y1 || z > sr.y2) {
                        continue;
                    }
                    let cell = self.cell_index(x, z);
                    let key_xz = self.trip_key(0, x, z);
                    for net in 0..6u32 {
                        let Some(info) = self.world.network_info(net, x, z) else { continue };
                        if lot_start && (0xfcbu64 >> (u64::from(info.kind) & 63)) & 1 == 0 {
                            continue;
                        }
                        for t in 0..9usize {
                            if (self.travel_types_2 >> t) & 1 == 0 || K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t] != net {
                                continue;
                            }
                            for e in 0..4u32 {
                                let word = u32::from(self.world.cell_word(cell, t));
                                if valid[e as usize] == 0 || word & (15 << (4 * e)) == 0 {
                                    continue;
                                }
                                let key = key_xz.wrapping_add(t.trunc::<u32>() << (2 * self.cell_shift()))
                                    | e << 24
                                    | 0x1000_0000;
                                let n = self.nodes.get_node(key);
                                let cost = costs[t];
                                let g = self.goal_rect;
                                let h = if g.x1 <= x && g.y1 <= z && g.x2 >= x && g.y2 >= z {
                                    0.0f32
                                } else {
                                    self.dist_x_at(x).wrapping_add(self.dist_z_at(z)).to_f32_lossy()
                                };
                                let node = &mut self.nodes.nodes[n as usize];
                                node.cost = cost;
                                node.queued = 1;
                                node.closed = 0;
                                node.parent = None;
                                node.edge = e.trunc::<u8>();
                                self.nodes.scores[n as usize] = cost + h * w;
                                self.queue.push(&mut self.nodes, n);
                                pushed = true;
                            }
                        }
                    }
                }
                let more = ring < self.world.start_ring_count();
                ring = ring.wrapping_add(1);
                if !more {
                    break;
                }
            }
            if pushed {
                return true;
            }
        }
        if (cx.cast_unsigned()) <= sx.cast_unsigned() || (cz.cast_unsigned()) <= sz.cast_unsigned() {
            for conn in self.world.neighbor_connections() {
                for &(ex, ez, ecost) in &conn.entries {
                    if sx != i32::from(ex) || sz != i32::from(ez) {
                        continue;
                    }
                    for t in 0..9u32 {
                        if (self.travel_types_2 >> t) & 1 == 0 || (1u32 << t) & u32::from(conn.travel_mask) == 0 {
                            continue;
                        }
                        let key = self.trip_key(t, i32::from(conn.x), i32::from(conn.z)) | 0x1000_0000;
                        let n = self.nodes.get_node(key);
                        let cost = costs[t as usize] + ecost;
                        let (x, z) = (i32::from(conn.x), i32::from(conn.z));
                        let g = self.goal_rect;
                        let h = if g.x1 <= x && g.y1 <= z && g.x2 >= x && g.y2 >= z {
                            0.0f32
                        } else {
                            self.dist_x_at(x).wrapping_add(self.dist_z_at(z)).to_f32_lossy()
                        };
                        let node = &mut self.nodes.nodes[n as usize];
                        node.cost = cost;
                        node.queued = 1;
                        node.closed = 0;
                        node.parent = None;
                        node.edge = 0;
                        self.nodes.scores[n as usize] = cost + h * w;
                        self.queue.push(&mut self.nodes, n);
                        pushed = true;
                    }
                }
            }
        }
        pushed
    }

    /// Walks from the goal (`goal`) to the root. The last step from a type other than 1 into type 1
    /// records that cell in `transfer_cell_x` and `transfer_cell_z`, and the edge toward the next one in
    /// `transfer_edge`. Trip length = goal cost - root cost, clamped to 0 when negative (NaN kept).
    /// Standard destinations (not kind 3) ending outside the map add the neighbor connection's +4.
    /// With a route (`route_info`), the route is cleared, then (x, z, type) entries are pushed at the front
    /// from the goal down to the root.
    pub fn do_successful_trip(&mut self) {
        let goal = self.goal.expect("cSC4PathFinder::DoSuccessfulTrip: no goal");
        let pool = &self.nodes.nodes;
        let g = pool[goal as usize];
        let mut cur = goal;
        while let Some(p) = pool[cur as usize].parent {
            let c = pool[cur as usize];
            let pn = pool[p as usize];
            if pn.travel_type == 1 && c.travel_type != 1 {
                self.transfer_cell_x = c.x.cast_unsigned();
                self.transfer_cell_z = c.z.cast_unsigned();
                self.transfer_edge = if pn.x < c.x {
                    0
                } else if pn.x <= c.x {
                    if pn.z >= c.z { 3 } else { 1 }
                } else {
                    2
                };
            }
            cur = p;
        }
        // Under a cost transform the trip length is the game's own cost, without the path's price.
        let len = if self.step_costs.is_some() {
            self.game_cost_at(goal) - self.game_cost_at(cur)
        } else {
            g.cost - pool[cur as usize].cost
        };
        self.max_trip_length = if len < 0.0 { 0.0 } else { len };
        if self.trip_destination_filter.0 == 0 && self.destination_kind != 3 {
            let (x, z) = (i32::from(g.x), i32::from(g.z));
            if (self.cell_count_x.cast_unsigned() <= x.cast_unsigned()
                || self.cell_count_z.cast_unsigned() <= z.cast_unsigned())
                && let Some(c) = self.world.neighbor_connection_cost(x, z)
            {
                self.max_trip_length += c;
            }
        }
        // Mod site TripGoalCost (no mod: not called).
        if self.world.mods_active() {
            self.max_trip_length = self.mod_commute_cost(self.max_trip_length);
        }
        let Some(r) = self.route.as_mut() else { return };
        r.clear();
        let mut n = Some(goal);
        while let Some(i) = n {
            let node = self.nodes.nodes[i as usize];
            r.push_front(PathFinder_RouteData::new(
                node.x.cast_unsigned().trunc::<u16>(),
                node.z.cast_unsigned().trunc::<u16>(),
                node.travel_type,
            ));
            n = node.parent;
        }
    }

    /// Does nothing if there is no goal or nothing arrived. Volume = `arrived` as f32; type 1 carries
    /// `ceilf(0.8f * volume)` when the `APPLY_TRAFFIC_ORDINANCE` ordinance is on.
    /// From the goal to the root, for each node in the map: a travel type change from its parent at a
    /// transit switch adds the volume to the switch (twice for style 2). The network's traffic grid gets
    /// the volume (added twice for style 2) when the network has a record there and the type counts. The
    /// edge density for key `style 1 << 24 | type << 16 | x << 8 | z` gets round(volume) on [edge to
    /// parent][edge to the previous node], saturating at 65535. Style 2 also writes the reverse key
    /// 1 << 24 the other way. The cost sum grows by arrived * the type's cost. Finally the simulator's
    /// total grows by the sum.
    pub fn apply_traffic(&mut self, style: i32) {
        let Some(goal) = self.goal else { return };
        if self.traffic_arrived == 0 {
            return;
        }
        self.world.enter();
        self.apply_traffic_from(goal, style);
        self.world.leave();
    }

    /// [`Self::apply_traffic`] along the path that ends at `goal`, inside the world's query burst.
    fn apply_traffic_from(&mut self, goal: NodeId, style: i32) {
        let arrived = self.traffic_arrived.cast_unsigned();
        let vol = i64::from(arrived).to_f32_lossy();
        let car_vol = if self.world.carpool_ordinance_on() { (f32::from_bits(0x3f4c_cccd) * vol).ceil() } else { vol };
        let axis = (1i32 << self.cell_shift()) - 1;
        let mut prev_x = self.end_cell_x & axis;
        let mut prev_z = self.end_cell_z & axis;
        let mut sum = 0.0f32;
        let cx = self.cell_count_x.cast_unsigned();
        let cz = self.cell_count_z.cast_unsigned();
        let mut cur = Some(goal);
        while let Some(i) = cur {
            let node = self.nodes.nodes[i as usize];
            let t = node.travel_type;
            let (x, z) = (i32::from(node.x), i32::from(node.z));
            let load = if t == 1 { car_vol } else { vol };
            if cx > x.cast_unsigned() && cz > z.cast_unsigned() {
                let parent = node.parent.map(|p| self.nodes.nodes[p as usize]);
                if let Some(p) = parent
                    && p.travel_type != t
                {
                    let id = self.world.transit_switch_at(x, z);
                    if id != 0 {
                        let amount = if style == 2 { load + load } else { load };
                        self.world.add_transit_switch_traffic(id, amount);
                    }
                }
                let net = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t as usize];
                if self.world.network_info(net, x, z).is_some() && self.world.network_traffic_enabled(t as usize) {
                    let mut v = self.world.network_traffic(net, x, z) + load;
                    if style == 2 {
                        v += load;
                    }
                    self.world.set_network_traffic(net, x, z, v);
                }
                let xz = self.trip_key(0, x, z);
                let key = u32::from(style == 1) << 24 | xz | u32::from(t) << (2 * self.cell_shift());
                let to_parent = match parent {
                    None => {
                        let sr = self.start_rect;
                        if sr.x1 <= x && sr.x2 >= x {
                            if sr.y2 >= z { 3 } else { 1 }
                        } else if sr.x2 >= x {
                            2
                        } else {
                            0
                        }
                    }
                    Some(p) => {
                        if i32::from(p.x) < x {
                            0
                        } else if i32::from(p.x) > x {
                            2
                        } else if i32::from(p.z) >= z {
                            3
                        } else {
                            1
                        }
                    }
                };
                let add = (load + 12582912.0f32).to_bits().wrapping_sub(0x4b40_0000);
                let (px, pz) = (prev_x, prev_z);
                let to_prev = if px < x {
                    0
                } else if px > x {
                    2
                } else if pz >= z {
                    3
                } else {
                    1
                };
                self.world.add_edge_density(key, to_parent, to_prev, add);
                if style == 2 {
                    let key2 = (u32::from(t) << (2 * self.cell_shift())).wrapping_add(xz).wrapping_add(0x0100_0000);
                    self.world.add_edge_density(key2, to_prev, to_parent, add);
                }
                sum += arrived.to_f32_lossy() * self.world.travel_type_cost(t as usize);
            }
            prev_z = z & axis;
            prev_x = x & axis;
            cur = node.parent;
        }
        self.world.add_route_cost(sum);
    }
}

/// Whether `SC4DBG_PF` is set, read once per process instead of on every path search.
fn pf_debug_env() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SC4DBG_PF").is_some())
}

fn pfdbg(line: &str) {
    use std::io::Write;
    if let Some(p) = std::env::var_os("SC4DBG_PF")
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{line}");
    }
}

impl<W: PathWorld> PathFinderState<W> {
    /// Returns 0 for no path, 1 when found (goal set, `do_successful_trip` done), and 2 when out of work
    /// time (`resume_search` set, so the next call resumes the open queue). The timer (in milliseconds)
    /// is an inline dynamic limit timer, destroyed on every return.
    pub fn find_path(&mut self) -> i32 {
        self.world.enter();
        let r = self.find_path_timed();
        self.world.leave();
        r
    }

    /// [`Self::find_path`] inside the world's query burst.
    fn find_path_timed(&mut self) -> i32 {
        let mut timer = PathFinderTimer::start(&self.world, self.max_work_time);
        let dbg_day = if pf_debug_env() { self.world.trace_day() } else { 0 };
        self.trace = (2451625..=2451628).contains(&dbg_day);
        if self.trace {
            pfdbg(&format!(
                "PF start day={dbg_day} reads={} step={} resume={} filter={} start={:?} end={:?} tt={:#x} tt2={:#x} flags={:#x} maxlen={} mwt={}",
                self.world.trace_clock_reads(),
                timer.step,
                self.resume_search,
                self.trip_destination_filter.0,
                self.start_rect,
                self.end_rect,
                self.travel_types,
                self.travel_types_2,
                self.flags,
                self.max_trip_length,
                self.max_work_time
            ));
        }
        if self.trace {
            let hist = self.world.timer_history();
            let mut line = format!("PF heap hist={hist:?} next={} count={}:", self.nodes.next, self.queue.count);
            for s in 1..=self.queue.count as usize {
                if let Some(n) = self.queue.heap[s] {
                    let nd = self.nodes.nodes[n as usize];
                    line.push_str(&format!(
                        " [{s}]n{n}({},{},t{},e{},q{},c{},s{:#x})",
                        nd.x,
                        nd.z,
                        nd.travel_type,
                        nd.edge,
                        nd.queued,
                        nd.closed,
                        self.nodes.scores[n as usize].to_bits()
                    ));
                }
            }
            pfdbg(&line);
        }
        let r = self.find_path_inner(&mut timer);
        if self.trace {
            pfdbg(&format!(
                "PF end r={r} count={} goal={:?}",
                timer.count,
                self.goal.map(|g| self.nodes.nodes[g as usize])
            ));
        }
        timer.finish(&mut self.world);
        // Mod site CommuteTrip (no mod: not called).
        if r != 2 {
            self.world.commute_trip(|| self.mod_commute_trip(r));
        }
        r
    }

    /// Setup: `traffic_arrived` is 0. Without `TripSettings` bit 8, the transfer cell is (-2, -2).
    /// `max_costs[i]` = trip length + start cost (from `starting_costs`, or the simulator's own).
    /// A fresh search (`resume_search` clear): without bit 4 the excluded rect is (-2,-2,-2,-2) and path nodes are released.
    /// The goal is nulled, the per-search fields up to `dropped_types` are zeroed, and
    /// `goal_rect` = `start_rect` + (-4,-4,4,4).
    /// By the goal mode (`trip_destination_filter`): 3 = tables and the heuristic weight; 0 = weight, then
    /// `find_nearest_standard_dest` (none: 0), then tables (bit 4: recalculate node scores); otherwise tables and weight 1.0.
    /// With no `travel_types_2` types, or (without bit 4) no start node, it returns 0.
    /// Loop: pop. `between` is set when the type can't end in a cell (`end_cell_x`-based check on the node's type), or when in the map the network kind there is not in 0xc49. A map cell with a transit switch expands; otherwise `at_goal` is checked. If it is true: the goal is set, the node is pushed, `do_successful_trip` runs, and it returns 1. Only map cells expand. The node is closed (`closed` = 0x100), and the timer is checked every 0x400 of count.
    /// When the queue is empty with bit 2, kind 3 and a route: the node nearest to the end rect (hash-map order, first of equals) becomes the goal, and it returns 1. Otherwise 0.
    fn find_path_inner(&mut self, timer: &mut PathFinderTimer) -> i32 {
        self.traffic_arrived = 0;
        let flags = self.flags;
        if flags & 8 == 0 {
            self.transfer_cell_x = 0xfffe;
            self.transfer_cell_z = 0xfffe;
        }
        let costs = match self.starting_costs {
            Some(c) => c,
            None => self.world.default_starting_costs(),
        };
        for (i, c) in costs.iter().enumerate() {
            self.max_costs[i] = self.max_trip_length + *c;
        }
        if self.resume_search == 0 {
            if flags & 4 == 0 {
                self.excluded_rect = GridRect { x1: -2, y1: -2, x2: -2, y2: -2 };
                // Calls the concrete type's `release_path_nodes`.
                self.release_path_nodes();
            }
            self.goal = None;
            self.over_length = [0; 9];
            self.dropped_types = 0;
        }
        // The transit switch grid and one other grid are fetched here in the original. The port
        // reads the switch grid through `transit_switch_at`, and the other grid's result is unused.
        let mode = self.world.strike_state();
        let mask16 = u32::from(if mode == 1 { self.travel_types & 0x33 } else { self.travel_types });
        let flags2 = self.flags;
        if self.resume_search == 0 {
            let s = self.start_rect;
            self.goal_rect = GridRect {
                x1: s.x1.wrapping_sub(4),
                y1: s.y1.wrapping_sub(4),
                x2: s.x2.wrapping_add(4),
                y2: s.y2.wrapping_add(4),
            };
            match self.trip_destination_filter.0 {
                3 => {
                    self.setup_distance_tables();
                    self.heuristic_weight = self.world.path_heuristic_weight();
                }
                0 => {
                    self.heuristic_weight = self.world.path_heuristic_weight();
                    if !self.find_nearest_standard_dest() {
                        return 0;
                    }
                    self.setup_distance_tables();
                    if flags & 4 != 0 {
                        self.recalculate_node_scores();
                    }
                }
                _ => {
                    self.setup_distance_tables();
                    self.heuristic_weight = f32::from_bits(0x3f80_0000);
                }
            }
            if self.travel_types_2 == 0 {
                return 0;
            }
            if flags & 4 == 0 && !self.create_start_nodes() {
                return 0;
            }
        }
        // The six network traffic grids are fetched here; the port reads them through
        // `network_traffic`.
        self.resume_search = 0;
        let cx = self.cell_count_x.cast_unsigned();
        let cz = self.cell_count_z.cast_unsigned();
        while self.queue.count != 0 {
            let n = self.queue.pop(&mut self.nodes).expect("TripNodePriorityQueue::Pop");
            let node = self.nodes.nodes[n as usize];
            if self.trace {
                pfdbg(&format!(
                    "PF pop n={n} x={} z={} t={} e={} cost={} score={} left={}",
                    node.x,
                    node.z,
                    node.travel_type,
                    node.edge,
                    node.cost,
                    self.nodes.scores[n as usize],
                    self.queue.count
                ));
            }
            let t = node.travel_type as usize;
            let (x, z) = (i32::from(node.x), i32::from(node.z));
            let in_map = cx > x.cast_unsigned() && cz > z.cast_unsigned();
            let ends = self.world.travel_type_ends_in_cell(t);
            let mut between = !ends;
            if ends
                && in_map
                && let Some(info) = self.world.network_info(K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t], x, z)
            {
                between = (0xc49u64 >> (info.kind & 63)) & 1 == 0;
                if self.trace {
                    pfdbg(&format!("PF btw kind={} between={between}", info.kind));
                }
            } else if self.trace {
                pfdbg(&format!("PF btw ends={ends} in_map={in_map} between={between} noinfo"));
            }
            let expand = if in_map && self.world.transit_switch_at(x, z) != 0 {
                true
            } else {
                if self.at_goal(x, z, t.trunc::<i32>(), between) {
                    self.goal = Some(n);
                    self.queue.push(&mut self.nodes, n);
                    self.do_successful_trip();
                    return 1;
                }
                in_map
            };
            if expand {
                self.expand_node(n, mode, mask16, flags, flags2);
            }
            let nd = &mut self.nodes.nodes[n as usize];
            nd.queued = 0;
            nd.closed = 1;
            if self.max_work_time != 0 {
                timer.count = timer.count.wrapping_add(timer.step);
                if timer.count.trailing_zeros() >= 10
                    && (timer.deadline.wrapping_sub(self.world.clock_now()).cast_signed()) < 0
                {
                    timer.timed_out = true;
                    self.resume_search = 1;
                    return 2;
                }
                if timer.timed_out {
                    self.resume_search = 1;
                    return 2;
                }
            }
        }
        if self.flags & 2 != 0 && self.trip_destination_filter.0 == 3 && self.route.is_some() {
            let order = self.nodes.hash_order();
            let Some((&first, rest)) = order.split_first() else { return 0 };
            let er = self.end_rect;
            let at = |s: &Self, i: NodeId| {
                let nd = s.nodes.nodes[i as usize];
                s.distance_to_rectangle(i32::from(nd.x), i32::from(nd.z), er)
            };
            let mut best = first;
            let mut best_d = at(self, first);
            for &nxt in rest {
                let d = at(self, nxt);
                if best_d > d {
                    best = nxt;
                }
                best_d = if d < best_d { d } else { best_d };
            }
            self.goal = Some(best);
            self.do_successful_trip();
            return 1;
        }
        0
    }

    /// Expands a popped map node. From the cell record (`x << 8 | z`): `same` is the nibble `edge` of
    /// the type's word (for types 3, 5, 7, 8 with a parent, the parent's and the node's edge are dropped).
    /// `trans` is the word `type + 9`.
    /// For each direction d: a `same` bit steps into a map neighbor (opposite edge) at the network cost.
    /// If the transit switch has no record of the network, its entry cost is used instead.
    /// Types 1, 2, 4 with a parent need bit `4d + parent edge` of the word `18 + edge`.
    /// An outside neighbor adds the node "between" with step `score - cost`.
    /// The nibble d of `trans` (not 15, and an allowed type of `mask16`) switches type into the neighbor,
    /// at the switch cost or else the new type's network cost.
    /// Then by the record's flag byte: 2 = the tunnel at the cell, when mode != 1: 1 = the other of types 6 / 0
    /// at this cell on all 4 edges (when the nibble is not 0); 4 (unless `TripSettings` bit 0x10) = the ferry
    /// terminal's links. With `TripSettings` bit 8 at the transfer cell, a type 1 step toward edge `transfer_edge` is taken.
    /// Known bug kept ("rail path jumping"): the previous-trip-connection check (word `18 + edge`,
    /// the `priorCarConnectionsPerEntrySide` bytes) runs only for the road types 1, 2, 4, using the mask `0x16`.
    /// Train (3), freight train (5), subway (6), lightrail (7) and monorail (8) skip it, so they can change
    /// level at grade-separated crossings where no real connecting piece exists.
    /// The travel types checked, and the group of words each reads, are the world's
    /// [`PathWorld::prior_policy`]: a mod's policy may check rail types too. The traffic
    /// simulator fills the bits for those types (`full_set_path_node_connection`, `remove_bad_elevated_paths`), a
    /// grouped type in its group's own words ([`PathWorld::rail_prior_word`]) so they never mix with the road word
    /// of the same cell.
    fn expand_node(&mut self, n: NodeId, mode: u32, mask16: u32, flags: u32, flags2: u32) {
        let node = self.nodes.nodes[n as usize];
        let t = node.travel_type as usize;
        let (x, z) = (i32::from(node.x), i32::from(node.z));
        let cx = self.cell_count_x.cast_unsigned();
        let cz = self.cell_count_z.cast_unsigned();
        let in_map = |x: i32, z: i32| cx > x.cast_unsigned() && cz > z.cast_unsigned();
        let cell = self.cell_index(x, z);
        let mut same = (u32::from(self.world.cell_word(cell, t)) >> u32::from((node.edge.wrapping_shl(2)) & 31)) & 0xf;
        let mut trans = u32::from(self.world.cell_word(cell, t + 9));
        // The policy may add travel types to the original's road mask 0x16, and group their words.
        let policy = self.world.prior_policy();
        let turn_check = policy.checks(t) && node.parent.is_some();
        if (0x1a8u64 >> (t & 63)) & 1 != 0
            && let Some(p) = node.parent
        {
            let pe = u32::from(self.nodes.nodes[p as usize].edge);
            same &= !((1u32 << (pe & 31)) | (1u32 << (u32::from(node.edge) & 31)));
        }
        for d in 0..4usize {
            let nx = x.wrapping_add(K_DX[d]);
            let nz = z.wrapping_add(K_DZ[d]);
            if same & 1 != 0 {
                let max = self.max_costs[t];
                if in_map(nx, nz) {
                    let net = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t];
                    let e2 = opposite_edge(d);
                    if let Some(info) = self.world.network_info(net, nx, nz) {
                        let ok = !turn_check || {
                            let cur = self.nodes.nodes[n as usize];
                            let pe = u32::from(self.nodes.nodes[cur.parent.expect("parent") as usize].edge);
                            let w = u32::from(match policy.group_of(t) {
                                Some(_) => self.world.rail_prior_word(cell, t, cur.edge as usize),
                                None => self.world.cell_word(cell, 18 + cur.edge as usize),
                            });
                            (w >> ((4 * d.trunc::<u32>()).wrapping_add(pe) & 31)) & 1 != 0
                        };
                        if ok {
                            let mut c = network_step_cost(&self.world, self.trace, t, net, nx, nz, &info);
                            if self.step_costs.is_some() {
                                c = self.priced_step(c, t, nx, nz);
                            }
                            self.add_trip_node(nx, nz, e2, t.trunc::<u8>(), c, n, max, false);
                        }
                    } else {
                        let sw = self.world.transit_switch_at(nx, nz);
                        if sw != 0 {
                            let c = self.world.transit_switch_entry_cost(sw);
                            self.add_trip_node(nx, nz, e2, t.trunc::<u8>(), c, n, max, false);
                        }
                    }
                } else {
                    let step = self.nodes.scores[n as usize] - self.nodes.nodes[n as usize].cost;
                    self.add_trip_node(x, z, d.trunc::<u8>(), t.trunc::<u8>(), step, n, max, true);
                }
            }
            let t2 = trans & 0xf;
            if t2 != 15 && (mask16 >> t2) & 1 != 0 {
                let t2 = t2 as usize;
                let e2 = opposite_edge(d);
                let sw = self.world.transit_switch_at(nx, nz);
                if sw != 0 {
                    let c = self.world.transit_switch_entry_cost(sw);
                    self.add_trip_node(nx, nz, e2, t2.trunc::<u8>(), c, n, self.max_costs[t2], false);
                } else {
                    let net2 = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[t2];
                    if let Some(info) = self.world.network_info(net2, nx, nz) {
                        let mut c = network_step_cost(&self.world, self.trace, t2, net2, nx, nz, &info);
                        if self.step_costs.is_some() {
                            c = self.priced_step(c, t2, nx, nz);
                        }
                        self.add_trip_node(nx, nz, e2, t2.trunc::<u8>(), c, n, self.max_costs[t2], false);
                    }
                }
            }
            same >>= 1;
            trans >>= 4;
        }
        let cf = self.world.cell_flags(cell);
        if cf != 0 {
            if cf & 2 != 0
                && let Some(ti) = self.world.tunnel_at(self.cell_table_key(cell))
                && (u32::from(ti.travel_type_mask) >> (t & 31)) & 1 != 0
            {
                let e = self.nodes.nodes[n as usize].edge;
                self.add_trip_node(
                    i32::from(ti.other_x),
                    i32::from(ti.other_z),
                    e,
                    t.trunc::<u8>(),
                    ti.travel_costs[t],
                    n,
                    self.max_costs[t],
                    false,
                );
            }
            if mode != 1 {
                if cf & 1 != 0 {
                    let other: usize = if t == 6 { 0 } else { 6 };
                    for e in 0..4u8 {
                        let sh = u32::from(self.nodes.nodes[n as usize].edge.wrapping_shl(2) & 31);
                        if u32::from(self.world.cell_word(cell, t)) >> sh != 0 {
                            self.add_trip_node(x, z, e, other.trunc::<u8>(), 0.0, n, self.max_costs[other], false);
                        }
                    }
                }
                if flags2 & 0x10 == 0
                    && cf & 4 != 0
                    && let Some(ft) = self.world.ferry_terminal_at(self.cell_table_key(cell))
                    && (u32::from(ft.transit_networks.trunc::<u16>()) >> (t & 31)) & 1 != 0
                {
                    for l in &ft.terminal_links {
                        if !cell_in_range(i32::from(l.other_exit_x), i32::from(l.other_exit_z), self.cell_shift()) {
                            continue;
                        }
                        self.add_trip_node(
                            i32::from(l.other_exit_x),
                            i32::from(l.other_exit_z),
                            0,
                            t.trunc::<u8>(),
                            l.length,
                            n,
                            self.max_costs[t],
                            false,
                        );
                    }
                    for l in &ft.neighbor_links {
                        if !cell_in_range(i32::from(l.edge_x), i32::from(l.edge_z), self.cell_shift())
                            || !cell_in_range(i32::from(l.conn_x), i32::from(l.conn_z), self.cell_shift())
                        {
                            continue;
                        }
                        let e =
                            edge_to(i32::from(l.edge_x), i32::from(l.edge_z), i32::from(l.conn_x), i32::from(l.conn_z));
                        self.add_trip_node(
                            i32::from(l.edge_x),
                            i32::from(l.edge_z),
                            e,
                            t.trunc::<u8>(),
                            l.length,
                            n,
                            self.max_costs[t],
                            true,
                        );
                    }
                }
            }
        }
        if flags & 8 != 0 && x.trunc::<u16>() == self.transfer_cell_x && z.trunc::<u16>() == self.transfer_cell_z {
            let e = self.transfer_edge as usize;
            let nx = i32::from(K_DX[e].wrapping_add(x).trunc::<i16>());
            let nz = i32::from(K_DZ[e].wrapping_add(z).trunc::<i16>());
            let between = !in_map(nx, nz);
            self.add_trip_node(nx, nz, edge_to(nx, nz, x, z), 1, 0.0, n, self.max_costs[t], between);
        }
    }

    /// Clears both outputs. With no goal, it is done. From the root: its type and cell (a map cell as two bytes, otherwise the neighbor connection's inner cell). Each next node one step away appends a 2-bit direction (0 x-1, 1 z-1, 2 x+1, 3 z+1) to a run of one type. A type change, or 255 steps, flushes the run as `type | 0x40`, a count, and the packed bytes. Any other step flushes the run and writes `type | 0x80` (when the previous cell is outside the map or has record flag 4), followed by the new cell. The types used are added to the mask.
    pub fn get_compressed_route(&self, out: &mut Vec<u8>, types: &mut u32) {
        out.clear();
        *types = 0;
        let Some(goal) = self.goal else { return };
        let pool = &self.nodes.nodes;
        let mut path: Vec<NodeId> = Vec::new();
        let mut c = Some(goal);
        while let Some(i) = c {
            path.push(i);
            c = pool[i as usize].parent;
        }
        path.reverse();
        let world = &self.world;
        let cx = self.cell_count_x.cast_unsigned();
        let cz = self.cell_count_z.cast_unsigned();
        let in_map = |x: i32, z: i32| cx > x.cast_unsigned() && cz > z.cast_unsigned();
        // The int outputs of GetNeighborConnectionInnerCell land on stack bytes the original
        // reuses (l312 starts zeroed, l320/l340 hold earlier bytes); they are only read unwritten
        // when it returns -1, and start at 0 here.
        let (mut ox, mut oz) = (0i32, 0i32);
        let mut push_cell = |out: &mut Vec<u8>, x: i32, z: i32| {
            if in_map(x, z) {
                out.push(x.trunc::<u8>());
                out.push(z.trunc::<u8>());
            } else {
                world.neighbor_connection_inner_cell(x, z, &mut ox, &mut oz);
                out.push(ox.trunc::<u8>());
                out.push(oz.trunc::<u8>());
            }
        };
        let flush = |out: &mut Vec<u8>, ty: u8, run: u8, buf: &[u8; 256]| {
            out.push(ty | 0x40);
            out.push(run);
            let k = (run >> 2) as usize + 1 - usize::from((run & 3) < 1);
            out.extend_from_slice(&buf[..k]);
        };
        let root = pool[path[0] as usize];
        out.push(root.travel_type);
        *types |= 1u32 << (root.travel_type & 31);
        push_cell(out, i32::from(root.x), i32::from(root.z));
        let mut buf = [0u8; 256];
        let mut run: u8 = 0;
        let mut ty = root.travel_type;
        let mut prev = root;
        for &i in &path[1..] {
            let cur = pool[i as usize];
            let dx = (cur.x.cast_unsigned()).wrapping_sub(prev.x.cast_unsigned());
            let dz = (cur.z.cast_unsigned()).wrapping_sub(prev.z.cast_unsigned());
            let dir = match (dx, dz) {
                (0, 1) => Some(3u8),
                (0, 0xffff) => Some(1),
                (1, 0) => Some(2),
                (0xffff, 0) => Some(0),
                _ => None,
            };
            if let Some(dir) = dir {
                if run == 255 || cur.travel_type != ty {
                    if run != 0 {
                        flush(out, ty, run, &buf);
                    }
                    ty = cur.travel_type;
                    *types |= 1u32 << (ty & 31);
                    run = 0;
                }
                let sh = (run << 1) & 6;
                if sh == 0 {
                    buf[(run >> 2) as usize] = dir;
                } else {
                    buf[(run >> 2) as usize] |= dir << sh;
                }
                run += 1;
            } else {
                if run != 0 {
                    flush(out, ty, run, &buf);
                    run = 0;
                }
                let (px, pz) = (i32::from(prev.x), i32::from(prev.z));
                let flag = if in_map(px, pz) { (world.cell_flags(self.cell_index(px, pz)) << 5) & 0x80 } else { 0x80 };
                out.push(flag | cur.travel_type);
                push_cell(out, i32::from(cur.x), i32::from(cur.z));
                ty = cur.travel_type;
                *types |= 1u32 << (ty & 31);
            }
            prev = cur;
        }
        if run != 0 {
            flush(out, ty, run, &buf);
        }
    }
}

/// Path finder component, implementing the `PathFinderInterface` interface over the live game.
pub struct PathFinder {
    pub ref_count: framework::refcount::RefCount,
    pub s: RefCell<PathFinderState<LiveWorld>>,
    /// The route deque the caller shares through `set_route_info`. A successful search fills the state's
    /// own route, which then moves into this deque.
    route_info: RefCell<Option<Rc<RefCell<VecDeque<PathFinder_RouteData>>>>>,
}

impl PathFinder {
    /// Creates the component; see [`PathFinderState::new`].
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            ref_count: framework::refcount::RefCount::new(0),
            s: RefCell::new(PathFinderState::new()),
            route_info: RefCell::new(None),
        })
    }

    /// The traffic simulator pointer, which the traffic simulator writes after the path finder is
    /// created.
    pub fn set_traffic_sim(&self, sim: Weak<dyn PathFinderTrafficSim>) {
        self.s.borrow_mut().world.set_sim(sim);
    }
}

impl Drop for TripNodeHashMap {
    /// Frees every block of the hash map, then the vector. The Vecs free themselves.
    fn drop(&mut self) {}
}

impl Drop for PathFinder {
    /// Drops the queue vector and the two distance vectors after the hash map. The fields free themselves.
    fn drop(&mut self) {}
}

impl Object for PathFinder {
    // Interface query: the interface IDs 1 and 0xaa0db766 return this, with AddRef, and true. AddRef increments the count and returns it. Release: a count of 2 or more is decremented and returned. Otherwise, shutdown runs if initialized, the object is destroyed, and it returns 0. The memory is owned by this `Rc`.
    framework::interfaces! { PathFinder [ref_count => |o| if o.s.borrow().initialized { PathFinderInterface::shutdown(o); }] {
        dyn Object,
        dyn PathFinderInterface,
    } }
}

impl PathFinderInterface for PathFinder {
    /// Returns false if already initialized. Otherwise it sets the flag, reads the cell counts from the city (`CellCountX`, `CellCountZ`), sets up the tables (see [`PathFinderState::init_tables`]), and returns true.
    fn init(&self) -> bool {
        if self.s.borrow().initialized {
            return false;
        }
        self.s.borrow_mut().initialized = true;
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        self.s.borrow_mut().init_tables(cx, cz);
        true
    }
    /// Returns false if not initialized. Otherwise it clears the flag, releases the path nodes (dispatched virtually; this is the final class), and nulls the table bases (the vectors stay). Returns true.
    fn shutdown(&self) -> bool {
        let mut s = self.s.borrow_mut();
        if !s.initialized {
            return false;
        }
        s.initialized = false;
        s.release_path_nodes();
        s.dist_bound = false;
        true
    }
    /// ORs `a` into the trip settings bits (`flags`).
    fn set_flag(&self, flag_bits: PathFinder_TripSettings) {
        self.s.borrow_mut().flags |= flag_bits.0;
    }
    /// Clears the given trip-settings flag bits.
    fn clear_flag(&self, flag_bits: PathFinder_TripSettings) {
        self.s.borrow_mut().flags &= !flag_bits.0;
    }
    /// Clears all trip-settings flags.
    fn clear_all_flags(&self) {
        self.s.borrow_mut().flags = 0;
    }
    /// Stores the route-info queue: a successful search fills it from then on (none: no route).
    fn set_route_info(&self, route_queue: Option<Rc<RefCell<VecDeque<PathFinder_RouteData>>>>) {
        let mut s = self.s.borrow_mut();
        if route_queue.is_some() {
            s.route.get_or_insert_with(VecDeque::new);
        } else {
            s.route = None;
        }
        *self.route_info.borrow_mut() = route_queue;
    }
    /// Sets the trip destination filter.
    fn set_trip_destination_filter(&self, destination_filter: PathFinder_TripDestinationFilter) {
        self.s.borrow_mut().trip_destination_filter = destination_filter;
    }
    /// Sets the given destination flag bits.
    fn set_destination_flag(&self, destination_flag: PathFinder_DestinationFlag) {
        let mut s = self.s.borrow_mut();
        s.destination_flags = (destination_flag.0 | u32::from(s.destination_flags)).trunc::<u8>();
    }
    /// Clears the given destination flag bits.
    fn clear_destination_flag(&self, destination_flag: PathFinder_DestinationFlag) {
        let mut s = self.s.borrow_mut();
        s.destination_flags = (!destination_flag.0 & u32::from(s.destination_flags)).trunc::<u8>();
    }
    /// Clears all destination flags.
    fn clear_all_destination_flags(&self) {
        self.s.borrow_mut().destination_flags = 0;
    }
    /// Sets the given travel-type flag bit in the primary mask. When `a1` is true, it is also set in the secondary mask.
    fn set_travel_type_flag(&self, travel_type_flag: TrafficSimulator_TravelTypeFlag, also_secondary: bool) {
        let mut s = self.s.borrow_mut();
        s.travel_types |= travel_type_flag.0.trunc::<u16>();
        if also_secondary {
            s.travel_types_2 |= travel_type_flag.0.trunc::<u16>();
        }
    }
    /// Clears the given travel-type flag bit from both masks.
    fn clear_travel_type_flag(&self, travel_type_flag: TrafficSimulator_TravelTypeFlag) {
        let mut s = self.s.borrow_mut();
        s.travel_types &= (!travel_type_flag.0).trunc::<u16>();
        s.travel_types_2 &= (!travel_type_flag.0).trunc::<u16>();
    }
    /// Clears all travel-type flags in both masks.
    fn clear_all_travel_type_flags(&self) {
        let mut s = self.s.borrow_mut();
        s.travel_types = 0;
        s.travel_types_2 = 0;
    }
    /// Copies in the nine starting cost values.
    fn set_starting_cost_array(&self, starting_costs: Option<&[f32; 9]>) {
        self.s.borrow_mut().starting_costs = starting_costs.copied();
    }
    /// Sets the maximum trip length.
    fn set_max_trip_length(&self, max_length: f32) {
        self.s.borrow_mut().max_trip_length = max_length;
    }
    /// Sets the traffic density.
    fn set_traffic_density(&self, density: u32) {
        self.s.borrow_mut().traffic_density = density;
    }
    /// Sets the start rectangle.
    fn set_start_rect(&self, rect: GridRect<i32>) {
        self.s.borrow_mut().start_rect = rect;
    }
    /// Sets the end rectangle.
    fn set_end_rect(&self, rect: GridRect<i32>) {
        self.s.borrow_mut().end_rect = rect;
    }
    /// Sets the maximum work time.
    fn set_max_work_time(&self, max_time: u32) {
        self.s.borrow_mut().max_work_time = max_time;
    }
    /// Resets the search-state byte to zero.
    fn reset(&self) {
        self.s.borrow_mut().resume_search = 0;
    }
    /// Runs the path search; see [`PathFinderState::find_path`]. A found trip's route moves into the
    /// shared route deque (whose old contents land in the state's buffer, cleared before its next use).
    fn find_path(&self) -> i32 {
        let mut s = self.s.borrow_mut();
        let r = s.find_path();
        if r == 1
            && let Some(shared) = self.route_info.borrow().as_ref()
            && let Some(route) = s.route.as_mut()
        {
            std::mem::swap(&mut *shared.borrow_mut(), route);
        }
        r
    }
    /// Returns the traffic-arrived count.
    fn get_traffic_arrived(&self) -> i32 {
        self.s.borrow().traffic_arrived
    }
    /// Returns the trip length.
    fn get_trip_length(&self) -> f32 {
        self.s.borrow().max_trip_length
    }
    /// Returns the trip length scaled by the simulator's display scale.
    fn get_trip_length_scaled_for_display(&self) -> f32 {
        let s = self.s.borrow();
        let len = s.max_trip_length;
        s.world.trip_scale_for_display() * len
    }
    /// Returns the end cell coordinates.
    fn get_end_cell(&self, out_x: &mut i32, out_z: &mut i32) {
        let s = self.s.borrow();
        *out_x = s.end_cell_x;
        *out_z = s.end_cell_z;
    }
    /// Returns the goal's travel type, or 0 if there is no goal.
    fn get_last_travel_type(&self) -> i32 {
        let s = self.s.borrow();
        match s.goal {
            None => 0,
            Some(g) => i32::from(s.nodes.nodes[g as usize].travel_type),
        }
    }
    /// Applies traffic along the found path; see [`PathFinderState::apply_traffic`].
    fn apply_traffic(&self, style: PathFinder_TrafficApplicationStyle) {
        self.s.borrow_mut().apply_traffic(style.0.cast_signed());
    }
    /// Reports whether the trip was reversible; see [`PathFinderState::was_trip_reversible`].
    fn was_trip_reversible(&self) -> bool {
        self.s.borrow().was_trip_reversible()
    }
    /// Releases the path nodes; see [`PathFinderState::release_path_nodes`].
    fn release_path_nodes(&self) {
        self.s.borrow_mut().release_path_nodes();
    }
    /// Retrieves the compressed route; see [`PathFinderState::get_compressed_route`].
    fn get_compressed_route(&self, out_values: &mut Vec<u8>, out_compressed_route: &mut u32) {
        self.s.borrow().get_compressed_route(out_values, out_compressed_route);
    }
    /// Start rectangle, read from the request record (`start_rect`).
    fn raw_start_rect(&self) -> GridRect<i32> {
        self.s.borrow().start_rect
    }
    /// Goal travel type, read from the goal record's `travel_type`. A null goal is not guarded and
    /// crashes.
    fn raw_goal_travel_type(&self) -> u8 {
        let s = self.s.borrow();
        let g = s.goal.expect("cSC4PathFinder +0x18 null (the original crashes)");
        s.nodes.nodes[g as usize].travel_type
    }
    /// Raw travel-type masks, read from `travel_types` and `travel_types_2`.
    fn raw_travel_types(&self) -> (u16, u16) {
        let s = self.s.borrow();
        (s.travel_types, s.travel_types_2)
    }
    fn set_raw_travel_types(&self, a: u16, b: u16) {
        let mut s = self.s.borrow_mut();
        s.travel_types = a;
        s.travel_types_2 = b;
    }
    /// Raw starting cost values, read from `starting_costs`.
    fn raw_starting_costs(&self) -> Option<[f32; 9]> {
        self.s.borrow().starting_costs
    }
    /// Raw transfer cell fields: `transfer_cell_x`, `transfer_cell_z` and `transfer_edge`.
    fn raw_f112(&self) -> (u16, u16, u8) {
        let s = self.s.borrow();
        (s.transfer_cell_x, s.transfer_cell_z, s.transfer_edge)
    }
    fn set_raw_f112(&self, v: (u16, u16, u8)) {
        let mut s = self.s.borrow_mut();
        (s.transfer_cell_x, s.transfer_cell_z, s.transfer_edge) = v;
    }
}

/// The path-finder view of the traffic simulator, reached through the simulator pointer (`traffic_sim`).
/// Fields are read directly. `get_max_trip_capacity` and `trip_scale_for_display` go through the trait;
/// the other functions call the implementations in `traffic_simulator.rs` directly.
impl PathFinderTrafficSim for TrafficSimulator {
    /// Counter array of four unsigned values. Two of the entries are the two halves of `f324`.
    /// Callers only pass bits 0..3 of the index.
    fn destination_count(&self, kind: usize) -> u32 {
        match kind {
            0 => self.commute_count_0().cast_unsigned(),
            1 => self.commute_count_1().cast_unsigned(),
            2 => self.commute_counts_2_3().trunc::<u32>(),
            3 => (self.commute_counts_2_3() >> 32) as u32,
            _ => panic!("cSC4TrafficSimulator +0x31c[{kind}]: past the four counters"),
        }
    }
    /// Destination flag grid, indexed `[x + 1][z + 1]`.
    fn destination_flags(&self, xi: usize, zi: usize) -> u8 {
        self.commute_bits_grid.borrow()[xi][zi]
    }
    /// Reads the u16 at word index `word` of the cell record `cell`. Words 0..8 come from the start of the
    /// record, words 9..17 from the middle, words 18..21 from the trailing bytes (little endian),
    /// and word 22 from the last two bytes. No records exist before init, so reading then is a
    /// null read.
    fn cell_word(&self, cell: usize, word: usize) -> u16 {
        let recs = self.cell_path_records.borrow();
        let r: &CellPathRecord =
            &recs.as_ref().expect("cSC4TrafficSimulator +0x98: no cell records (null in the original)")[cell];
        match word {
            0..=8 => r.connection_masks[word],
            9..=17 => r.edge_transitions[word - 9],
            18..=21 => {
                let k = 2 * (word - 18);
                u16::from_le_bytes([r.prior_bits[k], r.prior_bits[k + 1]])
            }
            22 => u16::from_le_bytes([r.flags, r.byte_2d]),
            _ => panic!("cSC4TrafficSimulator +0x98: word {word} past the 0x2e-byte record"),
        }
    }
    fn prior_policy(&self) -> crate::traffic_simulator::prior_groups::PriorPolicy {
        self.prior_policy.get()
    }
    fn rail_prior_word(&self, cell: usize, travel_type: usize, edge: usize) -> u16 {
        let group = self.prior_policy.get().group_of(travel_type).expect("a grouped travel type");
        self.rail_prior_bits.borrow().as_ref().expect("rail prior bits allocated with the records")[cell][group][edge]
    }
    /// Flag byte of the cell record.
    fn cell_flags(&self, cell: usize) -> u8 {
        self.cell_path_records
            .borrow()
            .as_ref()
            .expect("cSC4TrafficSimulator +0x98: no cell records (null in the original)")[cell]
            .flags
    }
    /// Trip scale for display, obtained from the traffic simulator.
    fn trip_scale_for_display(&self) -> f32 {
        <TrafficSimulator as TrafficSimulatorInterface>::get_trip_scale_for_display(self)
    }
    /// Maximum trip capacity for the given holder and kind, dispatched through the trait.
    /// The int result is reinterpreted as unsigned. Used by the destination capacity check.
    fn get_max_trip_capacity(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, kind: u32) -> u32 {
        (<TrafficSimulator as TrafficSimulatorInterface>::get_max_trip_capacity(self, holder, kind)).cast_unsigned()
    }
    /// Used trip capacity for the given holder and kind. A null holder is not guarded and crashes. Called directly by the destination capacity check.
    fn get_used_trip_capacity(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, kind: u32) -> u32 {
        let h =
            holder.expect("cSC4TrafficSimulator::GetUsedTripCapacity: null cISCPropertyHolder (the original crashes)");
        TrafficSimulator::get_used_trip_capacity(self, &**h, kind).cast_unsigned()
    }
    fn get_neighbor_pool_property_holder(
        &self,
        travel_type: i32,
        x: i32,
        z: i32,
    ) -> Option<Rc<dyn PropertyHolderInterface>> {
        TrafficSimulator::get_neighbor_pool_property_holder(self, travel_type, x, z)
    }
    /// Reads the entry at `begin + 8 * position` of one of the four edge vectors. The vector is null only if it was never allocated at position 0, and then it is empty.
    /// The float at offset 4 of the 8-byte entry is the `f4` field (u32) of [`crate::traffic_simulator::NeighborEdgeEntry`].
    fn get_traffic_neighbor_connection(&self, x: i32, z: i32) -> Option<f32> {
        let (edge, pos) = TrafficSimulator::get_traffic_neighbor_connection(self, x, z);
        let v = self.neighbor_edges[edge].borrow();
        if v.is_empty() && pos == 0 {
            return None;
        }
        let e = v.get(pos).expect(
            "cSC4TrafficSimulator::GetTrafficNeighborConnection: past the edge vector (the original reads past it)",
        );
        Some(f32::from_bits(e.capacity_bits))
    }
    /// Reads the record's float at offset 0, the kind byte at offset 5 and the float at offset 8.
    fn get_network_info(&self, network: u32, x: i32, z: i32) -> Option<PathFinderNetworkInfo> {
        self.with_network_info(network.cast_signed(), x, z, |n| {
            let n = n.borrow();
            PathFinderNetworkInfo {
                congestion_scale: n.capacity_inverse,
                kind: n.network_type,
                extra_step_cost: n.damage_penalty,
            }
        })
    }
    /// Writes the `[x + 1][z + 1]` entry of the field at offset 0x80.
    fn set_destination_flags(&self, xi: usize, zi: usize, v: u8) {
        self.commute_bits_grid.borrow_mut()[xi][zi] = v;
    }
    /// Writes the u32 slot at offset 0x31c + 4 * kind.
    fn set_destination_count(&self, kind: usize, v: u32) {
        match kind {
            0 => self.put_commute_count_0(v.cast_signed()),
            1 => self.put_commute_count_1(v.cast_signed()),
            2 => self.put_commute_counts_2_3((self.commute_counts_2_3() & !0xffff_ffff) | u64::from(v)),
            3 => self.put_commute_counts_2_3((self.commute_counts_2_3() & 0xffff_ffff) | u64::from(v) << 32),
            _ => panic!("cSC4TrafficSimulator +0x31c[{kind}]: past the four counters"),
        }
    }
    /// Returned as a copy. Nothing writes this `float[9]` at offset 0xee0 while the path finder reads it.
    fn default_starting_costs(&self) -> [f32; 9] {
        *self.initial_costs_ee0.borrow()
    }
    /// Reads the u32 at offset 0xea8.
    fn start_ring_count(&self) -> u32 {
        self.value_ea8()
    }
    /// Walks the ferry-terminal list in order. Each terminal's second end is at offsets 0x12 and 0x13 (`f0[2]`, `f0[3]`), its networks are the u16 at offset 0x1c (`fc`), and its ferry neighbour links at offset 0x28 each yield the fields at offsets 0x0, 0x2 and 0x8.
    fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> {
        self.ferry_terminals
            .borrow()
            .iter()
            .map(|t| PathFinderNeighborConnection {
                x: t.end_cells[2],
                z: t.end_cells[3],
                travel_mask: t.transit_networks.trunc::<u16>(),
                entries: t.neighbor_links.iter().map(|l| (l.conn_x, l.conn_z, l.length)).collect(),
            })
            .collect()
    }
    /// Reads the u32 grid at `[x][z]` from the grid data of the object at offset 0x890, via slot 27 (offset 0xd8).
    fn transit_switch_at(&self, x: i32, z: i32) -> u32 {
        // Borrowed, not cloned: this runs several times per A* node, and the Rc inc/dec is pure overhead.
        let slot = self.transit_switch_key_grid.borrow();
        let g = slot.as_ref().expect("cSC4TrafficSimulator +0x890: no transit switch grid (null in the original)");
        let rows = g.get_grid_data();
        rows[x.wrap::<usize>()][z.wrap::<usize>()].get()
    }
    /// Looks up the transit switch for `id` in the map at offset 0x8a0, inserting an empty one if absent. Then adds `amount` to its float at offset 8.
    fn add_transit_switch_traffic(&self, id: u32, amount: f32) {
        let mut m = self.transit_switches.borrow_mut();
        let ts = m.get_or_insert_with(id, TransitSwitch::default);
        ts.traffic_load_bits = (amount + f32::from_bits(ts.traffic_load_bits)).to_bits();
    }
    /// Reads the `bool[9]` flag array at offset 0xe8c.
    fn network_traffic_enabled(&self, travel_type: usize) -> bool {
        self.travel_type_traffic_flags.borrow()[travel_type]
    }
    /// Reads the float grid at `[x][z]` from the grid data of network `n` (the entry in the list at offset 0x298), via slot 27.
    fn network_traffic(&self, network: u32, x: i32, z: i32) -> f32 {
        let grids = self.traffic_grids.borrow();
        let rows = grids[network as usize].get_grid_data();
        rows[x.wrap::<usize>()][z.wrap::<usize>()].get()
    }
    /// Writes that cell.
    fn set_network_traffic(&self, network: u32, x: i32, z: i32, v: f32) {
        let grids = self.traffic_grids.borrow();
        let rows = grids[network as usize].get_grid_data();
        rows[x.wrap::<usize>()][z.wrap::<usize>()].set(v);
    }
    /// Looks up the edge density for `key` in the map at offset 0x2c0, inserting a zeroed entry if absent. Passes its 4x4 array of u16 (at offset 0x22) to `f` for mutation.
    fn with_edge_density(&self, key: u32, f: &mut dyn FnMut(&mut [[u16; 4]; 4])) {
        let mut m = self.edge_densities.borrow_mut();
        let d = m.get_or_insert_with(key, TrafficEdgeDensity::default);
        f(&mut d.grid_22);
    }
    /// Reads the `float[9]` at offset 0xdfc, indexed by travel type.
    fn travel_type_cost(&self, travel_type: usize) -> f32 {
        self.travel_mode_costs.borrow()[travel_type]
    }
    /// Reads the f64 at offset 0x958.
    fn trip_cost_total(&self) -> f64 {
        self.route_cost_sum()
    }
    /// Writes the f64 at offset 0x958.
    fn set_trip_cost_total(&self, v: f64) {
        self.put_route_cost_sum(v);
    }
    fn transit_switch_entry_cost(&self, id: u32) -> f32 {
        TrafficSimulator::transit_switch_entry_cost(self, id)
    }
    fn get_neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32 {
        TrafficSimulator::get_neighbor_connection_inner_cell(self, x, z, ox, oz)
    }
    /// Read as a u32 at offset 0x96c. Every writer stores a full int, so the value is the zero-extended u8 read back.
    fn f96c(&self) -> u32 {
        u32::from(self.strike_state())
    }
    /// Reads the `bool[9]` at offset 0xe95.
    fn travel_type_ends_in_cell(&self, travel_type: usize) -> bool {
        self.travel_type_flags_e95.borrow()[travel_type]
    }
    /// Reads the f32 at offset 0xf60.
    fn path_heuristic_weight(&self) -> f32 {
        self.value_f60()
    }
    /// Finds the tunnel for `key` in the map at offset 0x170. The stored value has two bytes at offsets 0x14 and 0x15, a mask at 0x16, and floats at 0x18.
    fn tunnel_at(&self, key: u32) -> Option<crate::traffic_simulator::TunnelInfo> {
        self.tunnels.borrow().get(&key).cloned()
    }
    /// Finds the ferry terminal whose first end has the key `key`, and copies out what the search reads:
    /// its travel types and its links, without their routes and use counters.
    fn ferry_terminal_at(&self, key: u32) -> Option<PathFerryTerminal> {
        let i = *self.ferry_by_first_end.borrow().get(&key)?;
        let terminals = self.ferry_terminals.borrow();
        let t = &terminals[i];
        Some(PathFerryTerminal {
            transit_networks: t.transit_networks,
            terminal_links: t
                .terminal_links
                .iter()
                .map(|l| PathFerryLink { other_exit_x: l.other_exit_x, other_exit_z: l.other_exit_z, length: l.length })
                .collect(),
            neighbor_links: t
                .neighbor_links
                .iter()
                .map(|l| PathFerryNeighborLink {
                    conn_x: l.conn_x,
                    conn_z: l.conn_z,
                    edge_x: l.edge_x,
                    edge_z: l.edge_z,
                    length: l.length,
                })
                .collect(),
        })
    }
}

/// Test fakes of [`PathFinderTrafficSim`] implement only what their scenario reads:
/// `unused_sim_methods!(a b ...)` writes the listed methods as `unreachable!()`.
#[cfg(test)]
macro_rules! unused_sim_methods {
    ($($m:ident)*) => { $( unused_sim_methods!(@one $m); )* };
    (@one destination_count) => { fn destination_count(&self, _: usize) -> u32 { unreachable!() } };
    (@one destination_flags) => { fn destination_flags(&self, _: usize, _: usize) -> u8 { unreachable!() } };
    (@one cell_word) => { fn cell_word(&self, _: usize, _: usize) -> u16 { unreachable!() } };
    (@one rail_prior_word) => { fn rail_prior_word(&self, _: usize, _: usize, _: usize) -> u16 { unreachable!() } };
    (@one cell_flags) => { fn cell_flags(&self, _: usize) -> u8 { unreachable!() } };
    (@one trip_scale_for_display) => { fn trip_scale_for_display(&self) -> f32 { unreachable!() } };
    (@one get_max_trip_capacity) => {
        fn get_max_trip_capacity(&self, _: Option<&Rc<dyn PropertyHolderInterface>>, _: u32) -> u32 { unreachable!() }
    };
    (@one get_used_trip_capacity) => {
        fn get_used_trip_capacity(&self, _: Option<&Rc<dyn PropertyHolderInterface>>, _: u32) -> u32 { unreachable!() }
    };
    (@one get_neighbor_pool_property_holder) => {
        fn get_neighbor_pool_property_holder(&self, _: i32, _: i32, _: i32) -> Option<Rc<dyn PropertyHolderInterface>> { unreachable!() }
    };
    (@one get_traffic_neighbor_connection) => {
        fn get_traffic_neighbor_connection(&self, _: i32, _: i32) -> Option<f32> { unreachable!() }
    };
    (@one get_network_info) => {
        fn get_network_info(&self, _: u32, _: i32, _: i32) -> Option<PathFinderNetworkInfo> { unreachable!() }
    };
    (@one set_destination_flags) => { fn set_destination_flags(&self, _: usize, _: usize, _: u8) { unreachable!() } };
    (@one set_destination_count) => { fn set_destination_count(&self, _: usize, _: u32) { unreachable!() } };
    (@one default_starting_costs) => { fn default_starting_costs(&self) -> [f32; 9] { unreachable!() } };
    (@one start_ring_count) => { fn start_ring_count(&self) -> u32 { unreachable!() } };
    (@one neighbor_connections) => { fn neighbor_connections(&self) -> Vec<PathFinderNeighborConnection> { unreachable!() } };
    (@one transit_switch_at) => { fn transit_switch_at(&self, _: i32, _: i32) -> u32 { unreachable!() } };
    (@one add_transit_switch_traffic) => { fn add_transit_switch_traffic(&self, _: u32, _: f32) { unreachable!() } };
    (@one network_traffic_enabled) => { fn network_traffic_enabled(&self, _: usize) -> bool { unreachable!() } };
    (@one network_traffic) => { fn network_traffic(&self, _: u32, _: i32, _: i32) -> f32 { unreachable!() } };
    (@one set_network_traffic) => { fn set_network_traffic(&self, _: u32, _: i32, _: i32, _: f32) { unreachable!() } };
    (@one with_edge_density) => {
        fn with_edge_density(&self, _: u32, _: &mut dyn FnMut(&mut [[u16; 4]; 4])) { unreachable!() }
    };
    (@one travel_type_cost) => { fn travel_type_cost(&self, _: usize) -> f32 { unreachable!() } };
    (@one trip_cost_total) => { fn trip_cost_total(&self) -> f64 { unreachable!() } };
    (@one set_trip_cost_total) => { fn set_trip_cost_total(&self, _: f64) { unreachable!() } };
    (@one transit_switch_entry_cost) => { fn transit_switch_entry_cost(&self, _: u32) -> f32 { unreachable!() } };
    (@one get_neighbor_connection_inner_cell) => {
        fn get_neighbor_connection_inner_cell(&self, _: i32, _: i32, _: &mut i32, _: &mut i32) -> i32 { unreachable!() }
    };
    (@one f96c) => { fn f96c(&self) -> u32 { unreachable!() } };
    (@one travel_type_ends_in_cell) => { fn travel_type_ends_in_cell(&self, _: usize) -> bool { unreachable!() } };
    (@one path_heuristic_weight) => { fn path_heuristic_weight(&self) -> f32 { unreachable!() } };
    (@one tunnel_at) => { fn tunnel_at(&self, _: u32) -> Option<crate::traffic_simulator::TunnelInfo> { unreachable!() } };
    (@one ferry_terminal_at) => {
        fn ferry_terminal_at(&self, _: u32) -> Option<PathFerryTerminal> { unreachable!() }
    };
}

mod mod_hooks;
mod world;
pub use mod_hooks::mod_edge_density;
pub use world::{LiveDest, LiveWorld, PathFerryLink, PathFerryNeighborLink, PathFerryTerminal, PathWorld};

/// A search over a world that can move to another thread can move with it: the state holds no shared
/// or thread-bound handle of its own.
#[allow(dead_code, reason = "a compile-time check, never called")]
fn state_is_send<W: PathWorld + Send>(state: PathFinderState<W>) -> impl Send {
    state
}

#[cfg(test)]
mod tests_ctor_values;

#[cfg(test)]
mod tests_find_path_and_route;

#[cfg(test)]
mod tests_commute_corners {
    use super::*;

    const CX: i32 = 6;
    const CZ: i32 = 5;
    const WEST: GridRect<i32> = GridRect { x1: -1, y1: 1, x2: -1, y2: 1 };
    const EAST: GridRect<i32> = GridRect { x1: CX, y1: 1, x2: CX, y2: 1 };
    const NORTH: GridRect<i32> = GridRect { x1: 2, y1: -1, x2: 2, y2: -1 };
    const SOUTH: GridRect<i32> = GridRect { x1: 2, y1: CZ, x2: 2, y2: CZ };

    /// A matrix a mod may publish (west and east starts end west or east, north and south starts end north or
    /// south). A test fixture only: the engine holds no such constant.
    const FIXTURE_MATRIX: [u8; 4] = [0b0101, 0b1010, 0b0101, 0b1010];

    fn blocked(start: &GridRect<i32>, x: i32, z: i32) -> bool {
        commute_edge_blocked(&FIXTURE_MATRIX, start, CX, CZ, x, z)
    }

    /// Every start edge refuses the neighbor cells of both adjacent edges, which covers all four corners.
    #[test]
    fn all_four_corners_are_blocked() {
        // NW: West start to North row, North start to West column.
        assert!(blocked(&WEST, 0, -1) && blocked(&NORTH, -1, 0));
        // NE: East start to North row, North start to East column.
        assert!(blocked(&EAST, 0, -1) && blocked(&NORTH, CX, 0));
        // SW: West start to South row, South start to West column.
        assert!(blocked(&WEST, 0, CZ) && blocked(&SOUTH, -1, 0));
        // SE: East start to South row, South start to East column.
        assert!(blocked(&EAST, 0, CZ) && blocked(&SOUTH, CX, 0));
    }

    /// Opposite-edge pairs and inner cells are never blocked.
    #[test]
    fn opposite_edges_and_inner_cells_stay_allowed() {
        assert!(!blocked(&WEST, CX, 2) && !blocked(&EAST, -1, 2));
        assert!(!blocked(&NORTH, 2, CZ) && !blocked(&SOUTH, 2, -1));
        assert!(!blocked(&WEST, 3, 3) && !blocked(&NORTH, 3, 3));
    }

    /// A start inside the map never triggers the filter.
    #[test]
    fn inner_start_is_never_blocked() {
        let inner = GridRect { x1: 2, y1: 2, x2: 3, y2: 3 };
        assert!(!blocked(&inner, -1, -1) && !blocked(&inner, CX, CZ));
    }
}

#[cfg(test)]
mod tests_commute_edges;

#[cfg(test)]
mod tests_curve_cache;

#[cfg(test)]
mod tests_node_pool_clear;

#[cfg(test)]
mod tests_node_index;

#[cfg(test)]
mod tests_trip_keys_and_queue;

#[cfg(test)]
mod tests_search_steps;

#[cfg(test)]
mod tests_find_path_outcomes;

#[cfg(test)]
mod tests_step_costs;
