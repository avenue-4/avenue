//! Traffic simulator. Holds the struct layout, constructor and destructor, interface query and reference counting, loading of tunable values, travel strategy updates, and the traffic source iterator reset. The remaining methods are added in later sections.
//! The static initializer also sets up shared header constants (percentages, zero and one vectors, colour-to-luminance and colour ARGB8 tables). Those are kept once, in the module that owns their types.
//! Layout is 4368 bytes. Each field name carries its byte offset, in declaration order. Fields are wrapped in `Cell`/`RefCell`, so methods take `&self`. Members used only by later work take their types from the layout. Nested structs whose contents are not yet known stay empty until needed.
//! Unlike an uninitialised allocation, all fields start zeroed.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::atomic::AtomicU32;

use ::av_lib::cell_key::CellKey;
use ::av_lib::load_save_help::{LoadError, MAX_VECTOR_COUNT};
use av_iface::types::ResponseCurve;
use av_iface::*;
use framework::libcxx::{UnorderedMap, UnorderedSet};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::RandomSuper;
use framework::string::EngineString;

#[cfg(test)]
use crate::weather_simulator::IID_IGZ_MESSAGE_TARGET2;

/// Size in bytes of one network-info record block.
pub const NETWORK_INFO_ALLOCATOR_SIZE: u32 = 0x20;

/// Allocator state for network-info blocks. Holds the block size from the start rather than zero; nothing reads it before the initializer runs.
pub static NETWORK_INFO_ALLOCATOR: AtomicU32 = AtomicU32::new(NETWORK_INFO_ALLOCATOR_SIZE);

/// The daily pass's default slice in milliseconds.
const DEFAULT_SLICE_MS: f32 = 4.0;

/// Live-only cap on the daily pass's slice, in microseconds; 0 means unset (the default 4 ms).
/// Published by the frame pacing so one traffic call cannot spend a large part of a 120 Hz frame.
static LIVE_SLICE_BUDGET_US: AtomicU32 = AtomicU32::new(0);

/// Caps the daily traffic pass's slice to `us` microseconds (0 removes the cap). Ignored while
/// `framework::clock::deterministic()` is on.
pub fn set_live_slice_budget_us(us: u32) {
    LIVE_SLICE_BUDGET_US.store(us, std::sync::atomic::Ordering::Relaxed);
}

/// The cap last set by [`set_live_slice_budget_us`] (0 when unset).
pub fn live_slice_budget_us() -> u32 {
    LIVE_SLICE_BUDGET_US.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay delivers posted network/lot messages
    /// ([`with_giant_replay_defer_traffic_connections`]).
    static PORT_GIANT_REPLAY_DEFER_TRAFFIC_CONNECTIONS: Cell<bool> = const { Cell::new(false) };
}

/// This exists only in Avenue: runs `f` with `TrafficSimulator::do_connections_changed` calls coalesced into a
/// single bounding rectangle, flushed once via [`TrafficSimulator::flush_deferred_connections`]. Ignored in
/// deterministic runs.
pub fn with_giant_replay_defer_traffic_connections<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_DEFER_TRAFFIC_CONNECTIONS.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_DEFER_TRAFFIC_CONNECTIONS.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether `TrafficSimulator::do_connections_changed` is coalescing calls during a live
/// giant city replay.
pub fn giant_replay_defer_traffic_connections() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_DEFER_TRAFFIC_CONNECTIONS.with(Cell::get)
}

/// The slice length in ms: always 4 ms in deterministic mode or without a cap, otherwise the cap
/// (never above the 4 ms default).
fn daily_slice_ms(budget_us: u32, deterministic: bool) -> f32 {
    if deterministic || budget_us == 0 {
        return DEFAULT_SLICE_MS;
    }
    (budget_us.to_f32_lossy() / 1000.0).min(DEFAULT_SLICE_MS)
}

thread_local! {
    /// Congestion-to-inverse-speed response curve, starting empty.
    pub static CONGESTION_TO_INVERSE_SPEED_CURVE: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());
}

/// Static initializer. Sets up the shared header constants, the empty congestion-to-speed curve, and the network-info allocator size, in that order.
pub fn global_init() {
    CONGESTION_TO_INVERSE_SPEED_CURVE.with(|_| ());
    NETWORK_INFO_ALLOCATOR.store(NETWORK_INFO_ALLOCATOR_SIZE, std::sync::atomic::Ordering::Relaxed);
}

/// Class identifier of the traffic simulator.
pub const CLSID_TRAFFIC_SIMULATOR: u32 = 0x6990_c1aa;
/// Simulator type identifier for traffic.
pub const SIMULATOR_TYPE_TRAFFIC: u32 = 0x8802_7f0d;
/// Key of the traffic tuning resource, used when reading tunable values and updating travel strategies.
pub const K_TRAFFIC_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc913_3286 };
const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// Property IDs of the traffic exemplar, in the order they are read when loading tunables.
pub const PROP_FBCC: u32 = 0x4913_32e6;
/// Velocidades máximas por tipo de viagem: 0x491332e7 + tipo (0..=8).
pub const PROP_MAX_SPEED_BASE: u32 = 0x4913_32e7;
pub const PROP_FBD4: u32 = 0x2913_6788;
pub const PROP_FBD0: u32 = 0x2913_6789;
pub const PROP_FDAC: u32 = 0x6a84_493e;
pub const PROP_FDE0: u32 = 0xa923_56ae;
pub const PROP_FDE4: u32 = 0xa923_56af;
pub const PROP_FDE8: u32 = 0xa923_56b0;
pub const PROP_FEA0: u32 = 0xa923_56b6;
pub const PROP_FEA4: u32 = 0xa923_56b7;
pub const PROP_FEA8: u32 = 0xa923_56b8;
pub const PROP_FDFC: u32 = 0xa923_56b1;
pub const PROP_FE24: u32 = 0xa923_56b3;
pub const PROP_FE8C: u32 = 0xa923_56b4;
pub const PROP_TRAVEL_TYPE_AFFECTED: u32 = 0xa923_56bf;
pub const PROP_FE95: u32 = 0xa923_56b5;
pub const PROP_CONGESTION_CURVE: u32 = 0xa923_56b9;
pub const PROP_FEAC: u32 = 0xa923_56ba;
pub const PROP_FEC8: u32 = 0xa923_56bb;
pub const PROP_FEE0: u32 = 0xa923_56bc;
pub const PROP_FF04: u32 = 0xea8c_3cdb;
pub const PROP_FF28: u32 = 0xcad6_4136;
pub const PROP_FF4C: u32 = 0xa923_56bd;
pub const PROP_FF5C: u32 = 0x49a2_e8be;
pub const PROP_FF60: u32 = 0x4a67_8060;
pub const PROP_FF64: u32 = 0xca76_013b;
pub const PROP_FF68: u32 = 0xea7b_5f06;
pub const PROP_FF50: u32 = 0xa923_56be;
pub const PROP_CURVE_FF78: u32 = 0xca5f_7821;
pub const PROP_CURVE_FFB8: u32 = 0x4be0_9ec9;
pub const PROP_CURVE_FFD8: u32 = 0x4be0_9eca;
pub const PROP_FFF8: u32 = 0x4be0_9ecb;
pub const PROP_FFFC: u32 = 0x4be0_9ecc;
pub const PROP_CURVE_FF98: u32 = 0x0bd8_6fd4;
pub const PROP_FF6C: u32 = 0x0bd8_6fd5;
pub const PROP_FF70: u32 = 0x8c3c_aef5;
/// Estratégias de viagem por riqueza: 0x4953e8a3 + grupo (0..=3) (`UpdateTravelStrategies`).
pub const PROP_TRAVEL_STRATEGY_BASE: u32 = 0x4953_e8a3;
/// Adjustment of the strategies in the miscellaneous properties of each active ordinance.
pub const PROP_ORDINANCE_TRAVEL_STRATEGY: u32 = 0x8a61_2fee;
/// Community fix B0422: the ordinance id of Carpool Incentive (its exemplar's 0x28ebbc30,
/// `SimCity_1.dat` 0x6534284a/0xa9c2c209/0xa2bf1ddc; also its class id,
/// `CLSID_SC4_ORDINANCE_CARPOOL_INCENTIVE`).
pub const ORDINANCE_CARPOOL_INCENTIVE: u32 = 0xa2bf_1ddc;
/// Community fix B0422: the travel-strategy adjustment the port gives Carpool Incentive. Per
/// wealth $, $$, $$$ the three strategies of `GetTravelStrategyPercentages` (transit preferred,
/// car preferred, fastest; the tuning's bases are [80, 20, 0], [30, 0, 70], [10, 80, 10]). The
/// original shipped no value: the Carpool exemplar has costs and no 0x8a612fee. The port uses the one
/// shipped car-reduction ordinance's own numbers, Shuttle Service's 0x8a612fee
/// ([5, -5, 0, 5, 0, -5, 5, -5, 0], `SimCity_1.dat` 0xa2bf1de5): 5 points of every wealth's trips
/// move from the car-bound strategy to transit.
pub const CARPOOL_INCENTIVE_TRAVEL_STRATEGY: [i32; 9] = [5, -5, 0, 5, 0, -5, 5, -5, 0];

/// Community fix B0422 (live gameplay). Carpool Incentive costs money but has no effect: its exemplar lacks the travel strategy property, which is the only thing travel strategy updates read from an enacted ordinance, and its class overrides nothing (a data bug).
/// For an enacted ordinance missing the property, the adjustment used in its place is the rule's fallback strategy when a mod set one ([`crate::extension::ordinance_travel_fallback`]), else [`CARPOOL_INCENTIVE_TRAVEL_STRATEGY`] for Carpool Incentive when the fixes are on, otherwise none (no adjustment). A mod that adds the property takes precedence, since this is only consulted when it is missing. Ordinance properties are not modified, so saves are unchanged.
pub fn community_ordinance_travel_strategy(ordinance_id: u32) -> Option<[i32; 9]> {
    crate::extension::with_rules(|rules| crate::extension::ordinance_travel_fallback(rules, ordinance_id, false))
}

/// The volume of a car-mode route when `vol` trips are routed: an enacted Carpool Incentive cuts car traffic to ceil(0.8 * volume).
/// Community fix B0422 ([`community_ordinance_travel_strategy`]) gives Carpool Incentive its mode-share adjustment instead, so that with the fix on the 20% cut is not applied on top of it and the ordinance counts once. A mod's car volume rule decides first ([`crate::extension::carpool_cuts_car_volume`]).
pub fn carpool_car_volume(vol: f32, carpool_enacted: bool) -> f32 {
    let cuts = crate::extension::with_rules(|rules| crate::extension::carpool_cuts_car_volume(rules, false));
    trip_engine::carpool_cut(vol, carpool_enacted && cuts)
}

/// Applies one ordinance's travel strategy values. Groups 1 to 3 each add the nine integers and keep results within 0 to 100. Values missing from the list count as 0.
pub fn apply_ordinance_travel_strategy(ts: &mut [[u8; 3]; 4], l: &[i32]) {
    for g in 0..3 {
        for (k, cell) in ts[g + 1].iter_mut().enumerate() {
            let s = l.get(g * 3 + k).copied().unwrap_or(0).wrapping_add(i32::from(*cell));
            let s = if s < 0 { 0 } else { s };
            *cell = if s >= 100 { 100 } else { s.trunc::<u8>() };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Nested types (contents in the cards that use them)
// ---------------------------------------------------------------------------------------------

/// Per-subnetwork totals: a map of unsigned keys to unsigned values that accumulates on update, plus four u32 values that are copied together.
#[derive(Debug, Default)]
pub struct SubnetworkInfo {
    pub populations_by_key: BTreeMap<u32, u32>,
    pub trip_capacities: [u32; 4],
}

impl Clone for SubnetworkInfo {
    /// Clone: copies the map node by node (inserting each at the end as a hint) and copies the 16 bytes of the four u32 values.
    fn clone(&self) -> Self {
        Self { populations_by_key: self.populations_by_key.clone(), trip_capacities: self.trip_capacities }
    }

    /// Assignment from another value (self-assignment excepted): clears the map and copies it node by node. Always copies the 16 bytes of the four u32 values.
    fn clone_from(&mut self, src: &Self) {
        if !std::ptr::eq(self, src) {
            self.populations_by_key.clear();
            self.populations_by_key.extend(src.populations_by_key.iter().map(|(k, v)| (*k, *v)));
        }
        self.trip_capacities = src.trip_capacities;
    }
}

/// Network info record, allocated from the network-info allocator, with one linked list per cell. Fields are set when a cell's connections change and zeroed when the record is added.
#[derive(Clone, Debug, Default)]
pub struct NetworkInfo {
    /// The value looked up for the network manager's type (cru), or 1.0.
    pub capacity_inverse: f32,
    /// How many edges it connects (u8).
    pub connection_count: u8,
    /// The network manager's enum value for the network (255 while it is being chosen).
    pub network_type: u8,
    /// The transit network, which `GetNetworkInfo` compares.
    pub transit_network: u8,
    /// Bit flags. A 1 means the network has flag 0x40000.
    pub flags: u8,
    /// fde8 when the road is damaged (`IsRoadDamaged`), otherwise 0.
    pub damage_penalty: f32,
    pub subnetworks_lo: u32,
    pub subnetworks_hi: u32,
    /// The next entry in the cell's list.
    pub next: Option<NetworkInfoRef>,
}
/// The network info entries of `network_info_grid`.
pub type NetworkInfoRef = Rc<RefCell<NetworkInfo>>;

/// Element of the four lists kept for the map edges (one per edge: `GetNeighborConnection`,
/// `HasMapExit`); the constructor only zeroes them and the destructor only frees the buffers.
#[derive(Clone, Debug, Default)]
pub struct NeighborEdgeEntry {
    /// Flags byte: nonzero means the neighbour connection capacities need recalculating.
    /// Second flags byte: bit 2 marks a map exit.
    /// A u16 key into a per-record map. Each element is 8 bytes; the field at offset 4 has no reader yet.
    pub connection_mask_lo: u8,
    pub connection_mask_hi: u8,
    pub pool_key: u16,
    pub capacity_bits: u32,
}

/// Tunnel info, stored as the value of a map keyed by u16. Fields are saved in the same form as written to save data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TunnelInfo {
    pub other_x: u16,
    pub other_z: u16,
    pub travel_type_mask: u16,
    /// Nine floats.
    pub travel_costs: [f32; 9],
    pub network_type: u16,
}

/// Ferry terminal, kept in a list. Fields are read when connections change and when a lot is deactivated.
#[derive(Clone, Debug, Default)]
pub struct FerryTerminal {
    /// (x, z) of the two ends. The `x<<8|z` key of the first end is the key of the first lookup
    /// entry, and the key of the second end is the key of the second lookup entry.
    pub end_cells: [u16; 4],
    /// Saved as a single byte (offset 4). Offset 5 is stored the same way.
    pub water_x: u16,
    pub water_z: u16,
    /// The `FerryType`, an index into the per-type counts.
    pub ferry_type: u32,
    /// The transit networks (bits 0..8) that the ferry links at the ends.
    pub transit_networks: u32,
    /// A list of `FerryTerminalLink`.
    pub terminal_links: Vec<FerryTerminalLink>,
    /// List of neighbour links, saved with the terminal.
    pub neighbor_links: Vec<FerryNeighborLink>,
    /// Two 16-bit values that Write saves.
    pub use_count_prev: u16,
    pub use_count_cur: u16,
    /// The cell of the terminal's lot, as x and z.
    pub lot_x: u16,
    pub lot_z: u16,
    /// Set to 1 on every terminal during post-city initialisation.
    pub needs_routing: u8,
}

/// Element of a ferry terminal's link list.
#[derive(Clone, Debug, Default)]
pub struct FerryTerminalLink {
    /// The `x<<8|z` key of the terminal at the other end, from the lookup table.
    pub other_key: u32,
    /// Fields at offsets 2 and 4 are saved as signed 16-bit values; offset 8 is saved as a 32-bit float.
    pub other_exit_x: i16,
    pub other_exit_z: i16,
    pub length: f32,
    /// A list of bytes (the route).
    pub route: Vec<u8>,
    /// Four 16-bit counters. Write saves them in a different order than they are laid out.
    pub use_forward_prev: u16,
    pub use_forward_cur: u16,
    pub use_back_prev: u16,
    pub use_back_cur: u16,
}

/// Element of a terminal's second list, saved with it: four shorts, one float, two byte vectors and four u16 values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FerryNeighborLink {
    pub conn_x: i16,
    pub conn_z: i16,
    pub edge_x: i16,
    pub edge_z: i16,
    pub length: f32,
    pub route_forward: Vec<u8>,
    pub route_back: Vec<u8>,
    /// Another four 16-bit counters, saved by Write in a different order than they are laid out.
    pub use_forward_prev: u16,
    pub use_forward_cur: u16,
    pub use_back_prev: u16,
    pub use_back_cur: u16,
}

/// Potential accident spot, 12 bytes. Read when checking for accidents: x at offset 0, z at offset 4, and the probability as a float at offset 8.
#[derive(Clone, Debug, Default)]
pub struct PotentialAccident {
    pub x: i32,
    pub z: i32,
    pub probability: f32,
}

/// Traffic edge density type, defined in the av_iface crate and returned by the traffic edge density query.
pub use av_iface::TrafficEdgeDensity;

/// Value of the transit switch map, built when a lot is activated and filled from the transit switch rules.
#[derive(Clone, Default)]
pub struct TransitSwitch {
    /// The building's occupant. A reference is taken in `DoLotActivated` and released in
    /// `DoLotDeactivated`.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub traffic_load_bits: u32,
    pub entry_cost_factor: f32,
    pub capacity: f32,
    /// Bits read by `ReadTransitSwitchRules` (4 = look up the exit cell).
    pub rule_bits: u8,
    /// Set when the exit cell is valid. The cell itself is in the two bytes after it.
    pub exit_cell_valid: u8,
    pub exit_cell_x: u16,
    pub exit_cell_z: u16,
    pub last_load_bits: u32,
    pub congestion: Percentage,
    /// A list of `TransitSwitchRule`.
    pub rules: Vec<TransitSwitchRule>,
    /// The networks (1 << f8) of the common rules, set by `ReadTransitSwitchRules`.
    pub common_networks_mask: u32,
    pub value_3c: f32,
    pub flag_40: bool,
}

/// A transit switch rule, 10 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransitSwitchRule {
    /// 1 when the rule's first byte is 130.
    pub is_special: u8,
    /// The edges, already rotated by the lot's orientation.
    pub edges: [u8; 4],
    /// The origin network, then the destination network.
    pub source_network: u16,
    pub dest_network: u16,
}

/// Standard trip parameters, 60 bytes. Its pointer field starts null and is released on drop when set.
/// The two fields copied from the simulator's path fields are `Weak` here, so they do not keep the path finder alive after shutdown releases it.
#[derive(Clone, Default)]
pub struct StandardTripParams {
    /// Source x coordinate, saved as a signed 32-bit value. The field at offset 4 is saved the same way.
    pub source_x: i32,
    pub source_z: i32,
    pub path_finder_a: Option<Weak<dyn PathFinderInterface>>,
    pub path_finder_b: Option<Weak<dyn PathFinderInterface>>,
    pub traffic_source: Option<Rc<dyn TrafficSource>>,
    /// Saved as an unsigned 32-bit value.
    /// Offset 36 holds four unsigned 32-bit values, offset 52 a float, offset 56 a byte, and offset 57 the byte written for a bool.
    pub value_20: u32,
    pub values_24: [u32; 4],
    pub float_34: f32,
    pub byte_38: u8,
    pub flag_39: u8,
}

/// Timer, 24 bytes: a unit selector, a start tick (0 when stopped), and accumulated time. Built with unit 4 (milliseconds).
/// The framework has no timer of this kind yet, so this is a local copy covering only what this file uses. Ticks are taken as milliseconds since the first read.
#[derive(Clone, Debug, Default)]
pub struct TimerSlot {
    pub units: u32,
    pub start: u64,
    pub elapsed: u64,
}

/// Milliseconds since the first call, read from the platform clock. Virtual in the test kernel's deterministic mode.
fn sdl_get_ticks() -> u32 {
    framework::clock::sdl_get_ticks()
}

impl TimerSlot {
    /// Creates a stopped, zeroed timer using the given units.
    pub fn new(units: u32) -> Self {
        Self { units, start: 0, elapsed: 0 }
    }
    /// Sets the units and clears the start and accumulated time.
    pub fn set_units(&mut self, units: u32) {
        self.units = units;
        self.elapsed = 0;
        self.start = 0;
    }
    /// Starts the timer by recording the current tick count as the start time.
    pub fn start(&mut self) {
        self.start = u64::from(sdl_get_ticks());
    }
    /// Total elapsed time in the timer's units: accumulated time plus the running interval when started (current ticks minus start).
    /// Units: 3 multiplies milliseconds by 1000, 4 is milliseconds, 5 divides by 1000, 6 divides by 60000. Any other unit gives 0. The result is truncated to 32 bits.
    /// Local copy (see [`TimerSlot`]).
    pub fn get_elapsed_time(&self) -> u32 {
        let mut t = self.elapsed;
        if self.start != 0 {
            t = t.wrapping_sub(self.start).wrapping_add(u64::from(sdl_get_ticks()));
        }
        (match self.units {
            3 => t.wrapping_mul(1000),
            4 => t,
            5 => t / 1000,
            6 => t / 60000,
            _ => 0,
        })
        .trunc::<u32>()
    }
}

/// Boundary iterator, 32 bytes. Bytes 0 and 1 are saved as signed 8-bit values. Ints at offsets 4, 8 and 12 (12 is set to 1 on init). The boundary rectangle is at offset 16.
/// Created during initialisation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoundaryIterator {
    pub state: u8,
    pub byte_1: u8,
    pub cur_x: i32,
    pub cur_z: i32,
    pub step: i32,
    pub rect: IntRect,
}

/// Writes the boundary iterator to the stream: signed 8-bit fields at offsets 0 and 1, 32-bit fields at 4, 8 and 0xc, and the rectangle at offset 0x10 via its own serializer. Returns the stream.
pub fn write_boundary_iterator<'a>(s: &'a dyn OStream, b: &BoundaryIterator) -> &'a dyn OStream {
    s.set_sint8(b.state.cast_signed());
    s.set_sint8(b.byte_1.cast_signed());
    s.set_sint32(b.cur_x);
    s.set_sint32(b.cur_z);
    s.set_sint32(b.step);
    ::av_lib::load_save_help::write_rz_rect(s, &b.rect);
    s
}

/// Reads the boundary iterator from the stream: two signed 8-bit fields, three 32-bit fields, and the four ints of the rectangle read directly rather than through its own deserializer. Returns the stream. A failed read leaves the field unchanged.
pub fn read_boundary_iterator<'a>(s: &'a dyn IStream, b: &mut BoundaryIterator) -> &'a dyn IStream {
    let mut v = b.state.cast_signed();
    s.get_sint8(&mut v);
    b.state = v.cast_unsigned();
    let mut v = b.byte_1.cast_signed();
    s.get_sint8(&mut v);
    b.byte_1 = v.cast_unsigned();
    s.get_sint32(&mut b.cur_x);
    s.get_sint32(&mut b.cur_z);
    s.get_sint32(&mut b.step);
    s.get_sint32(&mut b.rect.left);
    s.get_sint32(&mut b.rect.top);
    s.get_sint32(&mut b.rect.right);
    s.get_sint32(&mut b.rect.bottom);
    s
}

/// One record per cell of the 65536 x 0x2e-byte array. Each record starts as 0x12 zero bytes, then 0x12 0xff bytes, then a zero final byte. Padding bytes that are left uninitialised in the source are zeroed here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPathRecord {
    pub connection_masks: [u16; 9],
    pub edge_transitions: [u16; 9],
    pub prior_bits: [u8; 8],
    pub flags: u8,
    pub byte_2d: u8,
}

impl CellPathRecord {
    /// O molde do Init.
    pub const INIT: Self =
        Self { connection_masks: [0; 9], edge_transitions: [0xffff; 9], prior_bits: [0; 8], flags: 0, byte_2d: 0 };
}

/// The number of records in `cell_path_records`.
pub const CELL_PATH_RECORD_COUNT: usize = 0x2e_0000 / 0x2e;

/// The traffic stats types and their row types are defined in the av_iface crate and re-exported here.
pub use av_iface::{TrafficStats, TrafficStatsEntry, TrafficStatsRow};

/// Iterator state over traffic sources: a lot iterator, the list of neighbour connections, the current position in that list (as an index), and a counter.
#[derive(Default)]
pub struct TrafficSourceIterator {
    pub lot_iterator: RefCell<Option<Rc<SafeListIterator_Lot>>>,
    pub connections: RefCell<Vec<Rc<dyn NeighborConnectionInterface>>>,
    pub connection_index: Cell<usize>,
    pub lots_done: Cell<u32>,
}

/// The element of the list that `GetSafeLotIterator`'s safe list iterator walks (the zone
/// developer's list).
#[cfg(test)]
type LotNode = framework::libcxx::ByAddress<Rc<dyn LotInterface>>;

/// The inline seek of `DoPostCityInit` state 15: the `lot_iterator` advances until it has passed
/// `lot`; reaching `end()` without it (the last lot seen is not `lot`) goes back to `begin()`.
/// With no list (null) next gives None and the reset does nothing, as the original.
fn seek_past_lot(it: &SafeListIterator_Lot, lot: &Rc<dyn LotInterface>) {
    let mut last: Option<Rc<dyn LotInterface>> = None;
    let is_lot = |l: &Option<Rc<dyn LotInterface>>| {
        l.as_ref().is_some_and(|l| std::ptr::addr_eq(Rc::as_ptr(l), Rc::as_ptr(lot)))
    };
    loop {
        match it.next_value() {
            None => {
                if !is_lot(&last) {
                    it.reset();
                }
                break;
            }
            Some(v) => {
                last = Some(v.0);
                if is_lot(&last) {
                    break;
                }
            }
        }
    }
}

impl TrafficSourceIterator {
    /// Resets the iterator. If it has no lot iterator yet, one is obtained from the lot manager. All neighbour connections are fetched into the list. If the list is non-empty, the cursor moves to its start. The start index is set to the list start and the counter to 0. The fetch's return value is unused.
    pub fn reset(&self) {
        if self.lot_iterator.borrow().is_none() {
            let lm = ctx().lot_manager();
            let it = lm.get_safe_lot_iterator();
            *self.lot_iterator.borrow_mut() = Some(it);
        }
        let ns = ctx().neighbors_sim();
        ns.get_all_connections(&mut self.connections.borrow_mut());
        if let Some(it) = self.lot_iterator.borrow().as_ref() {
            // The iterator of ZoneDeveloper (safe_list): with a list, returns to the start.
            crate::lot_developer::lot_iterator_reset(it);
        }
        self.connection_index.set(0);
        self.lots_done.set(0);
    }
}

// ---------------------------------------------------------------------------------------------
// cSCPropertyHelp::GetPropertyValue (Lib), the local copies of the overloads this file uses
// ---------------------------------------------------------------------------------------------

/// Reads a float property by id. Returns false and leaves the output unchanged if the property is absent.
fn prop_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut f32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_float32(out) & 0xff != 0,
        None => false,
    }
}

/// Reads a u32 property by id.
fn prop_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// Reads a percentage property by id, delegating to the av_lib property helper. The output changes only when the property is found.
fn prop_percentage(h: &dyn PropertyHolderInterface, id: u32, out: &mut Percentage) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, out)
}

/// The vector that `GetCount()` values of `data` give (`resize` and copy, like the vector helpers).
fn copy_values<T: Copy + Default>(mut values: Vec<T>, n: usize, out: &mut Vec<T>) {
    // A count with no stored values reads as defaults.
    values.resize(n, T::default());
    *out = values;
}

/// Reads a float list property into the vector, sized to the property's element count. Returns true if the property exists.
fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    copy_values(var.float32_values(), var.get_count() as usize, out);
    true
}

/// Reads a u8 list property into the vector, sized to the property's element count.
fn prop_u8s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    copy_values(var.uint8_values(), var.get_count() as usize, out);
    true
}

/// Reads an i32 list property into the vector, sized to the property's element count.
fn prop_i32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<i32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    copy_values(var.sint32_values(), var.get_count() as usize, out);
    true
}

/// Reads a bool list property. The vector is resized to the element count and each bit is true when the stored byte is non-zero. The final shrink-to-fit does not change the contents.
fn prop_bools(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<bool>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    *out = var.bool_values();
    true
}

/// Loads a response curve from the resource with the given key (type id 0xa52160f5). Returns false if the resource cannot be fetched or lacks the property. Otherwise the property is applied to the curve. This local version exists because the av_iface version is unimplemented, since that crate cannot reach the resource manager.
pub fn response_curve_from_key(curve: &mut ResponseCurve, key: &PersistResourceKey, id: u32) -> bool {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
    let Some(any) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR) else { return false };
    let ex: Rc<dyn ResExemplarInterface> =
        any.role::<dyn ResExemplarInterface>().expect("GetResource: cISCResExemplar");
    let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");

    match h.get_property(id) {
        Some(p) => curve.set_response_curve_data_from_property(Some(&*p)),
        None => false,
    }
}

/// The tunables example through `SL::spRM` (`GetResource` slot 3 with IID 0xa52160f5); `None` if it failed.
fn tuning_exemplar() -> Option<Rc<dyn ResExemplarInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
    let any = rm.get_resource(&K_TRAFFIC_TUNING_KEY, IID_ISC_RES_EXEMPLAR)?;
    Some(any.role::<dyn ResExemplarInterface>().expect("GetResource: cISCResExemplar"))
}

fn pts(v: &[(f32, f32)]) -> Vec<GridPoint<f32>> {
    v.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

// ---------------------------------------------------------------------------------------------
// TrafficSimulator
// ---------------------------------------------------------------------------------------------

/// One cell's grouped previous-trip-connection words: per group of the policy
/// ([`prior_groups::PriorPolicy::group_of`]) one u16 per entry side.
pub type RailPriorWords = [[u16; 4]; prior_groups::MAX_PRIOR_GROUPS];

/// Plain-data core of [`TrafficSimulator`]: every scalar field of the simulator is owned data with no `Cell`,
/// `RefCell` or COM pointer, so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell` and only
/// ever borrows it for a single access, so no borrow guard crosses a call or a COM callback.
pub struct TrafficSimState {
    /// Only used by `WorkOnStartRecalc`.
    pub start_recalc_value_c: u32,
    /// Used by Init and Shutdown.
    pub initialized: u8,
    /// Set by Init.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    pub max_cell_x: i32,
    pub max_cell_z: i32,
    /// Starts at 1; the constructor does not set this.
    /// Byte stored at a later point in the struct.
    pub next_subnetwork_id: u16,
    pub byte_a6: u8,
    /// Ferry list cursors, stored as indices into the list (the list length is its end). Deactivating a terminal adjusts them when it removes an entry.
    pub ferry_outer_index: u64,
    pub ferry_inner_index: u64,
    pub ferry_neighbor_index: usize,
    pub ferry_route_state: i32,
    /// Counts of ferry terminals, one for each terminal type.
    pub ferry_terminal_count_type0: i32,
    pub ferry_terminal_count_type1: u32,
    /// Third count for ferry type 2. It is incremented when a type-2 terminal is activated and is included in the terminal count getter.
    pub ferry_terminal_count_type2: i32,
    pub min_cell_x: i32,
    pub min_cell_z: i32,
    pub recount_transit_pending: u8,
    /// Set when a transit switch from save version 28 or earlier is read. Initialised to zero and otherwise unused.
    pub old_transit_switch_version_read: u8,
    /// Starts at -1; the constructor does not set it.
    /// The next fields are zeroed.
    pub last_day: i32,
    pub commute_count_0: i32,
    pub commute_count_1: i32,
    pub commute_counts_2_3: u64,
    /// Three int[3] triples zeroed during init. The named fields are the ones other functions read.
    pub max_trip_capacity_sum_0: u32,
    pub max_trip_capacity_sum_1: u32,
    pub max_trip_capacity_sum_2: u32,
    pub trip_count_0: u32,
    pub trip_count_1: u32,
    pub trip_count_2: u32,
    pub trip_total_0: u32,
    pub trip_total_1: u32,
    pub trip_total_2: u32,
    pub value_5c0: i32,
    pub max_congestion_special_bits: u32,
    /// Thirteen ints; the same loop writes zero at the first one plus 4 times i.
    pub cell_count_type0: u32,
    pub cell_count_special: i32,
    pub trip_length_sum: f32,
    pub trip_length_count: u32,
    pub sum_878_f32: f32,
    pub count_87c: u32,
    /// Starts at 1; the constructor does not set it.
    pub next_transit_switch_key: i32,
    /// Starts at 1.0; the constructor does not set it.
    /// Cost of entering a transit switch.
    pub transit_switch_entry_cost_value: f32,
    /// The constructor zeroes 52 bytes, starting with the first of these.
    pub network_count_0: u32,
    pub network_count_1: u32,
    pub network_count_2: u32,
    pub network_count_3: u32,
    pub network_count_4_5: u64,
    pub network_count_6: u32,
    pub network_count_7: u32,
    pub network_count_8: u32,
    pub network_count_9: u32,
    pub network_count_10: u32,
    /// The Write routine saves the 13 u32 values from the first network count up to the end
    /// of the block.
    pub network_count_11: u32,
    pub network_count_12: u32,
    /// The fields here are zeroed, and the daily income fields start at 0.0.
    pub passenger_count: u64,
    pub daily_income_passengers: f32,
    pub daily_income_transit_switch: f32,
    pub last_monthly_income: f32,
    pub route_cost_sum: f64,
    pub transit_switch_cost_sum: f64,
    pub sim_date_number: i32,
    /// Starts at 2; the constructor does not set it.
    pub strike_state: u8,
    pub strike_duration: i32,
    pub road_total: i32,
    pub road_applied: i32,
    pub road_funding_factor: f32,
    pub rail_total: i32,
    pub rail_applied: i32,
    pub rail_funding_factor: f32,
    /// Sim cycle state, zeroed during init. The scanning iterator is also created during init and is written with the state.
    pub sim_cycle_state: i32,
    pub intersection_dirty: u8,
    pub intersection_min_x: i32,
    pub intersection_min_z: i32,
    pub intersection_max_x: i32,
    pub intersection_max_z: i32,
    /// Starts at 1; the constructor does not set it.
    pub need_next_source: u8,
    /// A rectangle with i32 coordinates.
    pub rect_aac: GridRect<i32>,
    pub value_abc: i32,
    pub byte_ac0: u8,
    pub trip_split_flag: u8,
    pub path_search_state: i32,
    pub reset_path_finders: u8,
    /// Round-trip flag. Set to 1 for trips of type below 3 and to 0 for type 3 when trip parameters are set up.
    pub round_trip: u8,
    pub max_work_time_ms: i32,
    /// Part of the standard trip parameters.
    /// The trip setup routine writes 0 when the trip type is less than 3, or 1 when it is 3.
    pub freight_trip: i32,
    pub byte_b40: u8,
    pub byte_b41: u8,
    pub current_source_x: u16,
    pub current_source_z: u16,
    /// Trip counters, up to `tract_size`. The constructor zeroes several of them.
    pub trip_counters: [i32; 24],
    /// Set to 1 in the constructor.
    pub tract_size: i32,
    pub tunable_bcc: f32,
    /// Set to 1/32 in the constructor.
    pub tunable_bd0: f32,
    pub traffic_scale: f32,
    /// Defaults from the constructor: 1.2, 32.0, 100%, 0.7, 24 and 100%.
    pub roads_max_funding: Percentage,
    pub transit_max_funding: Percentage,
    pub damaged_road_value: f32,
    pub strike_start_funding_threshold: Percentage,
    pub strike_chance_limit: f32,
    pub strike_max_duration: u32,
    pub strike_chance_scale: Percentage,
    /// Set to 60 in the constructor.
    pub byte_e20: u8,
    /// Defaults: 365 (days per year), 128 (`lot_bucket_count`), 1 (`value_ea8`), 90.0 and 64.0.
    pub days_per_year: u32,
    pub lot_bucket_count: u32,
    pub value_ea8: u32,
    pub trip_scale: f32,
    pub congestion_map_scale: f32,
    /// The count, and a list of floats holding the inverses in `inverse_intersection_factors`.
    pub intersection_radius: u8,
    /// Default 1.0, then three raw floats, then another value, then 0.75, 0.5, 4.0,
    /// 0.0 and 0.001.
    pub value_f4c: f32,
    pub freight_scaling_factor: f32,
    pub value_f60: f32,
    pub trip_scale_for_display: f32,
    pub value_f68: f32,
    pub rail_accident_chance: f32,
    pub ferry_use_factor: f32,
    /// Defaults of 10.0 and 60.0.
    pub accident_duration: f32,
    pub accident_check_interval: f32,
    pub f1010: u8,
    pub f10f0: u64,
    pub f1100: u32,
    pub f1108: u64,
    /// Bumped by every live change to what a trip search reads (network, lots, neighbor connections,
    /// tunables); a worker chunk gathered under an older value is reconciled instead of applied
    /// exactly. Never saved.
    pub world_epoch: u64,
    /// A test's choice to run states 17 and 18 on the background worker (`Some(true)`) or in-thread
    /// (`Some(false)`) regardless of the run's switches. Deterministic runs never use the worker.
    pub trip_worker_forced: Option<bool>,
}

impl TrafficSimState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        let hundred = Percentage(1.0);
        Self {
            start_recalc_value_c: 0,
            initialized: 0,
            cell_count_x: 0,
            cell_count_z: 0,
            max_cell_x: 0,
            max_cell_z: 0,
            next_subnetwork_id: 1,
            byte_a6: 0,
            ferry_outer_index: 0,
            ferry_inner_index: 0,
            ferry_neighbor_index: 0,
            ferry_route_state: 0,
            ferry_terminal_count_type0: 0,
            ferry_terminal_count_type1: 0,
            ferry_terminal_count_type2: 0,
            min_cell_x: 0,
            min_cell_z: 0,
            recount_transit_pending: 0,
            old_transit_switch_version_read: 0,
            last_day: -1,
            commute_count_0: 0,
            commute_count_1: 0,
            commute_counts_2_3: 0,
            max_trip_capacity_sum_0: 0,
            max_trip_capacity_sum_1: 0,
            max_trip_capacity_sum_2: 0,
            trip_count_0: 0,
            trip_count_1: 0,
            trip_count_2: 0,
            trip_total_0: 0,
            trip_total_1: 0,
            trip_total_2: 0,
            value_5c0: 0,
            max_congestion_special_bits: 0,
            cell_count_type0: 0,
            cell_count_special: 0,
            trip_length_sum: 0.0,
            trip_length_count: 0,
            sum_878_f32: 0.0,
            count_87c: 0,
            next_transit_switch_key: 1,
            transit_switch_entry_cost_value: 1.0,
            network_count_0: 0,
            network_count_1: 0,
            network_count_2: 0,
            network_count_3: 0,
            network_count_4_5: 0,
            network_count_6: 0,
            network_count_7: 0,
            network_count_8: 0,
            network_count_9: 0,
            network_count_10: 0,
            network_count_11: 0,
            network_count_12: 0,
            passenger_count: 0,
            daily_income_passengers: 0.0,
            daily_income_transit_switch: 0.0,
            last_monthly_income: 0.0,
            route_cost_sum: 0.0,
            transit_switch_cost_sum: 0.0,
            sim_date_number: 0,
            strike_state: 2,
            strike_duration: 0,
            road_total: 0,
            road_applied: 0,
            road_funding_factor: 0.0,
            rail_total: 0,
            rail_applied: 0,
            rail_funding_factor: 0.0,
            sim_cycle_state: 0,
            intersection_dirty: 0,
            intersection_min_x: 0,
            intersection_min_z: 0,
            intersection_max_x: 0,
            intersection_max_z: 0,
            need_next_source: 1,
            rect_aac: GridRect::default(),
            value_abc: 0,
            byte_ac0: 0,
            trip_split_flag: 0,
            path_search_state: 0,
            reset_path_finders: 0,
            round_trip: 0,
            max_work_time_ms: 0,
            freight_trip: 0,
            byte_b40: 0,
            byte_b41: 0,
            current_source_x: 0,
            current_source_z: 0,
            trip_counters: [0; 24],
            tract_size: 1,
            tunable_bcc: 0.0,
            tunable_bd0: f32::from_bits(0x3d00_0000),
            traffic_scale: 0.0,
            roads_max_funding: Percentage(f32::from_bits(0x3f99_999a)),
            transit_max_funding: Percentage(f32::from_bits(0x3f99_999a)),
            damaged_road_value: f32::from_bits(0x4200_0000),
            strike_start_funding_threshold: hundred,
            strike_chance_limit: f32::from_bits(0x3f33_3333),
            strike_max_duration: 24,
            strike_chance_scale: hundred,
            byte_e20: 60,
            days_per_year: 365,
            lot_bucket_count: 128,
            value_ea8: 1,
            trip_scale: f32::from_bits(0x42b4_0000),
            congestion_map_scale: f32::from_bits(0x4280_0000),
            intersection_radius: 0,
            value_f4c: 1.0,
            freight_scaling_factor: 0.0,
            value_f60: 0.75,
            trip_scale_for_display: 0.5,
            value_f68: 4.0,
            rail_accident_chance: 0.0,
            ferry_use_factor: f32::from_bits(0x3a83_126f),
            accident_duration: 0.0,
            accident_check_interval: 0.0,
            f1010: 0,
            f10f0: 0,
            f1100: 0,
            f1108: 0,
            world_epoch: 0,
            trip_worker_forced: None,
        }
    }
}

impl Default for TrafficSimState {
    fn default() -> Self {
        Self::new()
    }
}

/// Generates the by-value getter and the `put_` setter of every plain `Copy` field of the state.
macro_rules! traffic_state_accessors {
    ($($f:ident, $put:ident: $ty:ty;)*) => {
        impl TrafficSimulator {
            $(
                pub fn $f(&self) -> $ty {
                    self.st.borrow().$f
                }
                pub fn $put(&self, v: $ty) {
                    self.st.borrow_mut().$f = v;
                }
            )*
        }
    };
}
traffic_state_accessors! {
    start_recalc_value_c, put_start_recalc_value_c: u32;
    initialized, put_initialized: u8;
    cell_count_x, put_cell_count_x: i32;
    cell_count_z, put_cell_count_z: i32;
    max_cell_x, put_max_cell_x: i32;
    max_cell_z, put_max_cell_z: i32;
    next_subnetwork_id, put_next_subnetwork_id: u16;
    byte_a6, put_byte_a6: u8;
    ferry_outer_index, put_ferry_outer_index: u64;
    ferry_inner_index, put_ferry_inner_index: u64;
    ferry_neighbor_index, put_ferry_neighbor_index: usize;
    ferry_route_state, put_ferry_route_state: i32;
    ferry_terminal_count_type0, put_ferry_terminal_count_type0: i32;
    ferry_terminal_count_type1, put_ferry_terminal_count_type1: u32;
    ferry_terminal_count_type2, put_ferry_terminal_count_type2: i32;
    min_cell_x, put_min_cell_x: i32;
    min_cell_z, put_min_cell_z: i32;
    recount_transit_pending, put_recount_transit_pending: u8;
    old_transit_switch_version_read, put_old_transit_switch_version_read: u8;
    last_day, put_last_day: i32;
    commute_count_0, put_commute_count_0: i32;
    commute_count_1, put_commute_count_1: i32;
    commute_counts_2_3, put_commute_counts_2_3: u64;
    max_trip_capacity_sum_0, put_max_trip_capacity_sum_0: u32;
    max_trip_capacity_sum_1, put_max_trip_capacity_sum_1: u32;
    max_trip_capacity_sum_2, put_max_trip_capacity_sum_2: u32;
    trip_count_0, put_trip_count_0: u32;
    trip_count_1, put_trip_count_1: u32;
    trip_count_2, put_trip_count_2: u32;
    trip_total_0, put_trip_total_0: u32;
    trip_total_1, put_trip_total_1: u32;
    trip_total_2, put_trip_total_2: u32;
    value_5c0, put_value_5c0: i32;
    max_congestion_special_bits, put_max_congestion_special_bits: u32;
    cell_count_type0, put_cell_count_type0: u32;
    cell_count_special, put_cell_count_special: i32;
    trip_length_sum, put_trip_length_sum: f32;
    trip_length_count, put_trip_length_count: u32;
    sum_878_f32, put_sum_878_f32: f32;
    count_87c, put_count_87c: u32;
    next_transit_switch_key, put_next_transit_switch_key: i32;
    transit_switch_entry_cost_value, put_transit_switch_entry_cost_value: f32;
    network_count_0, put_network_count_0: u32;
    network_count_1, put_network_count_1: u32;
    network_count_2, put_network_count_2: u32;
    network_count_3, put_network_count_3: u32;
    network_count_4_5, put_network_count_4_5: u64;
    network_count_6, put_network_count_6: u32;
    network_count_7, put_network_count_7: u32;
    network_count_8, put_network_count_8: u32;
    network_count_9, put_network_count_9: u32;
    network_count_10, put_network_count_10: u32;
    network_count_11, put_network_count_11: u32;
    network_count_12, put_network_count_12: u32;
    passenger_count, put_passenger_count: u64;
    daily_income_passengers, put_daily_income_passengers: f32;
    daily_income_transit_switch, put_daily_income_transit_switch: f32;
    last_monthly_income, put_last_monthly_income: f32;
    route_cost_sum, put_route_cost_sum: f64;
    transit_switch_cost_sum, put_transit_switch_cost_sum: f64;
    sim_date_number, put_sim_date_number: i32;
    strike_state, put_strike_state: u8;
    strike_duration, put_strike_duration: i32;
    road_total, put_road_total: i32;
    road_applied, put_road_applied: i32;
    road_funding_factor, put_road_funding_factor: f32;
    rail_total, put_rail_total: i32;
    rail_applied, put_rail_applied: i32;
    rail_funding_factor, put_rail_funding_factor: f32;
    sim_cycle_state, put_sim_cycle_state: i32;
    intersection_dirty, put_intersection_dirty: u8;
    intersection_min_x, put_intersection_min_x: i32;
    intersection_min_z, put_intersection_min_z: i32;
    intersection_max_x, put_intersection_max_x: i32;
    intersection_max_z, put_intersection_max_z: i32;
    need_next_source, put_need_next_source: u8;
    rect_aac, put_rect_aac: GridRect<i32>;
    value_abc, put_value_abc: i32;
    byte_ac0, put_byte_ac0: u8;
    trip_split_flag, put_trip_split_flag: u8;
    path_search_state, put_path_search_state: i32;
    reset_path_finders, put_reset_path_finders: u8;
    round_trip, put_round_trip: u8;
    max_work_time_ms, put_max_work_time_ms: i32;
    freight_trip, put_freight_trip: i32;
    byte_b40, put_byte_b40: u8;
    byte_b41, put_byte_b41: u8;
    current_source_x, put_current_source_x: u16;
    current_source_z, put_current_source_z: u16;
    tract_size, put_tract_size: i32;
    tunable_bcc, put_tunable_bcc: f32;
    tunable_bd0, put_tunable_bd0: f32;
    traffic_scale, put_traffic_scale: f32;
    roads_max_funding, put_roads_max_funding: Percentage;
    transit_max_funding, put_transit_max_funding: Percentage;
    damaged_road_value, put_damaged_road_value: f32;
    strike_start_funding_threshold, put_strike_start_funding_threshold: Percentage;
    strike_chance_limit, put_strike_chance_limit: f32;
    strike_max_duration, put_strike_max_duration: u32;
    strike_chance_scale, put_strike_chance_scale: Percentage;
    byte_e20, put_byte_e20: u8;
    days_per_year, put_days_per_year: u32;
    lot_bucket_count, put_lot_bucket_count: u32;
    value_ea8, put_value_ea8: u32;
    trip_scale, put_trip_scale: f32;
    congestion_map_scale, put_congestion_map_scale: f32;
    intersection_radius, put_intersection_radius: u8;
    value_f4c, put_value_f4c: f32;
    freight_scaling_factor, put_freight_scaling_factor: f32;
    value_f60, put_value_f60: f32;
    trip_scale_for_display, put_trip_scale_for_display: f32;
    value_f68, put_value_f68: f32;
    rail_accident_chance, put_rail_accident_chance: f32;
    ferry_use_factor, put_ferry_use_factor: f32;
    accident_duration, put_accident_duration: f32;
    accident_check_interval, put_accident_check_interval: f32;
    f1010, put_f1010: u8;
    f10f0, put_f10f0: u64;
    f1100, put_f1100: u32;
    f1108, put_f1108: u64;
    world_epoch, put_world_epoch: u64;
    trip_worker_forced, put_trip_worker_forced: Option<bool>;
}

impl TrafficSimulator {
    /// One of the 24 trip counters.
    pub fn trip_counter(&self, i: usize) -> i32 {
        self.st.borrow().trip_counters[i]
    }
    /// Sets one of the 24 trip counters.
    pub fn put_trip_counter(&self, i: usize, v: i32) {
        self.st.borrow_mut().trip_counters[i] = v;
    }

    /// The nine per-purpose trip bookkeeping words in save order: the three maximum capacity sums, the three trip
    /// counts, then the three trip totals.
    pub fn trip_book(&self) -> [u32; 9] {
        let s = self.st.borrow();
        [
            s.max_trip_capacity_sum_0,
            s.max_trip_capacity_sum_1,
            s.max_trip_capacity_sum_2,
            s.trip_count_0,
            s.trip_count_1,
            s.trip_count_2,
            s.trip_total_0,
            s.trip_total_1,
            s.trip_total_2,
        ]
    }
    /// Sets the nine words of [`TrafficSimulator::trip_book`].
    pub fn put_trip_book(&self, w: [u32; 9]) {
        let mut s = self.st.borrow_mut();
        s.max_trip_capacity_sum_0 = w[0];
        s.max_trip_capacity_sum_1 = w[1];
        s.max_trip_capacity_sum_2 = w[2];
        s.trip_count_0 = w[3];
        s.trip_count_1 = w[4];
        s.trip_count_2 = w[5];
        s.trip_total_0 = w[6];
        s.trip_total_1 = w[7];
        s.trip_total_2 = w[8];
    }
}

/// The traffic simulator. It implements the traffic simulator interface, the message target
/// interface, and the serializable interface.
pub struct TrafficSimulator {
    /// Self handle: `target`, `create_path_finder_impl`, `me_rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data scalar state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<TrafficSimState>,
    /// Handles to the city, the MS2 notification service and the city's traffic network. They are acquired on init and released on shutdown, and start out as none.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    pub message_server: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub traffic_network: RefCell<Option<Rc<dyn TrafficNetworkMapInterface>>>,
    /// Grid handles created during init. Most are u8 grids, but one between the air-polluting and commercial maps is a float grid. Init creates any that are missing.
    pub air_polluting_traffic_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub grid_float_50: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    pub commercial_traffic_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub grid_u8_60: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub grid_u8_68: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub trip_length_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub congestion_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of lists of bytes.
    pub commute_bits_grid: RefCell<Vec<Vec<u8>>>,
    /// An array allocated in Init, with one [`CellPathRecord`] per cell (65536 cells).
    pub cell_path_records: RefCell<Option<Box<[CellPathRecord]>>>,
    /// Exists only in Avenue: per cell, the previous-trip-connection words of the grouped travel types, one set
    /// per group of the policy ([`Self::prior_policy`]) and one u16 per entry side, laid out like the record's road
    /// words. They are kept apart from the record so road and rail through one cell (an elevated rail over a road)
    /// never overwrite each other's bits. Allocated with the records, reset with them by the connection rebuild,
    /// written and read only for grouped travel types, never saved.
    pub rail_prior_bits: RefCell<Option<Box<[RailPriorWords]>>>,
    /// The previous-connection policy every search, rebuild and gathered batch reads; one revision of it.
    pub prior_policy: Cell<prior_groups::PriorPolicy>,
    /// Goes up whenever [`Self::prior_policy`] changes; a batch gathered under another revision is gathered again.
    pub prior_policy_rev: Cell<u64>,
    /// The rules and decision generations the policy was last resolved at ([`crate::extension::policy_inputs`]).
    pub prior_inputs_seen: Cell<(u64, u64)>,
    /// The ordered journal of route projection marks and the city generation (detached, so empty, until a route
    /// consumer attaches). Kept apart from [`TrafficSimState::world_epoch`], which is the native reconcile counter.
    pub(crate) projection_journal: RefCell<projection::journal::Journal>,
    /// A list of `SubnetworkInfo` entries.
    pub subnetwork_infos: RefCell<Vec<SubnetworkInfo>>,
    pub subnetwork_infos_final: RefCell<Vec<SubnetworkInfo>>,
    /// A grid of rows of optional `NetworkInfoRef` references (a list of lists).
    /// Init fills it with f38 by f3c null pointers.
    pub network_info_grid: RefCell<Vec<Vec<Option<NetworkInfoRef>>>>,
    /// Four lists; the destructor frees them starting from the last one.
    pub neighbor_edges: [RefCell<Vec<NeighborEdgeEntry>>; 4],
    /// Neighbour property holders keyed by a u16 id. They are stored as the concrete holder type so they can be written directly.
    pub neighbor_pool_holders: RefCell<BTreeMap<u16, Rc<::av_lib::property::PropertyHolder>>>,
    /// The property holder that Init creates, set to a maximum trip capacity of 3 with
    /// -1 as the second argument.
    /// The destructor and Shutdown release it when it is not null.
    pub common_pool_holder: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
    /// An unordered map from u16 to `TunnelInfo`.
    pub tunnels: RefCell<UnorderedMap<u32, TunnelInfo>>,
    /// Unordered maps from u16 to an index into `ferry_terminals`.
    pub ferry_by_first_end: RefCell<UnorderedMap<u32, usize>>,
    pub ferry_by_second_end: RefCell<UnorderedMap<u32, usize>>,
    /// A list of `FerryTerminal` entries.
    pub ferry_terminals: RefCell<Vec<FerryTerminal>>,
    /// The water path finder created by Init.
    /// The destructor releases it when it is not null.
    pub water_path_finder: RefCell<Option<Rc<crate::water_pathfinder::WaterPathFinder>>>,
    /// Cells of the ferry connections with neighbouring regions, filled during the sim cycle. The ferry route cursor for state 2 is an index into this list.
    pub ferry_neighbor_cells: RefCell<Vec<GridPoint<i32>>>,
    /// Lists of `PotentialAccident` entries; space for 100 is reserved outside the constructor,
    /// and the second list comes first.
    pub potential_accidents_building: RefCell<Vec<PotentialAccident>>,
    pub potential_accidents: RefCell<Vec<PotentialAccident>>,
    pub timer: RefCell<TimerSlot>,
    pub next_accident_check_time: Cell<i32>,
    /// A list of `SimGridInterface`<f32> references.
    pub traffic_grids: RefCell<Vec<Rc<dyn SimGridInterface<f32>>>>,
    /// Float grids set up by Init.
    pub float_grid_2b0: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    pub congestion_grid: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    /// An unordered map from u32 to `TrafficEdgeDensity`.
    pub edge_densities: RefCell<UnorderedMap<u32, TrafficEdgeDensity>>,
    pub max_cell_x_2f0: Cell<i32>,
    pub max_cell_z_2f4: Cell<i32>,
    /// This exists only in Avenue: union rectangle of `do_connections_changed` calls deferred during a live giant city
    /// first-open replay ([`with_giant_replay_defer_traffic_connections`]).
    deferred_connections_rect: Cell<Option<(i32, i32, i32, i32)>>,
    /// Lots grouped by traffic bucket. Each key maps to its lot positions in insertion order. The key comes from a counter that wraps at a fixed limit.
    pub lots_by_traffic_bucket: RefCell<BTreeMap<u32, Vec<GridPoint<u16>>>>,
    /// Traffic statistics record.
    pub traffic_stats: RefCell<TrafficStats>,
    /// Lists of u32 values. Each is filled with nine zeros, but not in the constructor.
    pub mode_stats_590: RefCell<Vec<u32>>,
    pub mode_stats_5a8: RefCell<Vec<u32>>,
    /// Traffic statistics record.
    pub work_stats: RefCell<TrafficStats>,
    /// Twelve floats after the traffic stats block, used as per-type congestion values. The sim cycle sets them to -1.0 as a sentinel.
    pub max_congestion_by_type: RefCell<[f32; 12]>,
    pub cell_counts_by_type: RefCell<[u32; 12]>,
    /// The random number generator created by Init, seeded by the local time.
    pub random: RefCell<Option<Box<RandomSuper>>>,
    /// Grids of u8 and u32 that Init creates.
    pub transit_switch_mask_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub transit_switch_key_grid: RefCell<Option<Rc<dyn SimGridInterface<u32>>>>,
    /// An unordered map from u32 to `TransitSwitch`.
    pub transit_switches: RefCell<UnorderedMap<u32, TransitSwitch>>,
    /// The two department budgets created by Init.
    pub road_budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    pub mass_transit_budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// A string.
    pub string_8e0: RefCell<EngineString>,
    /// Two unordered sets of u16.
    pub road_potholes: RefCell<UnorderedSet<u32>>,
    pub road_fixed_potholes: RefCell<UnorderedSet<u32>>,
    /// Two unordered sets of u16.
    pub rail_holes: RefCell<UnorderedSet<u32>>,
    pub rail_fixed: RefCell<UnorderedSet<u32>>,
    pub scanning_iterator: RefCell<Option<Box<::av_lib::load_save_help::ScanningIterator>>>,
    /// The two path finders that Init creates.
    pub path_finder_outward: RefCell<Option<Rc<dyn PathFinderInterface>>>,
    pub path_finder_return: RefCell<Option<Rc<dyn PathFinderInterface>>>,
    /// Standard trip parameters.
    pub standard_trip_params: RefCell<StandardTripParams>,
    /// Three rows of nine u32 values, written in sequence when saving.
    pub values_ad4: RefCell<[[u32; 9]; 3]>,
    /// A safe-list iterator over lots, taken from the lot manager.
    pub lot_iterator: RefCell<Option<Rc<SafeListIterator_Lot>>>,
    /// The traffic source iterator that Init creates.
    pub traffic_source_iterator: RefCell<Option<Box<TrafficSourceIterator>>>,
    /// The second `BoundaryIterator` from Init, which covers the edge of the region with one cell
    /// of slack.
    pub boundary_iterator: RefCell<Option<Box<BoundaryIterator>>>,
    /// Maximum speed for each trip type (9) and congestion level (13), in cells per minute.
    pub max_speed_by_type: RefCell<[[f32; 13]; 9]>,
    /// 13 floats, used by `UpdateRoadsBudget` and `UpdateMassTransitBudget`.
    pub budget_factors: RefCell<[f32; 13]>,
    /// Nine raw values copied directly from a float vector.
    pub travel_mode_costs: RefCell<[f32; 9]>,
    /// Thirteen floats, with their inverses in `inverse_max_speed_by_network`.
    pub max_speed_by_network: RefCell<[f32; 13]>,
    pub inverse_max_speed_by_network: RefCell<[f32; 13]>,
    /// Nine bools each, this set and `travel_type_flags_e95`.
    pub travel_type_traffic_flags: RefCell<[bool; 9]>,
    pub travel_type_flags_e95: RefCell<[bool; 9]>,
    /// Travel strategies: four groups of three percentages each, stored as u8.
    pub travel_strategies: RefCell<[[u8; 3]; 4]>,
    pub inverse_intersection_factors: RefCell<Vec<f32>>,
    /// Nine floats each, this one plus `initial_costs_f04` and `initial_costs_f28`.
    pub initial_costs_ee0: RefCell<[f32; 9]>,
    pub initial_costs_f04: RefCell<[f32; 9]>,
    pub initial_costs_f28: RefCell<[f32; 9]>,
    pub background_traffic_factors: RefCell<[f32; 3]>,
    /// Response curves of type `ResponseCurve`.
    pub entry_cost_curve: RefCell<ResponseCurve>,
    pub funding_curve: RefCell<ResponseCurve>,
    pub accident_traffic_curve: RefCell<ResponseCurve>,
    pub accident_capacity_curve: RefCell<ResponseCurve>,
    /// The background trip worker of live runs and the pass it is on. Never saved.
    pub trip_worker: RefCell<TripWorkerState>,
}

framework::concrete_slot!(TrafficSimulator);

impl TrafficSimulator {
    /// Constructor. Zeroes all pointers and containers, then sets these defaults: 1, -1, 1, 1.0, 2, 1,
    /// `tract_size` = 1, 1/32, 1.2 and 1.2, 32.0, kPercentageOneHundred twice, 0.7, 24,
    /// `byte_e20` = 60, 365, 128, 1, 90.0, 64.0, 1.0, 0.75, 0.5, 4.0, 0.0 and 0.001.
    /// It also creates a timer with period 4, four empty response curves, two traffic stats,
    /// and reserves the list capacities.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(TrafficSimState::new()),
            city: RefCell::new(None),
            message_server: RefCell::new(None),
            traffic_network: RefCell::new(None),
            air_polluting_traffic_map: RefCell::new(None),
            grid_float_50: RefCell::new(None),
            commercial_traffic_map: RefCell::new(None),
            grid_u8_60: RefCell::new(None),
            grid_u8_68: RefCell::new(None),
            trip_length_map: RefCell::new(None),
            congestion_map: RefCell::new(None),
            commute_bits_grid: RefCell::new(Vec::new()),
            cell_path_records: RefCell::new(None),
            rail_prior_bits: RefCell::new(None),
            prior_policy: Cell::new(prior_groups::PriorPolicy::ORIGINAL),
            prior_policy_rev: Cell::new(0),
            prior_inputs_seen: Cell::new((0, 0)),
            projection_journal: RefCell::new(projection::journal::Journal::new()),
            subnetwork_infos: RefCell::new(Vec::new()),
            subnetwork_infos_final: RefCell::new(Vec::new()),
            network_info_grid: RefCell::new(Vec::new()),
            neighbor_edges: Default::default(),
            neighbor_pool_holders: RefCell::new(BTreeMap::new()),
            common_pool_holder: RefCell::new(None),
            tunnels: RefCell::new(UnorderedMap::new()),
            ferry_by_first_end: RefCell::new(UnorderedMap::new()),
            ferry_by_second_end: RefCell::new(UnorderedMap::new()),
            ferry_terminals: RefCell::new(Vec::new()),
            water_path_finder: RefCell::new(None),
            ferry_neighbor_cells: RefCell::new(Vec::new()),
            potential_accidents_building: RefCell::new(Vec::with_capacity(100)),
            potential_accidents: RefCell::new(Vec::with_capacity(100)),
            timer: RefCell::new(TimerSlot::new(4)),
            next_accident_check_time: Cell::new(0),
            traffic_grids: RefCell::new(Vec::new()),
            float_grid_2b0: RefCell::new(None),
            congestion_grid: RefCell::new(None),
            edge_densities: RefCell::new(UnorderedMap::new()),
            max_cell_x_2f0: Cell::new(0),
            max_cell_z_2f4: Cell::new(0),
            deferred_connections_rect: Cell::new(None),
            lots_by_traffic_bucket: RefCell::new(BTreeMap::new()),
            traffic_stats: RefCell::new(TrafficStats::zeroed()),
            mode_stats_590: RefCell::new(vec![0; 9]),
            mode_stats_5a8: RefCell::new(vec![0; 9]),
            work_stats: RefCell::new(TrafficStats::zeroed()),
            max_congestion_by_type: RefCell::new([0.0; 12]),
            cell_counts_by_type: RefCell::new([0; 12]),
            random: RefCell::new(None),
            transit_switch_mask_grid: RefCell::new(None),
            transit_switch_key_grid: RefCell::new(None),
            transit_switches: RefCell::new(UnorderedMap::new()),
            road_budget: RefCell::new(None),
            mass_transit_budget: RefCell::new(None),
            string_8e0: RefCell::new(EngineString::new()),
            road_potholes: RefCell::new(UnorderedSet::new()),
            road_fixed_potholes: RefCell::new(UnorderedSet::new()),
            rail_holes: RefCell::new(UnorderedSet::new()),
            rail_fixed: RefCell::new(UnorderedSet::new()),
            scanning_iterator: RefCell::new(None),
            path_finder_outward: RefCell::new(None),
            path_finder_return: RefCell::new(None),
            standard_trip_params: RefCell::new(StandardTripParams::default()),
            values_ad4: RefCell::new([[0; 9]; 3]),
            lot_iterator: RefCell::new(None),
            traffic_source_iterator: RefCell::new(None),
            boundary_iterator: RefCell::new(None),
            max_speed_by_type: RefCell::new([[0.0; 13]; 9]),
            budget_factors: RefCell::new([0.0; 13]),
            travel_mode_costs: RefCell::new([0.0; 9]),
            max_speed_by_network: RefCell::new([0.0; 13]),
            inverse_max_speed_by_network: RefCell::new([0.0; 13]),
            travel_type_traffic_flags: RefCell::new([false; 9]),
            travel_type_flags_e95: RefCell::new([false; 9]),
            travel_strategies: RefCell::new([[0; 3]; 4]),
            inverse_intersection_factors: RefCell::new(Vec::new()),
            initial_costs_ee0: RefCell::new([0.0; 9]),
            initial_costs_f04: RefCell::new([0.0; 9]),
            initial_costs_f28: RefCell::new([0.0; 9]),
            background_traffic_factors: RefCell::new([0.0; 3]),
            entry_cost_curve: RefCell::new(ResponseCurve::new()),
            funding_curve: RefCell::new(ResponseCurve::new()),
            accident_traffic_curve: RefCell::new(ResponseCurve::new()),
            accident_capacity_curve: RefCell::new(ResponseCurve::new()),
            trip_worker: RefCell::new(TripWorkerState::default()),
        });
        TrafficSimulator::publish_concrete(&rc);
        rc
    }

    /// Updates travel strategies. From the tunables example, if available, each group 0 to 3 takes three bytes into its strategy entry. Then, if the ordinance simulator reports active ordinances, their ids are collected into an array sized by the active count (passed as its capacity). For each ordinance that has the integer-list property 0x8a612fee, groups 1 to 3 sum its nine ints and clamp the result to [0, 100]. Missing bytes or ints count as 0 rather than reading past the end of the data.
    /// Community fix B0422 ([`community_ordinance_travel_strategy`]): an enacted Carpool Incentive without property 0x8a612fee applies the local adjustment instead of nothing.
    pub fn update_travel_strategies(&self) {
        self.bump_world_epoch();
        self.mark_tables();
        if let Some(ex) = tuning_exemplar() {
            let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
            for g in 0..4u32 {
                let mut v: Vec<u8> = Vec::new();
                if prop_u8s(&*h, PROP_TRAVEL_STRATEGY_BASE + g, &mut v) {
                    let mut ts = self.travel_strategies.borrow_mut();
                    for k in 0..3 {
                        ts[g as usize][k] = v.get(k).copied().unwrap_or(0);
                    }
                }
            }
        }
        let Some(os) = ctx().try_ordinance_sim() else { return };
        if os.get_ordinance_on_count() == 0 {
            return;
        }
        let n = os.get_ordinance_on_count().cast_unsigned();
        let mut ids = vec![0u32; n as usize];
        let mut count = n;
        os.get_ordinance_on_array(&mut ids, &mut count);
        for &id in &ids[..count as usize] {
            let Some(o) = os.get_ordinance_by_id(id) else { continue };
            if o.get_misc_properties().is_none() {
                continue;
            }
            let h = o.get_misc_properties().expect("GetMiscProperties");
            let mut l: Vec<i32> = Vec::new();
            if !prop_i32s(&*h, PROP_ORDINANCE_TRAVEL_STRATEGY, &mut l) {
                // Community fix B0422 (live gameplay): Carpool Incentive's missing adjustment.
                match community_ordinance_travel_strategy(id) {
                    Some(fix) => l = fix.to_vec(),
                    None => continue,
                }
            }
            apply_ordinance_travel_strategy(&mut self.travel_strategies.borrow_mut(), &l);
        }
    }

    /// Loads the simulator tunables from the example resource. Without the example, nothing is loaded and the result is false. The function always returns false.
    /// Per vehicle type (0 to 9), speeds are converted to cell-per-tick values (s * 1000 / 60 / cell width) and their inverses are stored. Missing types get 0 and `FLT_MAX`. Up to 13 speeds are read. Entries past the data get 0 and `FLT_MAX`.
    /// It then loads scalar and percentage tunables, nine raw values, 13 floats and their inverses (an inverse of a value near zero is 1), and three bool lists (true past their end). A congestion-to-inverse-speed curve is loaded with each y inverted, and a scale of 255 / (last y - 1) is derived. Remaining tunables come from their properties or fall back to defaults. Finally the travel strategies are updated.
    /// Missing values read as 0 here; the source can copy uninitialised data for them.
    pub fn read_simulator_tunable_values(&self) -> bool {
        self.bump_world_epoch();
        self.mark_tables();
        let Some(ex) = tuning_exemplar() else { return false };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let h: &dyn PropertyHolderInterface = &*h;
        {
            let mut v = self.tunable_bcc();
            prop_f32(h, PROP_FBCC, &mut v);
            self.put_tunable_bcc(v);
        }
        let mut l216: Vec<f32> = Vec::new();
        for t in 0..9usize {
            let found = prop_f32s(h, PROP_MAX_SPEED_BASE + t.trunc::<u32>(), &mut l216);
            THREAD_STATE.with(|tls| {
                let inv = &tls.inverse_maximum_speed;
                let mut inv = inv.borrow_mut();
                let mut sp = self.max_speed_by_type.borrow_mut();
                if !found {
                    for i in 0..13 {
                        sp[t][i] = 0.0;
                        inv[t][i] = f32::MAX;
                    }
                    return;
                }
                let count = l216.len().trunc::<i32>();
                let n = if count < 14 { count } else { 13 };
                for i in 0..n.max(0).wrap::<usize>() {
                    let s = l216[i];
                    if s > 0.0 {
                        let w = ctx().city().cell_width_x();
                        let v = s * 1000.0 / 60.0 / w;
                        sp[t][i] = v;
                        inv[t][i] = 1.0 / v;
                    } else {
                        sp[t][i] = 0.0;
                        inv[t][i] = f32::MAX;
                    }
                }
                if count <= 12 {
                    for i in n.max(0).wrap::<usize>()..13 {
                        sp[t][i] = 0.0;
                        inv[t][i] = f32::MAX;
                    }
                }
            });
        }
        {
            let mut v = self.traffic_scale();
            prop_f32(h, PROP_FBD4, &mut v);
            self.put_traffic_scale(v);
        }
        {
            let mut v = self.tunable_bd0();
            prop_f32(h, PROP_FBD0, &mut v);
            self.put_tunable_bd0(v);
        }
        let mut l344: Vec<f32> = Vec::new();
        prop_f32s(h, PROP_FDAC, &mut l344);
        {
            let mut a = self.budget_factors.borrow_mut();
            for i in 0..13 {
                a[i] = if l344.len() > i { l344[i] } else { 0.0 };
            }
        }
        {
            let mut v = self.roads_max_funding();
            prop_percentage(h, PROP_FDE0, &mut v);
            self.put_roads_max_funding(v);
        }
        {
            let mut v = self.transit_max_funding();
            prop_percentage(h, PROP_FDE4, &mut v);
            self.put_transit_max_funding(v);
        }
        {
            let mut v = self.damaged_road_value();
            prop_f32(h, PROP_FDE8, &mut v);
            self.put_damaged_road_value(v);
        }
        {
            let mut v = self.days_per_year();
            prop_u32(h, PROP_FEA0, &mut v);
            self.put_days_per_year(v);
        }
        {
            let mut v = self.lot_bucket_count();
            prop_u32(h, PROP_FEA4, &mut v);
            self.put_lot_bucket_count(v);
        }
        {
            let mut v = self.value_ea8();
            prop_u32(h, PROP_FEA8, &mut v);
            self.put_value_ea8(v);
        }
        let mut l376: Vec<f32> = Vec::new();
        if prop_f32s(h, PROP_FDFC, &mut l376) {
            let mut a = self.travel_mode_costs.borrow_mut();
            for i in 0..9 {
                a[i] = l376.get(i).copied().unwrap_or(0.0);
            }
        }
        let mut l312: Vec<f32> = Vec::new();
        if prop_f32s(h, PROP_FE24, &mut l312) {
            let (mut a, mut b) =
                (self.max_speed_by_network.borrow_mut(), self.inverse_max_speed_by_network.borrow_mut());
            for i in 0..13 {
                let v = if l312.len() > i { l312[i] } else { 0.0 };
                a[i] = v;
                b[i] = if f64::from(v.abs()) > 1e-10 { 1.0 / v } else { 1.0 };
            }
        }
        let mut lb: Vec<bool> = Vec::new();
        let bits = |lb: &Vec<bool>, out: &mut [bool; 9]| {
            for i in 0..9 {
                out[i] = if lb.len() > i { lb[i] } else { true };
            }
        };
        if prop_bools(h, PROP_FE8C, &mut lb) {
            bits(&lb, &mut self.travel_type_traffic_flags.borrow_mut());
        }
        if prop_bools(h, PROP_TRAVEL_TYPE_AFFECTED, &mut lb) {
            THREAD_STATE.with(|tls| bits(&lb, &mut tls.travel_type_affected_by_traffic.borrow_mut()));
        }
        if prop_bools(h, PROP_FE95, &mut lb) {
            bits(&lb, &mut self.travel_type_flags_e95.borrow_mut());
        }
        let mut cpts: Vec<GridPoint<f32>> = Vec::new();
        CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| {
            let mut c = c.borrow_mut();
            response_curve_from_key(&mut c, &K_TRAFFIC_TUNING_KEY, PROP_CONGESTION_CURVE);
            c.get_response_curve_data(&mut cpts);
            for p in &mut cpts {
                p.y = 1.0 / p.y;
            }
            c.set_response_curve_data(&cpts);
        });
        let last = cpts.last().expect("empty congestion curve: the original reads end[-1] (crashes)");
        self.put_congestion_map_scale(255.0 / (last.y + -1.0));
        {
            let mut v = self.trip_scale();
            prop_f32(h, PROP_FEAC, &mut v);
            self.put_trip_scale(v);
        }
        let mut l248: Vec<f32> = Vec::new();
        if prop_f32s(h, PROP_FEC8, &mut l248) {
            let n = l248.len().trunc::<u8>();
            self.put_intersection_radius(n);
            let mut v = self.inverse_intersection_factors.borrow_mut();
            v.resize(n as usize, 0.0);
            for i in 0..n as usize {
                v[i] = 1.0 / l248[i];
            }
        }
        let mut l120: Vec<f32> = Vec::new();
        for (id, arr) in [
            (PROP_FEE0, &self.initial_costs_ee0),
            (PROP_FF04, &self.initial_costs_f04),
            (PROP_FF28, &self.initial_costs_f28),
        ] {
            if prop_f32s(h, id, &mut l120) {
                let mut a = arr.borrow_mut();
                for i in 0..9 {
                    a[i] = if l120.len() > i { l120[i] } else { 0.0 };
                }
            }
        }
        {
            let mut v = self.value_f4c();
            prop_f32(h, PROP_FF4C, &mut v);
            self.put_value_f4c(v);
        }
        {
            let mut v = self.freight_scaling_factor();
            prop_f32(h, PROP_FF5C, &mut v);
            self.put_freight_scaling_factor(v);
        }
        {
            let mut v = self.value_f60();
            prop_f32(h, PROP_FF60, &mut v);
            self.put_value_f60(v);
        }
        {
            let mut v = self.trip_scale_for_display();
            prop_f32(h, PROP_FF64, &mut v);
            self.put_trip_scale_for_display(v);
        }
        {
            let mut v = self.value_f68();
            prop_f32(h, PROP_FF68, &mut v);
            self.put_value_f68(v);
        }
        let mut l280: Vec<f32> = Vec::new();
        if prop_f32s(h, PROP_FF50, &mut l280) {
            let mut a = self.background_traffic_factors.borrow_mut();
            let count = l280.len().trunc::<i32>();
            let n = if count > 0 { count.min(3).wrap::<usize>() } else { 0 };
            a[..n].copy_from_slice(&l280[..n]);
            for x in a.iter_mut().skip(n) {
                *x = 1.0;
            }
        }
        let curve = |c: &RefCell<ResponseCurve>, id: u32, def: &[(f32, f32)]| match h.get_property(id) {
            Some(p) => {
                c.borrow_mut().set_response_curve_data_from_property(Some(&*p));
            }
            None => {
                c.borrow_mut().set_response_curve_data(&pts(def));
            }
        };
        curve(&self.entry_cost_curve, PROP_CURVE_FF78, &[(0.0, 0.0), (1.0, 1.0)]);
        curve(
            &self.accident_traffic_curve,
            PROP_CURVE_FFB8,
            &[(0.0, 0.0), (0.25, 0.0), (1.0, f32::from_bits(0x3d4c_cccd)), (2.0, 0.25)],
        );
        curve(&self.accident_capacity_curve, PROP_CURVE_FFD8, &[(0.0, 1.0), (1000.0, 1.0)]);
        self.put_accident_duration(10.0);
        {
            let mut v = self.accident_duration();
            prop_f32(h, PROP_FFF8, &mut v);
            self.put_accident_duration(v);
        }
        self.put_accident_check_interval(60.0);
        {
            let mut v = self.accident_check_interval();
            prop_f32(h, PROP_FFFC, &mut v);
            self.put_accident_check_interval(v);
        }
        curve(
            &self.funding_curve,
            PROP_CURVE_FF98,
            &[
                (0.0, f32::from_bits(0x3ca3_d70a)),
                (100.0, f32::from_bits(0xbc23_d70a)),
                (120.0, f32::from_bits(0xbd23_d70a)),
            ],
        );
        self.put_rail_accident_chance(1.0);
        {
            let mut v = self.rail_accident_chance();
            prop_f32(h, PROP_FF6C, &mut v);
            self.put_rail_accident_chance(v);
        }
        {
            let mut v = self.ferry_use_factor();
            prop_f32(h, PROP_FF70, &mut v);
            self.put_ferry_use_factor(v);
        }
        self.update_travel_strategies();
        false
    }
}

// ---------------------------------------------------------------------------------------------
// Init/Shutdown (R5-O0-11b): constantes e ajudantes
// ---------------------------------------------------------------------------------------------

/// Set the first time init runs. Guards one-time static setup.
pub static STATIC_INITIALIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Notification ids registered with the MS2 service during init, in order.
pub const INIT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::CityPostInit,
    msg::LotStateChanged,
    msg::ExemplarChanged,
    msg::ConnectionCreated,
    msg::ConnectionDeleted,
    msg::FundingPercentageChanged,
    msg::OrdinanceOn
];
/// Notification ids removed from the MS2 service during shutdown, in order.
pub const SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::OrdinanceOn,
    msg::FundingPercentageChanged,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::CityPostInit,
    msg::LotStateChanged,
    msg::ExemplarChanged,
    msg::ConnectionCreated,
    msg::ConnectionDeleted
];
/// O primeiro argumento de todo SetDepartmentName/SetName do Init (`movl $0x6a3ff01c, %esi`).
pub const BUDGET_NAME_GROUP: u32 = 0x6a3f_f01c;

/// `SL::spMS2`: o servidor do framework ou um trait object embrulhado.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The `SimGrid<T>` that Init builds inline, with two of its fields set to 1,
/// then sets the tract size with `SL::spCity` and sets the instance ID.
/// It also builds the grid for the new positions of `traffic_grids` (the same effect, reached through
/// a reference count increment, initialization, tract size and instance ID calls).
fn new_grid<T: ::av_lib::sim_grid::SimGridValue>(tract: i32, id: u32) -> Rc<dyn SimGridInterface<T>>
where
    ::av_lib::sim_grid::SimGrid<T>: SimGridInterface<T>,
{
    let g = ::av_lib::sim_grid::SimGrid::<T>::new();
    framework::refcount::add_ref(&*g); // Adds a reference to the grid. The grid shuts down when its last reference is released.
    SimGridInterface::init(&*g);
    let g: Rc<dyn SimGridInterface<T>> = g;
    g.set_tract_size(tract);
    g.set_instance_id(id);
    g
}

/// `if (grade == 0) grade = nova`.
fn fill_grid<T: ?Sized>(slot: &RefCell<Option<Rc<T>>>, make: impl FnOnce() -> Rc<T>) {
    if slot.borrow().is_none() {
        let g = make();
        *slot.borrow_mut() = Some(g);
    }
}

/// O par do Shutdown: Shutdown (slot 4), Release (slot 2) e nulo.
fn shut_grid<T: 'static>(slot: &RefCell<Option<Rc<dyn SimGridInterface<T>>>>) {
    let g = slot.borrow_mut().take();
    if let Some(g) = g {
        g.shutdown();
        drop(g);
    }
}

impl TrafficSimulator {
    /// this+8 (o MessageTarget2Interface) como os AddAgent/AddNotification o recebem.
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4TrafficSimulator outside its Rc") as TargetRef
    }
}

/// Stops the trip worker (cancel and join) before the simulator goes; Rust drops the fields.
impl Drop for TrafficSimulator {
    fn drop(&mut self) {
        self.stop_trip_worker();
    }
}

impl Object for TrafficSimulator {
    // Reference counting and interface lookup. Interface ids are checked in a fixed order. AddRef increments the count and returns it. Release decrements the count while it is at least 2 and returns it. On the last release the simulator shuts down and is freed. In Rust, dropping the last Rc does this.
    framework::interfaces! { TrafficSimulator [ref_count signed => TrafficSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn TrafficSimulatorInterface,
    } }
}

impl TrafficSimulatorInterface for TrafficSimulator {
    /// Initialises the simulator once. If already started, returns true. Otherwise it sets the started and static-initialised flags, reads tunables, and registers three agents (types 0, 6 and 4, priority 2). It subscribes to nine notifications and obtains the city, map size and grids (creating any missing ones), the edge vectors, the traffic network, the per-cell and other vectors, the random source, the budgets and lines, the iterators, and the two path finders. It zeroes the traffic counters, creates the trip-capacity property holder, the water path finder, and starts the timer (unit 5).
    /// Allocations that the source leaks (the old per-cell array and the network info) are dropped here.
    fn init(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        self.put_initialized(1);
        STATIC_INITIALIZED.store(true, std::sync::atomic::Ordering::Relaxed);
        self.read_simulator_tunable_values();

        let name = EngineString::from_str("cSC4TrafficSimulator");
        let target = self.target();
        let sim = ctx().simulator();
        for kind in [0, 6, 4] {
            sim.add_agent(Some(&target), kind, &name, 2);
        }
        if self.message_server.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original falls into AddRef)");
            *self.message_server.borrow_mut() = Some(ms2.clone());
            INIT_NOTIFICATIONS.add(&*ms2, &target);
        }
        if self.city.borrow().is_none() {
            let city = ctx().city();
            *self.city.borrow_mut() = Some(city);
        }
        let city = self.city.borrow().clone().expect("+0x20");
        let cx = city.cell_count_x();
        self.put_cell_count_x(cx);
        let cz = city.cell_count_z();
        self.put_cell_count_z(cz);
        let (x2, z2) = (cx.wrapping_sub(1), cz.wrapping_sub(1));
        self.put_max_cell_x(x2);
        self.put_max_cell_z(z2);
        self.put_min_cell_x(0);
        self.put_min_cell_z(0);
        self.max_cell_x_2f0.set(x2);
        self.max_cell_z_2f4.set(z2);
        // Fills each neighbor edge list with n default entries. The first and third lists take the
        // Z cell count, the second and fourth take the X cell count (int converted to size_t).
        for (v, n) in self.neighbor_edges.iter().zip([cz, cx, cz, cx]) {
            *v.borrow_mut() = vec![NeighborEdgeEntry::default(); (n as isize).cast_unsigned()];
        }
        if self.traffic_network.borrow().is_none() {
            let net = city.get_traffic_network().expect("GetTrafficNetwork null (the original falls into AddRef)");
            *self.traffic_network.borrow_mut() = Some(net);
        }

        let tract = self.tract_size();
        fill_grid(&self.air_polluting_traffic_map, || new_grid::<u8>(tract, 0x89d5_c3a2));
        fill_grid(&self.grid_float_50, || new_grid::<f32>(tract, 0x69d5_c3ac));
        fill_grid(&self.commercial_traffic_map, || new_grid::<u8>(4, 0xcabd_2925));
        fill_grid(&self.grid_u8_60, || new_grid::<u8>(4, 0xcabd_2926));
        fill_grid(&self.grid_u8_68, || new_grid::<u8>(1, 0x69d5_c3b5));
        fill_grid(&self.trip_length_map, || new_grid::<u8>(1, 0x69d5_c3bf));
        // With 5 or fewer grids in `traffic_grids`, it resizes the list to 6 and creates one float
        // grid per new position, with id 0x69d5c3e0 + i (the same calls as above: a reference count
        // increment, initialization, setting the tract size to 1 and setting the instance ID).
        let n = self.traffic_grids.borrow().len();
        if n <= 5 {
            for i in n..6 {
                let g = new_grid::<f32>(1, 0x69d5_c3e0u32.wrapping_add(i.trunc::<u32>()));
                self.traffic_grids.borrow_mut().push(g);
            }
        }
        fill_grid(&self.float_grid_2b0, || new_grid::<f32>(1, 0x69d5_c3fa));
        fill_grid(&self.congestion_map, || new_grid::<u8>(1, 0x69d5_c402));
        fill_grid(&self.congestion_grid, || new_grid::<f32>(1, 0x69d5_c40e));

        let rows = (cx.cast_unsigned()).wrapping_add(2);
        if rows as usize != self.commute_bits_grid.borrow().len() {
            let cols = (cz.cast_unsigned()).wrapping_add(2) as usize;
            let mut v = self.commute_bits_grid.borrow_mut();
            v.resize_with(rows as usize, Vec::new);
            for row in v.iter_mut() {
                *row = vec![0; cols];
            }
        }
        fill_grid(&self.transit_switch_mask_grid, || new_grid::<u8>(1, 0x69d5_c424));
        fill_grid(&self.transit_switch_key_grid, || new_grid::<u32>(1, 0x69d5_c42d));
        {
            let mut v = self.network_info_grid.borrow_mut();
            v.clear();
            v.resize_with(cx.cast_unsigned() as usize, Vec::new);
            for row in v.iter_mut() {
                row.resize(cz.cast_unsigned() as usize, None);
            }
        }
        self.alloc_cell_records();
        if self.random.borrow().is_none() {
            // Seed from local time and date: seconds since the time reference date, with day 0 giving 0. This matches the other random seeds.
            use ::av_lib::lot_base_texture_occupant::{local_now, local_time_random_seed};
            let seed = local_time_random_seed(local_now(), 0);
            *self.random.borrow_mut() = Some(Box::new(RandomSuper::new(seed)));
        }

        let bs = ctx().try_budget_sim();
        let bs = || bs.clone().expect("SL::spBudgetSim null (the original crashes)");
        let line = |d: &Rc<dyn DepartmentBudgetInterface>, i: u32| {
            d.create_line_item(i, false).expect("CreateLineItem null (the original crashes)")
        };
        let get = |d: &Rc<dyn DepartmentBudgetInterface>, i: u32| d.get_line_item(i);
        if self.road_budget.borrow().is_none() {
            let d = bs()
                .create_department_budget(0xc921_ceea, 0xaa36_9059)
                .expect("CreateDepartmentBudget null (the original crashes)");
            *self.road_budget.borrow_mut() = Some(d.clone());
            d.set_department_name(BUDGET_NAME_GROUP, 0x4a49_3b73);
            d.set_max_allowed_funding_percentage(&self.roads_max_funding());
            line(&d, 1).set_name(BUDGET_NAME_GROUP, 0xea84_46be);
            line(&d, 2).set_name(BUDGET_NAME_GROUP, 0x2a84_46da);
            line(&d, 3).set_name(BUDGET_NAME_GROUP, 0x2a84_46df);
        }
        if self.mass_transit_budget.borrow().is_none() {
            let d = bs()
                .create_department_budget(0xc921_ceeb, 0xaa36_9059)
                .expect("CreateDepartmentBudget null (the original crashes)");
            *self.mass_transit_budget.borrow_mut() = Some(d.clone());
            d.set_department_name(BUDGET_NAME_GROUP, 0xea49_3b83);
            d.set_max_allowed_funding_percentage(&self.transit_max_funding());
            line(&d, 1);
            get(&d, 1).expect("GetLineItem(1)").set_name(BUDGET_NAME_GROUP, 0xea5f_96e7);
            line(&d, 2);
            let li = get(&d, 2).expect("GetLineItem(2)");
            li.set_type(LineItem_LineItemType(1));
            li.set_name(BUDGET_NAME_GROUP, 0x8a5f_978c);
            line(&d, 3).set_name(BUDGET_NAME_GROUP, 0x6a8b_0cfb);
        }
        let d0 = self.road_budget.borrow().clone().expect("+0x8d0");
        let d8 = self.mass_transit_budget.borrow().clone().expect("+0x8d8");
        if get(&d8, 4).is_none() {
            line(&d8, 4).set_name(BUDGET_NAME_GROUP, 0x2ab7_ea93);
        }
        if get(&d8, 5).is_none() {
            line(&d8, 5).set_name(BUDGET_NAME_GROUP, 0x8bce_33e0);
        }
        if get(&d0, 4).is_none() {
            line(&d0, 4).set_name(BUDGET_NAME_GROUP, 0xcbce_33d5);
        }
        if get(&d8, 6).is_none() {
            line(&d8, 6).set_name(BUDGET_NAME_GROUP, 0x8bce_33e1);
        }
        if get(&d0, 5).is_none() {
            let li = line(&d0, 5);
            li.set_name(BUDGET_NAME_GROUP, 0x0c3b_f3c4);
            li.set_type(LineItem_LineItemType(1));
        }
        if get(&d0, 6).is_none() {
            line(&d0, 6).set_name(BUDGET_NAME_GROUP, 0xea5f_96e7);
        }

        if self.scanning_iterator.borrow().is_none() {
            // Zeroes the first byte. The second byte stays as the allocator left it, which is 0
            // here.
            let mut r = IntRect { left: 0, top: 0, right: self.max_cell_x(), bottom: self.max_cell_z() };
            if r.right < 0 {
                r.right = 0;
            }
            if r.bottom < 0 {
                r.bottom = 0;
            }
            *self.scanning_iterator.borrow_mut() = Some(Box::new(::av_lib::load_save_help::ScanningIterator {
                byte_0: 0,
                value_4: 0,
                value_8: 0,
                value_c: 1,
                rect: r,
            }));
            self.put_sim_cycle_state(0);
            self.put_intersection_dirty(0);
        }
        if self.path_finder_outward.borrow().is_none() {
            let p = Some(self.create_path_finder_impl());
            *self.path_finder_outward.borrow_mut() = p;
            self.put_trip_split_flag(0);
        }
        if self.path_finder_return.borrow().is_none() {
            let p = Some(self.create_path_finder_impl());
            *self.path_finder_return.borrow_mut() = p;
        }
        {
            let mut t = self.standard_trip_params.borrow_mut();
            t.path_finder_a = self.path_finder_outward.borrow().as_ref().map(Rc::downgrade);
            t.path_finder_b = self.path_finder_return.borrow().as_ref().map(Rc::downgrade);
        }
        if self.lot_iterator.borrow().is_none() {
            let lm = ctx().lot_manager();
            *self.lot_iterator.borrow_mut() = Some(lm.get_safe_lot_iterator());
        }
        if self.boundary_iterator.borrow().is_none() {
            // Pads the cell range by one cell on each side: the left and top edges move by -1, the
            // right and bottom edges by 1,
            // and the bottom edge never ends up before the top edge.
            let (x1, z1) = (self.min_cell_x().wrapping_sub(1), self.min_cell_z().wrapping_sub(1));
            let (x2, z2) = (self.max_cell_x_2f0.get().wrapping_add(1), self.max_cell_z_2f4.get().wrapping_add(1));
            let r = IntRect { left: x1, top: z1, right: x2.max(x1), bottom: z2.max(z1) };
            *self.boundary_iterator.borrow_mut() =
                Some(Box::new(BoundaryIterator { state: 0, byte_1: 0, cur_x: 0, cur_z: 0, step: 1, rect: r }));
        }
        if self.traffic_source_iterator.borrow().is_none() {
            *self.traffic_source_iterator.borrow_mut() = Some(Box::new(TrafficSourceIterator::default()));
            self.traffic_source_iterator.borrow().as_ref().expect("+0xb50").reset();
        }
        self.put_reset_path_finders(1);
        // Order in which init zeroes these fields: the pair at 0x32c and 0x330, then 0x338, 0x33c, the pair at 0x344 and 0x348, then 0x334, 0x340 and 0x34c.
        self.put_trip_book([0; 9]);

        // Creates a new property holder, replacing the current one and releasing the old one. Sets its max trip capacity with arguments 3 and 0xffffffff through this simulator's setter.
        let holder: Rc<dyn PropertyHolderInterface> = ::av_lib::property::PropertyHolder::new().into_rc();
        let old = self.common_pool_holder.borrow_mut().replace(holder.clone());
        drop(old);
        TrafficSimulatorInterface::set_max_trip_capacity(self, Some(&holder), 3, 0xffff_ffff);
        // Creates the water pathfinder and swaps it into `water_path_finder` in the same way as the
        // other swaps, then runs Init.
        let wpf = crate::water_pathfinder::WaterPathFinder::new();
        let old = self.water_path_finder.borrow_mut().replace(wpf);
        drop(old);
        let wpf = self.water_path_finder.borrow().clone().expect("+0x200");
        wpf.init();
        self.next_accident_check_time.set(0);
        let mut t = self.timer.borrow_mut();
        t.set_units(5);
        t.start();
        true
    }

    /// Returns true straight away if the simulator was never started. Otherwise clears the started flag and releases, in order: two fields;
    /// six grids; the path records grids (then resized to 0); two more grids; one more grid; the network info lists; the budgets; the transit
    /// switches (each released, then cleared); the path finders; the lot iterator; the notification removals and release of the message service;
    /// removal of the agent from the city's simulator; the property holders (released in key order, then cleared); one holder (zeroed before
    /// release); and the water pathfinder (shut down, then nulled and released).
    fn shutdown(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.put_initialized(0);
        self.stop_trip_worker();
        drop(self.traffic_network.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        shut_grid(&self.air_polluting_traffic_map);
        shut_grid(&self.grid_float_50);
        shut_grid(&self.commercial_traffic_map);
        shut_grid(&self.grid_u8_60);
        shut_grid(&self.grid_u8_68);
        shut_grid(&self.trip_length_map);
        {
            let grids = std::mem::take(&mut *self.traffic_grids.borrow_mut());
            for g in grids {
                g.shutdown();
                drop(g);
            }
        }
        shut_grid(&self.float_grid_2b0);
        shut_grid(&self.congestion_map);
        shut_grid(&self.congestion_grid);
        self.commute_bits_grid.borrow_mut().clear();
        shut_grid(&self.transit_switch_mask_grid);
        shut_grid(&self.transit_switch_key_grid);
        // Each network info list (linked through its next pointer) goes with its Rc; then the
        // vectors.
        self.network_info_grid.borrow_mut().clear();
        *self.cell_path_records.borrow_mut() = None;
        *self.rail_prior_bits.borrow_mut() = None;
        *self.random.borrow_mut() = None;
        drop(self.road_budget.borrow_mut().take());
        drop(self.mass_transit_budget.borrow_mut().take());
        // Releases the pointer of each transit switch in the hash list's order, and clears the list.
        self.transit_switches.borrow_mut().clear();
        *self.scanning_iterator.borrow_mut() = None;
        drop(self.path_finder_outward.borrow_mut().take());
        drop(self.path_finder_return.borrow_mut().take());
        drop(self.lot_iterator.borrow_mut().take());
        *self.boundary_iterator.borrow_mut() = None;
        drop(self.traffic_source_iterator.borrow_mut().take());
        let ms2 = self.message_server.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let target = self.target();
            SHUTDOWN_NOTIFICATIONS.remove(&*ms2, &target);
            drop(ms2);
        }
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        let holders = std::mem::take(&mut *self.neighbor_pool_holders.borrow_mut());
        for (_, h) in holders {
            drop(h);
        }
        let h = self.common_pool_holder.borrow_mut().take();
        drop(h);
        let Some(wpf) = self.water_path_finder.borrow().clone() else {
            return true;
        };
        wpf.shutdown();
        let w = self.water_path_finder.borrow_mut().take();
        drop(w);
        true
    }
    fn get_simulator_type(&self) -> i32 {
        0x8802_7f0du32.cast_signed()
    }
    /// Creates a path finder: see [`Self::create_path_finder_impl`].
    fn create_path_finder(&self, out_path_finder: &mut Option<Rc<dyn PathFinderInterface>>) -> bool {
        *out_path_finder = Some(self.create_path_finder_impl());
        true
    }
    fn setup_path_finder_for_lot(
        &self,
        path_finder: Option<&Rc<dyn PathFinderInterface>>,
        lot: Option<&Rc<dyn LotInterface>>,
    ) -> i32 {
        self.setup_path_finder_for_lot_impl(path_finder, lot)
    }
    fn get_air_polluting_traffic_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.air_polluting_traffic_map.borrow().clone()
    }
    fn get_commercial_traffic_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.commercial_traffic_map.borrow().clone()
    }
    fn get_congestion_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.congestion_map.borrow().clone()
    }
    /// See [`Self::background_traffic`].
    fn get_background_traffic(&self, x: i32, z: i32) -> f32 {
        self.background_traffic(x, z)
    }
    /// See [`Self::traffic_edge_density`].
    fn get_traffic_edge_density(
        &self,
        x: u8,
        z: u8,
        travel_type: TrafficSimulator_TravelType,
        ignore_ferry: bool,
    ) -> Rc<TrafficSimulator_TrafficEdgeDensity> {
        self.get_traffic_edge_density_at(u16::from(x), u16::from(z), travel_type, ignore_ferry)
    }
    /// See [`Self::traffic_edge_density_at`]: the cell may pass column or row 255 in a city wider than 256 cells.
    fn get_traffic_edge_density_at(
        &self,
        x: u16,
        z: u16,
        travel_type: TrafficSimulator_TravelType,
        ignore_ferry: bool,
    ) -> Rc<TrafficSimulator_TrafficEdgeDensity> {
        let mut d = self.traffic_edge_density_at(x, z, travel_type.0, ignore_ferry);
        // port-only mod site: EdgeDensity (no mod: not called). Patches f0 and f20 (= saturating sum of f0).
        if let Some(t) = crate::path_finder::mod_edge_density(x, z, travel_type.0, ignore_ferry, &d.grid) {
            d.grid = t;
            d.total = t.iter().flatten().fold(0u16, |s, v| s.saturating_add(*v));
        }
        Rc::new(d)
    }
    fn get_trip_length_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.trip_length_map.borrow().clone()
    }
    fn get_trip_scale(&self) -> f32 {
        self.trip_scale()
    }
    fn get_trip_scale_for_display(&self) -> f32 {
        self.trip_scale_for_display()
    }
    fn is_road_damaged(&self, x: i32, z: i32) -> bool {
        self.road_fixed_potholes.borrow().contains(&self.cell_key(x, z))
    }
    fn check_rail_accident(&self, x: i32, z: i32) -> bool {
        let key = self.cell_key(x, z);
        if !self.rail_fixed.borrow().contains(&key) {
            return false;
        }
        let r = self
            .random
            .borrow_mut()
            .as_mut()
            .expect("+0x880 cRZRandomSuper null (the original crashes)")
            .random_double_uniform();
        f64::from(self.rail_accident_chance()) > r
    }
    fn get_last_monthly_income(&self) -> f32 {
        self.last_monthly_income()
    }
    fn set_max_trip_capacity(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        trip_index: u32,
        capacity: u32,
    ) -> i32 {
        // Tail-calls `set_trip_capacity`, which returns nothing, so the return value would be garbage; 0 is returned instead. Panics if the holder is null.
        set_trip_capacity(
            &**property_holder.expect("cISCPropertyHolder null (the original crashes)"),
            trip_index,
            capacity,
        );
        0
    }
    fn get_max_trip_capacity(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, trip_index: u32) -> i32 {
        get_trip_capacity(&**property_holder.expect("cISCPropertyHolder null (the original crashes)"), trip_index)
    }
    fn get_traffic_arrived(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, trip_index: u32) -> i32 {
        get_trip_capacity(
            &**property_holder.expect("cISCPropertyHolder null (the original crashes)"),
            trip_index.wrapping_add(8),
        )
    }
    /// Returns the safe-list lot iterator when the cycle state (`sim_cycle_state`) is 1, otherwise None. It is the same iterator the lot manager handed out,
    /// and lot creation calls `AddAfter` on it.
    fn get_desired_lot_insertion_point(&self) -> Option<Rc<SafeListIterator_Lot>> {
        if self.sim_cycle_state() != 1 {
            return None;
        }
        self.lot_iterator.borrow().clone()
    }
    /// See [`Self::capacity`].
    fn get_capacity(&self, network_type: TrafficSimulator_NetworkType, x: i32, z: i32) -> f32 {
        self.capacity(network_type.0, x, z)
    }
    /// See [`Self::travel_time_ratio`].
    fn get_travel_time_ratio(&self, x: i32, z: i32, travel_type: TrafficSimulator_TravelType) -> f32 {
        self.travel_time_ratio(x, z, travel_type.0)
    }
    /// See [`Self::connection_count`].
    fn get_connection_count(&self, network_type: TrafficSimulator_NetworkType, x: i32, z: i32) -> i32 {
        self.connection_count(network_type.0, x, z)
    }
    /// See [`Self::travel_strategy_percentages`].
    fn get_travel_strategy_percentages(
        &self,
        wealth_type: BuildingOccupant_WealthType,
        out_percentages: &mut Vec<Percentage>,
    ) {
        self.travel_strategy_percentages(wealth_type.0, out_percentages);
    }
    fn get_freight_scaling_factor(&self) -> f32 {
        self.freight_scaling_factor()
    }
    fn get_transit_switches(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        out_occupants.clear();
        for (_, ts) in self.transit_switches.borrow().iter() {
            out_occupants.push(ts.occupant.clone().expect("TransitSwitch +0x0 null (the original falls into AddRef)"));
        }
    }
    fn get_ferry_route_between_tiles(&self, x1: i32, z1: i32, x2: i32, z2: i32) -> Option<Vec<u8>> {
        self.ferry_route_between_tiles(x1, z1, x2, z2)
    }
    fn get_all_ferry_routes(&self, out_vecs: &mut Vec<Vec<u8>>) {
        out_vecs.clear();
        for t in self.ferry_terminals.borrow().iter() {
            for l in &t.terminal_links {
                out_vecs.push(l.route.clone());
            }
            for l in &t.neighbor_links {
                out_vecs.push(l.route_forward.clone());
            }
        }
    }
    /// See [`Self::ferry_routes_in_use`].
    fn get_ferry_routes_in_use(&self, out_ferry_route_infos: &mut Vec<TrafficSimulator_FerryRouteInfo>) {
        self.ferry_routes_in_use(out_ferry_route_infos);
    }
    fn get_ferry_terminal_count(&self, ferry_type: TrafficSimulator_FerryType) -> i32 {
        // Reads the ferry count for the terminal type from `*(int *)(this + 0x23c + tipo * 4)`:
        // three consecutive counts (`ferry_count_cell`).
        match i64::from(ferry_type.0) {
            0 => self.ferry_terminal_count_type0(),
            1 => self.ferry_terminal_count_type1().cast_signed(),
            2 => self.ferry_terminal_count_type2(),
            t => panic!("GetFerryTerminalCount: type {t} reads outside +0x23c..+0x244"),
        }
    }
    fn get_water_route(&self, x1: i32, z1: i32, x2: i32, z2: i32, out_route: &mut Vec<u8>) -> bool {
        let wpf =
            self.water_path_finder.borrow().clone().expect("+0x200 cSC4WaterPathFinder null (the original crashes)");
        let mut count = 0i32;
        wpf.find_path(x1, z1, x2, z2, &mut count, Some(out_route), None)
    }
    fn get_traffic_stats(&self) -> Rc<TrafficSimulator_TrafficStats> {
        // Unlike the original game, which returns the address of `traffic_stats`, this returns a
        // snapshot of it (the readers, the advisor traffic code,
        // only read it right away), so no borrow of `traffic_stats` stays alive while the simulator
        // updates it.
        Rc::new(self.traffic_stats.borrow().clone())
    }
    /// See [`TrafficSimulator::transit_switch_query_data`].
    fn get_transit_switch_query_data(
        &self,
        x: u32,
        z: u32,
        out_query_data: &mut TrafficSimulator_TransitSwitchQueryData,
    ) -> bool {
        self.transit_switch_query_data(x, z, out_query_data)
    }
    fn are_lots_connected(&self, lot: Option<&Rc<dyn LotInterface>>, other_lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let a = lot.expect("cISC4Lot null (the original crashes)");
        let b = other_lot.expect("cISC4Lot null (the original crashes)");
        let mut va: Vec<u32> = Vec::new();
        let mut vb: Vec<u32> = Vec::new();
        if !prop_u32s(&*a.as_property_holder().expect("AsPropertyHolder"), PROP_LOT_SUBNETWORKS, &mut va) {
            return false;
        }
        if !prop_u32s(&*b.as_property_holder().expect("AsPropertyHolder"), PROP_LOT_SUBNETWORKS, &mut vb)
            || vb.is_empty()
        {
            return false;
        }
        for &x in &va {
            for &y in &vb {
                if x == y {
                    return true;
                }
            }
        }
        false
    }
    fn get_connected_occupant_count(&self, a0: Option<&Rc<dyn LotInterface>>, occupant_key: u32) -> u32 {
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        let mut v: Vec<u32> = Vec::new();
        if !prop_u32s(&*lot.as_property_holder().expect("AsPropertyHolder"), PROP_LOT_SUBNETWORKS, &mut v) {
            return 0;
        }
        let fc0 = self.subnetwork_infos_final.borrow();
        let n = fc0.len() as u64;
        let mut best = 0u32;
        for &id in &v {
            if n > u64::from(id)
                && let Some(&c) = fc0[id as usize].populations_by_key.get(&occupant_key)
                && c > best
            {
                best = c;
            }
        }
        best
    }
    fn get_connected_destination_count(&self, a0: Option<&Rc<dyn LotInterface>>, destination_kind: i32) -> u32 {
        if destination_kind > 3 {
            return 0;
        }
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        let mut v: Vec<u32> = Vec::new();
        if !prop_u32s(&*lot.as_property_holder().expect("AsPropertyHolder"), PROP_LOT_SUBNETWORKS, &mut v) {
            return 0;
        }
        let fc0 = self.subnetwork_infos_final.borrow();
        let n = fc0.len() as u64;
        let mut best = 0u32;
        for &id in &v {
            if n > u64::from(id) {
                let c = subnetwork_destinations(&fc0[id as usize], destination_kind);
                if c > best {
                    best = c;
                }
            }
        }
        best
    }
    fn get_subnetworks_for_lot(&self, a0: Option<&Rc<dyn LotInterface>>, out_subnetworks: &mut Vec<u32>) -> bool {
        out_subnetworks.clear();
        let lot = a0.expect("cISC4Lot null (the original crashes)");
        prop_u32s(&*lot.as_property_holder().expect("AsPropertyHolder"), PROP_LOT_SUBNETWORKS, out_subnetworks)
    }
    fn get_subnetworks_in_rectangle(&self, rect: &GridRect<i32>, out_subnetworks: &mut Vec<u32>) {
        self.collect_subnetworks(rect, |_, _| true, out_subnetworks);
    }
    fn get_subnetworks_in_region(&self, cell_region: &CellRegion<i32>, out_subnetworks: &mut Vec<u32>) {
        let r = &cell_region.bounds;
        self.collect_subnetworks(
            r,
            |x, z| {
                let dx = x.wrapping_sub(r.x1).cast_unsigned();
                let dz = z.wrapping_sub(r.y1).cast_unsigned();
                cell_region.width > dx
                    && cell_region.height > dz
                    && (cell_region.rows[dx as usize][(dz >> 5) as usize] >> (dz & 31)) & 1 != 0
            },
            out_subnetworks,
        );
    }
    fn get_occupant_count_for_all_subnetworks(&self, occupant_key: u32, out_counts: &mut Vec<u32>) {
        let fc0 = self.subnetwork_infos_final.borrow();
        let n = fc0.len().trunc::<i32>();
        out_counts.clear();
        out_counts.resize(n.wrap::<usize>(), 0);
        if n >= 2 {
            for i in 1..n.wrap::<usize>() {
                if let Some(&c) = fc0[i].populations_by_key.get(&occupant_key) {
                    out_counts[i] = c;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Write (R-O0-11c)
// ---------------------------------------------------------------------------------------------

/// The write helper's result is not used here.
fn write_ser(os: &dyn OStream, obj: Option<&Rc<dyn Object>>) {
    ::av_lib::load_save::write_serializable_rc(os, obj);
}

/// Writes the bool as one byte, passing the field's raw byte through without normalising it to 0 or 1.
fn write_bool_byte(os: &dyn OStream, b: u8) {
    os.set_uint8(b);
}

impl TrafficSimulator {
    /// Body of the write; see [`Serializable::write`].
    pub fn write_to(&self, os: &dyn OStream) -> bool {
        // A chunk the trip worker sent is finished first, so every source is saved with all or none of
        // its results; the worker's pass goes on.
        self.flush_trip_worker_apply();
        macro_rules! ser {
            ($slot:expr) => {
                write_ser(os, $slot.borrow().clone().map(|g| g as Rc<dyn Object>).as_ref())
            };
        }
        // A city wider than 256 cells writes version 0x2a, whose cell fields are 16 bits wide; every other city keeps 0x29.
        let wide = self.cell_shift() > 8;
        os.set_uint16(if wide { 0x2a } else { 0x29 });
        for v in [13, 1, 13, 9] {
            os.set_sint32(v);
        }
        ser!(self.air_polluting_traffic_map);
        ser!(self.grid_float_50);
        ser!(self.commercial_traffic_map);
        ser!(self.grid_u8_60);
        ser!(self.trip_length_map);
        ser!(self.congestion_map);
        {
            let v = self.commute_bits_grid.borrow();
            let n = v.len().trunc::<u32>();
            let inner = v.first().map_or(0, Vec::len).trunc::<u32>();
            os.set_uint32(n);
            os.set_uint32(inner);
            for row in v.iter().take(n as usize) {
                for &x in &row[..inner as usize] {
                    os.set_uint8(x);
                }
            }
        }
        {
            let grids = self.traffic_grids.borrow();
            let n = grids.len().trunc::<u32>();
            os.set_uint32(n);
            for g in grids.iter().take(n as usize) {
                write_ser(os, Some(&(g.clone() as Rc<dyn Object>)));
            }
        }
        ser!(self.float_grid_2b0);
        ser!(self.congestion_grid);
        {
            let m = self.edge_densities.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, d) in m.iter() {
                os.set_uint32(*k);
                for &x in d.grid.iter().flatten() {
                    os.set_uint16(x);
                }
                os.set_uint16(d.total);
                for &x in d.grid_22.iter().flatten() {
                    os.set_uint16(x);
                }
            }
        }
        // `for (i = -3; i != 0; i++)` over the three interleaved int[3] arrays.
        let w = self.trip_book();
        for i in 0..3 {
            os.set_uint32(w[i]);
            os.set_uint32(w[3 + i]);
            os.set_uint32(w[6 + i]);
        }
        ser!(self.transit_switch_mask_grid);
        ser!(self.transit_switch_key_grid);
        os.set_uint32(self.next_transit_switch_key().cast_unsigned());
        {
            let m = self.transit_switches.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, t) in m.iter() {
                os.set_uint32(*k);
                write_ser(os, t.occupant.clone().map(|o| o as Rc<dyn Object>).as_ref());
                // These values are written with `set_float32` as raw bits, without conversion.
                os.set_float32(f32::from_bits(t.traffic_load_bits));
                os.set_float32(t.entry_cost_factor);
                os.set_float32(t.capacity);
                write_bool_byte(os, t.exit_cell_valid);
                put_cell(os, wide, t.exit_cell_x);
                put_cell(os, wide, t.exit_cell_z);
                os.set_float32(f32::from_bits(t.last_load_bits));
                os.set_float32(t.congestion.0);
                let n = t.rules.len().trunc::<u32>();
                os.set_uint32(n);
                for r in t.rules.iter().take(n as usize) {
                    write_bool_byte(os, r.is_special);
                    for &e in &r.edges {
                        write_bool_byte(os, e);
                    }
                    os.set_uint16(r.source_network);
                    os.set_uint16(r.dest_network);
                }
                os.set_float32(t.value_3c);
                write_bool_byte(os, u8::from(t.flag_40));
            }
        }
        ser!(self.road_budget);
        ser!(self.mass_transit_budget);
        os.set_sint64(self.passenger_count().cast_signed());
        os.set_float32(self.daily_income_passengers());
        os.set_float32(self.daily_income_transit_switch());
        os.set_float32(self.last_monthly_income());
        os.set_float64(self.route_cost_sum());
        os.set_float64(self.transit_switch_cost_sum());
        os.set_uint32(self.sim_date_number().cast_unsigned());
        os.set_uint8(self.strike_state());
        os.set_sint32(self.strike_duration());
        os.set_uint32(self.road_total().cast_unsigned());
        os.set_uint32(self.road_applied().cast_unsigned());
        os.set_float32(self.road_funding_factor());
        let set = |s: &RefCell<UnorderedSet<u32>>| {
            let s = s.borrow();
            os.set_uint32(s.len().trunc::<u32>());
            for &v in s.iter() {
                put_key(os, wide, v);
            }
        };
        set(&self.road_potholes);
        set(&self.road_fixed_potholes);
        os.set_uint32(self.rail_total().cast_unsigned());
        os.set_uint32(self.rail_applied().cast_unsigned());
        os.set_float32(self.rail_funding_factor());
        set(&self.rail_holes);
        set(&self.rail_fixed);
        os.set_uint8(self.sim_cycle_state().trunc::<u8>()); // `movzbl 0xa30`
        ::av_lib::load_save_help::write_scanning_iterator(
            os,
            self.scanning_iterator.borrow().as_deref().expect("+0xa38 null (the original falls into operator<<)"),
        );
        write_bool_byte(os, self.intersection_dirty());
        os.set_sint32(self.intersection_min_x());
        os.set_sint32(self.intersection_min_z());
        os.set_sint32(self.intersection_max_x());
        os.set_sint32(self.intersection_max_z());
        let c = |i: usize| self.trip_counter(i);
        write_bool_byte(os, c(4).trunc::<u8>()); // +0xb78
        os.set_uint32(c(5).cast_unsigned());
        os.set_uint32(c(6).cast_unsigned());
        os.set_sint16(self.current_source_x().cast_signed());
        os.set_sint16(self.current_source_z().cast_signed());
        write_boundary_iterator(
            os,
            self.boundary_iterator.borrow().as_deref().expect("+0xb60 null (the original falls into operator<<)"),
        );
        write_bool_byte(os, self.byte_ac0());
        {
            let p = self.standard_trip_params.borrow();
            write_bool_byte(os, p.flag_39);
            os.set_float32(p.float_34);
            os.set_sint32(p.source_x);
            os.set_sint32(p.source_z);
            os.set_uint32(self.value_abc().cast_unsigned());
            for &v in &p.values_24 {
                os.set_uint32(v);
            }
            os.set_uint8(p.byte_38);
            os.set_uint32(p.value_20);
        }
        ::av_automata::operator::write_rect_i32(os, &self.rect_aac());
        for &v in self.values_ad4.borrow().iter().flatten() {
            os.set_uint32(v);
        }
        os.set_uint8(self.byte_b40());
        os.set_uint8(self.byte_b41());
        for i in 0..3 {
            os.set_sint32(c(i)); // +0xb68..+0xb70
        }
        for i in 7..11 {
            os.set_uint32(c(i).cast_unsigned()); // +0xb84..+0xb90
        }
        for i in 11..14 {
            os.set_sint32(c(i)); // +0xb94..+0xb9c
        }
        for i in 14..24 {
            os.set_uint32(c(i).cast_unsigned()); // +0xba0..+0xbc4
        }
        for st in [&self.traffic_stats, &self.work_stats] {
            let s = st.borrow();
            let row = |r: &TrafficStatsRow| {
                os.set_float32(r.mean_congestion);
                os.set_uint32(r.congested_tiles);
                os.set_sint32(r.worst_cell_x);
                os.set_sint32(r.worst_cell_y);
                os.set_float32(r.worst_congestion);
            };
            for r in &s.network_rows {
                row(r);
            }
            row(&s.bridge_row);
            for &v in &s.tile_counts {
                os.set_uint16(v);
            }
            os.set_uint16(s.bridge_tiles);
            os.set_uint16(s.potholes);
            os.set_sint32(12);
            for e in &s.station_stats {
                os.set_uint16(e.station_count);
                os.set_float32(e.mean_utilization.0);
                os.set_sint32(e.most_used_cell_x);
                os.set_sint32(e.most_used_cell_y);
                os.set_float32(e.most_used_utilization.0);
            }
            os.set_float32(s.road_funding.0);
            os.set_float32(s.transit_funding.0);
            write_bool_byte(os, s.transit_strike);
            os.set_float32(s.percentage_234.0);
            os.set_uint8(s.freight_trip_length);
        }
        {
            let m = self.tunnels.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, t) in m.iter() {
                put_key(os, wide, *k);
                put_cell(os, wide, t.other_x);
                put_cell(os, wide, t.other_z);
                os.set_uint16(t.travel_type_mask);
                os.set_uint16(t.network_type);
                for &f in &t.travel_costs {
                    os.set_float32(f);
                }
            }
        }
        os.set_float32(self.traffic_stats.borrow().value_23c); // +0x58c
        os.set_float32(self.trip_length_sum());
        os.set_uint32(self.trip_length_count());
        os.set_float32(self.sum_878_f32());
        os.set_uint32(self.count_87c());
        let (lo, hi) = (|v: u64| v.trunc::<u32>(), |v: u64| (v >> 32) as u32);
        for v in [
            self.network_count_0(),
            self.network_count_1(),
            self.network_count_2(),
            self.network_count_3(),
            lo(self.network_count_4_5()),
            hi(self.network_count_4_5()),
            self.network_count_6(),
            self.network_count_7(),
            self.network_count_8(),
            self.network_count_9(),
            self.network_count_10(),
            self.network_count_11(),
            self.network_count_12(),
        ] {
            os.set_uint32(v);
        }
        os.set_uint32(4);
        for v in [
            self.commute_count_0().cast_unsigned(),
            self.commute_count_1().cast_unsigned(),
            lo(self.commute_counts_2_3()),
            hi(self.commute_counts_2_3()),
        ] {
            os.set_uint32(v);
        }
        {
            let m = self.neighbor_pool_holders.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, h) in m.iter() {
                os.set_uint16(*k);
                h.write(os);
            }
        }
        {
            let (a, b) = (self.mode_stats_590.borrow(), self.mode_stats_5a8.borrow());
            for i in 0..9 {
                os.set_uint32(a[i]);
                os.set_uint32(b[i]);
            }
        }
        os.set_uint32(self.value_5c0().cast_unsigned());
        {
            let l = self.ferry_terminals.borrow();
            os.set_uint32(l.len().trunc::<u32>());
            for ft in l.iter() {
                for &b in &ft.end_cells {
                    put_cell(os, wide, b);
                }
                put_cell(os, wide, ft.water_x);
                put_cell(os, wide, ft.water_z);
                os.set_uint8(ft.ferry_type.trunc::<u8>());
                os.set_uint16(ft.transit_networks.trunc::<u16>());
                os.set_uint16(ft.use_count_prev);
                os.set_uint16(ft.use_count_cur);
                put_cell(os, wide, ft.lot_x);
                put_cell(os, wide, ft.lot_z);
                os.set_uint32(ft.terminal_links.len().trunc::<u32>());
                for r in &ft.terminal_links {
                    os.set_float32(r.length);
                    os.set_sint16(r.other_exit_x);
                    os.set_sint16(r.other_exit_z);
                    put_key(os, wide, r.other_key);
                    ::av_lib::load_save_help::write_vec_u8(os, &r.route);
                    os.set_uint16(r.use_forward_prev);
                    os.set_uint16(r.use_back_prev);
                    os.set_uint16(r.use_forward_cur);
                    os.set_uint16(r.use_back_cur);
                }
                os.set_uint32(ft.neighbor_links.len().trunc::<u32>());
                for r in &ft.neighbor_links {
                    os.set_float32(r.length);
                    os.set_sint16(r.conn_x);
                    os.set_sint16(r.conn_z);
                    os.set_sint16(r.edge_x);
                    os.set_sint16(r.edge_z);
                    ::av_lib::load_save_help::write_vec_u8(os, &r.route_forward);
                    ::av_lib::load_save_help::write_vec_u8(os, &r.route_back);
                    os.set_uint16(r.use_forward_prev);
                    os.set_uint16(r.use_back_prev);
                    os.set_uint16(r.use_forward_cur);
                    os.set_uint16(r.use_back_cur);
                }
            }
        }
        !os.get_error()
    }
}

/// Writes one cell coordinate: a byte in a record of a city up to 256 cells wide, 16 bits in a wider city's record.
fn put_cell(os: &dyn OStream, wide: bool, v: u16) {
    if wide {
        os.set_uint16(v);
    } else {
        os.set_uint8(v.trunc::<u8>());
    }
}

/// Writes one packed cell key: 16 bits in a record of a city up to 256 cells wide, 32 bits in a wider city's record.
fn put_key(os: &dyn OStream, wide: bool, v: u32) {
    if wide {
        os.set_uint32(v);
    } else {
        os.set_uint16(v.trunc::<u16>());
    }
}

/// Reads what [`put_cell`] wrote.
fn get_cell(is: &dyn IStream, wide: bool) -> u16 {
    let mut v = 0u16;
    if wide {
        is.get_uint16(&mut v);
    } else {
        let mut b = 0u8;
        is.get_uint8(&mut b);
        v = u16::from(b);
    }
    v
}

/// Reads what [`put_key`] wrote.
fn get_key(is: &dyn IStream, wide: bool) -> u32 {
    let mut v = 0u32;
    if wide {
        is.get_uint32(&mut v);
    } else {
        let mut h = 0u16;
        is.get_uint16(&mut h);
        v = u32::from(h);
    }
    v
}

// ---------------------------------------------------------------------------------------------
// Read (R-O0-11d)
// ---------------------------------------------------------------------------------------------

/// Maps each old traffic-stats type (versions before 35) to its current `TrafficStats` type.
pub const K_LOCAL_TYPE_CONV_TABLE: [i32; 8] = [0, 0, 1, 7, 8, 9, 0, 0];

/// Reads a bool as one byte. The destination is set from whether the byte is non-zero, even if the read fails, in which case the byte counts as 0.
fn read_bool(is: &dyn IStream) -> u8 {
    let mut b = 0u8;
    is.get_uint8(&mut b);
    u8::from(b != 0)
}

/// Converts a version-19 float density to u16. Adds 12582912.0f and takes the bit difference from 0x4b400000, so the float is rounded to an integer; results of 0xffff or more clamp to 0xffff.
fn density_from_f32(f: f32) -> u16 {
    let v = (f + 12_582_912.0f32).to_bits().wrapping_sub(0x4b40_0000);
    if v >= 0xffff { 0xffff } else { v.trunc::<u16>() }
}

/// The loop "reads `n` and zeroes from `n` up to index 8" of Read (the lines for the `TunnelInfo`
/// floats): with `n > 0` it reads indexes `0..n` (`f(j, true)`); with `n <= 8` it zeroes
/// `n..=8` (`f(j, false)`).
fn read_cols(n: i32, mut f: impl FnMut(i64, bool)) {
    for j in 0..i64::from(n.max(0)) {
        f(j, true);
    }
    if n <= 8 {
        for j in i64::from(n)..9 {
            f(j, false);
        }
    }
}

/// Index of an array in Read; outside it (negative or past the end) it panics, where the original writes
/// into the neighboring memory.
fn ix(j: i64, len: usize, what: &str) -> usize {
    match usize::try_from(j) {
        Ok(u) if u < len => u,
        _ => panic!("cSC4TrafficSimulator::Read: index {j} outside {what} (the original writes past it)"),
    }
}

/// Row `i` of the 14 `TrafficStats`; row 13 is the bridge row.
fn stats_row(s: &mut TrafficStats, i: i64) -> &mut TrafficStatsRow {
    match ix(i, 14, "TrafficStats+0x0..+0x118") {
        13 => &mut s.bridge_row,
        k => &mut s.network_rows[k],
    }
}

/// The u16 at index `i` of `TrafficStats` (13 is `bridge_tiles`, then the two later entries).
fn stats_u16(s: &mut TrafficStats, i: i64) -> &mut u16 {
    match ix(i, 15, "TrafficStats+0x118..+0x136") {
        13 => &mut s.bridge_tiles,
        14 => &mut s.potholes,
        k => &mut s.tile_counts[k],
    }
}

impl TrafficSimulator {
    /// The 13 u32 values, by index. The two halves of `f918` are among them.
    fn f908_set(&self, i: i64, f: impl FnOnce(u32) -> u32) {
        match ix(i, 13, "+0x908..+0x93c") {
            0 => self.put_network_count_0(f(self.network_count_0())),
            1 => self.put_network_count_1(f(self.network_count_1())),
            2 => self.put_network_count_2(f(self.network_count_2())),
            3 => self.put_network_count_3(f(self.network_count_3())),
            4 => {
                let v = self.network_count_4_5();
                self.put_network_count_4_5((v & !0xffff_ffff) | u64::from(f(v.trunc::<u32>())));
            }
            5 => {
                let v = self.network_count_4_5();
                self.put_network_count_4_5((v & 0xffff_ffff) | (u64::from(f((v >> 32) as u32)) << 32));
            }
            6 => self.put_network_count_6(f(self.network_count_6())),
            7 => self.put_network_count_7(f(self.network_count_7())),
            8 => self.put_network_count_8(f(self.network_count_8())),
            9 => self.put_network_count_9(f(self.network_count_9())),
            10 => self.put_network_count_10(f(self.network_count_10())),
            11 => self.put_network_count_11(f(self.network_count_11())),
            _ => self.put_network_count_12(f(self.network_count_12())),
        }
    }

    /// The 4 u32 values, by index. Two of them are the halves of `f324`.
    fn f31c_set(&self, i: i64, f: impl FnOnce(u32) -> u32) {
        match ix(i, 4, "+0x31c..+0x32c") {
            0 => self.put_commute_count_0(f(self.commute_count_0().cast_unsigned()).cast_signed()),
            1 => self.put_commute_count_1(f(self.commute_count_1().cast_unsigned()).cast_signed()),
            2 => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & !0xffff_ffff) | u64::from(f(v.trunc::<u32>())));
            }
            _ => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & 0xffff_ffff) | (u64::from(f((v >> 32) as u32)) << 32));
            }
        }
    }

    /// Reads the simulator state, the inverse of [`TrafficSimulator::write_to`], branching on the stored version.
    /// Versions below 19 stop early. Header counts are read from version 23, 37 and 27 onward, with fixed defaults otherwise.
    /// Grids are read through their serialized IDs and take the read sizes. A commute grid size, transit switch rule or
    /// old byte list count, or ferry count above [`MAX_VECTOR_COUNT`](::av_lib::load_save_help::MAX_VECTOR_COUNT) ends
    /// the read with false. So does a record cut inside any counted list, a refused property holder, or a traffic grid
    /// that is null or cannot be read; lists grow only as whole items are read.
    /// Densities are floats in version 19 (converted by [`density_from_f32`]) and u16 otherwise.
    /// Transit switches read discarded byte lists up to version 28, convert percentages (x0.01) below 23, and build their rule mask and bit set from version 29 on.
    /// Iterators, counters, traffic stats, tunnels, property holders and ferry terminals are read per version, with defaults and type conversion where noted.
    /// Ferry terminals are registered in two index maps, keyed by pairs of cell bytes.
    /// Returns `!GetError()`. Containers are only added to, never cleared first.
    /// Read templates belong to each loop iteration and start zeroed, so a failed read yields zero.
    /// A header, station or commute count that would index past its fixed array (or a negative column count) ends the
    /// read with false before its loop runs.
    /// Two bytes of `TransitSwitch` stay zero.
    /// Behaviour follows the version branches as they were, with no later fixes applied.
    #[allow(
        clippy::needless_range_loop,
        reason = "the original's loops run over fixed index ranges of the field array, not its length"
    )]
    pub fn read_checked(&self, is: &dyn IStream) -> Result<(), LoadError> {
        // The results of a background pass belong to the city being replaced.
        self.stop_trip_worker();
        self.bump_world_epoch();
        self.reset_projection_city();
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version < 19 {
            return Err(LoadError::UnsupportedVersion { expected: 0x2a, got: u32::from(version) });
        }
        // Version 0x2a is the record of a city wider than 256 cells: its cell fields are 16 bits wide.
        let wide = version >= 0x2a;
        let (mut n_stats, mut n_extra, mut n_old, mut n_cols) = (8i32, 1i32, 4i32, 7i32);
        if version > 23 {
            is.get_sint32(&mut n_stats);
            if version >= 37 {
                is.get_sint32(&mut n_extra);
            }
            if version > 27 {
                is.get_sint32(&mut n_old);
                is.get_sint32(&mut n_cols);
            }
        }
        // The limits are the sizes of the arrays the counts index: 13 network counts, one bridge row, the old type
        // table (used below version 35 only) and 9 cost columns.
        if n_stats > 13 || n_extra > 1 || (version < 35 && n_old > 8) || !(0..=9).contains(&n_cols) {
            return Err(LoadError::InvalidData("traffic header counts"));
        }
        macro_rules! rd {
            ($get:ident, $cur:expr, $put:ident, $t:ty) => {{
                // The field's raw bits are reinterpreted as the stream's integer type and back.
                #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
                let mut v = $cur as $t;
                is.$get(&mut v);
                #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
                self.$put(v as _);
            }};
        }
        macro_rules! rdc {
            ($get:ident, $i:expr, $t:ty) => {{
                // The counter's raw bits are reinterpreted as the stream's integer type and back.
                #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
                let mut v = self.trip_counter($i) as $t;
                is.$get(&mut v);
                #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
                self.put_trip_counter($i, v as _);
            }};
        }
        *self.air_polluting_traffic_map.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.grid_float_50.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.commercial_traffic_map.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.grid_u8_60.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.trip_length_map.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.congestion_map.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        {
            let (mut n, mut inner) = (0u32, 0u32);
            is.get_uint32(&mut n);
            is.get_uint32(&mut inner);
            if n.max(inner) > MAX_VECTOR_COUNT {
                return Err(LoadError::CountExceedsLimit { count: n.max(inner), max: MAX_VECTOR_COUNT });
            }
            if is.get_error() {
                return Err(LoadError::StreamError);
            }
            let mut v = self.commute_bits_grid.borrow_mut();
            v.truncate(n as usize);
            for i in 0..n as usize {
                if i == v.len() {
                    v.push(Vec::new());
                }
                let row = &mut v[i];
                row.truncate(inner as usize);
                for j in 0..inner as usize {
                    if j == row.len() {
                        row.push(0);
                    }
                    is.get_uint8(&mut row[j]);
                    if is.get_error() {
                        return Err(LoadError::StreamError);
                    }
                }
            }
        }
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            let mut grids = self.traffic_grids.borrow_mut();
            grids.truncate(n as usize);
            for i in 0..n as usize {
                // The original falls over on a null grid; the load fails instead.
                let Some(g) = ::av_lib::load_save::read_serializable(is, false).ok().flatten() else {
                    return Err(LoadError::MissingRequiredObject("traffic grid"));
                };
                if i < grids.len() {
                    grids[i] = g;
                } else {
                    grids.push(g);
                }
            }
        }
        *self.float_grid_2b0.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.congestion_grid.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            let mut m = self.edge_densities.borrow_mut();
            for _ in 0..n {
                let mut key = 0u32;
                let mut d = TrafficEdgeDensity::default();
                is.get_uint32(&mut key);
                if version <= 19 {
                    let mut f = 0.0f32;
                    for r in &mut d.grid {
                        for x in r.iter_mut() {
                            is.get_float32(&mut f);
                            *x = density_from_f32(f);
                        }
                    }
                    is.get_float32(&mut f);
                    d.total = density_from_f32(f);
                    for r in &mut d.grid_22 {
                        for x in r.iter_mut() {
                            is.get_float32(&mut f);
                            *x = density_from_f32(f);
                        }
                    }
                    is.get_float32(&mut f);
                } else {
                    for x in d.grid.iter_mut().flatten() {
                        is.get_uint16(x);
                    }
                    is.get_uint16(&mut d.total);
                    for x in d.grid_22.iter_mut().flatten() {
                        is.get_uint16(x);
                    }
                }
                if is.get_error() {
                    return Err(LoadError::StreamError);
                }
                *m.get_or_insert_with(key, TrafficEdgeDensity::default) = d;
            }
        }
        // `for (i = -12; i != 0; i += 4)` over the three arrays, as in Write.
        let mut w = self.trip_book();
        for i in 0..3 {
            is.get_uint32(&mut w[i]);
            is.get_uint32(&mut w[3 + i]);
            is.get_uint32(&mut w[6 + i]);
        }
        self.put_trip_book(w);
        *self.transit_switch_mask_grid.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.transit_switch_key_grid.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        rd!(get_uint32, self.next_transit_switch_key(), put_next_transit_switch_key, u32);
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            for _ in 0..n {
                let mut key = 0u32;
                is.get_uint32(&mut key);
                let mut t = TransitSwitch {
                    occupant: ::av_lib::load_save::read_serializable(is, false).ok().flatten(),
                    ..Default::default()
                };
                let mut f = 0.0f32;
                is.get_float32(&mut f);
                t.traffic_load_bits = f.to_bits();
                is.get_float32(&mut t.entry_cost_factor);
                is.get_float32(&mut t.capacity);
                if version <= 28 {
                    let mut k = 0u32;
                    is.get_uint32(&mut k);
                    if k > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
                        return Err(LoadError::CountExceedsLimit { count: k, max: MAX_VECTOR_COUNT });
                    }
                    for _ in 0..k {
                        let mut b = 0u8;
                        is.get_uint8(&mut b);
                        if is.get_error() {
                            return Err(LoadError::StreamError);
                        }
                    }
                    self.put_old_transit_switch_version_read(1);
                }
                t.exit_cell_valid = read_bool(is);
                t.exit_cell_x = get_cell(is, wide);
                t.exit_cell_z = get_cell(is, wide);
                let mut f = 0.0f32;
                is.get_float32(&mut f);
                t.last_load_bits = f.to_bits();
                let mut f = 0.0f32;
                is.get_float32(&mut f);
                t.congestion = Percentage(if version >= 23 { f } else { f * 0.01 });
                let mut mask = 0u16;
                t.rule_bits = 0;
                if version >= 29 {
                    let mut k = 0u32;
                    is.get_uint32(&mut k);
                    if k > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
                        return Err(LoadError::CountExceedsLimit { count: k, max: MAX_VECTOR_COUNT });
                    }
                    for _ in 0..k {
                        let mut r = TransitSwitchRule { is_special: read_bool(is), ..Default::default() };
                        for e in &mut r.edges {
                            *e = read_bool(is);
                        }
                        is.get_uint16(&mut r.source_network);
                        is.get_uint16(&mut r.dest_network);
                        if is.get_error() {
                            return Err(LoadError::StreamError);
                        }
                        t.rules.push(r);
                        if r.is_special != 0 {
                            mask |= r.dest_network;
                        }
                        let k = r.dest_network.wrapping_sub(2);
                        if k <= 6 && (0x7bu32 >> k) & 1 != 0 {
                            t.rule_bits |= (0x0010_0804_2001_0201u64 >> (k * 8)).trunc::<u8>();
                        }
                        if (r.dest_network == 7 && r.source_network == 6)
                            || (r.dest_network == 6 && r.source_network == 7)
                        {
                            t.rule_bits |= 0x40;
                        }
                    }
                    if version >= 33 {
                        is.get_float32(&mut t.value_3c);
                        t.flag_40 = read_bool(is) != 0;
                    }
                }
                t.common_networks_mask = u32::from(mask);
                if is.get_error() {
                    return Err(LoadError::StreamError);
                }
                *self.transit_switches.borrow_mut().get_or_insert_with(key, TransitSwitch::default) = t;
            }
        }
        *self.road_budget.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *self.mass_transit_budget.borrow_mut() = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        rd!(get_sint64, self.passenger_count(), put_passenger_count, i64);
        rd!(get_float32, self.daily_income_passengers(), put_daily_income_passengers, f32);
        if version >= 41 {
            rd!(get_float32, self.daily_income_transit_switch(), put_daily_income_transit_switch, f32);
        }
        rd!(get_float32, self.last_monthly_income(), put_last_monthly_income, f32);
        if version >= 22 {
            rd!(get_float64, self.route_cost_sum(), put_route_cost_sum, f64);
        } else {
            let mut f = 0.0f32;
            is.get_float32(&mut f);
            self.put_route_cost_sum(f64::from(f));
        }
        if version >= 41 {
            rd!(get_float64, self.transit_switch_cost_sum(), put_transit_switch_cost_sum, f64);
        }
        rd!(get_uint32, self.sim_date_number(), put_sim_date_number, u32);
        {
            let mut b = 0u8;
            is.get_uint8(&mut b);
            self.put_strike_state(b);
        }
        rd!(get_sint32, self.strike_duration(), put_strike_duration, i32);
        rd!(get_uint32, self.road_total(), put_road_total, u32);
        rd!(get_uint32, self.road_applied(), put_road_applied, u32);
        rd!(get_float32, self.road_funding_factor(), put_road_funding_factor, f32);
        let set = |s: &RefCell<UnorderedSet<u32>>| -> bool {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            let mut s = s.borrow_mut();
            for _ in 0..n {
                let v = get_key(is, wide);
                if is.get_error() {
                    return false;
                }
                s.insert(v);
            }
            true
        };
        if !(set(&self.road_potholes) && set(&self.road_fixed_potholes)) {
            return Err(LoadError::InvalidData("road pothole sets"));
        }
        if version >= 26 {
            rd!(get_uint32, self.rail_total(), put_rail_total, u32);
            rd!(get_uint32, self.rail_applied(), put_rail_applied, u32);
            rd!(get_float32, self.rail_funding_factor(), put_rail_funding_factor, f32);
            if !(set(&self.rail_holes) && set(&self.rail_fixed)) {
                return Err(LoadError::InvalidData("rail pothole sets"));
            }
        }
        {
            let mut b = 0u8;
            is.get_uint8(&mut b);
            self.put_sim_cycle_state(i32::from(b));
        }
        {
            let mut it = Box::new(::av_lib::load_save_help::ScanningIterator {
                byte_0: 0,
                value_4: 0,
                value_8: 0,
                value_c: 1,
                rect: IntRect { left: i32::MIN, top: i32::MIN, right: i32::MAX, bottom: i32::MAX },
            });
            ::av_lib::load_save_help::read_scanning_iterator(is, &mut it);
            *self.scanning_iterator.borrow_mut() = Some(it);
        }
        self.put_intersection_dirty(read_bool(is));
        rd!(get_sint32, self.intersection_min_x(), put_intersection_min_x, i32);
        rd!(get_sint32, self.intersection_min_z(), put_intersection_min_z, i32);
        rd!(get_sint32, self.intersection_max_x(), put_intersection_max_x, i32);
        rd!(get_sint32, self.intersection_max_z(), put_intersection_max_z, i32);
        self.put_trip_counter(4, (self.trip_counter(4) & !0xff) | i32::from(read_bool(is))); // +0xb78: only the byte
        rdc!(get_uint32, 5, u32);
        rdc!(get_uint32, 6, u32);
        if version <= 24 {
            let (mut a, mut b) = (0u8, 0u8);
            is.get_uint8(&mut a);
            is.get_uint8(&mut b);
            self.put_current_source_x(u16::from(a));
            self.put_current_source_z(u16::from(b));
        } else {
            rd!(get_sint16, self.current_source_x(), put_current_source_x, i16);
            rd!(get_sint16, self.current_source_z(), put_current_source_z, i16);
        }
        {
            let mut it = Box::new(BoundaryIterator {
                rect: IntRect { left: i32::MIN, top: i32::MIN, right: i32::MAX, bottom: i32::MAX },
                step: 1,
                ..Default::default()
            });
            read_boundary_iterator(is, &mut it);
            *self.boundary_iterator.borrow_mut() = Some(it);
        }
        self.put_byte_ac0(read_bool(is));
        {
            let mut p = self.standard_trip_params.borrow_mut();
            p.flag_39 = read_bool(is);
            is.get_float32(&mut p.float_34);
            is.get_sint32(&mut p.source_x);
            is.get_sint32(&mut p.source_z);
            rd!(get_uint32, self.value_abc(), put_value_abc, u32);
            for v in &mut p.values_24 {
                is.get_uint32(v);
            }
            is.get_uint8(&mut p.byte_38);
            is.get_uint32(&mut p.value_20);
        }
        {
            let mut r = self.rect_aac();
            is.get_sint32(&mut r.x1);
            is.get_sint32(&mut r.y1);
            is.get_sint32(&mut r.x2);
            is.get_sint32(&mut r.y2);
            self.put_rect_aac(r);
        }
        {
            let mut a = self.values_ad4.borrow_mut();
            let flat = a.as_flattened_mut();
            for row in 0..3i64 {
                let base = row * 9;
                read_cols(n_cols, |j, rd| {
                    let x = &mut flat[ix(base + j, 27, "+0xad4..+0xb40")];
                    if rd {
                        is.get_uint32(x);
                    } else {
                        *x = 0;
                    }
                });
            }
        }
        rd!(get_uint8, self.byte_b40(), put_byte_b40, u8);
        rd!(get_uint8, self.byte_b41(), put_byte_b41, u8);
        rdc!(get_sint32, 0, i32);
        rdc!(get_sint32, 1, i32);
        if version >= 25 {
            rdc!(get_sint32, 2, i32);
        }
        for i in 7..11 {
            rdc!(get_uint32, i, u32);
        }
        if version > 24 {
            for i in 11..14 {
                rdc!(get_sint32, i, i32);
            }
            for i in 14..18 {
                rdc!(get_uint32, i, u32);
            }
        }
        if version >= 40 {
            for i in 18..24 {
                rdc!(get_uint32, i, u32);
            }
        } else {
            for i in 18..24 {
                self.put_trip_counter(i, 0);
            }
        }
        let mut f = 0.0f32; // o float da pilha (l200) que passa de um campo ao outro
        for st in [&self.traffic_stats, &self.work_stats] {
            let mut s = st.borrow_mut();
            let count = if version < 35 { n_old } else { n_stats };
            for i in 0..i64::from(count.max(0)) {
                let k =
                    if version < 35 { i64::from(K_LOCAL_TYPE_CONV_TABLE[ix(i, 8, "kLocalTypeConvTable")]) } else { i };
                let r = stats_row(&mut s, k);
                is.get_float32(&mut r.mean_congestion);
                is.get_uint32(&mut r.congested_tiles);
                is.get_sint32(&mut r.worst_cell_x);
                is.get_sint32(&mut r.worst_cell_y);
                is.get_float32(&mut r.worst_congestion);
            }
            if version >= 37 {
                for i in 0..i64::from(n_extra.max(0)) {
                    let r = stats_row(&mut s, 13 + i);
                    is.get_float32(&mut r.mean_congestion);
                    is.get_uint32(&mut r.congested_tiles);
                    is.get_sint32(&mut r.worst_cell_x);
                    is.get_sint32(&mut r.worst_cell_y);
                    is.get_float32(&mut r.worst_congestion);
                }
            }
            for i in 0..i64::from(n_stats.max(0)) {
                is.get_uint16(stats_u16(&mut s, i));
            }
            if version >= 37 {
                for i in 0..i64::from(n_extra.max(0)) {
                    is.get_uint16(stats_u16(&mut s, 13 + i));
                }
            }
            is.get_uint16(&mut s.potholes);
            let mut n = 3i32;
            if version >= 34 {
                is.get_sint32(&mut n);
            }
            if n > 12 {
                return Err(LoadError::InvalidData("station count"));
            }
            for i in 0..i64::from(n.max(0)) {
                let e = &mut s.station_stats[ix(i, 12, "TrafficStats+0x138..+0x228")];
                is.get_uint16(&mut e.station_count);
                is.get_float32(&mut f);
                e.mean_utilization = Percentage(if version >= 23 { f } else { f * 0.01 });
                is.get_sint32(&mut e.most_used_cell_x);
                is.get_sint32(&mut e.most_used_cell_y);
                is.get_float32(&mut f);
                e.most_used_utilization = Percentage(if version >= 23 { f } else { f * 0.01 });
            }
            is.get_float32(&mut f);
            s.road_funding = Percentage(f);
            is.get_float32(&mut f);
            s.transit_funding = Percentage(f);
            s.transit_strike = read_bool(is);
            is.get_float32(&mut f);
            s.percentage_234 = Percentage(f);
            if version > 20 {
                is.get_uint8(&mut s.freight_trip_length);
            } else {
                s.freight_trip_length = 128;
            }
        }
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            let mut m = self.tunnels.borrow_mut();
            for _ in 0..n {
                let mut t = TunnelInfo::default();
                let key = get_key(is, wide);
                t.other_x = get_cell(is, wide);
                t.other_z = get_cell(is, wide);
                is.get_uint16(&mut t.travel_type_mask);
                is.get_uint16(&mut t.network_type);
                read_cols(n_cols, |j, rd| {
                    let x = &mut t.travel_costs[ix(j, 9, "TunnelInfo+0x4..+0x28")];
                    if rd {
                        is.get_float32(x);
                    } else {
                        *x = 0.0;
                    }
                });
                if is.get_error() {
                    return Err(LoadError::StreamError);
                }
                *m.get_or_insert_with(key, TunnelInfo::default) = t;
            }
        }
        {
            let mut s = self.traffic_stats.borrow_mut();
            is.get_float32(&mut s.value_23c); // +0x58c
        }
        rd!(get_float32, self.trip_length_sum(), put_trip_length_sum, f32);
        rd!(get_uint32, self.trip_length_count(), put_trip_length_count, u32);
        if version >= 21 {
            rd!(get_float32, self.sum_878_f32(), put_sum_878_f32, f32);
            rd!(get_uint32, self.count_87c(), put_count_87c, u32);
        } else {
            self.put_sum_878_f32(0.0);
            self.put_count_87c(0);
        }
        let mut i = 0i64;
        while i < i64::from(n_stats) {
            self.f908_set(i, |v| {
                let mut v = v;
                is.get_uint32(&mut v);
                v
            });
            i += 1;
        }
        if i <= 12 {
            for j in i..13 {
                self.f908_set(j, |_| 0);
            }
        }
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            if n > 4 {
                return Err(LoadError::InvalidData("neighbor pool count"));
            }
            let mut i = 0i64;
            while i64::from(n) > i {
                self.f31c_set(i, |v| {
                    let mut v = v;
                    is.get_uint32(&mut v);
                    v
                });
                i += 1;
            }
            if i <= 3 {
                for j in i..4 {
                    self.f31c_set(j, |_| 0xffff_ffff);
                }
            }
        }
        {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            for _ in 0..n {
                let mut key = 0u16;
                is.get_uint16(&mut key);
                let h = ::av_lib::property::PropertyHolder::new().into_rc();
                if !h.read(is) {
                    return Err(LoadError::InvalidData("neighbor pool holder"));
                }
                self.neighbor_pool_holders.borrow_mut().insert(key, h);
            }
        }
        if version >= 27 {
            {
                let mut a = self.mode_stats_590.borrow_mut();
                let mut b = self.mode_stats_5a8.borrow_mut();
                let (la, lb) = (a.len(), b.len());
                read_cols(n_cols, |j, rd| {
                    let (x, y) = (ix(j, la, "+0x590"), ix(j, lb, "+0x5a8"));
                    if rd {
                        is.get_uint32(&mut a[x]);
                        is.get_uint32(&mut b[y]);
                    } else {
                        a[x] = 0;
                        b[y] = 0;
                    }
                });
            }
            if version >= 39 {
                rd!(get_uint32, self.value_5c0(), put_value_5c0, u32);
            }
            if version >= 30 && !self.read_ferry_terminals(is, version, wide) {
                return Err(LoadError::InvalidData("ferry terminals"));
            }
        }
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Reads the simulator state; the boolean form of [`TrafficSimulator::read_checked`] that the serializable
    /// interface and the tests use.
    pub fn read_from(&self, is: &dyn IStream) -> bool {
        self.read_checked(is).is_ok()
    }

    /// Ferry-terminal part of the read for version 30 and later; see [`TrafficSimulator::read_from`].
    /// Returns false, ending the read, for a terminal or link count above the vector limit, when a link's route vector
    /// cannot be read, or when the record is cut inside a terminal; only whole terminals are added.
    fn read_ferry_terminals(&self, is: &dyn IStream, version: u16, wide: bool) -> bool {
        use ::av_lib::load_save_help::MAX_VECTOR_COUNT;
        let mut n = 0u32;
        is.get_uint32(&mut n);
        if n > MAX_VECTOR_COUNT {
            return false;
        }
        for _ in 0..n {
            if version <= 31 {
                let mut x = 0u16;
                is.get_uint16(&mut x);
            }
            let mut t = FerryTerminal::default();
            let (k1, k2, ty) = {
                for b in &mut t.end_cells {
                    *b = get_cell(is, wide);
                }
                t.water_x = get_cell(is, wide);
                t.water_z = get_cell(is, wide);
                let mut b = 0u8;
                is.get_uint8(&mut b);
                t.ferry_type = u32::from(b);
                let mut w = t.transit_networks.trunc::<u16>();
                is.get_uint16(&mut w);
                t.transit_networks = u32::from(w);
                is.get_uint16(&mut t.use_count_prev);
                is.get_uint16(&mut t.use_count_cur);
                if version >= 38 {
                    t.lot_x = get_cell(is, wide);
                    t.lot_z = get_cell(is, wide);
                } else {
                    // Loads the first two bytes of the record unchanged.
                    t.lot_x = t.end_cells[0];
                    t.lot_z = t.end_cells[1];
                }
                let mut k = 0u32;
                is.get_uint32(&mut k);
                if k > MAX_VECTOR_COUNT {
                    return false;
                }
                for _ in 0..k {
                    let mut r = FerryTerminalLink::default();
                    is.get_float32(&mut r.length);
                    is.get_sint16(&mut r.other_exit_x);
                    is.get_sint16(&mut r.other_exit_z);
                    r.other_key = get_key(is, wide);
                    if !::av_lib::load_save_help::read_vec_u8(is, &mut r.route) {
                        return false;
                    }
                    if version >= 36 {
                        is.get_uint16(&mut r.use_forward_prev);
                        is.get_uint16(&mut r.use_back_prev);
                        is.get_uint16(&mut r.use_forward_cur);
                        is.get_uint16(&mut r.use_back_cur);
                    }
                    if is.get_error() {
                        return false;
                    }
                    t.terminal_links.push(r);
                }
                let mut k = 0u32;
                is.get_uint32(&mut k);
                if k > MAX_VECTOR_COUNT {
                    return false;
                }
                for _ in 0..k {
                    let mut r = FerryNeighborLink::default();
                    is.get_float32(&mut r.length);
                    is.get_sint16(&mut r.conn_x);
                    is.get_sint16(&mut r.conn_z);
                    is.get_sint16(&mut r.edge_x);
                    is.get_sint16(&mut r.edge_z);
                    if !::av_lib::load_save_help::read_vec_u8(is, &mut r.route_forward) {
                        return false;
                    }
                    if version >= 31 {
                        if !::av_lib::load_save_help::read_vec_u8(is, &mut r.route_back) {
                            return false;
                        }
                        if version >= 36 {
                            is.get_uint16(&mut r.use_forward_prev);
                            is.get_uint16(&mut r.use_back_prev);
                            is.get_uint16(&mut r.use_forward_cur);
                            is.get_uint16(&mut r.use_back_cur);
                        }
                    }
                    if is.get_error() {
                        return false;
                    }
                    t.neighbor_links.push(r);
                }
                let b = t.end_cells;
                let shift = if wide { 9 } else { 8 };
                (u32::from(b[0]) << shift | u32::from(b[1]), u32::from(b[2]) << shift | u32::from(b[3]), t.ferry_type)
            };
            if is.get_error() {
                return false;
            }
            let idx = {
                let mut l = self.ferry_terminals.borrow_mut();
                l.push(t);
                l.len() - 1
            };
            *self.ferry_by_first_end.borrow_mut().get_or_insert_with(k1, || 0) = idx;
            *self.ferry_by_second_end.borrow_mut().get_or_insert_with(k2, || 0) = idx;
            match ty {
                0 => self.put_ferry_terminal_count_type0(self.ferry_terminal_count_type0().wrapping_add(1)),
                1 => self.put_ferry_terminal_count_type1(self.ferry_terminal_count_type1().wrapping_add(1)),
                _ => {}
            }
        }
        true
    }
}

impl Serializable for TrafficSimulator {
    /// Serialises the whole simulator as version 0x29, followed by the header counts, grids, byte vectors, density maps, interleaved int arrays, budgets, trip parameters, traffic stats, tunnels, property holders and ferry terminals; returns `!GetError()`.
    /// Bool fields are written as their raw byte. Unordered containers come out in libc++ node-list order (`framework::libcxx`).
    /// An empty first inner vector is written with size 0. An index past a shorter inner vector panics rather than reading out of bounds.
    /// A null iterator pointer panics.
    fn write(&self, os: &dyn OStream) -> bool {
        self.write_to(os)
    }
    /// Reads the simulator state; see [`TrafficSimulator::read_from`].
    fn read(&self, is: &dyn IStream) -> bool {
        self.read_from(is)
    }
    framework::gzclsid! {
        return CLSID_TRAFFIC_SIMULATOR
    }
}

impl MessageTarget2Interface for TrafficSimulator {
    /// Handles messages by delegating to [`TrafficSimulator::do_message_impl`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

#[cfg(test)]
mod tests_ctor_and_qi;

#[cfg(test)]
mod tests_write_iterator_and_guards;

// ---------------------------------------------------------------------------------------------
// R-O1-03a: DoConnectionsChanged, DoLotDeactivated, DoLotActivated
// ---------------------------------------------------------------------------------------------

use crate::path_finder::{K_DX, K_DZ, K_TRAVEL_MODE_TO_TRANSIT_NETWORK, edge_to};

/// Path type of each transit network, indexed 0..=5.
pub const K_PATH_TYPE: [u32; 6] = [2, 1, 3, 4, 6, 7];

/// The travel types whose paths rebuild their group's previous-connection words at the cell `(cx, cz)`, one flag
/// per travel type: the policy's rebuild sources. At a tunnel cell (`tunnel`) each source asks
/// [`crate::extension::prior_rebuild_tunnel_cell`] (community fix B0593): the edge through the tunnel faces a cell
/// without the tunnel's other end, so the rebuild would clear the words there and block the tunnel. With no source
/// at all nothing is asked.
fn rebuilt_rail_types(policy: &prior_groups::PriorPolicy, tunnel: bool, cx: i32, cz: i32) -> [bool; 9] {
    let tunnel = tunnel && policy.any_rebuild();
    std::array::from_fn(|n| {
        policy.rebuilds(n) && (!tunnel || crate::extension::prior_rebuild_tunnel_cell(cx, cz, n.trunc::<u32>()))
    })
}
/// Transit-network bitmask for each network manager type, indexed 0..=12.
pub const K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE: [u32; 13] = [3, 4, 2, 3, 0, 0, 3, 8, 16, 32, 3, 3, 2];
/// The same table with the `nam` mod's dual network transit: Road, Street and Avenue also carry LightRail (bit 16),
/// Rail also carries Monorail (bit 32).
pub const K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE_NAM: [u32; 13] =
    [3 | 16, 4 | 32, 2, 3 | 16, 0, 0, 3 | 16, 8, 16, 32, 3, 3, 2];

/// The table of the legacy switch: the original's, or the `nam` mod's when its dual network transit feature is on.
/// The table in force, which a mod's rule may replace, is [`transit_network_types`].
pub fn network_manager_type_to_transit_network_type() -> &'static [u32; 13] {
    &K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE
}
/// The transit network bits of each network type in force: the rule's table when a mod set one, else the legacy
/// switch's ([`network_manager_type_to_transit_network_type`]).
pub fn transit_network_types() -> [u32; 13] {
    crate::extension::with_rules(|rules| crate::extension::transit_network_types(rules, false))
}

/// Interface ID of the network occupant interface; not provided by the interface crate.
pub const IID_NETWORK_OCCUPANT: u32 = 0xa821_ef94;
/// Occupant type of network occupants when looking them up by city cell.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// O tipo de ocupante que `DoLotActivated` procura na célula de saída do `TransitSwitch`.
pub const OCCUPANT_TYPE_8A13918A: u32 = 0x8a13_918a;
/// Property of the lot keyed by the traffic bucket key (set when a lot is activated).
pub const PROP_LOT_TRAFFIC_BUCKET: u32 = 0x691c_863c;
/// Propriedade do lote com o sorteio de 0..100 do `DoLotActivated`.
pub const PROP_LOT_TRAFFIC_RANDOM: u32 = 0x4a61_1773;
/// The `TransitSwitch` rules (vector<u8>, 4 B per rule) and the properties that `DoLotActivated` reads.
pub const PROP_TRANSIT_SWITCH_RULES: u32 = 0xe90e_25a1;
pub const PROP_TRANSIT_SWITCH_FC: u32 = 0xe90e_25a2;
pub const PROP_TRANSIT_SWITCH_F10: u32 = 0xe90e_25a3;
pub const PROP_TRANSIT_SWITCH_F3C: u32 = 0x0bfc_0a4c;
pub const PROP_TRANSIT_SWITCH_F40: u32 = 0x4bfc_47b0;
/// `HasProperty` no prédio: terminal de balsa (`DoFerryTerminalActivated`).
pub const PROP_FERRY_TERMINAL: u32 = 0x0bd8_6fd3;
/// The two budget item purposes (`GetBudgetItemForPurpose`) of the transport lots.
pub const BUDGET_PURPOSE_CA550301: u32 = 0xca55_0301;
/// Travel types supported by each ferry type.
pub const K_TRAVEL_TYPES_SUPPORTED_BY_FERRY_TYPE: [u16; 3] = [1, 3, 2];
/// Occupant type requested from the occupant manager when a ferry terminal is activated.
pub const FERRY_PROP_OCCUPANT_TYPE: u32 = 0xa823_821e;
/// Interface ID queried on each occupant to get its prop occupant interface.
pub const IID_PROP_OCCUPANT_QI: u32 = 0xe979_3a65;
/// Prop types of a ferry's first end, second end and water marker.
pub const FERRY_PROP_END_A: u32 = 0x2c52_0000;
pub const FERRY_PROP_END_B: u32 = 0x2c53_0000;
pub const FERRY_PROP_WATER: u32 = 0x2c54_0000;
pub const BUDGET_PURPOSE_0C3BF549: u32 = 0x0c3b_f549;

use av_iface::get_property_value as prop_bool;

impl TrafficSimulator {
    /// The four int trip counts: the first, the second, and the two halves of the third.
    fn trip_count(&self, i: usize) -> i32 {
        match i {
            0 => self.commute_count_0(),
            1 => self.commute_count_1(),
            2 => (self.commute_counts_2_3().trunc::<u32>()).cast_signed(),
            _ => ((self.commute_counts_2_3() >> 32) as u32).cast_signed(),
        }
    }

    fn set_trip_count(&self, i: usize, v: i32) {
        match i {
            0 => self.put_commute_count_0(v),
            1 => self.put_commute_count_1(v),
            2 => {
                self.put_commute_counts_2_3(self.commute_counts_2_3() & !0xffff_ffff | u64::from(v.cast_unsigned()));
            }
            _ => self
                .put_commute_counts_2_3(self.commute_counts_2_3() & 0xffff_ffff | u64::from(v.cast_unsigned()) << 32),
        }
    }

    /// The ferry terminal counts, an array of three ints. Types above 2 (out of
    /// the array in the original) keep landing on the second entry, as before.
    fn ferry_count_cell(&self, ty: usize) -> (i32, Box<dyn Fn(i32) + '_>) {
        if ty == 0 {
            (self.ferry_terminal_count_type0(), Box::new(move |v| self.put_ferry_terminal_count_type0(v)))
        } else if ty == 2 {
            (self.ferry_terminal_count_type2(), Box::new(move |v| self.put_ferry_terminal_count_type2(v)))
        } else {
            (
                self.ferry_terminal_count_type1().cast_signed(),
                Box::new(move |v| self.put_ferry_terminal_count_type1(v.cast_unsigned())),
            )
        }
    }

    /// The key of the cell held in `cells[at]`, `cells[at + 1]` (a ferry terminal end).
    pub fn end_key(&self, cells: &[u16; 4], at: usize) -> u32 {
        u32::from(cells[at]) << self.cell_shift() | u32::from(cells[at + 1])
    }

    /// Bits per cell axis of this city's cell keys: 8 up to 256 cells, 9 above (see [`CellKey::shift_for`]).
    pub fn cell_shift(&self) -> u32 {
        CellKey::shift_for(self.cell_count_x().max(self.cell_count_z()).max(0).cast_unsigned())
    }

    /// The index of cell (x, z) in the cell records: `x << 8 | z` up to 256 cells, `x << 9 | z` above.
    pub fn cell_idx(&self, x: i32, z: i32) -> i32 {
        x << self.cell_shift() | z
    }

    /// Coordinate `v` kept to the bits one axis of this city's cell keys uses: the low byte up to 256 cells (the
    /// byte the vanilla game stores), nine bits above.
    pub fn cell_coord(&self, v: i32) -> u16 {
        (v & ((1 << self.cell_shift()) - 1)).trunc::<u16>()
    }

    /// The key of cell (x, z) in the tunnel, ferry and pothole tables: the cell index kept to the bits a city of this size
    /// uses (16 bits up to 256 cells, 18 above).
    pub fn cell_key(&self, x: i32, z: i32) -> u32 {
        self.cell_idx(x, z).cast_unsigned() & crate::path_finder::low_bits(2 * self.cell_shift())
    }

    /// The key of the edge density of travel type `travel` at cell (x, z); `rev` selects the reverse table.
    pub fn density_key(&self, x: i32, z: i32, travel: u32, rev: bool) -> u32 {
        crate::path_finder::trip_key_shifted(travel, x, z, self.cell_shift()) | u32::from(rev) << 24
    }

    /// Allocates the cell records and the rail words for this city's size: one per cell key (65536 up to 256 cells,
    /// 262144 at 512, 1048576 at 1024 in the same dense `x << shift | z` order, about 70 MB at most).
    ///
    /// # Panics
    /// For a city wider than the key layout holds ([`crate::path_finder::key_layout_fits`]): its edge density keys
    /// of different travel types and directions would collide. The game refuses such cities before they open
    /// ([`framework::city_limits::ENGINE_MAX_CITY_CELLS`]).
    pub fn alloc_cell_records(&self) {
        let shift = self.cell_shift();
        assert!(
            crate::path_finder::key_layout_fits(shift),
            "a city of {}x{} cells is wider than the traffic keys address ({} cells a side)",
            self.cell_count_x(),
            self.cell_count_z(),
            framework::city_limits::ENGINE_MAX_CITY_CELLS
        );
        let count = 1usize << (2 * shift);
        debug_assert!(count >= CELL_PATH_RECORD_COUNT);
        *self.cell_path_records.borrow_mut() = Some(vec![CellPathRecord::INIT; count].into_boxed_slice());
        // Every grouped entry allowed until the connection rebuild fills the cell.
        *self.rail_prior_bits.borrow_mut() =
            Some(vec![[[0xffff; 4]; prior_groups::MAX_PRIOR_GROUPS]; count].into_boxed_slice());
        // The records take the policy in force; the connection rebuild of the load builds under it.
        self.prior_inputs_seen.set(crate::extension::policy_inputs());
        self.prior_policy.set(crate::extension::with_rules(prior_groups::PriorPolicy::resolve));
    }

    fn rec(&self, idx: i32) -> CellPathRecord {
        self.cell_path_records.borrow().as_ref().expect("+0x98")[idx.wrap::<usize>()]
    }

    fn rec_mut<R>(&self, idx: i32, f: impl FnOnce(&mut CellPathRecord) -> R) -> R {
        f(&mut self.cell_path_records.borrow_mut().as_mut().expect("+0x98")[idx.wrap::<usize>()])
    }

    fn in_bounds(&self, x: i32, z: i32) -> bool {
        self.min_cell_x() <= x
            && self.min_cell_z() <= z
            && self.max_cell_x_2f0.get() >= x
            && self.max_cell_z_2f4.get() >= z
    }

    /// Returns `None` if x or z is negative or past the grid bounds. Otherwise walks the cell's list and returns the first record whose type byte equals `ty`.
    pub fn get_network_info(&self, ty: i32, x: i32, z: i32) -> Option<NetworkInfoRef> {
        self.with_network_info(ty, x, z, Rc::clone)
    }

    /// [`Self::get_network_info`]'s walk, handing the found record to `f` by reference: the
    /// chain is followed through borrows instead of an `Rc` clone (and drop) per link, which the
    /// path finder pays several times per expanded node. Same records, same order.
    pub(crate) fn with_network_info<R>(
        &self,
        ty: i32,
        x: i32,
        z: i32,
        f: impl FnOnce(&NetworkInfoRef) -> R,
    ) -> Option<R> {
        if x < 0 || z < 0 {
            return None;
        }
        let grid = self.network_info_grid.borrow();
        let mut p = grid.get(x.wrap::<usize>())?.get(z.wrap::<usize>())?.clone();
        while let Some(n) = p {
            // The record is only borrowed long enough to read its type and its link, so `f` may borrow it mutably.
            let (record_type, next) = {
                let rec = n.borrow();
                (rec.transit_network, rec.next.clone())
            };
            if i32::from(record_type) == ty {
                return Some(f(&n));
            }
            p = next;
        }
        None
    }

    /// Marks intersection data dirty for a rectangle. The first call stores the rectangle and sets the dirty flag; later calls grow it to cover the new one.
    pub fn invalidate_intersection_data(&self, x1: i32, z1: i32, x2: i32, z2: i32) {
        if self.intersection_dirty() == 0 {
            self.put_intersection_min_x(x1);
            self.put_intersection_min_z(z1);
            self.put_intersection_max_x(x2);
            self.put_intersection_max_z(z2);
            self.put_intersection_dirty(1);
        } else {
            let cur_min_x = self.intersection_min_x();
            let cur_min_z = self.intersection_min_z();
            self.put_intersection_min_x(if cur_min_x > x1 { x1 } else { cur_min_x });
            self.put_intersection_min_z(if cur_min_z > z1 { z1 } else { cur_min_z });
            let cur_max_x = self.intersection_max_x();
            self.put_intersection_max_x(if cur_max_x < x2 { x2 } else { cur_max_x });
            let cur_max_z = self.intersection_max_z();
            self.put_intersection_max_z(if cur_max_z < z2 { z2 } else { cur_max_z });
        }
    }

    /// Removes the first record of network `ty` from the cell's list and frees it. The type is compared as a u8.
    pub fn remove_network_info(&self, ty: i32, x: i32, z: i32) {
        let mut fd8 = self.network_info_grid.borrow_mut();
        let slot = &mut fd8[x.wrap::<usize>()][z.wrap::<usize>()];
        let Some(head) = slot.clone() else { return };
        if i32::from(head.borrow().transit_network) == ty {
            *slot = head.borrow_mut().next.take();
            return;
        }
        let mut prev = head;
        loop {
            let next = prev.borrow().next.clone();
            let Some(n) = next else { return };
            if i32::from(n.borrow().transit_network) == ty {
                let after = n.borrow_mut().next.take();
                prev.borrow_mut().next = after;
                return;
            }
            prev = n;
        }
    }

    /// Recomputes the prior-car connection mask for the cell entered through `from`. Considers type-1 paths that enter via `from` and exit via `to`, takes each one's first point, and for each network occupant with the network flag set in the neighbouring cell, ORs in the exit edges of type-1 paths near those points.
    /// Writes the result into the `to` nibble of the cell's u16 mask, keeping the other nibbles.
    /// Only road travel types read this mask; rail types never do, which is why trains jump levels at grade-separated crossings.
    /// Panics if the path info is null.
    pub fn remove_bad_elevated_paths(
        &self,
        x: i32,
        z: i32,
        path_info: Option<&Rc<dyn PathInfoInterface>>,
        from: i32,
        to: i32,
    ) {
        self.remove_bad_elevated_paths_of_type(x, z, path_info, from, to, PathInfoPathType(1), None);
    }

    /// The body of [`Self::remove_bad_elevated_paths`] with the path type as a parameter: the
    /// original hard-codes type 1 (car) and writes the record's road word, `rail_group` None.
    /// Community fix B0409 also runs it with the train (3), lightrail (6) and monorail (7) path
    /// types, `rail_group` the rail group of the travel type: the nibble then goes to that group's
    /// own word ([`TrafficSimulator::rail_prior_bits`]), so the car's bits of a cell shared by
    /// road and rail stay the car's, and it is the union of the neighbour occupants' bits (the
    /// road word keeps the original's rule, where each occupant replaces the nibble, so a road
    /// occupant without rail paths cannot clear a train's bits).
    #[allow(
        clippy::needless_range_loop,
        reason = "the loop bound is the count the query returned, not the vector length; an out-of-range count must still panic"
    )]
    fn remove_bad_elevated_paths_of_type(
        &self,
        x: i32,
        z: i32,
        path_info: Option<&Rc<dyn PathInfoInterface>>,
        from: i32,
        to: i32,
        path_type: PathInfoPathType,
        rail_group: Option<usize>,
    ) {
        let pi = path_info.expect("cISC4PathInfo null (the original crashes)");
        let mut keys: Vec<u32> = Vec::new();
        let n = pi.get_paths_from_entry_edge(path_type, from.trunc::<u8>(), &mut keys).cast_unsigned();
        let mut pts: Vec<Vector3> = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            let k = keys[i];
            if (k & 0xff).cast_signed() != to {
                continue;
            }
            if let Some(path) = pi.get_path_by_key(k, None) {
                pts.push(path.points[0]);
            }
        }
        if pts.is_empty() {
            return;
        }
        let p = [x.wrapping_add(K_DX[from.wrap::<usize>()]), z.wrapping_add(K_DZ[from.wrap::<usize>()])];
        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        ctx().occupant_manager().get_occupants_by_standard_city_cells(
            &mut occs,
            Some(&p),
            Some(&p),
            0xc772_bf98,
            0xffff_ffff,
        );
        if occs.is_empty() {
            return;
        }
        // Opposite edge index. `%` keeps C remainder semantics, so the sign follows the dividend.
        let opp = (from.wrapping_add(2) % 4).trunc::<u8>();
        let shift = (to.cast_unsigned()).wrapping_mul(4);
        let mask = (0xfu32.wrapping_shl(shift) ^ 0xffff).trunc::<u16>();
        let idx = self.cell_idx(x, z).wrap::<usize>();
        let mut rail_bits: Option<u32> = None;
        for occ in &occs {
            let Some(net) = occ.as_network_occupant() else {
                continue;
            };
            if !net.has_any_network_flag(0x1f4f) {
                continue;
            }
            let Some(npi) = net.get_path_info() else { continue };
            let mut bits = 0u32;
            for pt in &pts {
                for k in npi.get_paths_near_end_point(path_type, pt, 255, opp, 4.0f32) {
                    bits |= 1u32.wrapping_shl((k >> 8) & 0xff);
                }
            }
            if rail_group.is_some() {
                rail_bits = Some(rail_bits.unwrap_or(0) | bits);
                continue;
            }
            let mut g = self.cell_path_records.borrow_mut();
            let r = &mut g.as_mut().expect("+0x98 null (the original crashes)")[idx];
            let f = from.wrap::<usize>() * 2;
            let old = u16::from_le_bytes([r.prior_bits[f], r.prior_bits[f + 1]]);
            let v = (u32::from(bits.trunc::<u16>()).wrapping_shl(shift).trunc::<u16>()) | (mask & old);
            [r.prior_bits[f], r.prior_bits[f + 1]] = v.to_le_bytes();
        }
        if let (Some(group), Some(bits)) = (rail_group, rail_bits) {
            let mut rail = self.rail_prior_bits.borrow_mut();
            let word = &mut rail.as_mut().expect("rail prior bits allocated with the records")[idx][group]
                [from.wrap::<usize>()];
            *word = (u32::from(bits.trunc::<u16>()).wrapping_shl(shift).trunc::<u16>()) | (mask & *word);
        }
    }

    /// Sets the bit `1 << (to + from*4)` in the network's mask of the cell's record ([`Self::cell_idx`]). For networks 1, 2 and 4 (`22 >> network`), also writes the prior bit flags for `from` into the u16 of the opposite edge of the neighbouring cell through `to`, if that index is in range.
    /// The prior-bit write is gated by the same mask 22 (0x16) as `FindPath`'s previous-connection check, so only road networks get these bits; rail networks never set them and their trips never test them.
    /// The gate is the travel types the path search checks ([`Self::prior_policy`]), which a mod's policy may widen to rail types (community fix B0409). A grouped type writes its group's own word ([`TrafficSimulator::rail_prior_bits`]), not the record's road word.
    pub fn full_set_path_node_connection(&self, x: i32, z: i32, from: i32, to: i32, network: i32) {
        let mut g = self.cell_path_records.borrow_mut();
        let recs = g.as_mut().expect("+0x98 null (the original crashes)");
        let r = &mut recs[self.cell_idx(x, z).wrap::<usize>()];
        r.connection_masks[network.wrap::<usize>()] |=
            (1u32.wrapping_shl(to.wrapping_add(from.wrapping_mul(4)).cast_unsigned())).trunc::<u16>();
        // The policy may add travel types to the original's road mask, which then set the prior bits too.
        let policy = self.prior_policy.get();
        if !policy.checks(network.wrap::<usize>()) {
            return;
        }
        let nx = x + K_DX[to.wrap::<usize>()];
        if self.min_cell_x() > nx {
            return;
        }
        let nz = z + K_DZ[to.wrap::<usize>()];
        if self.min_cell_z() > nz || self.max_cell_x_2f0.get() < nx || self.max_cell_z_2f4.get() < nz {
            return;
        }
        let bit = K_PRIOR_BIT_FLAGS[from.wrap::<usize>()];
        if let Some(group) = policy.group_of(network.wrap::<usize>()) {
            let mut rail = self.rail_prior_bits.borrow_mut();
            let words = &mut rail.as_mut().expect("rail prior bits allocated with the records")
                [self.cell_idx(nx, nz).wrap::<usize>()][group];
            words[((to + 2) % 4).wrap::<usize>()] |= bit;
            return;
        }
        let k = (((to + 2) % 4) * 2).wrap::<usize>();
        let r2 = &mut recs[self.cell_idx(nx, nz).wrap::<usize>()];
        let v = u16::from_le_bytes([r2.prior_bits[k], r2.prior_bits[k + 1]]) | bit;
        r2.prior_bits[k..k + 2].copy_from_slice(&v.to_le_bytes());
    }

    /// Returns the record of network `ty` in the cell's list, appending a new one if absent. Appending also clears byte 7 of the previous last record. New records start with all fields zeroed.
    pub fn add_network_info(&self, ty: i32, x: i32, z: i32) -> NetworkInfoRef {
        let mut fd8 = self.network_info_grid.borrow_mut();
        let slot = &mut fd8[x.wrap::<usize>()][z.wrap::<usize>()];
        let new = || Rc::new(RefCell::new(NetworkInfo { transit_network: ty.trunc::<u8>(), ..Default::default() }));
        let Some(mut cur) = slot.clone() else {
            let n = new();
            *slot = Some(n.clone());
            return n;
        };
        loop {
            if i32::from(cur.borrow().transit_network) == ty {
                return cur;
            }
            let next = cur.borrow().next.clone();
            if let Some(nx) = next {
                cur = nx;
            } else {
                let n = new();
                let mut c = cur.borrow_mut();
                c.flags = 0;
                c.next = Some(n.clone());
                return n;
            }
        }
    }

    /// Fills the query data for cell (`x`, `z`) and returns whether a switch or ferry terminal is there.
    /// A non-zero grid key refers to a `TransitSwitch`, inserted empty if missing. With the flag at 1 it reports zero costs and 0%; otherwise it reports the stored values and percentages. Its budget comes from its occupant.
    /// A zero key uses the lot at the cell and the first ferry terminal whose cell lies in the lot's bounding rectangle (none: false). With the flag at 1 the costs are zero and the percentage 0%; otherwise the terminal's stored value and 100%.
    /// A cell without a building returns true with the budget part skipped.
    /// The budget cost is the funded cost of budget item purpose 0xca550301, when present and a department budget exists, scaled by the funding percentage.
    /// The flag is read as a byte; the three bytes after it are never written and stay zero.
    pub fn transit_switch_query_data(&self, x: u32, z: u32, out: &mut TrafficSimulator_TransitSwitchQueryData) -> bool {
        let grid = self.transit_switch_key_grid.borrow().clone().expect("+0x890 null (the original crashes)");
        let key = grid.get_cell_value(x.cast_signed(), z.cast_signed());

        let holder: Option<Rc<dyn PropertyHolderInterface>> = if key != 0 {
            // Inserts an empty `TransitSwitch` for an absent key. The borrow ends before any call back into the simulator.
            let (occ, f10, f18, f1c) = {
                let mut m = self.transit_switches.borrow_mut();
                let ts = m.get_or_insert_with(key, TransitSwitch::default);
                (ts.occupant.clone(), ts.capacity, f32::from_bits(ts.last_load_bits), ts.congestion)
            };
            out.int_4 = cvtt_f32_i64(f10).trunc::<i32>();
            if self.strike_state() == 1 {
                out.int_0 = 0;
                out.int_c = 0;
                out.percentage = Percentage(0.0);
            } else {
                out.int_0 = cvtt_f32_i64(f10).trunc::<i32>();
                out.int_c = cvtt_f32_i64(f18).trunc::<i32>();
                out.percentage = f1c;
            }
            out.cost = 0;
            let occ = occ.expect("TransitSwitch +0x0 null (the original crashes)");
            occ.as_property_holder()
        } else {
            let lm = ctx().lot_manager();
            let Some(lot) = lm.get_lot(x.cast_signed(), z.cast_signed(), false) else { return false };
            let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            let found = self
                .ferry_terminals
                .borrow()
                .iter()
                .find(|t| {
                    r.x1 <= i32::from(t.lot_x)
                        && r.y1 <= i32::from(t.lot_z)
                        && r.x2 >= i32::from(t.lot_x)
                        && r.y2 >= i32::from(t.lot_z)
                })
                .map(|t| t.use_count_prev);
            let Some(f40) = found else { return false };
            if self.strike_state() == 1 {
                out.int_0 = 0;
                out.int_4 = 0;
                out.int_c = 0;
                out.percentage = Percentage(0.0);
            } else {
                out.int_0 = i32::from(f40);
                out.int_4 = i32::from(f40);
                out.int_c = i32::from(f40);
                out.percentage = Percentage(1.0);
            }
            out.cost = 0;
            let Some(b) = LotInterface::get_building(&*lot) else { return true };
            b.as_occupant().as_property_holder()
        };
        let bs = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if bs.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_CA550301, &mut item)
            && let Some(dept) = bs.get_department_budget(item.department_id)
        {
            let cost = item.cost.to_f32_lossy();
            out.cost = cvtt_f32_i64(cost * dept.get_funding_percentage().0).trunc::<i32>();
        }
        true
    }

    /// Registers a ferry terminal when its lot is activated. The lot's building gives the ferry type; types above 2, or types that already have more than 15 terminals, are ignored.
    /// The new terminal records its type, supported travel types and the lot's location, with its other fields zeroed.
    /// Its two ends and water cell come from prop occupants in the lot's bounding rectangle. The last prop of each kind wins; the water cell is the first of the four neighbours outside the lot that has water. Without all three nothing is added.
    /// The terminal is appended, its type count incremented, both end keys indexed, and it is routed to the other terminals of its type and to connected neighbour cells.
    /// The terminal list is borrowed only around each routing call, which touches only terminals and the water path finder.
    pub fn do_ferry_terminal_activated(&self, lot: &Rc<dyn LotInterface>) {
        self.bump_world_epoch();
        self.mark_topology_all();
        let Some(building) = LotInterface::get_building(&**lot) else { return };
        let occ = building.as_occupant();
        let mut rect = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut ty = 0u8;
        if !::av_lib::property::PropertyHelp::get_property_value_uint8(&*holder, PROP_FERRY_TERMINAL, &mut ty) {
            return;
        }
        let ty = ty as usize;
        if ty > 2 || self.ferry_count_cell(ty).0 > 15 {
            return;
        }
        let mut t = FerryTerminal {
            ferry_type: ty.trunc::<u32>(),
            transit_networks: u32::from(K_TRAVEL_TYPES_SUPPORTED_BY_FERRY_TYPE[ty]),
            ..Default::default()
        };
        let (mut lx, mut lz) = (0i32, 0i32);
        lot.get_location(&mut lx, &mut lz);
        t.lot_x = lx.trunc::<u16>();
        t.lot_z = lz.trunc::<u16>();
        let om = ctx().occupant_manager();
        let mut props: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells(
            &mut props,
            Some(&[rect.x1, rect.y1]),
            Some(&[rect.x2, rect.y2]),
            FERRY_PROP_OCCUPANT_TYPE,
            u32::MAX,
        );
        let (mut has_a, mut has_b, mut has_water) = (false, false, false);
        for o in &props {
            let Some(prop) = o.as_prop_occupant() else {
                continue;
            };
            let pt = prop.get_prop_type();
            if pt != FERRY_PROP_END_A && pt != FERRY_PROP_END_B && pt != FERRY_PROP_WATER {
                continue;
            }
            let mut pos = [0f32; 3];
            o.get_position(&mut pos);
            let city = self.city.borrow().clone().expect("+0x20 null (the original crashes)");
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            if pt == FERRY_PROP_END_A {
                t.end_cells[0] = cx.trunc::<u16>();
                t.end_cells[1] = cz.trunc::<u16>();
                has_a = true;
            } else if pt == FERRY_PROP_END_B {
                t.end_cells[2] = cx.trunc::<u16>();
                t.end_cells[3] = cz.trunc::<u16>();
                has_b = true;
            } else {
                for i in 0..4 {
                    let nx = cx.wrapping_add(K_DX[i]);
                    let nz = cz.wrapping_add(K_DZ[i]);
                    let inside = rect.y2 >= nz && rect.x1 <= nx && rect.y1 <= nz && rect.x2 >= nx;
                    if inside {
                        continue;
                    }
                    let terrain = ctx().terrain();
                    if terrain.cell_has_water(nx.cast_unsigned(), nz.cast_unsigned()) {
                        t.water_x = nx.trunc::<u16>();
                        t.water_z = nz.trunc::<u16>();
                        has_water = true;
                        break;
                    }
                }
            }
        }
        // The occupant list's references (Release slot 2 per element) go with the Vec.
        drop(props);
        if !(has_a && has_b && has_water) {
            return;
        }
        let key1 = self.end_key(&t.end_cells, 0);
        let key2 = self.end_key(&t.end_cells, 2);
        let idx = {
            let mut l = self.ferry_terminals.borrow_mut();
            l.push(t);
            l.len() - 1
        };
        let (c, set) = self.ferry_count_cell(ty);
        set(c.wrapping_add(1));
        *self.ferry_by_first_end.borrow_mut().get_or_insert_with(key1, || 0) = idx;
        *self.ferry_by_second_end.borrow_mut().get_or_insert_with(key2, || 0) = idx;
        let n = self.ferry_terminals.borrow().len();
        for j in 0..n {
            let same = {
                let l = self.ferry_terminals.borrow();
                j != idx && l[j].ferry_type == l[idx].ferry_type
            };
            if same {
                let mut l = self.ferry_terminals.borrow_mut();
                let (a, b) = two_mut(&mut l, idx, j);
                self.route_and_link_terminals(a, b);
            }
        }
        let ns = ctx().neighbors_sim();
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        ns.get_connections_of_type(NeighborsSimulator_ConnectionType(9), &mut conns);
        for c in &conns {
            let (mut cx, mut cz) = (0i32, 0i32);
            c.get_connection_cell(&mut cx, &mut cz);
            let mut l = self.ferry_terminals.borrow_mut();
            self.route_terminal_to_neighbor(&mut l[idx], cx, cz);
        }
    }

    /// Rebuilds the union rectangle of deferred `do_connections_changed` calls accumulated during a live giant city
    /// first-open replay ([`with_giant_replay_defer_traffic_connections`]). Returns whether any rect was flushed.
    pub fn flush_deferred_connections(&self) -> bool {
        let Some((x1, z1, x2, z2)) = self.deferred_connections_rect.take() else {
            return false;
        };
        self.do_connections_changed(x1, z1, x2, z2);
        true
    }

    /// Rebuilds connections after a change. The rectangle grows by 2 cells, clamped to the grid. Clears the network info and records there; each network occupant not of types 4/5 and without flag 0x200000 rewrites its links for each transit network, creating network info and two traffic edge densities.
    /// Then, within the rectangle with one cell less of slack, rebuilds transit switches, tunnels and ferry terminals. Finally sets three state flags (two to 1, one to 0).
    /// Records reset their prior bits to all-ones and are rebuilt through `FullSetPathNodeConnection`, which sets them only for road networks. With community fixes on, rail types get them too.
    pub fn do_connections_changed(&self, min_x: i32, min_z: i32, max_x: i32, max_z: i32) {
        if giant_replay_defer_traffic_connections() {
            let next = match self.deferred_connections_rect.get() {
                Some((x1, z1, x2, z2)) => (x1.min(min_x), z1.min(min_z), x2.max(max_x), z2.max(max_z)),
                None => (min_x, min_z, max_x, max_z),
            };
            self.deferred_connections_rect.set(Some(next));
            return;
        }
        self.bump_world_epoch();
        self.mark_topology(min_x, min_z, max_x, max_z, 3);
        let x1 = min_x.wrapping_sub(2).max(0);
        let z1 = min_z.wrapping_sub(2).max(0);
        let x2 = {
            let v = max_x.wrapping_add(2);
            let m = self.max_cell_x();
            if m <= v { m } else { v }
        };
        let z2 = {
            let v = max_z.wrapping_add(2);
            let m = self.max_cell_z();
            if m <= v { m } else { v }
        };
        self.invalidate_intersection_data(x1, z1, x2, z2);
        self.put_trip_split_flag(0);
        for x in x1..=x2 {
            for z in z1..=z2 {
                for ty in 0..6 {
                    self.remove_network_info(ty, x, z);
                }
                // Resets the record's fields: u16 arrays of zeros and then all-ones, with the trailing eight bytes set to -1 and one byte to 0.
                self.rec_mut(self.cell_idx(x, z), |r| {
                    r.connection_masks = [0; 9];
                    r.edge_transitions = [0xffff; 9];
                    r.prior_bits = [0xff; 8];
                    r.flags = 0;
                });
                // The grouped words of the cell are reset like the record's road words.
                if let Some(rail) = self.rail_prior_bits.borrow_mut().as_mut() {
                    rail[self.cell_idx(x, z).wrap::<usize>()] = [[0xffff; 4]; prior_groups::MAX_PRIOR_GROUPS];
                }
            }
        }

        let lo = [x1, z1];
        let hi = [x2, z2];
        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if let Some(om) = ctx().try_occupant_manager() {
            om.get_occupants_by_standard_city_cells(
                &mut occs,
                Some(&lo),
                Some(&hi),
                OCCUPANT_TYPE_NETWORK,
                0xffff_ffff,
            );
        }
        for occ in &occs {
            let Some(net) = occ.as_network_occupant() else {
                continue;
            };
            let mut any = false;
            for t in 0..=12u32 {
                if (t | 1) != 5 && net.is_of_type(NetworkManager_eNetworkType(t)) {
                    any = true;
                }
            }
            let flag = net.has_network_flag(0x20_0000);
            if !any || flag {
                continue;
            }
            self.do_connections_changed_occupant(&**occ, &*net);
        }

        let x1 = x1.wrapping_sub(1).max(0);
        let z1 = z1.wrapping_sub(1).max(0);
        let x2 = {
            let m = self.max_cell_x();
            if m <= x2 { m } else { x2 + 1 }
        };
        let z2 = {
            let m = self.max_cell_z();
            if m <= z2 { m } else { z2 + 1 }
        };
        let grid = self.transit_switch_key_grid.borrow().clone().expect("+0x890");
        let rows = grid.get_grid_data();
        let cell = |x: i32, z: i32| -> u32 { rows[x.wrap::<usize>()][z.wrap::<usize>()].get() };
        for x in x1..=x2 {
            for z in z1..=z2 {
                let id = cell(x, z);
                if id != 0 {
                    self.transit_switch_connections(id, x, z, &cell);
                }
            }
        }
        for x in x1..=x2 {
            for z in z1..=z2 {
                let key = self.cell_key(x, z);
                if self.tunnels.borrow().contains(&key) {
                    self.rec_mut(self.cell_idx(x, z), |r| r.flags |= 2);
                }
            }
        }
        let n = self.ferry_terminals.borrow().len();
        for i in 0..n {
            let (ends, mask) = {
                let l = self.ferry_terminals.borrow();
                (l[i].end_cells, l[i].transit_networks.trunc::<u16>())
            };
            let (tx, tz) = (i32::from(ends[0]), i32::from(ends[1]));
            if x1 <= tx && x2 >= tx && z1 <= tz && z2 >= tz {
                self.rec_mut(self.cell_idx(tx, tz), |r| r.flags |= 4);
                for ty in 0..2 {
                    if self.get_network_info(ty, tx, tz).is_none() {
                        let info = self.add_network_info(ty, tx, tz);
                        let mut i = info.borrow_mut();
                        // Sets the connection count to 1.
                        i.connection_count = 1;
                        i.network_type = 0;
                        i.capacity_inverse = self.inverse_max_speed_by_network.borrow()[0];
                        i.damage_penalty = 0.0;
                    }
                }
                for e in 0..4usize {
                    let nx = K_DX[e] + tx;
                    let nz = K_DZ[e] + tz;
                    if !self.in_bounds(nx, nz) {
                        continue;
                    }
                    let back = i32::from(edge_to(nx, nz, tx, tz));
                    let nidx = self.cell_idx(nx, nz);
                    for net in 0..9usize {
                        if (mask >> net) & 1 == 0 {
                            for k in (0..16).step_by(4) {
                                let b = back + k;
                                self.rec_mut(nidx, |r| {
                                    let v = r.connection_masks[net];
                                    if (v >> b) & 1 != 0 {
                                        r.connection_masks[net] = v & !(1u16 << b);
                                    }
                                });
                            }
                        } else {
                            for c in 0..4 {
                                if back != c && self.rec(nidx).connection_masks[net] & (15 << (c * 4)) != 0 {
                                    self.full_set_path_node_connection(nx, nz, c, back, net.trunc::<i32>());
                                }
                            }
                        }
                    }
                }
            }
            let (ux, uz) = (i32::from(ends[2]), i32::from(ends[3]));
            if x1 <= ux && x2 >= ux && z1 <= uz && z2 >= uz {
                for e in 0..4usize {
                    let nx = K_DX[e] + ux;
                    let nz = K_DZ[e] + uz;
                    if !self.in_bounds(nx, nz) {
                        continue;
                    }
                    let back = i32::from(edge_to(nx, nz, ux, uz));
                    let nidx = self.cell_idx(nx, nz);
                    for net in 0..9usize {
                        if (mask >> net) & 1 == 0 {
                            for k in (0..16).step_by(4) {
                                let b = back + k;
                                self.rec_mut(nidx, |r| {
                                    let v = r.connection_masks[net];
                                    if (v >> b) & 1 != 0 {
                                        r.connection_masks[net] = v & !(1u16 << b);
                                    }
                                });
                            }
                        } else {
                            let mut any = false;
                            for c in 0..4 {
                                if c != back {
                                    for k in 0..4 {
                                        if (self.rec(nidx).connection_masks[net] >> (c * 4 + k)) & 1 != 0 {
                                            self.full_set_path_node_connection(nx, nz, back, k, net.trunc::<i32>());
                                            any = true;
                                        }
                                    }
                                }
                            }
                            if any {
                                for c in 0..4 {
                                    self.full_set_path_node_connection(ux, uz, c, e.trunc::<i32>(), net.trunc::<i32>());
                                }
                            }
                        }
                    }
                }
            }
        }
        self.put_byte_a6(1);
        self.put_trip_split_flag(0);
        self.put_reset_path_finders(1);
    }

    /// Handles one network occupant during the connection rebuild.
    #[allow(
        clippy::needless_range_loop,
        reason = "the loops index fixed-size tables over the original's fixed bounds (0..9, 0..=12)"
    )]
    fn do_connections_changed_occupant(&self, occ: &dyn OccupantInterface, net: &dyn NetworkOccupantInterface) {
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let city = self.city.borrow().clone().expect("+0x20 spCity");
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let idx = self.cell_idx(cx, cz);
        let mut path_info: Option<Rc<dyn PathInfoInterface>> = None;
        // The policy's rebuild sources rebuild their groups' words, unless a tunnel decision keeps them.
        let policy = self.prior_policy.get();
        let tunnel = policy.any_rebuild() && self.tunnels.borrow().contains(&self.cell_key(cx, cz));
        let rail_rebuild = rebuilt_rail_types(&policy, tunnel, cx, cz);
        for mode in 0..6u32 {
            let pt = PathInfoPathType(K_PATH_TYPE[mode as usize]);
            let mut count = 0i32;
            for e in 0..4i32 {
                let mut here = 0;
                for t in 0..4i32 {
                    if net.path_connection_exists(pt, e.trunc::<u8>(), t.trunc::<u8>()) == 0 {
                        continue;
                    }
                    count += 1;
                    here += 1;
                    let bit = 1u16 << (t + e * 4);
                    for n in 0..9usize {
                        if mode == K_TRAVEL_MODE_TO_TRANSIT_NETWORK[n] {
                            self.rec_mut(idx, |r| r.connection_masks[n] |= bit);
                            if n == 1 {
                                let pi = net.get_path_info();
                                self.remove_bad_elevated_paths(cx, cz, pi.as_ref(), e, t);
                            } else if rail_rebuild[n] {
                                // A rebuild source builds its group's prior bits from its own path
                                // type, as type 1 does for the road modes.
                                let pi = net.get_path_info();
                                let group = policy.group_of(n);
                                self.remove_bad_elevated_paths_of_type(cx, cz, pi.as_ref(), e, t, pt, group);
                            }
                        }
                    }
                }
                if here == 0 {
                    if path_info.is_none() {
                        path_info = net.get_path_info();
                    }
                    if let Some(pi) = &path_info
                        && pi.get_path(pt, e.trunc::<u8>(), 255, 0, None).is_some()
                    {
                        for n in 0..9usize {
                            if mode == K_TRAVEL_MODE_TO_TRANSIT_NETWORK[n] {
                                self.full_set_path_node_connection(cx, cz, e, e, n.trunc::<i32>());
                            }
                        }
                        count += 1;
                    }
                }
            }
            if count.trunc::<u16>() == 0 {
                continue;
            }
            let info = self.add_network_info(mode.cast_signed(), cx, cz);
            info.borrow_mut().connection_count = count.trunc::<u8>();
            // Asks `is_road_damaged` whether the road is damaged; the float returned with it is
            // garbage.
            let damaged = if mode == 1 {
                if TrafficSimulatorInterface::is_road_damaged(self, cx, cz) { self.damaged_road_value() } else { 0.0 }
            } else {
                0.0
            };
            info.borrow_mut().damage_penalty = damaged;
            if net.has_network_flag(0x4_0000) {
                info.borrow_mut().flags |= 1;
            }
            info.borrow_mut().network_type = 255;
            // N14: the network types of this transit mode (the rule's tables, or the `nam` mod's dual transit).
            let mode_networks = crate::extension::with_rules(|rules| {
                crate::extension::transit_mode_networks(
                    rules,
                    &crate::extension::transit_network_types(rules, false),
                    mode,
                )
            });
            for t in 0..=12usize {
                if (mode_networks >> t) & 1 == 0 {
                    continue;
                }
                if !net.is_of_type(NetworkManager_eNetworkType(t.trunc::<u32>())) {
                    continue;
                }
                let mut i = info.borrow_mut();
                // Type 0 applies only if the flag is not 2; type 3 only if the flag is still 255.
                let set = match t {
                    0 => i.network_type != 2,
                    3 => i.network_type == 255,
                    _ => true,
                };
                if set {
                    i.network_type = t.trunc::<u8>();
                    i.capacity_inverse = self.inverse_max_speed_by_network.borrow()[t];
                }
            }
            {
                let mut i = info.borrow_mut();
                if i.network_type == 255 {
                    i.network_type = 0;
                    i.capacity_inverse = 1.0;
                }
            }
            let mut m = self.edge_densities.borrow_mut();
            for n in 0..9u32 {
                if mode != K_TRAVEL_MODE_TO_TRANSIT_NETWORK[n as usize] {
                    continue;
                }
                let key = crate::path_finder::trip_key_shifted(n, cx, cz, self.cell_shift());
                if !m.contains(&key) {
                    m.insert(key, TrafficEdgeDensity::default());
                }
                let key = key | 0x100_0000;
                if !m.contains(&key) {
                    m.insert(key, TrafficEdgeDensity::default());
                }
            }
        }
    }

    /// Recomputes the links of the transit switch in cell (x, z) by the rules, using the neighbour of the same switch or the one from outside.
    fn transit_switch_connections(&self, id: u32, x: i32, z: i32, cell: &dyn Fn(i32, i32) -> u32) {
        let rules = self.transit_switches.borrow_mut().get_or_insert_with(id, TransitSwitch::default).rules.clone();
        let idx = self.cell_idx(x, z);
        self.rec_mut(idx, |r| {
            for n in 0..9 {
                if n != 6 {
                    r.connection_masks[n] = 0;
                    r.edge_transitions[n] = 0xffff;
                }
            }
        });
        for e in 0..4usize {
            let nx = K_DX[e] + x;
            let nz = K_DZ[e] + z;
            if !self.in_bounds(nx, nz) {
                continue;
            }
            let ei = e.trunc::<i32>();
            if cell(nx, nz) == id {
                for rule in &rules {
                    if rule.is_special == 0 && rule.edges[e] != 0 && rule.dest_network < 9 {
                        for c in 0..4i32 {
                            if rule.edges[c.wrap::<usize>()] != 0 {
                                self.full_set_path_node_connection(x, z, c, ei, i32::from(rule.dest_network));
                            }
                        }
                    }
                }
                continue;
            }
            let back = i32::from(edge_to(nx, nz, x, z));
            let nidx = self.cell_idx(nx, nz);
            let m1 = (15 << (back * 4)) ^ 0xffff;
            let m2 = (15 << (ei * 4)) ^ 0xffff;
            for rule in &rules {
                if rule.edges[e] == 0 || rule.source_network >= 9 || rule.dest_network >= 9 {
                    continue;
                }
                let from = i32::from(rule.source_network);
                let to = i32::from(rule.dest_network);
                if rule.is_special == 0 {
                    let tn = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[from.wrap::<usize>()].cast_signed();
                    if self.get_network_info(tn, nx, nz).is_none() {
                        continue;
                    }
                    if from == to {
                        for c in 0..4i32 {
                            if self.rec(nidx).connection_masks[from.wrap::<usize>()] & (15 << (c * 4)) != 0 {
                                self.full_set_path_node_connection(nx, nz, c, back, from);
                            }
                        }
                    } else {
                        self.rec_mut(nidx, |r| {
                            let v = i32::from(r.edge_transitions[from.wrap::<usize>()]);
                            r.edge_transitions[from.wrap::<usize>()] = (v & m1 | to << (back * 4)).trunc::<u16>();
                        });
                    }
                    if from == 1 {
                        for c in 0..4i32 {
                            if c == back {
                                continue;
                            }
                            let v = self.rec(nidx).connection_masks[1];
                            if (0..4).any(|k| (v >> (c + 4 * k)) & 1 != 0) {
                                self.full_set_path_node_connection(nx, nz, back, c, 1);
                            }
                        }
                    }
                } else {
                    let tn = K_TRAVEL_MODE_TO_TRANSIT_NETWORK[to.wrap::<usize>()].cast_signed();
                    if self.get_network_info(tn, nx, nz).is_some() {
                        if from == to {
                            for c in 0..4i32 {
                                self.full_set_path_node_connection(x, z, c, ei, from);
                            }
                        } else {
                            self.rec_mut(idx, |r| {
                                let v = i32::from(r.edge_transitions[from.wrap::<usize>()]);
                                r.edge_transitions[from.wrap::<usize>()] = (to << (ei * 4) | v & m2).trunc::<u16>();
                            });
                        }
                    }
                    for c in 0..4i32 {
                        if c == back {
                            continue;
                        }
                        let v = self.rec(nidx).connection_masks[to.wrap::<usize>()];
                        if (0..4).any(|k| (v >> (c + 4 * k)) & 1 != 0) {
                            self.full_set_path_node_connection(nx, nz, back, c, to);
                        }
                    }
                }
            }
        }
    }

    /// Removes a deactivated lot: drops it from the lot map by its property key and cell, and erases its `TransitSwitch` from the grid over its rectangle.
    /// Rebuilds connections with one cell of slack, removes its budget items and subtracts its trip capacities from the counts (for cells not in state 10).
    /// Erases the first ferry terminal in the rectangle and clears the cell flags there.
    pub fn do_lot_deactivated(&self, lot: Option<&Rc<dyn LotInterface>>) {
        self.bump_world_epoch();
        self.mark_lot(lot, 1);
        let Some(lot) = lot else { return };
        let holder = lot.as_property_holder();
        let mut key = 0u32;
        if prop_u32(&**holder.as_ref().expect("AsPropertyHolder"), PROP_LOT_TRAFFIC_BUCKET, &mut key) {
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            let k = key;
            let mut m = self.lots_by_traffic_bucket.borrow_mut();
            if let Some(v) = m.get_mut(&k)
                && let Some(p) = v.iter().position(|p| lx == i32::from(p.x) && lz == i32::from(p.y))
            {
                v.remove(p);
                if v.is_empty() {
                    m.remove(&k);
                }
            }
        }
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let g32 = self.transit_switch_key_grid.borrow().clone().expect("+0x890");
        let rows32 = g32.get_grid_data();
        let id = rows32[r.x1.wrap::<usize>()][r.y1.wrap::<usize>()].get();
        if self.transit_switches.borrow().contains(&id) {
            let g8 = self.transit_switch_mask_grid.borrow().clone().expect("+0x888");
            let rows8 = g8.get_grid_data();
            // Releases the occupant, then erases the entry.
            let removed = self.transit_switches.borrow_mut().remove(&id);
            drop(removed);
            for x in r.x1..=r.x2 {
                for z in r.y1..=r.y2 {
                    rows32[x.wrap::<usize>()][z.wrap::<usize>()].set(0);
                    rows8[x.wrap::<usize>()][z.wrap::<usize>()].set(0);
                }
            }
            self.do_connections_changed(r.x1 - 1, r.y1 - 1, r.x2 + 1, r.y2 + 1);
        }

        let bs = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if bs.get_budget_item_for_purpose(lot.as_property_holder().as_ref(), BUDGET_PURPOSE_CA550301, &mut item) {
            bs.remove_budget_item_from_budget(lot.as_property_holder().as_ref(), item.index.cast_signed());
            self.put_passenger_count(self.passenger_count().wrapping_sub(item.cost.cast_unsigned()));
        }
        if bs.get_budget_item_for_purpose(lot.as_property_holder().as_ref(), BUDGET_PURPOSE_0C3BF549, &mut item) {
            bs.remove_budget_item_from_budget(lot.as_property_holder().as_ref(), item.index.cast_signed());
        }
        if self.sim_cycle_state() != 10 {
            for i in 0..4usize {
                let bits = self.commute_bits_grid.borrow()[(r.x1 + 1).wrap::<usize>()][(r.y1 + 1).wrap::<usize>()];
                if (bits >> i) & 1 != 0 {
                    self.set_trip_count(i, self.trip_count(i).wrapping_sub(1));
                }
            }
        }
        let (mut fx, mut fz) = (0i32, 0i32);
        lot.get_location(&mut fx, &mut fz);
        let pos = self.ferry_terminals.borrow().iter().position(|t| {
            r.x1 <= i32::from(t.lot_x)
                && r.y1 <= i32::from(t.lot_z)
                && r.x2 >= i32::from(t.lot_x)
                && r.y2 >= i32::from(t.lot_z)
        });
        if let Some(p) = pos {
            self.erase_ferry_terminal(p);
        }
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                self.commute_bits_grid.borrow_mut()[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()] = 0;
            }
        }
    }

    /// Erases terminal `p`. The list is a vector and the stored iterators are indexes, so indexes above `p` shift down by one; an iterator pointing at the erased terminal moves to the next one.
    fn erase_ferry_terminal(&self, p: usize) {
        self.bump_world_epoch();
        self.mark_topology_all();
        let t = self.ferry_terminals.borrow()[p].clone();
        let ty = t.ferry_type as usize;
        let (c, set) = self.ferry_count_cell(ty);
        let c = c.wrapping_sub(1);
        set(if c < 0 { 0 } else { c });
        let key = self.end_key(&t.end_cells, 0);
        for link in &t.terminal_links {
            let other = *self.ferry_by_first_end.borrow_mut().get_or_insert_with(link.other_key, || usize::MAX);
            self.ferry_terminals.borrow_mut()[other].terminal_links.retain(|l| l.other_key != key);
        }
        self.ferry_by_first_end.borrow_mut().remove(&key);
        let key2 = self.end_key(&t.end_cells, 2);
        self.ferry_by_second_end.borrow_mut().remove(&key2);
        self.ferry_terminals.borrow_mut().remove(p);
        for m in [&self.ferry_by_first_end, &self.ferry_by_second_end] {
            for (_, v) in m.borrow_mut().iter_mut() {
                if *v > p && *v != usize::MAX {
                    *v -= 1;
                }
            }
        }
        let was_routing_erased = self.ferry_outer_index() == p as u64;
        if self.ferry_outer_index() > p as u64 {
            self.put_ferry_outer_index(self.ferry_outer_index() - 1);
        }
        if self.ferry_inner_index() > p as u64 {
            self.put_ferry_inner_index(self.ferry_inner_index() - 1);
        }
        // The terminal being routed was erased: restart the route state machine on the terminal that took its
        // place (or at the end of the list), instead of linking/routing a terminal index that no longer exists.
        if was_routing_erased {
            self.put_ferry_route_state(0);
        }
    }

    /// Activates a lot. With the switch rule property (size a multiple of 4; otherwise nothing happens), builds the `TransitSwitch` from its properties and exit cell, stores it under its key and writes its network mask into the grids.
    /// A ferry terminal or switch then triggers a connection rebuild. The first cell's lot enters the lot map under a key that wraps, and gets a 0–100 value; its budget items pass to it.
    /// Outside state 10, its max trip capacity sets the cell mask and counts.
    pub fn do_lot_activated(&self, lot: Option<&Rc<dyn LotInterface>>) {
        self.bump_world_epoch();
        self.mark_lot(lot, 0);
        let Some(lot) = lot else { return };
        let Some(bld) = lot.get_building() else { return };
        let occ = bld.as_occupant();
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let lot2 = ctx().lot_manager().get_lot(r.x1, r.y1, false);
        let mut raw: Vec<u8> = Vec::new();
        let is_switch =
            prop_u8s(&*occ.as_property_holder().expect("AsPropertyHolder"), PROP_TRANSIT_SWITCH_RULES, &mut raw);
        let mut changed = false;
        if is_switch {
            let g32 = self.transit_switch_key_grid.borrow().clone().expect("+0x890");
            let rows32 = g32.get_grid_data();
            let g8 = self.transit_switch_mask_grid.borrow().clone().expect("+0x888");
            let rows8 = g8.get_grid_data();
            if raw.len().trunc::<u8>() & 3 != 0 {
                return;
            }
            let mut ts = TransitSwitch { occupant: Some(occ.clone()), ..Default::default() };
            let h = occ.as_property_holder().expect("AsPropertyHolder");
            let mut v = 0f32;
            ts.entry_cost_factor = if prop_f32(&*h, PROP_TRANSIT_SWITCH_FC, &mut v) { v } else { 0.0 };
            ts.capacity = if prop_f32(&*h, PROP_TRANSIT_SWITCH_F10, &mut v) { v } else { 0.0 };
            ts.value_3c = if prop_f32(&*h, PROP_TRANSIT_SWITCH_F3C, &mut v) { v } else { 0.0 };
            let mut b = false;
            ts.flag_40 = if prop_bool(&*h, PROP_TRANSIT_SWITCH_F40, &mut b) { b } else { false };
            self.read_transit_switch_rules(&mut ts);
            if ts.rule_bits & 4 == 0 {
                ts.exit_cell_valid = 0;
            } else {
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                let lo = [r.x1, r.y1];
                let hi = [r.x2, r.y2];
                let om = ctx().occupant_manager();
                om.get_occupants_by_standard_city_cells(
                    &mut list,
                    Some(&lo),
                    Some(&hi),
                    OCCUPANT_TYPE_8A13918A,
                    0xffff_ffff,
                );
                if list.is_empty() {
                    ts.exit_cell_valid = 1;
                    let mut br = GridRect::<i32>::default();
                    ts.occupant.as_ref().expect("+0x0").get_bounding_city_cells(&mut br);
                    ts.exit_cell_x = br.x1.trunc::<u16>();
                    ts.exit_cell_z = br.y1.trunc::<u16>();
                } else {
                    let mut pos = [0f32; 3];
                    list[0].get_position(&mut pos);
                    let city = self.city.borrow().clone().expect("+0x20 spCity");
                    let (mut cx, mut cz) = (0i32, 0i32);
                    city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                    ts.exit_cell_valid = 1;
                    ts.exit_cell_x = cx.trunc::<u16>();
                    ts.exit_cell_z = cz.trunc::<u16>();
                    om.release_occupant_list(&mut list);
                }
                list.clear();
            }
            let mut mask = 0u32;
            for rule in &ts.rules {
                if rule.is_special == 0 && rule.source_network <= 7 {
                    mask |= 1 << rule.source_network;
                }
            }
            let key = self.next_transit_switch_key().cast_unsigned();
            for x in r.x1..=r.x2 {
                for z in r.y1..=r.y2 {
                    rows32[x.wrap::<usize>()][z.wrap::<usize>()].set(key);
                    rows8[x.wrap::<usize>()][z.wrap::<usize>()].set(mask.trunc::<u8>());
                }
            }
            // Unlike the original game, the occupant's added reference leaks when the key already exists;
            // here the copy that does not get in just drops.
            self.transit_switches.borrow_mut().insert(key, ts);
            self.put_next_transit_switch_key(self.next_transit_switch_key().wrapping_add(1));
            changed = true;
        }
        let ferry = occ.as_property_holder().expect("AsPropertyHolder").has_property(PROP_FERRY_TERMINAL);
        if ferry {
            self.do_ferry_terminal_activated(lot);
            self.do_connections_changed(r.x1, r.y1, r.x2, r.y2);
        } else if changed {
            self.do_connections_changed(r.x1, r.y1, r.x2, r.y2);
        }
        if let Some(lot2) = &lot2 {
            // Index 5 of the trip counters, which wraps back to 0 at the lot bucket count.
            let k = self.trip_counter(5).cast_unsigned();
            let n = k.wrapping_add(1);
            self.put_trip_counter(5, (if n == self.lot_bucket_count() { 0 } else { n }).cast_signed());
            let h2 = lot2.as_property_holder().expect("AsPropertyHolder");
            ::av_lib::property::PropertyHelp::set_property_value_uint32(&*h2, PROP_LOT_TRAFFIC_BUCKET, k);
            let (mut lx, mut lz) = (0i32, 0i32);
            lot2.get_location(&mut lx, &mut lz);
            self.lots_by_traffic_bucket
                .borrow_mut()
                .entry(k)
                .or_default()
                .push(GridPoint { x: self.cell_coord(lx), y: self.cell_coord(lz) });
            let rnd = self.random.borrow_mut().as_mut().expect("+0x880").random_uint32_uniform(100);
            let h2 = lot2.as_property_holder().expect("AsPropertyHolder");
            ::av_lib::property::PropertyHelp::set_property_value_uint8(
                &*h2,
                PROP_LOT_TRAFFIC_RANDOM,
                rnd.trunc::<u8>(),
            );
        }
        let bs = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if bs.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), BUDGET_PURPOSE_CA550301, &mut item) {
            if let Some(lot2) = &lot2 {
                bs.copy_budget_item_properties(occ.as_property_holder().as_ref(), lot2.as_property_holder().as_ref());
                bs.add_budget_item_to_budget(lot2.as_property_holder().as_ref(), item.index.cast_signed());
                self.put_passenger_count(self.passenger_count().wrapping_add(item.cost.cast_unsigned()));
            }
        } else {
            let ok =
                bs.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), BUDGET_PURPOSE_0C3BF549, &mut item);
            if let (Some(lot2), true) = (&lot2, ok) {
                bs.copy_budget_item_properties(occ.as_property_holder().as_ref(), lot2.as_property_holder().as_ref());
                bs.add_budget_item_to_budget(lot2.as_property_holder().as_ref(), item.index.cast_signed());
            }
        }
        if self.sim_cycle_state() != 10 {
            let mut mask = 0u8;
            for i in 0..4u32 {
                if TrafficSimulatorInterface::get_max_trip_capacity(self, lot.as_property_holder().as_ref(), i) != 0 {
                    mask |= 1 << i;
                    self.set_trip_count(i as usize, self.trip_count(i as usize).wrapping_add(1));
                }
            }
            for x in r.x1..=r.x2 {
                for z in r.y1..=r.y2 {
                    self.commute_bits_grid.borrow_mut()[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()] = mask;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests_binary_tables;
#[cfg(test)]
mod tests_freight_trips;
#[cfg(test)]
mod tests_roads_budget;
#[cfg(test)]
mod tests_setup_trip;
#[cfg(test)]
mod tests_sim_cycle_states;

// ---------------------------------------------------------------------------------------------
// R-O1-03b: DoPostCityInit, DoMessage, CreatePathFinder, GetFerryRoutesInUse
// ---------------------------------------------------------------------------------------------

/// Message type IDs matched by the `DoMessage` dispatch switch.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_LOT_STATE_CHANGED: u32 = <msg::LotStateChanged as MessageId>::ID;
pub const MSG_NEIGHBOR_CONNECTION_ADDED: u32 = <msg::ConnectionCreated as MessageId>::ID;
pub const MSG_NEIGHBOR_CONNECTION_REMOVED: u32 = <msg::ConnectionDeleted as MessageId>::ID;
pub const MSG_UPDATE_TRAVEL_STRATEGIES: u32 = <msg::OrdinanceOn as MessageId>::ID;
pub const MSG_TUNABLES_CHANGED: u32 = <msg::ExemplarChanged as MessageId>::ID;
pub const MSG_POST_CITY_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_BUDGET_FUNDING_CHANGED: u32 = <msg::FundingPercentageChanged as MessageId>::ID;
pub const MSG_SIM_MONTH: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_SIM_DAY: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_SIM_START_RECALC: u32 = <msg::IntervalBase as MessageId>::ID;
/// GetData1/GetData2 of `MSG_TUNABLES_CHANGED` that rereads the example.
const TUNABLES_D1: u32 = 0xe7e2_c2db;
const TUNABLES_D2: u32 = 0xc913_3286;
/// Flag checked by the network flag test that removes rail-track occupants from the network count.
const NETWORK_FLAG_80000000: u32 = 0x8000_0000;

/// The curve's `GetOutputValue(float)` is not yet in the av_iface curve type, so the output is computed here from the stored points, as in `demand_simulator.rs`.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// The message's object, looked up through the interface lookup. The port keeps both accessors'
/// results in the same place, like the other simulators.
fn msg_unknown_as<T: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    msg: &MessageRef,
) -> Option<Rc<T>> {
    framework::message2::take_unknown::<T>(&**msg)
}

/// The two u16 halves of `FerryRouteInfo`, in either of its two pairs: av_iface declares them as one i32,
/// but the ferry-route query writes each half separately.
fn pack_u16s(lo: u16, hi: u16) -> i32 {
    (u32::from(lo) | u32::from(hi) << 16).cast_signed()
}

/// The limit timer set in `DoPostCityInit` (`mach_absolute_time() + 0x7fffffffffffffff`): no
/// deadline.
fn unlimited_timer() -> ::av_lib::limit_timer::LimitTimer {
    ::av_lib::limit_timer::LimitTimer::unlimited()
}

/// The reset of the `ScanningIterator` that runs before each work pass (inline):
/// `f4` and `f8` are 0, and `f0` is 2 when the rectangle is empty, otherwise 0.
fn reset_scanning_iterator(it: &mut ::av_lib::load_save_help::ScanningIterator) {
    it.value_4 = 0;
    it.value_8 = 0;
    it.byte_0 = 0;
    if it.rect.left > 0 || it.rect.top > 0 || it.rect.right < 0 || it.rect.bottom < 0 {
        it.byte_0 = 2;
    }
}

// Calls from other cards still pending (the signatures they will have).
impl TrafficSimulator {
    /// Rebuilds subnetwork capacity totals for every lot in the scan window. For each lot (from the lot
    /// manager, read once at the start), the ring around its bounding rectangle (expanded by 1 and clamped
    /// to the map bounds; first and last rows step by 1, middle rows by the width) visits cells with x or z
    /// inside the lot, and joins the non-null sub-networks of the four u16 of its type-1 `NetworkInfo`,
    /// without duplicates, in order.
    /// If any were found, the lot's property is set to the vector. Each population entry adds into the
    /// per-subnetwork map, and the four max trip capacity values add into `next` of each sub-network.
    /// If none were found, the property is removed.
    /// At the end, the neighbor connections are walked: for each connection cell (a, b), a -1 becomes x 0
    /// and a == 0x38 becomes 0x40; otherwise b -1 becomes z 0 and b == 0x3c becomes 0x44. The cell's type-1
    /// `NetworkInfo` and the neighbor pool property holder (type 1, a, b) supply four capacities that add
    /// into `next` of each non-null sub-network of the cell. Returns true.
    /// Times out (checked at each step where the counter is a multiple of 0x400): returns false.
    pub fn update_subnetwork_info(
        &self,
        timer: &::av_lib::limit_timer::LimitTimer,
        it: &mut ::av_lib::load_save_help::ScanningIterator,
    ) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_UPDATE_SUBNETWORK_INFO);
        let lm = ctx().try_lot_manager();
        let mut subs: Vec<u32> = Vec::with_capacity(64);
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let Some((x, z)) = scanning_step(it) else { break };
            let lot = lm.as_ref().expect("SL::spLotManager null (the original crashes)").get_lot(x, z, true);
            let Some(lot) = lot else { continue };
            let mut rect = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut rect);
            let mut left = rect.x1.wrapping_sub(1);
            let mut top = rect.y1.wrapping_sub(1);
            let mut right = rect.x2.wrapping_add(1);
            let mut bottom = rect.y2.wrapping_add(1);
            if left < 0 {
                left = 0;
            }
            if top < 0 {
                top = 0;
            }
            if right > self.max_cell_x_2f0.get() {
                right = self.max_cell_x_2f0.get();
            }
            if bottom > self.max_cell_z_2f4.get() {
                bottom = self.max_cell_z_2f4.get();
            }
            if right < left {
                right = left;
            }
            if bottom < top {
                bottom = top;
            }
            subs.clear();
            let width = right.wrapping_sub(left);
            let (mut cx, mut cz, mut dx, mut started) = (left, top, 1i32, false);
            loop {
                if started {
                    cx = cx.wrapping_add(dx);
                    if cx > right {
                        if cz >= bottom {
                            break;
                        }
                        cz = cz.wrapping_add(1);
                        dx = if width > 0 { width } else { 1 };
                        if cz >= bottom {
                            dx = 1;
                        }
                        cx = left;
                    }
                } else {
                    started = true;
                }
                if (cx < rect.x1 || cx > rect.x2) && (cz < rect.y1 || cz > rect.y2) {
                    continue;
                }
                let Some(info) = self.get_network_info(1, cx, cz) else { continue };
                for k in 0..4 {
                    let sub = u32::from(subnet_of(&info.borrow(), k));
                    if sub != 0 && !subs.contains(&sub) {
                        subs.push(sub);
                    }
                }
            }
            if subs.is_empty() {
                let h = lot.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                h.remove_property(PROP_LOT_SUBNETWORKS, false);
                continue;
            }
            let h = lot.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&*h, PROP_LOT_SUBNETWORKS, &subs);
            for m in &lot.get_populations() {
                for (&key, &val) in m {
                    for &sub in &subs {
                        let mut fa8 = self.subnetwork_infos.borrow_mut();
                        let e = fa8[sub as usize].populations_by_key.entry(key).or_insert(0);
                        *e = e.wrapping_add(u32::from(val));
                    }
                }
            }
            let h = lot.as_property_holder();
            for &sub in &subs {
                for k in 0..4u32 {
                    let v = TrafficSimulatorInterface::get_max_trip_capacity(self, h.as_ref(), k).cast_unsigned();
                    let mut fa8 = self.subnetwork_infos.borrow_mut();
                    let f = &mut fa8[sub as usize].trip_capacities[k as usize];
                    *f = f.wrapping_add(v);
                }
            }
        }
        let ns = ctx().neighbors_sim();
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        ns.get_all_connections(&mut conns);
        for nc in &conns {
            let (mut a, mut b) = (0i32, 0i32);
            nc.get_connection_cell(&mut a, &mut b);
            let (gx, gz) = if a == -1 {
                (0, b)
            } else if a == self.cell_count_x() {
                (self.max_cell_x(), b)
            } else if b == -1 {
                (a, 0)
            } else if b == self.cell_count_z() {
                (a, self.max_cell_z())
            } else {
                (a, b)
            };
            let Some(info) = self.get_network_info(1, gx, gz) else { continue };
            let Some(h) = self.get_neighbor_pool_property_holder(1, a, b) else { continue };
            let mut caps = [0u32; 4];
            for (k, c) in caps.iter_mut().enumerate() {
                *c = TrafficSimulatorInterface::get_max_trip_capacity(self, Some(&h), k.trunc::<u32>()).cast_unsigned();
            }
            for e in 0..4 {
                let sub = subnet_of(&info.borrow(), e) as usize;
                if sub == 0 {
                    continue;
                }
                let mut fa8 = self.subnetwork_infos.borrow_mut();
                for (f, c) in fa8[sub].trip_capacities.iter_mut().zip(caps.iter()) {
                    *f = f.wrapping_add(*c);
                }
            }
        }
        true
    }
}

impl TrafficSourceIterator {
    /// Yields the next traffic source. While the current lot's source is pending, it advances to the next
    /// lot in the iterator (no list or the end sets the done flag), and takes its location into x/z and its
    /// traffic-source view. Otherwise it walks the connections from the saved index, taking each connection
    /// cell's location and traffic-source view. Returns false when nothing remains.
    /// The output is the source's `Rc`, or none if the view was null; x/z are truncated to i16. The result is
    /// kept in the simulator's saved source field.
    pub fn get_next(&self, src: &mut Option<Rc<dyn TrafficSource>>, x: &mut i16, z: &mut i16) -> bool {
        if self.lots_done.get() == 0 {
            let lot = {
                let it = self.lot_iterator.borrow();
                let it = it.as_ref().expect("TrafficSourceIterator without an iterator (the original crashes)");
                // Without a list or at the end: None; otherwise the lot of the node and the step to the next one.
                crate::lot_developer::lot_iterator_next(it)
            };
            if let Some(lot) = lot {
                let (mut lx, mut lz) = (0i32, 0i32);
                lot.get_location(&mut lx, &mut lz);
                *x = lx.trunc::<i16>();
                *z = lz.trunc::<i16>();
                *src = lot.as_traffic_source();
                return true;
            }
            self.lots_done.set(1);
        }
        let conn = {
            let l = self.connections.borrow();
            let i = self.connection_index.get();
            if i >= l.len() {
                return false;
            }
            l[i].clone()
        };
        let (mut cx, mut cz) = (0i32, 0i32);
        conn.get_connection_cell(&mut cx, &mut cz);
        *x = cx.trunc::<i16>();
        *z = cz.trunc::<i16>();
        *src = conn.as_traffic_source();
        self.connection_index.set(self.connection_index.get() + 1);
        true
    }
}

impl TrafficSimulator {
    /// The counter at position i, a u32 in a block of 13 counters.
    /// Positions 4 and 5 sit in the u64 `f918`.
    fn transit_count(&self, i: usize) -> u32 {
        match i {
            0 => self.network_count_0(),
            1 => self.network_count_1(),
            2 => self.network_count_2(),
            3 => self.network_count_3(),
            4 => self.network_count_4_5().trunc::<u32>(),
            5 => (self.network_count_4_5() >> 32) as u32,
            6 => self.network_count_6(),
            7 => self.network_count_7(),
            8 => self.network_count_8(),
            9 => self.network_count_9(),
            10 => self.network_count_10(),
            11 => self.network_count_11(),
            12 => self.network_count_12(),
            _ => unreachable!(),
        }
    }
    fn set_transit_count(&self, i: usize, v: u32) {
        match i {
            0 => self.put_network_count_0(v),
            1 => self.put_network_count_1(v),
            2 => self.put_network_count_2(v),
            3 => self.put_network_count_3(v),
            4 => self.put_network_count_4_5((self.network_count_4_5() & !0xffff_ffff) | u64::from(v)),
            5 => self.put_network_count_4_5((self.network_count_4_5() & 0xffff_ffff) | u64::from(v) << 32),
            6 => self.put_network_count_6(v),
            7 => self.put_network_count_7(v),
            8 => self.put_network_count_8(v),
            9 => self.put_network_count_9(v),
            10 => self.put_network_count_10(v),
            11 => self.put_network_count_11(v),
            12 => self.put_network_count_12(v),
            _ => unreachable!(),
        }
    }

    /// The transit switch entry cost (`transit_switch_entry_cost`) is the curve output for the mass transit
    /// funding percentage times 100. Shared by post-city-init and the message handler for one specific message.
    fn update_transit_switch_entry_cost(&self) {
        self.bump_world_epoch();
        self.mark_switches();
        let budget = self.mass_transit_budget.borrow().clone().expect("+0x8d8 null (the original crashes)");
        let pct = budget.get_funding_percentage().0;
        let v = curve_output(&self.entry_cost_curve.borrow(), pct * 100.0f32);
        self.put_transit_switch_entry_cost_value(v);
    }

    /// Runs the post-city-initialisation step of the simulator.
    pub fn do_post_city_init(&self) {
        self.bump_world_epoch();
        self.reset_projection_city();
        // The rules of the transit switches, in the original library's order, then the exit cell.
        let keys: Vec<u32> = self.transit_switches.borrow().keys().copied().collect();
        if !keys.is_empty() {
            for k in &keys {
                let mut ts = self.transit_switches.borrow().get(k).cloned().expect("chave");
                self.read_transit_switch_rules(&mut ts);
                if let Some(v) = self.transit_switches.borrow_mut().get_mut(k) {
                    *v = ts;
                }
            }
            for k in &keys {
                let occ = {
                    let mut m = self.transit_switches.borrow_mut();
                    let ts = m.get_mut(k).expect("chave");
                    if ts.rule_bits & 4 == 0 {
                        ts.exit_cell_valid = 0;
                        continue;
                    }
                    if ts.exit_cell_valid != 0 {
                        continue;
                    }
                    ts.exit_cell_valid = 1;
                    ts.occupant.clone().expect("TransitSwitch +0x0 null (the original crashes)")
                };
                let mut r = GridRect::<i32>::default();
                occ.get_bounding_city_cells(&mut r);
                let mut m = self.transit_switches.borrow_mut();
                let ts = m.get_mut(k).expect("chave");
                ts.exit_cell_x = r.x1.trunc::<u16>();
                ts.exit_cell_z = r.y1.trunc::<u16>();
            }
        }
        self.do_connections_changed(0, 0, self.max_cell_x(), self.max_cell_z());

        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        ctx().neighbors_sim().get_all_connections(&mut conns);
        for c in &conns {
            let (mut x, mut z) = (0i32, 0i32);
            c.get_connection_cell(&mut x, &mut z);
            let ty = c.get_type();
            self.add_neighbor_connection(ty, x, z);
        }
        self.remove_unused_pools();

        // The cells on the outer edge (x and z from -1 up to the cell counts): with no exit from
        // the map, the commute bits grid is set to 0.
        let count_x = if self.cell_count_x() <= -2 { -1 } else { self.cell_count_x() };
        let count_z = if self.cell_count_z() <= -2 { -1 } else { self.cell_count_z() };
        let limit_x = if count_x > 0 { count_x.wrapping_add(1) } else { 1 };
        let (mut x, mut z, mut step) = (-1i32, -1i32, 1i32);
        loop {
            if !self.has_map_exit(x, z) {
                self.commute_bits_grid.borrow_mut()[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()] = 0;
            }
            x = x.wrapping_add(step);
            if x > count_x {
                if z >= count_z {
                    break;
                }
                z += 1;
                step = if z >= count_z { 1 } else { limit_x };
                x = -1;
            }
        }

        self.clear_subnetworks();
        self.update_subnetworks();
        {
            let n = self.next_subnetwork_id() as usize;
            let mut v = self.subnetwork_infos.borrow_mut();
            v.clear();
            v.resize(n, SubnetworkInfo::default());
        }
        let mut it = ::av_lib::load_save_help::ScanningIterator::default();
        let (mut w, mut h) = (self.max_cell_x(), self.max_cell_z());
        it.value_c = 1;
        if w < 0 {
            w = 0;
        }
        if h < 0 {
            h = 0;
        }
        it.rect = IntRect { left: 0, top: 0, right: w, bottom: h };
        it.byte_0 = (((h | w).cast_unsigned() >> 30) & 2) as i8;
        loop {
            let t = unlimited_timer();
            if self.update_subnetwork_info(&t, &mut it) {
                break;
            }
        }
        *self.subnetwork_infos_final.borrow_mut() = self.subnetwork_infos.borrow().clone();
        if (self.sim_cycle_state().cast_unsigned() & 0xffff_fffe) == 12 {
            self.put_sim_cycle_state(8);
        }
        self.update_transit_switch_entry_cost();

        if self.recount_transit_pending() != 0 {
            let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            let lo = [0i32, 0i32];
            let hi = [self.max_cell_x(), self.max_cell_z()];
            ctx().occupant_manager().get_occupants_by_standard_city_cells(
                &mut occs,
                Some(&lo),
                Some(&hi),
                OCCUPANT_TYPE_NETWORK,
                0xffff_ffff,
            );
            for occ in &occs {
                if let Some(net) = occ.as_network_occupant() {
                    for t in 0..=12usize {
                        if net.is_of_type(NetworkManager_eNetworkType(t.trunc::<u32>())) {
                            self.set_transit_count(t, self.transit_count(t).wrapping_add(1));
                        }
                    }
                }
            }
            self.put_recount_transit_pending(0);
        }

        'sw: {
            match self.sim_cycle_state() {
                16..=18 => {
                    self.put_path_search_state(0);
                    let src = self.traffic_source_iterator.borrow();
                    let src = src.as_ref().expect("+0xb50 null (the original crashes)");
                    src.reset();
                    loop {
                        self.standard_trip_params.borrow_mut().traffic_source = None;
                        let (mut sx, mut sz) = (0i16, 0i16);
                        let mut f18 = None;
                        let more = src.get_next(&mut f18, &mut sx, &mut sz);
                        self.standard_trip_params.borrow_mut().traffic_source = f18;
                        if !more {
                            break;
                        }
                        if sx.cast_unsigned() == self.current_source_x()
                            && sz.cast_unsigned() == self.current_source_z()
                        {
                            break 'sw;
                        }
                    }
                    src.reset();
                    self.standard_trip_params.borrow_mut().traffic_source = None;
                }
                1 | 14 => {
                    self.put_commute_count_0(0);
                    self.put_commute_count_1(0);
                    self.put_commute_counts_2_3(0);
                    {
                        let mut g = self.scanning_iterator.borrow_mut();
                        reset_scanning_iterator(g.as_mut().expect("+0xa38 null (the original crashes)"));
                    }
                    loop {
                        let t = unlimited_timer();
                        if self.work_on_clear_trip_destinations(&t) {
                            break;
                        }
                    }
                    {
                        let mut g = self.scanning_iterator.borrow_mut();
                        reset_scanning_iterator(g.as_mut().expect("+0xa38 null (the original crashes)"));
                    }
                    loop {
                        let t = unlimited_timer();
                        if self.work_on_refresh_commute_map(&t) {
                            break;
                        }
                    }
                    self.put_sim_cycle_state(0);
                }
                15 => {
                    // The lot iterator (`lot_iterator`) is cloned out: its steps borrow only the
                    // list's nodes.
                    let it = self.lot_iterator.borrow().clone().expect("+0xb48 null (the original crashes)");
                    it.reset();
                    let lm = ctx().lot_manager();
                    if let Some(lot) =
                        lm.get_lot(i32::from(self.current_source_x()), i32::from(self.current_source_z()), false)
                    {
                        seek_past_lot(&it, &lot);
                    }
                }
                19 => {
                    for t in self.ferry_terminals.borrow_mut().iter_mut() {
                        t.needs_routing = 1;
                    }
                    // The ferry outer index starts at the first element of the ferry terminals list
                    // (here index 0).
                    self.put_ferry_outer_index(0);
                    self.put_ferry_route_state(0);
                }
                _ => {}
            }
        }

        // The lots grouped by traffic bucket (property key 0x691c863c), in the order of the safe
        // iterator.
        self.lots_by_traffic_bucket.borrow_mut().clear();
        let lm = ctx().lot_manager();
        // The safe list iterator over the lots in the zone developer's list.
        let it = lm.get_safe_lot_iterator();
        let mut key = 0u32;
        while let Some(lot) = it.next_value().map(|l| l.0) {
            let holder = lot.as_property_holder();
            if prop_u32(&**holder.as_ref().expect("AsPropertyHolder"), PROP_LOT_TRAFFIC_BUCKET, &mut key) {
                let (mut lx, mut lz) = (0i32, 0i32);
                lot.get_location(&mut lx, &mut lz);
                self.lots_by_traffic_bucket
                    .borrow_mut()
                    .entry(key)
                    .or_default()
                    .push(GridPoint { x: self.cell_coord(lx), y: self.cell_coord(lz) });
            }
        }
        // Releases this iterator, detaching it from the list's iterator set.
        it.release();
        self.put_trip_counter(7, (lm.get_lot_count().cast_unsigned() / 18).cast_signed());
        self.update_mass_transit_budget();
        self.update_roads_budget();
    }

    /// Handles incoming messages: returns true, except for the day message, which returns the result of the daily simulation step.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        match_msg!(msg {
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                if msg.get_data(3).trunc::<u32>() != OCCUPANT_TYPE_NETWORK {
                    return true;
                }
                let occ = msg_unknown_as::<dyn OccupantInterface>(msg).expect("GetVoid1: the occupant");
                let Some(net) = occ.as_network_occupant() else {
                    return true;
                };
                let ins = ty == MSG_OCCUPANT_INSERTED;
                let of = |t: u32| net.is_of_type(NetworkManager_eNetworkType(t));
                if of(6) {
                    self.do_road_changed(&*occ, ins, 6);
                }
                if of(0) {
                    self.do_road_changed(&*occ, ins, 0);
                }
                if of(10) {
                    self.do_road_changed(&*occ, ins, 10);
                } else if of(3) {
                    self.do_road_changed(&*occ, ins, 3);
                } else if of(2) {
                    self.do_road_changed(&*occ, ins, 2);
                } else if of(12) {
                    self.do_road_changed(&*occ, ins, 12);
                }
                if of(1) {
                    self.do_rail_changed(&*net, ins);
                }
                if of(7) && !net.has_network_flag(NETWORK_FLAG_80000000) {
                    if ins {
                        self.put_network_count_7(self.network_count_7().wrapping_add(1));
                    } else if self.network_count_7() != 0 {
                        self.put_network_count_7(self.network_count_7().wrapping_sub(1));
                    }
                    self.update_mass_transit_budget();
                }
                let mut any = false;
                for t in 0..13u32 {
                    if (t | 1) != 5 && of(t) {
                        any = true;
                    }
                }
                if any {
                    if occ.as_network_tunnel_occupant().is_some() {
                        self.do_tunnel_changed(&*occ, ins);
                    }
                    let mut pos = [0f32; 3];
                    occ.get_position(&mut pos);
                    let (mut cx, mut cz) = (0i32, 0i32);
                    let city = self.city.borrow().clone().expect("+0x20 null (the original crashes)");
                    city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                    if ty == MSG_OCCUPANT_REMOVED {
                        let mut m = self.edge_densities.borrow_mut();
                        for travel in 0..9 {
                            m.remove(&self.density_key(cx, cz, travel, false));
                            m.remove(&self.density_key(cx, cz, travel, true));
                        }
                    }
                    self.do_connections_changed(cx, cz, cx, cz);
                }
                true
            }
            msg::LotStateChanged(_) => {
                let Some(lot) = msg_unknown_as::<dyn LotInterface>(msg) else {
                    return true;
                };
                let new_state = msg.get_data(2).trunc::<u32>();
                if msg.get_data(1).trunc::<u32>() == 3 {
                    self.do_lot_deactivated(Some(&lot));
                } else if new_state == 3 {
                    self.do_lot_activated(Some(&lot));
                }
                true
            }
            msg::ConnectionCreated(_) => {
                let (a, b, c) =
                    (msg.get_data(1).trunc::<i32>(), msg.get_data(2).trunc::<i32>(), msg.get_data(3).trunc::<i32>());
                self.add_neighbor_connection(a, b, c);
                true
            }
            msg::OrdinanceOn(_) => {
                self.update_travel_strategies();
                true
            }
            msg::ExemplarChanged(_) => {
                if msg.get_data(1).trunc::<u32>() == TUNABLES_D1 && msg.get_data(2).trunc::<u32>() == TUNABLES_D2 {
                    self.read_simulator_tunable_values();
                }
                true
            }
            msg::CityPostInit(_) => {
                self.do_post_city_init();
                true
            }
            msg::ConnectionDeleted(_) => {
                let (a, b, c) =
                    (msg.get_data(1).trunc::<i32>(), msg.get_data(2).trunc::<i32>(), msg.get_data(3).trunc::<i32>());
                self.remove_neighbor_connection(a, b, c);
                true
            }
            msg::FundingPercentageChanged(_) => {
                if msg.get_data(2).trunc::<u32>() == 0xc921_ceeb {
                    self.update_transit_switch_entry_cost();
                }
                true
            }
            msg::GraphsView(_) => {
                self.do_monthly_simulation();
                true
            }
            msg::Daily(_) => self.do_daily_simulation(),
            msg::IntervalBase(_) => {
                // Index 4 of the trip counters is set to 1.
                self.put_trip_counter(4, 1);
                true
            }
            _ => true,
        })
    }

    /// Creates a new path finder bound to this simulator: the finder is reference-counted once,
    /// initialised, and given a weak handle back to this simulator (the trait it needs lives in
    /// `path_finder.rs`).
    pub fn create_path_finder_impl(&self) -> Rc<dyn PathFinderInterface> {
        let pf = crate::path_finder::PathFinder::new();
        framework::refcount::add_ref(&*pf);
        pf.init();
        let me: Weak<dyn crate::path_finder::PathFinderTrafficSim> = self.me.clone();
        pf.set_traffic_sim(me);
        pf
    }

    /// Fills the list with the ferry routes in use. It clears the list, then for each terminal (in order)
    /// adds one route per link in use to a terminal not yet visited (tracked in a set of the `x<<8|z`
    /// keys already walked), and one per neighbor link in use.
    pub fn ferry_routes_in_use(&self, out: &mut Vec<TrafficSimulator_FerryRouteInfo>) {
        out.clear();
        let lm = || ctx().lot_manager();
        let mut seen: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
        let terms = self.ferry_terminals.borrow();
        for t in terms.iter() {
            let key = self.end_key(&t.end_cells, 0);
            seen.insert(key);
            for l in &t.terminal_links {
                if l.use_forward_prev == 0 && l.use_back_prev == 0 {
                    continue;
                }
                if seen.contains(&l.other_key) {
                    continue;
                }
                let Some(&oi) = self.ferry_by_first_end.borrow().get(&l.other_key) else {
                    continue;
                };
                let other = &terms[oi];
                let mut r = TrafficSimulator_FerryRouteInfo {
                    int_10: t.ferry_type.cast_signed(),
                    value_1c: 0,
                    pair_1e: [-2, -2],
                    route: l.route.clone(),
                    lot_a: lm().get_lot(i32::from(t.lot_x), i32::from(t.lot_z), false),
                    lot_b: lm().get_lot(i32::from(other.lot_x), i32::from(other.lot_z), false),
                    ..Default::default()
                };
                let back = other.terminal_links.iter().find(|o| o.other_key == key);
                let (b28, b2c) = match back {
                    Some(o) => {
                        r.bytes_40 = o.route.clone();
                        (o.use_forward_prev, o.use_back_prev)
                    }
                    None => (0, 0),
                };
                r.int_14 = pack_u16s(l.use_forward_prev, b28);
                r.int_18 = pack_u16s(l.use_back_prev, b2c);
                out.push(r);
            }
            for n in &t.neighbor_links {
                if n.use_forward_prev == 0 && n.use_back_prev == 0 {
                    continue;
                }
                let r = TrafficSimulator_FerryRouteInfo {
                    int_14: pack_u16s(n.use_forward_prev, n.use_forward_prev),
                    int_18: pack_u16s(n.use_back_prev, n.use_back_prev),
                    route: n.route_forward.clone(),
                    bytes_40: n.route_back.clone(),
                    value_1c: 1,
                    int_10: t.ferry_type.cast_signed(),
                    lot_a: lm().get_lot(i32::from(t.lot_x), i32::from(t.lot_z), false),
                    lot_b: None,
                    pair_1e: [n.conn_x, n.conn_z],
                };
                out.push(r);
            }
        }
    }
}

#[cfg(test)]
mod tests_do_message_branches;

#[cfg(test)]
mod tests_read_and_network_info;

// ---------------------------------------------------------------------------------------------
// R-O0-11e: budget, holes, strikes, sub-networks, destination map and the start of the recalculation.
// ---------------------------------------------------------------------------------------------

use framework::message2::Message2 as _;

use framework::x86::cvttss2si as cvtt_f32_i32;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt_f32_i64;

/// Rounds by adding the magic number 1.5 * 2^23 (`12582912.0`) and reading the bits of the sum
/// minus 0x4b400000.
fn round_magic(v: f32) -> i32 {
    (v + 12582912.0f32).to_bits().wrapping_sub(0x4b40_0000).cast_signed()
}

/// The four u16 sub-network ids of `NetworkInfo`, one per edge. The original writes them directly
/// as u16 fields; the port keeps them in two u32 fields.
fn subnet_of(n: &NetworkInfo, edge: usize) -> u16 {
    match edge {
        0 => n.subnetworks_lo.trunc::<u16>(),
        1 => (n.subnetworks_lo >> 16) as u16,
        2 => n.subnetworks_hi.trunc::<u16>(),
        _ => (n.subnetworks_hi >> 16) as u16,
    }
}

/// Static timer history (initialised to 1024 on first use) for the clear-trip-destinations pass. The pass's dynamic limit timer adapts it when it is dropped ([`TimedLoop`]'s drop).
static TIMER_HISTORY_CLEAR_TRIP_DESTINATIONS: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();
/// `WorkOnRefreshCommuteMap`'s sTimerHistoryRefreshCommuteMap (as above).
static TIMER_HISTORY_REFRESH_COMMUTE_MAP: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

/// The dynamic limit timer used by the traffic simulator's timed passes, built at the top of each
/// work function: the counter, the step read from the history, and the history itself. Each loop head
/// adds the step, and reads the clock only when the counter's low 10 bits are 0 ([`TimedLoop::due`]).
/// Dropping it adapts the history's step from the final counter
/// ([`crate::land_value_simulator::dynamic_limit_timer_dtor`]).
/// This runs on every return from those functions.
struct TimedLoop {
    count: i32,
    step: i32,
    history: &'static crate::land_value_simulator::TimerHistory,
}

impl TimedLoop {
    fn start(history: &'static crate::land_value_simulator::TimerHistory) -> Self {
        Self { count: 0, step: history.interval.load(std::sync::atomic::Ordering::Relaxed), history }
    }

    /// The loop head: counter += step; true when its low 16 bits have the low 10 at 0 (the clock
    /// is due).
    fn due(&mut self) -> bool {
        self.count = self.count.wrapping_add(self.step);
        self.count.trunc::<u16>().trailing_zeros() >= 10
    }
}

impl Drop for TimedLoop {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        let h = self.history;
        let mut v = [h.interval.load(Relaxed).cast_unsigned(), h.trend.load(Relaxed).cast_unsigned()];
        crate::land_value_simulator::dynamic_limit_timer_dtor(self.count.cast_unsigned(), &mut v);
        h.interval.store(v[0].cast_signed(), Relaxed);
        h.trend.store(v[1].cast_signed(), Relaxed);
    }
}

/// The `ScanningIterator` step that the work passes do inline: state 0 starts at the current cell;
/// 2 finished; otherwise advances x by the step and, past the right edge, returns to the left edge and
/// advances z, which past the bottom edge ends. `None` = finished.
fn scanning_step(it: &mut ::av_lib::load_save_help::ScanningIterator) -> Option<(i32, i32)> {
    let x = if it.byte_0 == 0 {
        it.byte_0 = 1;
        it.value_4
    } else {
        if it.byte_0 == 2 {
            return None;
        }
        let mut nx = (it.value_c.cast_signed()).wrapping_add(it.value_4);
        it.value_4 = nx;
        if nx > it.rect.right {
            nx = it.rect.left;
            it.value_4 = nx;
            let z = it.value_8.wrapping_add(it.value_c.cast_signed());
            it.value_8 = z;
            if z > it.rect.bottom {
                it.byte_0 = 2;
                return None;
            }
        }
        nx
    };
    Some((x, it.value_8))
}

impl TrafficSimulator {
    /// The simulator as an Rc (so that the message carries the simulator).
    fn me_rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4TrafficSimulator without an Rc")
    }

    /// Posts the message to the second message server (`message_server`).
    #[allow(
        clippy::needless_pass_by_value,
        reason = "takes the message by value: it is released when the post returns, as in the original"
    )]
    fn post_to_ms2(&self, m: MessageRef) {
        let ms = self.message_server.borrow().clone().expect("+0x28 null (the original crashes)");
        ms.message_post(&m, false);
    }

    /// Moves pothole positions between two sets. `delta > 0` takes from `a` into `b`, otherwise the reverse.
    /// It repeats min(|delta|, source size) times: it picks a position from the source by a uniform random
    /// index into the set's iteration order, then in that cell the network of type `ty` gets its
    /// `damage_penalty` set to fde8 (or 0.0), and a notification is sent through the message server with x,
    /// z and delta > 0 as its three data values.
    /// The key leaves the source and is inserted into the destination, with the same rehash.
    pub fn apply_pothole_changes(
        &self,
        a: &RefCell<UnorderedSet<u32>>,
        b: &RefCell<UnorderedSet<u32>>,
        delta: i32,
        ty: i32,
    ) {
        let neg = delta.wrapping_neg();
        let (amount, src, dst) = if delta > 0 { (delta, a, b) } else { (neg, b, a) };
        let mut size = src.borrow().len() as u64;
        // `v7 > f18 ? (int)f18 : v7`, comparado como unsigned long.
        let mut n = if (i64::from(amount).cast_unsigned()) > size { size.trunc::<i32>() } else { amount };
        if n == 0 {
            return;
        }
        loop {
            let r = self.random.borrow_mut().as_mut().expect("+0x880").random_uint32_uniform(size.trunc::<u32>());
            // `testl %eax, %eax; jle`: a position <= 0 stays in the first node.
            let idx = if (r.cast_signed()) > 0 { r as usize } else { 0 };
            let key = *src.borrow().iter().nth(idx).expect("position not in the unordered_set (the original crashes)");
            let (x, z) = CellKey::unpack(key, 1 << self.cell_shift());
            let (x, z) = (x.cast_signed(), z.cast_signed());
            if let Some(info) = self.get_network_info(ty, x, z) {
                info.borrow_mut().damage_penalty = if delta > 0 { self.damaged_road_value() } else { 0.0 };
                let m = framework::message2::StandardMessage::with_type(<msg::RoadDamageChange as MessageId>::ID);
                m.set_data(1, u64::from(x.cast_unsigned()));
                m.set_data(2, u64::from(z.cast_unsigned()));
                m.set_data(3, u64::from(delta > 0));
                self.post_to_ms2(m);
            }
            src.borrow_mut().remove(&key);
            dst.borrow_mut().insert(key);
            n -= 1;
            if n == 0 {
                return;
            }
            size = src.borrow().len() as u64;
        }
    }

    /// The common middle of `apply_road_funding` and `apply_mass_transit_funding`: adds the output of the
    /// funding curve (at percent * 100) to the factor, clamps to [0, 1] (`!(v < 0)` keeps the value, so NaN
    /// stays) and returns the total times the factor, truncated to an int.
    fn funding_target(&self, funding: Percentage, factor: &mut f32, total: i32) -> i32 {
        let out = curve_output(&self.funding_curve.borrow(), funding.0 * 100.0f32);
        let adjusted = out + *factor;
        *factor = adjusted;
        if adjusted < 0.0 {
            *factor = 0.0;
        }
        if *factor > 1.0 {
            *factor = 1.0;
        }
        cvtt_f32_i32(total.cast_unsigned().to_f32_lossy() * *factor)
    }

    /// Applies road funding (factor `road_funding_factor`, total `road_total`, applied `road_applied`).
    /// The difference from the applied value goes to the pothole change routine with kind 1, and the new
    /// value is stored in `road_applied` and in the traffic stats' potholes value.
    pub fn apply_road_funding(&self, funding: &Percentage) {
        let mut factor = self.road_funding_factor();
        let target = self.funding_target(*funding, &mut factor, self.road_total());
        self.put_road_funding_factor(factor);
        let cur = self.road_applied();
        if cur == target {
            return;
        }
        let diff = target.wrapping_sub(cur);
        self.apply_pothole_changes(&self.road_potholes, &self.road_fixed_potholes, diff, 1);
        let v = diff.wrapping_add(self.road_applied());
        self.put_road_applied(v);
        // The original writes this with a 16-bit move: in the port, the traffic stats' potholes
        // field is a u16,
        // and the two bytes after it are padding.
        self.traffic_stats.borrow_mut().potholes = v.trunc::<u16>();
    }

    /// Applies mass transit funding (factor `rail_funding_factor`, total `rail_total`). The target is stored
    /// first, before the difference is passed to the pothole change routine with kind 2.
    pub fn apply_mass_transit_funding(&self, funding: &Percentage) {
        let mut factor = self.rail_funding_factor();
        let target = self.funding_target(*funding, &mut factor, self.rail_total());
        self.put_rail_funding_factor(factor);
        let cur = self.rail_applied();
        if cur == target {
            return;
        }
        self.put_rail_applied(target);
        self.apply_pothole_changes(&self.rail_holes, &self.rail_fixed, target.wrapping_sub(cur), 2);
    }

    /// Updates the strike state (`strike_state`: 0 possible strike, 1 strike, 2 no strike) from the traffic budget's funding percentage,
    /// compared against the four funding thresholds. The passenger count is also stored on the simulator.
    /// On a state change, notifications are sent to the listener along with the simulator.
    /// State 2 draws a random double from `random`.
    pub fn update_strikes(&self) {
        self.bump_world_epoch();
        self.mark_switches();
        let budget = self.mass_transit_budget.borrow().clone().expect("+0x8d8 null (the original crashes)");
        let funding = budget.get_funding_percentage().0;
        let riders = self.passenger_count().cast_signed();
        let ty;
        match self.strike_state() {
            0 => {
                if !(funding >= self.strike_start_funding_threshold().0) && riders != 0 {
                    self.put_strike_state(1);
                    self.put_strike_duration(0);
                    self.traffic_stats.borrow_mut().transit_strike = 1;
                    ty = 0x6924_7dc4;
                } else {
                    self.put_strike_state(2);
                    ty = 0x6924_7dc3;
                }
            }
            1 => {
                if !(funding >= self.strike_start_funding_threshold().0)
                    && (self.strike_duration().cast_unsigned()) < self.strike_max_duration()
                    && riders != 0
                {
                    self.put_strike_duration((self.strike_duration().cast_unsigned()).wrapping_add(1).cast_signed());
                    return;
                }
                self.put_strike_state(2);
                self.traffic_stats.borrow_mut().transit_strike = 0;
                ty = 0x6924_7dc5;
            }
            2 => {
                let limit = self.strike_chance_limit();
                if !(limit > funding && riders > 0) {
                    return;
                }
                let chance = (limit - funding) * self.strike_chance_scale().0;
                self.traffic_stats.borrow_mut().percentage_234 = Percentage(chance);
                let r = self.random.borrow_mut().as_mut().expect("+0x880").random_double_uniform();
                if !(f64::from(chance) > r) {
                    return;
                }
                self.put_strike_state(0);
                ty = 0x6924_7dc6;
            }
            _ => return,
        }
        let me = self.me_rc();
        let m = framework::message2::StandardMessage::with_type(ty);
        // The four strike messages (0x69247dc3..6) share one shape: TrafficStrikeBegin's.
        <msg::TrafficStrikeBegin as MessageId>::put(
            &msg::TrafficStrikeBegin {
                simulator_ptr: Rc::as_ptr(&me).cast::<u8>() as u64,
                simulator: Some(me as Rc<dyn TrafficSimulatorInterface>),
            },
            &*m,
        );
        self.post_to_ms2(m);
    }

    /// Picks at most one potential accident to trigger. If the elapsed time of the timer `timer` exceeds
    /// the next-check threshold (unsigned comparison), the threshold is set to now plus the interval (cast to int).
    /// Candidates in the visible area (the view rectangle divided by 16, with floor/ceil) are visited in random order,
    /// using a prime-mode linear iterator seeded by `rand()`.
    /// Each candidate draws a random double in [0, 1) and passes when the draw is greater than its probability.
    /// Then the vehicle manager, the tile in `traffic_network` and its network occupant are looked up. Missing ones
    /// skip to the next candidate. An accident is created with kind 2 and severity (int)(stored severity * 1000),
    /// and a notification (x, z, signed) is sent through the message service when present, then it stops.
    /// This exists only in Avenue, during live play (see [`port_live_accidents_enabled`]): probabilities are
    /// normalized to a 1024x768 reference viewport ([`port_scale_accident_probability`]), and the first check after
    /// a load only arms the cooldown. Disabled in deterministic mode, where the standard behaviour runs unchanged.
    pub fn check_for_accident(&self) {
        self.check_for_accident_with(
            port_live_accidents_enabled(),
            view_visible_area,
            || ctx().view_utilities().view_size(),
            |e| self.trigger_accident(e),
        );
    }

    /// The body of [`Self::check_for_accident`] with its view reads and its accident creation passed
    /// in (the port's seam for tests). `live` turns on the port-only live-play normalization;
    /// `visible_area` is read once the cooldown passes (as the original reads `SL::spViewUtilities`),
    /// `viewport_size` only in live play. `trigger` creates the accident of a candidate that passed
    /// and answers whether it did (false: the next candidate, as for the original's null tiles).
    pub(crate) fn check_for_accident_with(
        &self,
        live: bool,
        visible_area: impl FnOnce() -> [f32; 4],
        viewport_size: impl FnOnce() -> (i32, i32),
        mut trigger: impl FnMut(&PotentialAccident) -> bool,
    ) {
        let now = self.timer.borrow().get_elapsed_time();
        let interval = cvtt_f32_i64(self.accident_check_interval()).trunc::<u32>();
        // This exists only in Avenue, for live play: the check threshold starts at 0 (set at init),
        // so the first check
        // fires on the first tick after a load. Arm the cooldown instead, so a city never opens on
        // a crash.
        // B0576: the decision site (or the live switch) answers whether the first check only arms the cooldown. The
        // viewport is read at most once, and only when a mod answers a site or in live play.
        let mut viewport_size = Some(viewport_size);
        let mut viewport_read = None;
        let mut viewport =
            move || *viewport_read.get_or_insert_with(|| viewport_size.take().map_or((0, 0), |read| read()));
        if self.next_accident_check_time.get() == 0
            && now > 0
            && crate::extension::accident_first_check_arms(live, &mut viewport)
        {
            self.next_accident_check_time.set(now.wrapping_add(interval).cast_signed());
            return;
        }
        if now <= self.next_accident_check_time.get().cast_unsigned() {
            return;
        }
        self.next_accident_check_time.set(now.wrapping_add(interval).cast_signed());
        let [a, b, c, d] = visible_area();
        // This exists only in Avenue, for live play: 1.0 keeps every probability as the original
        // reads it.
        let probability_site = framework::extension::decide::Site::AccidentProbability;
        let (viewport_width, viewport_height) =
            if live || crate::extension::subscribed(probability_site) { viewport() } else { (0, 0) };
        let area_scale = if live { port_viewport_accident_scale(viewport_width, viewport_height) } else { 1.0 };
        let x_min = floor_magic(a * 0.0625f32);
        let x_max = ceil_magic(c * 0.0625f32);
        let z_min = floor_magic(b * 0.0625f32);
        let z_max = ceil_magic(0.0625f32 * d);
        let n = self.potential_accidents.borrow().len().trunc::<u32>();
        let mut it = ::av_lib::linear_random_iterator::LinearRandomIterator {
            state: 1,
            mode: 1,
            needs_rebuild: 1,
            vector_8: Vec::new(),
            count: n,
            position: 0,
            start: 0,
            step: 1,
        };
        it.reset(true);
        while it.state != 2 {
            let pos = it.position.cast_signed();
            let idx = if it.mode == 0 {
                if pos >= it.vector_8.len().trunc::<i32>() {
                    it.state = 2;
                    break;
                }
                it.position = pos.wrapping_add(1).cast_unsigned();
                it.vector_8[pos.wrap::<usize>()]
            } else {
                if pos >= it.count.cast_signed() {
                    it.state = 2;
                    break;
                }
                it.start = it.start.wrapping_add(it.step).wrapping_rem(it.count.cast_signed());
                it.position = pos.wrapping_add(1).cast_unsigned();
                it.start.cast_unsigned()
            };
            let r = (self
                .random
                .borrow_mut()
                .as_mut()
                .expect("+0x880 cRZRandomSuper null (the original crashes)")
                .random_double_range_uniform(0.0, 1.0))
            .to_f32_lossy();
            let e = self.potential_accidents.borrow()[idx as usize].clone();
            // B0576: the decision site folds the stored probability, else the live switch normalises it.
            let probability =
                crate::extension::accident_probability(e.probability, viewport_width, viewport_height, || {
                    port_scale_accident_probability(e.probability, area_scale)
                });
            if !(probability > r) || z_max < e.z || x_max < e.x || x_min > e.x || z_min > e.z {
                continue;
            }
            if trigger(&e) {
                break;
            }
        }
    }

    /// Triggers the accident on a candidate that passed. It looks up the vehicle manager, the tile and its network
    /// occupant (if any is missing, returns false so the next candidate is tried), creates the accident
    /// (occupant, kind 2, severity (int)(stored severity * 1000)) and sends the notification through the message
    /// service when present. Returns true once created.
    fn trigger_accident(&self, e: &PotentialAccident) -> bool {
        let vm = ctx().city().get_vehicle_manager();
        let map = self.traffic_network.borrow().clone().expect("+0x30 null (the original crashes)");
        let Some(tile) = map.safe_get_tile_info_at_cell(e.x, e.z) else { return false };
        let Some(net) = tile_info_occupant(&tile) else { return false };
        let occ = net.as_occupant().expect("AsOccupant null (the original does not test)");
        let time = cvtt_f32_i64(self.accident_duration() * 1000.0f32).trunc::<u32>();
        create_accident_on(&vm.expect("GetVehicleManager null (the original crashes)"), &occ, 2, time);
        if let Some(ms2) = sl_ms2() {
            post_accident_message(&*ms2, e.x, e.z);
        }
        true
    }

    /// Monthly update: applies road and mass transit funding using the percentages of the road and transit budgets
    /// (`road_budget`, `mass_transit_budget`), updates strikes, checks for accidents, and stores the percentages in the traffic stats.
    /// Records history data into the history warehouse: (`traffic_stats` × 100) under 0xea5ba01d, (one stat × 25)
    /// under 0x8a5d4116, the nine values of the next stat array under 0xabb8faac + i, and one more stat under 0xec0bdbf8.
    pub fn do_monthly_simulation(&self) {
        self.bump_world_epoch();
        self.mark_tables();
        let roads = self.road_budget.borrow().clone().expect("+0x8d0 null (the original crashes)");
        let transit = self.mass_transit_budget.borrow().clone().expect("+0x8d8 null (the original crashes)");
        self.apply_road_funding(&roads.get_funding_percentage());
        self.apply_mass_transit_funding(&transit.get_funding_percentage());
        self.update_strikes();
        self.check_for_accident();
        self.traffic_stats.borrow_mut().road_funding = roads.get_funding_percentage();
        self.traffic_stats.borrow_mut().transit_funding = transit.get_funding_percentage();
        let hw = ctx().history_warehouse();
        let congestion_pct = self.traffic_stats.borrow().network_rows[0].mean_congestion * 100.0f32;
        hw.record_history_data(0xea5b_a01d, cvtt_f32_i64(congestion_pct).trunc::<i32>());
        let scaled_stat = self.traffic_stats.borrow().value_23c * 25.0f32;
        hw.record_history_data(0x8a5d_4116, cvtt_f32_i64(scaled_stat).trunc::<i32>());
        for i in 0..9u32 {
            let v = self.mode_stats_590.borrow()[i as usize].cast_signed();
            hw.record_history_data(0xabb8_faacu32.wrapping_add(i), v);
        }
        hw.record_history_data(0xec0b_dbf8, self.value_5c0());
    }

    /// Returns whether a coordinate pair lies on a map exit. This only applies when exactly one coordinate is outside
    /// [0, 0x40] x [0, 0x44]. It first checks the nine u16 record of the edge cell (bits `4k | side`: side 0 x<0,
    /// 1 z<0, 2 x>0x40, 3 z>0x44), then bit 2 of the edge's 8-byte entry: the edge list for x < 0, the edge list for x above
    /// `max_cell_x`, the list for z < 0 or the list for the other z side.
    /// Unlike the original game, an index outside the vector returns false instead of reading out of bounds.
    pub fn has_map_exit(&self, x: i32, z: i32) -> bool {
        let outside_x = x < 0 || self.max_cell_x() < x;
        let (edge_x, edge_z, edge_side);
        if z < 0 {
            if outside_x {
                return false;
            }
            edge_x = x;
            edge_z = 0;
            edge_side = 1;
        } else {
            if i32::from((self.max_cell_z() < z) ^ outside_x) != 1 {
                return false;
            }
            let in_x = i32::from(!outside_x);
            let (mut a, mut b) = if outside_x { (0, z) } else { (x, self.max_cell_z()) };
            let mut c = in_x * 3;
            if x >= 0 && outside_x {
                a = self.max_cell_x();
                b = z;
                c = 2;
            }
            edge_x = a;
            edge_z = b;
            edge_side = c;
        }
        let idx = self.cell_idx(edge_x, edge_z).wrap::<usize>();
        {
            let recs = self.cell_path_records.borrow();
            let rec = &recs.as_ref().expect("+0x98")[idx];
            for mask in rec.connection_masks {
                for k in 0..4 {
                    if (mask >> ((4 * k) | edge_side)) & 1 != 0 {
                        return true;
                    }
                }
            }
        }
        let (side, i) = if x < 0 {
            (0, z)
        } else if self.max_cell_x_2f0.get() < x {
            (2, z)
        } else if z < 0 {
            (1, x)
        } else {
            (3, x)
        };
        let v = self.neighbor_edges[side].borrow();
        matches!(v.get(i64::from(i).wrap::<usize>()), Some(e) if e.connection_mask_hi & 2 != 0)
    }

    /// Clears all sub-network assignments: sets `next_subnetwork_id` to 1 and zeroes the four u16 sub-network fields
    /// of every cell's network info across [0, `max_cell_x_2f0`] x [0, the z limit].
    pub fn clear_subnetworks(&self) {
        self.put_next_subnetwork_id(1);
        if self.max_cell_x_2f0.get() < 0 {
            return;
        }
        let rows = self.network_info_grid.borrow();
        let mut x = 0i32;
        loop {
            if self.max_cell_z_2f4.get() >= 0 {
                let mut z = 0i32;
                loop {
                    // Walked link by link; each step clones only the next `Rc`, never a whole record.
                    let mut p = rows[x.wrap::<usize>()][z.wrap::<usize>()].clone();
                    while let Some(n) = p {
                        let next = {
                            let mut b = n.borrow_mut();
                            b.subnetworks_lo = 0;
                            b.subnetworks_hi = 0;
                            b.next.clone()
                        };
                        p = next;
                    }
                    let more = z < self.max_cell_z_2f4.get();
                    z += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = x < self.max_cell_x_2f0.get();
            x += 1;
            if !more {
                break;
            }
        }
    }

    /// Assigns a sub-network number to a connected set of edges, using a depth-first search with an explicit stack of
    /// (x, z, entry edge, next direction), starting from the cell's edge. Each reached edge gets the sub-network number in its u16 field.
    /// Links are followed through the travel-type mask for the network (`kDefaultTravelTypeForNetwork`) in the `cell_path_records` record:
    ///  to the neighboring cell (skipping cells of the same `TransitSwitch` when that cell has no `NetworkInfo`),
    ///  to the cell itself through the exit edge when the neighbor is off the map, and through the tunnel (bit 2 of its flags,
    /// once per cell, with the type mask).
    /// At the end, `next_subnetwork_id` is incremented if any link was seen. Popping a cell without `NetworkInfo` ends without incrementing.
    pub fn flood_subnetwork(&self, x: i32, z: i32, net: i32, edge: i32) {
        // Opposite edge for each of the four edges (0 and 2, 1 and 3 swap).
        const K_OPPOSITE_EDGE: [i32; 4] = [2, 3, 0, 1];
        const K_DEFAULT_TRAVEL_TYPE_FOR_NETWORK: [u32; 6] = [0, 1, 3, 6, 7, 8];
        // The four u16 sub-network fields are read as two halves, low and high, each two u16
        // values, little-endian.
        let sub = |ni: &NetworkInfoRef, e: usize| -> u16 {
            let n = ni.borrow();
            let w = if e < 2 { n.subnetworks_lo } else { n.subnetworks_hi };
            (w >> ((e & 1) * 16)).trunc::<u16>()
        };
        let set_sub = |ni: &NetworkInfoRef, e: usize, v: u16| {
            let mut n = ni.borrow_mut();
            let w = if e < 2 { &mut n.subnetworks_lo } else { &mut n.subnetworks_hi };
            let sh = (e & 1) * 16;
            *w = (*w & !(0xffffu32 << sh)) | u32::from(v) << sh;
        };
        let rec = |idx: usize| -> (u16, u8, [u16; 9]) {
            let g = self.cell_path_records.borrow();
            let r = &g.as_ref().expect("+0x98 null (the original crashes)")[idx];
            (0, r.flags, r.connection_masks)
        };
        let Some(mut ni) = self.get_network_info(net, x, z) else { return };
        if sub(&ni, edge.wrap::<usize>()) != 0
            || ni.borrow().connection_count > 2
            || rec(self.cell_idx(x, z).wrap::<usize>()).1 & 2 != 0
        {
            return;
        }
        let tsg = self.transit_switch_key_grid.borrow().clone().expect("+0x890 null (the original crashes)");
        let ts_at = |x: i32, z: i32| tsg.get_grid_data()[x.wrap::<usize>()][z.wrap::<usize>()].get();
        let tt = K_DEFAULT_TRAVEL_TYPE_FOR_NETWORK[net.wrap::<usize>()] as usize;
        let tt_mask = 1u32.wrapping_shl(tt.trunc::<u32>());
        // The flood step: x, z, entry edge, next direction. The cell is kept to this city's cell bits (the byte the
        // vanilla game keeps up to 256 cells); the edge and the direction stay bytes.
        let coord = |v: i32| self.cell_coord(v);
        let byte = |v: i32| u16::from(v.trunc::<u8>());
        let mut cur: [u16; 4] = [coord(x), coord(z), byte(edge), 0];
        let mut stack: std::collections::VecDeque<[u16; 4]> = std::collections::VecDeque::new();
        let mut next_e = tt.trunc::<i32>();
        let mut cand: Option<NetworkInfoRef> = None;
        let (mut r9, mut r10) = (0i32, 0i32);
        let mut found = false;
        loop {
            let (cx, cz) = (i32::from(cur[0]), i32::from(cur[1]));
            let idx = self.cell_idx(cx, cz).wrap::<usize>();
            let mut go = false;
            let bl: u32;
            let nogo: bool;
            if cur[3] > 3 {
                bl = u32::from(cur[3]);
                nogo = true;
            } else {
                let e = u32::from(cur[2]);
                let mut dir = u32::from(cur[3]);
                loop {
                    let mask = u32::from(rec(idx).2[tt]);
                    if (mask >> ((e * 4 + dir) & 31)) & 1 != 0 {
                        let old = go;
                        set_sub(&ni, e as usize, self.next_subnetwork_id());
                        let (dx, dz) = (K_DX[dir as usize], K_DZ[dir as usize]);
                        let (nx, nz) = (cx + dx, cz + dz);
                        found = true;
                        if self.in_bounds(nx, nz) {
                            next_e = K_OPPOSITE_EDGE[dir as usize];
                            let n2 = if let Some(n2) = self.get_network_info(net, nx, nz) {
                                r9 = nx;
                                r10 = nz;
                                Some(n2)
                            } else {
                                let ts = ts_at(nx, nz);
                                r9 = nx;
                                r10 = nz;
                                if ts == 0 {
                                    None
                                } else {
                                    // Walks through the cells of the same `TransitSwitch`.
                                    let (mut wx, mut wz) = (nx + dx, nz + dz);
                                    loop {
                                        if !self.in_bounds(wx, wz) {
                                            r9 = wx;
                                            r10 = wz;
                                            break None;
                                        }
                                        if ts_at(wx, wz) == ts {
                                            wx += dx;
                                            wz += dz;
                                            continue;
                                        }
                                        r9 = wx;
                                        r10 = wz;
                                        break self.get_network_info(net, wx, wz);
                                    }
                                }
                            };
                            go = match &n2 {
                                Some(n2) => sub(n2, next_e.wrap::<usize>()) == 0 || old,
                                None => old,
                            };
                            cand = n2;
                        } else if (mask >> ((e + dir * 4) & 31)) & 1 != 0 {
                            // Neighbor off the map: link back through edge `dir`.
                            if sub(&ni, dir as usize) == 0 {
                                go = true;
                                r9 = cx;
                                r10 = cz;
                                next_e = dir.cast_signed();
                                cand = Some(ni.clone());
                            } else {
                                go = old;
                            }
                        } else {
                            go = old;
                        }
                    }
                    dir += 1;
                    cur[3] = u16::from(dir.trunc::<u8>());
                    if dir > 3 || go {
                        break;
                    }
                }
                bl = dir;
                nogo = !go;
            }
            // The cell's tunnel, followed once (next direction 4).
            if bl <= 4 && nogo && rec(idx).1 & 2 != 0 {
                cur[3] = u16::from((bl + 1).trunc::<u8>());
                let t = self.tunnels.borrow().get(&self.cell_key(cx, cz)).cloned();
                if let Some(t) = t
                    && u32::from(t.travel_type_mask) & tt_mask != 0
                {
                    let e = cur[2] as usize;
                    set_sub(&ni, e, self.next_subnetwork_id());
                    r9 = i32::from(t.other_x);
                    r10 = i32::from(t.other_z);
                    next_e = e.trunc::<i32>();
                    cand = self.get_network_info(net, r9, r10);
                    if let Some(n2) = &cand {
                        go = sub(n2, e) == 0;
                    }
                }
            }
            if go {
                stack.push_back(cur);
                cur = [coord(r9), coord(r10), byte(next_e), 0];
                ni = cand.clone().expect("FloodSubnetwork: null candidate");
                continue;
            }
            let Some(top) = stack.pop_back() else {
                if found {
                    self.put_next_subnetwork_id(self.next_subnetwork_id().wrapping_add(1));
                }
                return;
            };
            cur = top;
            match self.get_network_info(net, i32::from(cur[0]), i32::from(cur[1])) {
                Some(n) => ni = n,
                None => return,
            }
        }
    }

    /// Clears sub-network assignments, then for network 1 floods from edges 0 and 1 (if still unassigned) in increasing x and z over [0, 0x2f0) x [0, 0x2f4), and from edges 2 and 3 in decreasing x and z. Each edge is rechecked after the previous flood.
    pub fn update_subnetworks(&self) {
        self.clear_subnetworks();
        if self.max_cell_x_2f0.get() <= 0 {
            return;
        }
        let mut x = 0;
        let mut back_x;
        loop {
            let mut z = 0;
            while z < self.max_cell_z_2f4.get() {
                if let Some(info) = self.get_network_info(1, x, z) {
                    if subnet_of(&info.borrow(), 0) == 0 {
                        self.flood_subnetwork(x, z, 1, 0);
                    }
                    if subnet_of(&info.borrow(), 1) == 0 {
                        self.flood_subnetwork(x, z, 1, 1);
                    }
                }
                z += 1;
            }
            x += 1;
            back_x = self.max_cell_x_2f0.get();
            if x >= back_x {
                break;
            }
        }
        while back_x > 0 {
            back_x -= 1;
            let mut back_z = self.max_cell_z_2f4.get();
            while back_z > 0 {
                let z = back_z - 1;
                if let Some(info) = self.get_network_info(1, back_x, z) {
                    if subnet_of(&info.borrow(), 2) == 0 {
                        self.flood_subnetwork(back_x, z, 1, 2);
                    }
                    if subnet_of(&info.borrow(), 3) == 0 {
                        self.flood_subnetwork(back_x, z, 1, 3);
                    }
                }
                back_z -= 1;
            }
        }
    }

    /// Scans lots through the iterator. On each lot with a property holder, trip capacities 4..7 move to 8..11 and are zeroed,
    /// and max trip capacities 0..2 add into the three totals. Returns false on timeout, true when the iterator finishes.
    pub fn work_on_clear_trip_destinations(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_CLEAR_TRIP_DESTINATIONS);
        let lm = ctx().lot_manager();
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let Some((x, z)) = scanning_step(self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38")) else {
                return true;
            };
            let Some(lot) = lm.get_lot(x, z, true) else { continue };
            let Some(holder) = lot.as_property_holder() else { continue };
            for i in 0..4u32 {
                let cap = get_trip_capacity(&*holder, 4 + i);
                set_trip_capacity(&*holder, 8 + i, cap.cast_unsigned());
                set_trip_capacity(&*holder, 4 + i, 0);
            }
            for i in 0..3 {
                let r = TrafficSimulatorInterface::get_max_trip_capacity(self, Some(&holder), i.trunc::<u32>());
                let mut w = self.trip_book();
                w[i] = w[i].wrapping_add(r.cast_unsigned());
                self.put_trip_book(w);
            }
        }
    }

    /// The commute counters from the first through the last. The last two counters share the u64
    /// `f324`.
    fn bump_commute_counter(&self, i: u32) {
        match i {
            0 => self.put_commute_count_0(self.commute_count_0().wrapping_add(1)),
            1 => self.put_commute_count_1(self.commute_count_1().wrapping_add(1)),
            2 => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & !0xffff_ffff) | u64::from((v.trunc::<u32>()).wrapping_add(1)));
            }
            _ => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & 0xffff_ffff) | (u64::from(((v >> 32) as u32).wrapping_add(1)) << 32));
            }
        }
    }

    /// Scans lots through the iterator. Clears bits 0..2 of the commute map cell at `commute_bits_grid[x+1][z+1]`.
    /// For a lot found with `GetLot(x, z, true)`, sets bit i for each max trip capacity i = 0..3 that is nonzero,
    /// and counts it into the counter for type i. Without a lot (`GetLot(x, z, false)`), only the bits are set.
    /// The property holder is used without a null check.
    pub fn work_on_refresh_commute_map(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_REFRESH_COMMUTE_MAP);
        let lm = ctx().lot_manager();
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let Some((x, z)) = scanning_step(self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38")) else {
                return true;
            };
            let (xi, zi) = ((i64::from(x) + 1).wrap::<usize>(), (i64::from(z) + 1).wrap::<usize>());
            self.commute_bits_grid.borrow_mut()[xi][zi] &= 0xf8;
            let set_bit = |i: u32| {
                let mut g = self.commute_bits_grid.borrow_mut();
                g[xi][zi] |= (1u32 << i).trunc::<u8>();
            };
            if let Some(lot) = lm.get_lot(x, z, true) {
                let holder = lot.as_property_holder();
                for i in 0..4u32 {
                    if TrafficSimulatorInterface::get_max_trip_capacity(self, holder.as_ref(), i) != 0 {
                        set_bit(i);
                        self.bump_commute_counter(i);
                    }
                }
            } else if let Some(lot) = lm.get_lot(x, z, false) {
                let holder = lot.as_property_holder();
                for i in 0..4u32 {
                    if TrafficSimulatorInterface::get_max_trip_capacity(self, holder.as_ref(), i) != 0 {
                        set_bit(i);
                    }
                }
            }
        }
    }

    /// Updates the mass transit budget (`mass_transit_budget`): sets full expenses for lines 3 (a stored value times a budget factor),
    /// 4 (a stored value times a budget factor), 5 (a stored value times a budget factor) and 6 (a stored value times a budget factor),
    /// each product rounded by 1.5 × 2^23. Line 3 is created and named if missing. Each rounded cost is a 32-bit value
    /// passed on unsigned, so a negative cost (a negative budget factor) becomes a large positive expense.
    pub fn update_mass_transit_budget(&self) {
        let d = self.mass_transit_budget.borrow().clone().expect("+0x8d8 null (the original crashes)");
        let k = *self.budget_factors.borrow();
        let expense = round_magic(self.network_count_1().to_f32_lossy() * k[1]);
        let li = if let Some(li) = d.get_line_item(3) {
            li
        } else {
            let li = d.create_line_item(3, false).expect("CreateLineItem null (the original crashes)");
            li.set_name(BUDGET_NAME_GROUP, 0x6a8b_0cfb);
            li
        };
        li.set_full_expenses(i64::from(expense.cast_unsigned()));
        let li = d.get_line_item(4).expect("GetLineItem(4) null (the original crashes)");
        li.set_full_expenses(i64::from(round_magic(self.network_count_7().to_f32_lossy() * k[7]).cast_unsigned()));
        let li = d.get_line_item(5).expect("GetLineItem(5) null (the original crashes)");
        li.set_full_expenses(i64::from(round_magic(self.network_count_8().to_f32_lossy() * k[8]).cast_unsigned()));
        let li = d.get_line_item(6).expect("GetLineItem(6) null (the original crashes)");
        li.set_full_expenses(i64::from(round_magic(self.network_count_9().to_f32_lossy() * k[9]).cast_unsigned()));
    }

    /// Updates the roads budget (`road_budget`): full expenses for line 2 (two products added, summed as u32 in 64 bits),
    /// line 1 (a stored value times a budget factor), line 3 (two products added) and line 4 (a stored value times a budget factor).
    /// Each rounded cost is a 32-bit value passed on unsigned, so a negative cost becomes a large positive expense.
    pub fn update_roads_budget(&self) {
        let d = self.road_budget.borrow().clone().expect("+0x8d0 null (the original crashes)");
        let k = *self.budget_factors.borrow();
        let part_a = round_magic(self.network_count_0().to_f32_lossy() * k[0]).cast_unsigned();
        let part_b = round_magic(self.network_count_10().to_f32_lossy() * k[10]).cast_unsigned();
        let li = d.get_line_item(2).expect("GetLineItem(2) null (the original crashes)");
        li.set_full_expenses(u64::from(part_a).wrapping_add(u64::from(part_b)).cast_signed());
        let cost_1 = round_magic(self.network_count_3().to_f32_lossy() * k[3]);
        let li = d.get_line_item(1).expect("GetLineItem(1) null (the original crashes)");
        li.set_full_expenses(i64::from(cost_1.cast_unsigned()));
        let part_c = round_magic(self.network_count_2().to_f32_lossy() * k[2]).cast_unsigned();
        let part_d = round_magic(self.network_count_12().to_f32_lossy() * k[12]).cast_unsigned();
        let li = d.get_line_item(3).expect("GetLineItem(3) null (the original crashes)");
        li.set_full_expenses(u64::from(part_c).wrapping_add(u64::from(part_d)).cast_signed());
        let cost_4 = round_magic(self.network_count_6().to_f32_lossy() * k[6]);
        let li = d.get_line_item(4).expect("GetLineItem(4) null (the original crashes)");
        li.set_full_expenses(i64::from(cost_4.cast_unsigned()));
    }

    /// Updates intersection data for the given rectangle. The rectangle grows by the radius r (`intersection_radius`, u8),
    /// clamped to [0, 0x40] x [0, 0x44]; the grid data is read first.
    /// For each type-1 network info with `network_type` != 2: if `connection_count` > 2 the limit is 0.
    /// Otherwise a depth-first search (a stack of cell and edge) starts from the cell, up to limit r + 1.
    /// It follows edges whose bit (edge + 4k) is set in the u16 field of the `cell_path_records` entry (ignoring bit 2 of its flags),
    /// and whose neighbor (kDX/kDZ) lies within [0, 0x38) on both axes.
    /// A cell with no network info whose grid key is in a transit switch with its flag set, or a network info with
    /// `connection_count` > 2, lowers the limit to the current depth. Finally `capacity_inverse` is set from a table
    /// indexed by `network_type` (raw), and if limit < r, is multiplied by a second table indexed by the limit.
    pub fn update_intersection_data(&self, x1: i32, z1: i32, x2: i32, z2: i32) {
        self.bump_world_epoch();
        self.mark_costs(x1, z1, x2, z2, i32::from(self.intersection_radius()) + 1);
        let r = i32::from(self.intersection_radius());
        let mut xa = x1.wrapping_sub(r);
        if xa < 0 {
            xa = 0;
        }
        let mut za = z1.wrapping_sub(r);
        if za < 0 {
            za = 0;
        }
        let mut xb = x2.wrapping_add(r);
        if self.max_cell_x() <= xb {
            xb = self.max_cell_x();
        }
        let mut zb = z2.wrapping_add(r);
        if self.max_cell_z() <= zb {
            zb = self.max_cell_z();
        }
        let grid_rc = self.transit_switch_key_grid.borrow().clone().expect("+0x890 null (the original crashes)");
        let grid = grid_rc.get_grid_data();
        // The neighbor offset tables `kDX`/`kDZ` hold the path finder's values.
        // The search stack: the cell and the edge taken out of it.
        let mut stack: Vec<(i32, i32, i32)> = Vec::new();
        if xa > xb {
            return;
        }
        let mut x = xa;
        loop {
            let mut z = za;
            // The condition tests the start bound rather than the cursor, as the original does; the body exits on `cur >= zb`.
            #[allow(clippy::while_immutable_condition)]
            while za <= zb {
                if let Some(info) = self.get_network_info(1, x, z)
                    && info.borrow().network_type != 2
                {
                    let mut limit = 0i32;
                    if info.borrow().connection_count <= 2 {
                        limit = r + 1;
                        let (mut cx, mut cz, mut dir, mut depth) = (x, z, 0i32, 0i32);
                        loop {
                            let mut blocked = false;
                            if dir == 0 {
                                match self.get_network_info(1, cx, cz) {
                                    None => {
                                        let key = grid[cx.wrap::<usize>()][cz.wrap::<usize>()].get();
                                        if key != 0
                                            && self
                                                .transit_switches
                                                .borrow_mut()
                                                .get_or_insert_with(key, TransitSwitch::default)
                                                .flag_40
                                        {
                                            limit = depth;
                                        }
                                        blocked = true;
                                    }
                                    Some(n2) => {
                                        if n2.borrow().connection_count > 2 {
                                            limit = depth;
                                        }
                                    }
                                }
                            }
                            if !blocked && depth < limit {
                                let idx = self.cell_idx(cx, cz);
                                let rec = self.rec(idx);
                                if rec.flags & 2 == 0 && dir <= 3 {
                                    let mask = u32::from(rec.connection_masks[1]);
                                    let mut found = false;
                                    loop {
                                        let mut bit: u32;
                                        let (mut k, mut sh) = (0, dir);
                                        loop {
                                            bit = (1u32 << (sh & 31)) & mask;
                                            if k > 2 {
                                                break;
                                            }
                                            k += 1;
                                            sh += 4;
                                            if bit != 0 {
                                                break;
                                            }
                                        }
                                        if bit != 0 {
                                            let nx = K_DX[dir.wrap::<usize>()].wrapping_add(cx);
                                            let nz = K_DZ[dir.wrap::<usize>()].wrapping_add(cz);
                                            found = nx >= 0
                                                && nx < self.cell_count_x()
                                                && nz >= 0
                                                && nz < self.cell_count_z();
                                        }
                                        if !found {
                                            dir += 1;
                                        }
                                        if dir > 3 || found {
                                            break;
                                        }
                                    }
                                    if found {
                                        stack.push((cx, cz, dir));
                                        cx = cx.wrapping_add(K_DX[dir.wrap::<usize>()]);
                                        cz = cz.wrapping_add(K_DZ[dir.wrap::<usize>()]);
                                        depth += 1;
                                        dir = 0;
                                        continue;
                                    }
                                }
                            }
                            let Some((px, pz, pdir)) = stack.pop() else { break };
                            cx = px;
                            cz = pz;
                            dir = pdir + 1;
                            depth -= 1;
                        }
                    }
                    let ty = info.borrow().network_type as usize;
                    let v = self.inverse_max_speed_by_network.borrow()[ty];
                    info.borrow_mut().capacity_inverse = v;
                    if limit < r {
                        info.borrow_mut().capacity_inverse =
                            v * self.inverse_intersection_factors.borrow()[limit.wrap::<usize>()];
                    }
                }
                let cur = z;
                z = z.wrapping_add(1);
                if cur >= zb {
                    break;
                }
            }
            let cur = x;
            x = x.wrapping_add(1);
            if cur >= xb {
                break;
            }
        }
    }

    /// Recomputes neighbor connection capacities. The three regional demands (keys 0x2010, 0x2020, 0x2030, flag `0x1_0000`)
    /// are converted to integers by truncation. The extrapolated population of each connected neighbor city is summed per type in u32.
    /// For each city, the first holder in the map of holders (in key order) whose position matches gets max trip capacity i set to
    /// `pop_i` / `sum_i` × `demand_i` (for i < 3), and max trip capacity 3 set to -1. Trip capacity i + 4 is set to 0.
    /// Then trip capacity entry 7 of `common_pool_holder` is set to 0.
    /// For each edge k < 4 and entry i below its scan length ([`Self::neighbor_edge_scan_len`]) with its first value nonzero and a map exit,
    /// the holder for the key in its second field is used (if 0 or absent, `common_pool_holder` is used, and an absent key becomes 0).
    /// For each type t < 4 with a nonzero max trip capacity, it sets bit 1 << t in the commute map cell at
    /// `commute_bits_grid[x+1][z+1]` and increments the counter for t.
    pub fn recalculate_neighbor_connection_capacities(&self) {
        let ds = ctx().demand_sim();
        let demand = |id: u32| -> f32 {
            ds.get_demand(id, 0x1_0000).expect("GetDemand null (the original crashes)").query_demand_value()
        };
        let d0 = demand(0x2010);
        let d1 = demand(0x2020);
        let d2 = demand(0x2030);
        let mut cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        ctx().neighbors_sim().get_connected_cities(&mut cities, false);
        let (mut s0, mut s1, mut s2) = (0u32, 0u32, 0u32);
        for c in &cities {
            s0 = s0.wrapping_add(c.get_extrapolated_population(0x2010).cast_unsigned());
            s1 = s1.wrapping_add(c.get_extrapolated_population(0x2020).cast_unsigned());
            s2 = s2.wrapping_add(c.get_extrapolated_population(0x2030).cast_unsigned());
        }
        let (s0, s1, s2) = (f64::from(s0), f64::from(s1), f64::from(s2));
        if !cities.is_empty() {
            let d0 = f64::from(cvtt_f32_i64(d0).trunc::<u32>());
            let d1 = f64::from(cvtt_f32_i64(d1).trunc::<u32>());
            let d2 = f64::from(cvtt_f32_i64(d2).trunc::<u32>());
            let holders: Vec<Rc<::av_lib::property::PropertyHolder>> =
                self.neighbor_pool_holders.borrow().values().cloned().collect();
            for c in &cities {
                let (mut cx, mut cz) = (0i32, 0i32);
                c.get_position(&mut cx, &mut cz);
                for h in &holders {
                    let hd: Rc<dyn PropertyHolderInterface> = h.clone();
                    let Some(px) = prop_sint32(&*hd, 0x4a23_576b) else {
                        continue;
                    };
                    if prop_sint32(&*hd, 0x4a23_576c) == Some(cz) && px == cx {
                        let cap =
                            |pop: i32, sum: f64, d: f64| ((f64::from(pop) / sum * d).trunc_sat::<i64>()).trunc::<u32>();
                        TrafficSimulatorInterface::set_max_trip_capacity(
                            self,
                            Some(&hd),
                            0,
                            cap(c.get_extrapolated_population(0x2010), s0, d0),
                        );
                        set_trip_capacity(&*hd, 4, 0);
                        TrafficSimulatorInterface::set_max_trip_capacity(
                            self,
                            Some(&hd),
                            1,
                            cap(c.get_extrapolated_population(0x2020), s1, d1),
                        );
                        set_trip_capacity(&*hd, 5, 0);
                        TrafficSimulatorInterface::set_max_trip_capacity(
                            self,
                            Some(&hd),
                            2,
                            cap(c.get_extrapolated_population(0x2030), s2, d2),
                        );
                        set_trip_capacity(&*hd, 6, 0);
                        TrafficSimulatorInterface::set_max_trip_capacity(self, Some(&hd), 3, u32::MAX);
                        set_trip_capacity(&*hd, 7, 0);
                        break;
                    }
                }
            }
        }
        let base = self.common_pool_holder.borrow().clone();
        set_trip_capacity(&**base.as_ref().expect("+0x168 null (the original crashes)"), 7, 0);
        for side in 0..4usize {
            let mut i = 0i32;
            while i < self.neighbor_edge_scan_len(side) {
                let e = self.neighbor_edges[side].borrow()[i.wrap::<usize>()].clone();
                if e.connection_mask_lo != 0 {
                    let (x, z) = match side {
                        0 => (-1, i),
                        1 => (i, -1),
                        2 => (self.max_cell_x_2f0.get() + 1, i),
                        _ => (i, self.max_cell_z_2f4.get() + 1),
                    };
                    if self.has_map_exit(x, z) {
                        let holder = if e.pool_key == 0 {
                            base.clone()
                        } else if let Some(h) = self.neighbor_pool_holders.borrow().get(&e.pool_key) {
                            Some(h.clone() as Rc<dyn PropertyHolderInterface>)
                        } else {
                            self.neighbor_edges[side].borrow_mut()[i.wrap::<usize>()].pool_key = 0;
                            base.clone()
                        };
                        for t in 0..4u32 {
                            if TrafficSimulatorInterface::get_max_trip_capacity(self, holder.as_ref(), t) != 0 {
                                let mut g = self.commute_bits_grid.borrow_mut();
                                let cell = &mut g[(x + 1).wrap::<usize>()][(z + 1).wrap::<usize>()];
                                *cell |= 1u8 << t;
                                drop(g);
                                self.set_trip_count(t as usize, self.trip_count(t as usize).wrapping_add(1));
                            }
                        }
                    }
                }
                i += 1;
            }
        }
    }

    /// Starts a recalculation: records the current simulation date number in `sim_date_number`, zeroes the counters just before it,
    /// the nine ints of the traffic stats and the block after them, cycles one counter through 0..3, then recalculates
    /// neighbor connection capacities. Always returns true; the timer is not read.
    pub fn work_on_start_recalc(&self, _timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let sim = ctx().simulator();
        self.put_sim_date_number(sim.get_sim_date_number());
        self.put_route_cost_sum(0.0);
        self.put_transit_switch_cost_sum(0.0);
        self.put_trip_book([0; 9]);
        self.put_trip_length_sum(0.0);
        self.put_trip_length_count(0);
        self.put_sum_878_f32(0.0);
        self.put_count_87c(0);
        let slot = (0xba8 - 0xb68) / 4;
        self.put_trip_counter(slot, self.trip_counter(slot).wrapping_add(1) & 3);
        self.recalculate_neighbor_connection_capacities();
        true
    }
}

/// The property for trip capacities, read and written by `set_trip_capacity`.
pub const PROP_TRIP_CAPACITY: u32 = 0x8a0b_4100;

/// Sets trip capacity entry `i` of the holder to `v`. The holder's trip capacity property (ID 0x8a0b4100) is looked up. If it is missing, a new property with twelve zeroed u16 entries is created with that ID and added to the holder.
/// Writing: if the property's type is 0x8004 and `v` <= 0xfffe, the u16 at index `i` is written. For type 0x8004 with a larger `v`, the first twelve u16 are copied into a twelve-entry u32 vector and the u32 at index `i` is written. Indices are not checked against the vector length, and an empty array panics with the reason. No return value.
pub fn set_trip_capacity(h: &dyn PropertyHolderInterface, i: u32, v: u32) {
    let prop = if let Some(p) = h.get_property(PROP_TRIP_CAPACITY) {
        p
    } else {
        let p: Rc<dyn PropertyInterface> = ::av_lib::property::Property::new(0).into_rc();
        let zeros = [0u16; 12];
        p.get_property_value_mut().set_uint16_values(&zeros);
        p.set_property_id(PROP_TRIP_CAPACITY);
        h.add_property(Some(&p), false);
        p
    };
    let var = prop.get_property_value_mut();
    if var.get_type() == 0x8004 {
        let mut p16 = var.uint16_values();
        assert!(!p16.is_empty(), "SetTripCapacity: the u16 array is empty (the original crashes)");
        if v <= 0xfffe {
            // The index is not checked against the length.
            p16[i as usize] = v.trunc::<u16>();
            var.set_uint16_values(&p16);
            return;
        }
        // The first twelve u16 are read without looking at the count: a short array reads as 0.
        let mut wide = [0u32; 12];
        for (k, w) in wide.iter_mut().enumerate() {
            *w = u32::from(p16.get(k).copied().unwrap_or_default());
        }
        var.set_uint32_values(&wide);
    }
    let mut p32 = var.uint32_values();
    assert!(!p32.is_empty(), "SetTripCapacity: the u32 array is empty (the original crashes)");
    // The index is not checked against the length.
    p32[i as usize] = v;
    var.set_uint32_values(&p32);
}

/// Returns trip capacity entry `i` of the holder, or 0 if the property (ID 0x8a0b4100) is missing. For property type 0x8004
/// the entry is read as an unsigned u16; for other types it is read as a u32. The index is not checked.
/// Unlike the original game, an empty array inside the property wrapper panics with the reason instead of crashing.
pub fn get_trip_capacity(h: &dyn PropertyHolderInterface, i: u32) -> i32 {
    let Some(prop) = h.get_property(0x8a0b_4100) else { return 0 };
    let v = prop.get_property_value_mut();
    if v.get_type() == 0x8004 {
        let p = v.uint16_values();
        assert!(!p.is_empty(), "GetTripCapacity: the u16 array is empty (the original crashes)");
        // The index is not checked against the length: past the end reads as 0.
        i32::from(p.get(i as usize).copied().unwrap_or_default())
    } else {
        let p = v.uint32_values();
        assert!(!p.is_empty(), "GetTripCapacity: the u32 array is empty (the original crashes)");
        p.get(i as usize).copied().unwrap_or_default().cast_signed()
    }
}

#[cfg(test)]
mod tests_map_exit;
#[cfg(test)]
mod tests_rectangular_city;

// ---------------------------------------------------------------------------------------------
// R-O0-11f
// ---------------------------------------------------------------------------------------------

/// Maps each travel mode index to its transit network type.
pub const K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS: [u32; 9] = [0, 1, 1, 2, 1, 2, 3, 4, 5];
/// Connection type bits (`ConnectionType`) that are valid for each transit network type.
pub const K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE: [u32; 6] =
    [0x200, 0x170c, 0x2, 0x40, 0x80, 0x800];
/// O tipo da mensagem que `WorkOnCreateFinalMap` posta no fim (`movl $0x69247dc7, %esi`).
pub const MSG_TRAFFIC_MAPS_UPDATED: u32 = <msg::ViewDirty as MessageId>::ID;
/// As propriedades vector<uint32> do NeighborConnectionInterface (0xaa9ea81a + i: `GetPropertyValue`
/// de `WorkOnUpdateNeighborConnections` e `ApplyTrafficToDestination`; 0xaa9ea81d + i: a cópia).
pub const PROP_NEIGHBOR_TRIPS: u32 = 0xaa9e_a81a;
pub const PROP_NEIGHBOR_TRIPS_LAST: u32 = 0xaa9e_a81d;

/// sTimerHistoryCreateFinalMap / sTimerHistoryReduceEdgeDensities: guarded local statics (1024
/// on first use), adapted by [`TimedLoop`]'s drop.
static TIMER_HISTORY_CREATE_FINAL_MAP: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();
static TIMER_HISTORY_REDUCE_EDGE_DENSITIES: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, vector<unsigned>&) (the local
/// copy, like `flora_simulator.rs)`: without the property, false and the output stays.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    // A count with no stored values reads as zeros.
    let mut values = var.uint32_values();
    values.resize(n, 0);
    *out = values;
    true
}

/// The `divss` of x86: a generated NaN (0/0, inf/inf) is the default with the sign bit set (0xFFC00000);
/// arm64 gives the positive one (0x7FC00000). The `WorkOnFinalCalculations` fixture (case 2) records it.
fn divss_x86(a: f32, b: f32) -> f32 {
    let r = a / b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// The cell `[x][z]` of a grid via `GetGridData` (slot 27, the raw vector<vector<T>>).
fn grid_get<T: Copy>(rows: &[Vec<std::cell::Cell<T>>], x: i32, z: i32) -> T {
    rows[x.wrap::<usize>()][z.wrap::<usize>()].get()
}

fn grid_set<T: Copy>(rows: &[Vec<std::cell::Cell<T>>], x: i32, z: i32, v: T) {
    rows[x.wrap::<usize>()][z.wrap::<usize>()].set(v);
}

/// Timer histories, each initialised to 1024 entries on first use and adapted by [`TimedLoop`]'s drop.
static TIMER_HISTORY_CREATE_MAPS: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();
static TIMER_HISTORY_FINISH_TRIP_MAP: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();
static TIMER_HISTORY_REROUTE_TRIPS: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();
static TIMER_HISTORY_FULL_TRIPS: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

/// The neighbouring tracts the traffic map also marks for cell (x, z), as (west, north, south, east). Tracts are 4x4
/// cells; a cell on its tract's west or north border marks the tract on that side when one exists (tract index above
/// 0), and a cell on the east or south border when that tract is inside the map: its index is below `last_tract_x`
/// across or `last_tract_z` down.
fn border_tracts(x: i32, z: i32, last_tract_x: i32, last_tract_z: i32) -> (bool, bool, bool, bool) {
    let (tx, tz, sx, sz) = (x >> 2, z >> 2, x & 3, z & 3);
    let west = sx == 0 && tx > 0;
    let north = sz == 0 && tz > 0;
    let south = sz == 3 && tz < last_tract_z;
    let east = sx == 3 && tx < last_tract_x;
    (west, north, south, east)
}

/// Remaining work time in ms: the deadline minus now, converted to ms and truncated, and 1 when that is <= 0. With no deadline it is also 1.
fn remaining_work_ms(timer: ::av_lib::limit_timer::LimitTimer) -> i32 {
    let v = timer.remaining_ms();
    if v <= 0 { 1 } else { v }
}

impl TrafficSimulator {
    /// How many entries of neighbour edge `side` the capacity and pool scans visit: the map's last Z cell for the west
    /// and east edges (0 and 2, one entry per Z cell) and its last X cell for the north and south edges (1 and 3, one
    /// entry per X cell). The scans stop before that last cell, as the original's do; on a square city every edge
    /// gives the same length.
    fn neighbor_edge_scan_len(&self, side: usize) -> i32 {
        if side % 2 == 0 { self.max_cell_z_2f4.get() } else { self.max_cell_x_2f0.get() }
    }

    /// The edge (0, 1, 2 or 3) and the index of the cell off the map, chosen as follows:
    /// x < 0 -> edge 0 at z; x > `max_cell_x_2f0` -> edge 2 at z; otherwise z < 0 -> edge 1 at x, otherwise edge 3 at
    /// x.
    fn neighbor_edge(&self, x: i32, z: i32) -> (usize, i32) {
        if x < 0 {
            (0, z)
        } else if self.max_cell_x_2f0.get() < x {
            (2, z)
        } else if z < 0 {
            (1, x)
        } else {
            (3, x)
        }
    }

    /// Returns the property holder for a neighbour cell under a travel mode. The mask is the valid connection bits for the mode's transit network plus 0x200 (mode -1 allows all bits). If the edge entry has no bit in the mask, returns None. If the edge's u16 key is nonzero, looks up its holder in the per-edge map with an exact match; otherwise the key becomes 0. Falls back to the common holder.
    pub fn get_neighbor_pool_property_holder(
        &self,
        mode: i32,
        x: i32,
        z: i32,
    ) -> Option<Rc<dyn PropertyHolderInterface>> {
        let mask = if mode == -1 {
            0xffff_ffff
        } else {
            K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE
                [K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS[mode.wrap::<usize>()] as usize]
                | 0x200
        };
        let (edge, idx) = self.neighbor_edge(x, z);
        let mut v = self.neighbor_edges[edge].borrow_mut();
        let e = &mut v[idx.wrap::<usize>()];
        if mask & (u32::from(e.connection_mask_lo) | u32::from(e.connection_mask_hi) << 8) == 0 {
            return None;
        }
        if e.pool_key != 0 {
            if let Some(h) = self.neighbor_pool_holders.borrow().get(&e.pool_key) {
                return Some(h.clone() as Rc<dyn PropertyHolderInterface>);
            }
            e.pool_key = 0;
        }
        self.common_pool_holder.borrow().clone()
    }

    /// Returns the neighbour connection at a cell for a travel mode, or None when the cell is inside the map. Otherwise uses the edge's entry (as in [`get_neighbor_pool_property_holder`], without the 0x200 bit). For each connection type 0..=12 whose bit is set in both the entry and the mask, asks the neighbours simulator for a connection of that type at (x, z) and returns the first one found.
    pub fn get_neighbor_connection(&self, mode: i32, x: i32, z: i32) -> Option<Rc<dyn NeighborConnectionInterface>> {
        if self.in_bounds(x, z) {
            return None;
        }
        let valid = K_VALID_NEIGHBOR_CONNECTION_TYPES_FOR_TRANSIT_NETWORK_TYPE
            [K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS[mode.wrap::<usize>()] as usize];
        let (edge, idx) = self.neighbor_edge(x, z);
        let bits = || {
            let v = self.neighbor_edges[edge].borrow();
            let e = &v[idx.wrap::<usize>()];
            u32::from(e.connection_mask_lo) | u32::from(e.connection_mask_hi) << 8
        };
        if valid & bits() == 0 {
            return None;
        }
        for t in 0..=12u32 {
            if bits() & (1u32 << t & valid) != 0 {
                let ns = ctx().neighbors_sim();
                if let Some(c) = ns.find_connection(NeighborsSimulator_ConnectionType(t), x, z) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// Whether a trip still has room at its destination ([`trip_engine::capacity_still_available`]).
    pub fn capacity_still_available(&self, trip: &TripData) -> bool {
        let mut w = LiveTripWorld::new(self);
        w.enter();
        let room = trip_engine::capacity_still_available(&mut w, &TripScalars::of(trip));
        w.leave();
        room
    }

    /// Checks that a compressed route can be confirmed. Reads the route and fails without a first node. For a first node inside the map whose flag byte is not 255, tries up to four times (advancing the flag by 4 each try) for a match: either the entry equals the exit and a bit of the entry's record is set, or a 4-bit nibble of the entry's field equals the exit. Later nodes: an entry equal to the exit fails unless a specific bit is set, with further bit conditions depending on flags; an entry differing from the exit fails when a flag is 1 or the nibble does not match. Shifts wrap modulo 32.
    pub fn confirm_route(&self, route: &mut Vec<u8>) -> bool {
        use ::av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
        let strike = self.strike_state();
        let mut rd = CompressedRouteReader {
            data: &[],
            pos: 0,
            count: 0,
            phase: 0,
            bits: 0,
            done: 0,
            cur: UncompressedData::default(),
        };
        rd.set_data(route.as_slice());
        let mut d = UncompressedData::default();
        if !rd.get_next(&mut d) {
            return false;
        }
        let recs = self.cell_path_records.borrow();
        let recs = recs.as_ref().expect("+0x98 null (the original crashes)");
        let (x, z) = (i32::from(d.x), i32::from(d.z));
        if self.in_bounds(x, z) && d.next_direction != 255 {
            let r = &recs[self.cell_idx(x, z).wrap::<usize>()];
            let mut dir = u32::from(d.next_direction);
            let dir_shift = dir.wrapping_mul(4);
            let (inn, out) = (d.flags as usize, u32::from(d.point_flags));
            let mut tries = u32::MAX;
            loop {
                if inn.trunc::<u32>() == out {
                    if u32::from(r.connection_masks[inn]).wrapping_shr(dir).trunc::<u8>() & 1 != 0 {
                        break;
                    }
                } else if u32::from(r.edge_transitions[inn]).wrapping_shr(dir_shift) & 0xf == out {
                    break;
                }
                dir = dir.wrapping_add(4);
                tries = tries.wrapping_add(1);
                if tries >= 3 {
                    if tries == 3 {
                        return false;
                    }
                    break;
                }
            }
        }
        while rd.get_next(&mut d) {
            let (x, z) = (i32::from(d.x), i32::from(d.z));
            if !(self.in_bounds(x, z) && d.next_direction != 255) {
                continue;
            }
            let r = &recs[self.cell_idx(x, z).wrap::<usize>()];
            if d.flags == d.point_flags {
                let sh = u32::from(d.next_direction).wrapping_add(u32::from(d.prev_direction).wrapping_mul(4));
                if u32::from(r.connection_masks[d.flags as usize]).wrapping_shr(sh).trunc::<u8>() & 1 == 0
                    && r.flags & 2 == 0
                    && (strike == 1 || r.flags & 4 == 0)
                {
                    return false;
                }
            } else if strike == 1
                || u32::from(r.edge_transitions[d.flags as usize])
                    .wrapping_shr(u32::from(d.next_direction).wrapping_mul(4))
                    & 0xf
                    != u32::from(d.point_flags)
            {
                return false;
            }
        }
        true
    }

    /// Adds `n` arrived travellers of purpose `ty` to the destination at (x, z)
    /// ([`trip_engine::apply_traffic_to_destination`]).
    pub fn apply_traffic_to_destination(&self, n: u32, x: i16, z: i16, mode: u8, ty: u8) {
        let mut w = LiveTripWorld::new(self);
        w.enter();
        trip_engine::apply_traffic_to_destination(&mut w, n, x, z, mode, ty);
        w.leave();
    }

    /// Updates subnetwork info with the timer. When finished, copies the pending vector into the current one, assigning over existing entries and copying new ones.
    pub fn work_on_update_subnetwork_info(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let done = {
            let mut it = self.scanning_iterator.borrow_mut();
            self.update_subnetwork_info(timer, it.as_mut().expect("+0xa38 null (the original crashes)"))
        };
        if !done {
            return false;
        }
        self.subnetwork_infos_final.borrow_mut().clone_from(&self.subnetwork_infos.borrow());
        true
    }

    /// Refreshes the derived averages from the totals: two float averages, a congestion value, and a byte scaled by 255 from the ratio (0 when the count is zero). Always returns true.
    pub fn work_on_final_calculations(&self, _timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let sim = ctx().simulator();
        let _ = sim.get_sim_date_number();
        self.put_daily_income_passengers(self.route_cost_sum().to_f32_lossy());
        self.put_daily_income_transit_switch(self.transit_switch_cost_sum().to_f32_lossy());
        let mut st = self.traffic_stats.borrow_mut();
        st.value_23c = divss_x86(self.trip_length_sum(), self.trip_length_count().to_f32_lossy());
        st.freight_trip_length = if self.count_87c() == 0 {
            0
        } else {
            cvtt_f32_i32(self.sum_878_f32() / self.count_87c().to_f32_lossy() / self.trip_scale() * 255.0f32)
                .trunc::<u8>()
        };
        true
    }

    /// For each edge density entry, copies its 16 u16 lanes into the first array and stores their sum, saturated at 0xffff, in the second. Each entry is independent, so order does not matter. Always returns true.
    pub fn work_on_dump_edge_densities(&self, _timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        for (_, d) in self.edge_densities.borrow_mut().iter_mut() {
            let mut sum = 0u32;
            for r in 0..4 {
                for k in 0..4 {
                    sum = sum.wrapping_add(u32::from(d.grid_22[r][k]));
                }
                d.grid[r] = d.grid_22[r];
            }
            d.total = if sum >= 0xffff { 0xffff } else { sum.trunc::<u16>() };
        }
        true
    }

    /// Zeroes the 32 bytes of each density key `base | type << 16 | b << 24` (type 0..=8, b 0..=1) that exists in
    /// `edge_densities`.
    fn clear_edge_densities(&self, base: u32) {
        let mut m = self.edge_densities.borrow_mut();
        for t in 0..=8u32 {
            for b in [0u32, 1 << 24] {
                if let Some(d) = m.get_mut(&(t << 16 | base | b)) {
                    d.grid_22 = [[0; 4]; 4];
                }
            }
        }
    }

    /// Walks all cells. Cells without network info and with a zero grid value are skipped without using the timer budget; others have their densities zeroed for the key `(x << 8) | z`, counting toward the timer (time out: false). Finally zeroes the densities at the second ends of the ferry terminals, in order, and returns true.
    pub fn work_on_reduce_edge_densities(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_REDUCE_EDGE_DENSITIES);
        let grid = self.transit_switch_key_grid.borrow().clone().expect("+0x890 null (the original crashes)");
        let rows = grid.get_grid_data();
        loop {
            let Some((x, z)) = scanning_step(self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38")) else {
                let keys: Vec<u32> =
                    self.ferry_terminals.borrow().iter().map(|t| self.end_key(&t.end_cells, 2)).collect();
                for k in keys {
                    self.clear_edge_densities(k);
                }
                return true;
            };
            if self.network_info_grid.borrow()[x.wrap::<usize>()][z.wrap::<usize>()].is_none()
                && grid_get(&rows, x, z) == 0
            {
                continue;
            }
            self.clear_edge_densities(self.density_key(x, z, 0, false));
            if timed.due() && timer.is_time_up() {
                return false;
            }
        }
    }

    /// Walks all cells, checking the timer before each (time out: false). Zero traffic sets the byte and congestion to 0. Otherwise the byte is min(round(traffic * 0.1), 255) and congestion is 1; if the inverse speed curve value exceeds 1.0, congestion is min(round((c - 1.0) * factor), 255), with 0 becoming 1. At the end, sends message 0x69247dc7 with this simulator and returns true.
    pub fn work_on_create_final_map(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_CREATE_FINAL_MAP);
        let g48_rc = self.air_polluting_traffic_map.borrow().clone().expect("+0x48 null (the original crashes)");
        let g48 = g48_rc.get_grid_data();
        let g78_rc = self.congestion_map.borrow().clone().expect("+0x78 null (the original crashes)");
        let g78 = g78_rc.get_grid_data();
        let g50_rc = self.grid_float_50.borrow().clone().expect("+0x50 null (the original crashes)");
        let g50 = g50_rc.get_grid_data();
        let g2b8_rc = self.congestion_grid.borrow().clone().expect("+0x2b8 null (the original crashes)");
        let g2b8 = g2b8_rc.get_grid_data();
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let Some((x, z)) = scanning_step(self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38")) else {
                let m = framework::message2::StandardMessage::with_type(MSG_TRAFFIC_MAPS_UPDATED);
                let me: Rc<dyn Object> =
                    framework::concrete_slot::published::<dyn av_iface::TrafficSimulatorInterface>(self.me_rc());
                m.set_unknown(Some(me));
                self.post_to_ms2(m);
                return true;
            };
            let t = grid_get(&g50, x, z);
            let cong;
            if t == 0.0 {
                grid_set(&g48, x, z, 0u8);
                cong = 0u8;
            } else {
                let v = round_magic(t * 0.1f32).cast_unsigned();
                grid_set(&g48, x, z, if v >= 255 { 255 } else { v.trunc::<u8>() });
                let c = CONGESTION_TO_INVERSE_SPEED_CURVE.with(|cv| curve_output(&cv.borrow(), grid_get(&g2b8, x, z)));
                if c > 1.0f32 {
                    let r = round_magic((c + -1.0f32) * self.congestion_map_scale()).cast_unsigned();
                    let r = if r >= 255 { 255 } else { r.trunc::<u8>() };
                    cong = if r == 0 { 1 } else { r };
                } else {
                    cong = 1;
                }
            }
            grid_set(&g78, x, z, cong);
        }
    }

    /// For each connection, on its holder: for offsets -1..=1, the per-mode vector property 0xaa9ea81b + i, if present, is moved to 0xaa9ea81e + i and replaced with nine zeros. Then capacities 4..=7 move to 8..=11 and are zeroed. Always returns true.
    pub fn work_on_update_neighbor_connections(&self, _timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut cur = vec![0u32; 9];
        let zeros = vec![0u32; 9];
        let mut list = Vec::new();
        let ns = ctx().neighbors_sim();
        ns.get_all_connections(&mut list);
        for conn in &list {
            let h = conn.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)");
            for i in 0..3u32 {
                let id = PROP_NEIGHBOR_TRIPS.wrapping_add(i);
                if prop_u32s(&*h, id, &mut cur) {
                    ::av_lib::property::PropertyHelp::set_property_value_uint32_array(
                        &*h,
                        PROP_NEIGHBOR_TRIPS_LAST.wrapping_add(i),
                        &cur,
                    );
                }
                ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&*h, id, &zeros);
            }
            for i in 0..4u32 {
                let cap = get_trip_capacity(&*h, 4 + i);
                set_trip_capacity(&*h, 8 + i, cap.cast_unsigned());
                set_trip_capacity(&*h, 4 + i, 0);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests_final_calculations;

pub mod apply;
pub mod gather;
pub mod live_world;
pub mod prior_groups;
pub(crate) mod projection;
pub(crate) mod route_seam;
pub mod snapshot;
pub mod trip_engine;
pub mod worker;

use crate::path_finder::PathWorld as _;
use live_world::{LiveTripClock, LiveTripWorld};
use trip_engine::{TripScalars, TripWorld as _};

#[cfg(test)]
mod tests_prior_groups;
#[cfg(test)]
mod tests_prior_tunnel;
#[cfg(test)]
mod tests_route_seam;
#[cfg(test)]
mod tests_trip_worker;

use apply::{ApplyCursor, ApplyMode};
use gather::{GatherACursor, GatherBCursor, GatherBSlice, PendingBatch};
use snapshot::TripPhase;
use worker::{SendError, TrafficWorker, WorkerMsg, WorkerReply};

/// The longest one gather slice of a background trip pass runs on the main thread, in microseconds.
const TRIP_GATHER_SLICE_US: u64 = 500;

/// Where the background pass of state 17 or 18 stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TripPassStage {
    /// No pass runs; the next work call starts one.
    #[default]
    Idle,
    /// Copying the network for the worker (Gather A).
    GatheringA,
    /// Streaming the traffic sources to the worker (Gather B) while applying its chunks.
    StreamingB,
    /// Every source was sent; applying chunks until the worker reports the pass done.
    Draining,
}

/// The main thread's side of the background trip worker: the worker, the pass it runs, and what is
/// still to be sent to it or applied from it.
#[derive(Default)]
pub struct TripWorkerState {
    /// The worker thread, started by the first background pass and kept across passes.
    pub worker: Option<TrafficWorker>,
    /// Set when the worker failed (a panic, a thread that could not start): the session routes trips
    /// on the main thread from then on.
    pub failed: bool,
    pub stage: TripPassStage,
    /// The phase of the running pass.
    pub phase: Option<TripPhase>,
    pub gather_a: GatherACursor,
    pub gather_b: GatherBCursor,
    /// The live sources and destinations behind the batch's indices.
    pub pending: PendingBatch,
    /// The chunk being applied, and where its apply stands.
    pub cursor: ApplyCursor,
    /// Messages the worker's full channel has not taken yet, in order.
    pub outbox: VecDeque<WorkerMsg>,
    /// Whether the worker reported the pass done.
    pub phase_done: bool,
    /// The bound route provider's link; kept across passes and worker restarts, so the provider is opened once.
    pub(crate) route: Option<route_seam::SeamHandle>,
    /// The route seam ended the pass (a provider fault, a paused source, a stale authoritative chunk): the pass is
    /// abandoned and its worker joined, so nothing it still sends can reach the next pass.
    seam_abort: bool,
    /// The pass a bound route provider runs on this thread when no worker runs it ([`route_seam::inline`]).
    pub(crate) inline: Option<route_seam::inline::InlinePass>,
    /// Inline passes started (diagnostics and tests).
    pub(crate) inline_passes: u64,
}

impl TripWorkerState {
    /// Forgets the pass; the worker stays.
    fn reset_pass(&mut self) {
        self.stage = TripPassStage::Idle;
        self.phase = None;
        self.gather_a = GatherACursor::default();
        self.gather_b = GatherBCursor::default();
        self.pending = PendingBatch::default();
        self.cursor = ApplyCursor::default();
        self.outbox.clear();
        self.phase_done = false;
        self.seam_abort = false;
        self.inline = None;
    }

    /// Whether a pass has taken sources from the source iterator.
    fn took_sources(&self) -> bool {
        matches!(self.stage, TripPassStage::StreamingB | TripPassStage::Draining)
    }
}

/// Whether a `AVENUE_TRAFFIC_WORKER` value allows the trip worker: anything but `0`, unset included.
#[must_use]
pub fn traffic_worker_switch(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// The process's `AVENUE_TRAFFIC_WORKER` switch, read once.
fn traffic_worker_env() -> bool {
    static SWITCH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SWITCH.get_or_init(|| traffic_worker_switch(std::env::var("AVENUE_TRAFFIC_WORKER").ok().as_deref()))
}

impl TrafficSimulator {
    /// Whether states 17 and 18 run on the background worker. Never in a deterministic run, never once
    /// the worker failed this session, and never while a mod listens to `TripGoalCost` (a search asks
    /// it and waits for the answer). Otherwise a test's choice ([`Self::force_trip_worker`]), or live
    /// enhancements on (not `--vanilla`) with `AVENUE_TRAFFIC_WORKER` not `0`.
    pub fn trip_worker_enabled(&self) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        if self.trip_worker.try_borrow().is_ok_and(|st| st.failed) {
            return false;
        }
        if crate::tract_developer::mods_want(avenue_mod_api::Hook::TripGoalCost) {
            return false;
        }
        self.trip_worker_forced().unwrap_or_else(|| framework::vanilla::enhancements() && traffic_worker_env())
    }

    /// Makes this simulator run states 17 and 18 on the worker (`Some(true)`), in-thread
    /// (`Some(false)`), or as the run's switches say (`None`). Deterministic runs stay in-thread.
    pub fn force_trip_worker(&self, on: Option<bool>) {
        self.put_trip_worker_forced(on);
    }

    /// Binds (`Some`) or unbinds (`None`) the route provider link of `traffic.routes@1`. Binding attaches the
    /// projection journal, so the changes between passes reach the provider; unbinding detaches it, and the trip
    /// pass takes its vanilla path again. A running pass is abandoned first: its batch was gathered under the
    /// previous binding.
    pub(crate) fn bind_route_seam(&self, link: Option<route_seam::SeamHandle>) {
        let mut st = std::mem::take(&mut *self.trip_worker.borrow_mut());
        if st.worker.is_some() || st.stage != TripPassStage::Idle {
            self.abandon_trip_pass(&mut st);
            if let Some(worker) = st.worker.take() {
                worker.join();
            }
        }
        {
            let mut journal = self.projection_journal.borrow_mut();
            if link.is_some() {
                journal.attach();
            } else {
                journal.detach();
            }
        }
        st.route = link;
        *self.trip_worker.borrow_mut() = st;
    }

    /// Binds the route port the app offered at city open ([`av_mods::provider::offer_route_port`]) as the
    /// authoritative link of `traffic.routes@1`, if one waits. Game thread; with no provider claimed there is never an
    /// offer, so a vanilla pass only finds the slot empty.
    fn take_offered_route_port(&self) {
        if let Some(port) = av_mods::provider::take_route_port() {
            let system = port.system();
            let link = route_seam::SeamLink::new(route_seam::SeamMode::Authoritative, Box::new(port), system);
            self.bind_route_seam(Some(link.into_handle()));
        }
    }

    /// The bound route provider link, if any.
    pub(crate) fn route_seam(&self) -> Option<route_seam::SeamHandle> {
        self.trip_worker.try_borrow().ok().and_then(|st| st.route.clone())
    }

    /// Records a live change to what a trip search reads (the network, lots, neighbor connections,
    /// tunables, ferries): chunks of a batch gathered before it are reconciled instead of applied
    /// exactly.
    pub fn bump_world_epoch(&self) {
        self.put_world_epoch(self.world_epoch().wrapping_add(1));
    }

    /// The previous-connection policy every search, rebuild and gathered batch reads.
    #[must_use]
    pub fn prior_policy(&self) -> prior_groups::PriorPolicy {
        self.prior_policy.get()
    }

    /// The revision of [`Self::prior_policy`].
    #[must_use]
    pub fn prior_policy_rev(&self) -> u64 {
        self.prior_policy_rev.get()
    }

    /// Takes a new previous-connection policy when the rules or the decision handler moved: two atomic loads when
    /// nothing moved. When the resolved policy differs from the one in force (never with no mod), or a tunnel
    /// decision may have changed under a policy that rebuilds, the policy is stored with a new revision, the
    /// worker's pass is cancelled (a batch gathered under the old one is never applied exact), and every
    /// connection is rebuilt under it, which also moves the world epoch. True when that happened. A refused table
    /// is reported once per change and gives the original policy.
    pub fn refresh_prior_policy(&self) -> bool {
        let inputs = crate::extension::policy_inputs();
        let seen = self.prior_inputs_seen.replace(inputs);
        if inputs == seen || self.rail_prior_bits.borrow().is_none() {
            return false;
        }
        let policy = crate::extension::with_rules(prior_groups::PriorPolicy::try_resolve).unwrap_or_else(|why| {
            eprintln!("[traffic] the previous-connection group table is refused ({why}); the original policy applies");
            prior_groups::PriorPolicy::ORIGINAL
        });
        let current = self.prior_policy.get();
        let decision_moved = inputs.1 != seen.1 && current.any_rebuild();
        if policy == current && !decision_moved {
            return false;
        }
        self.prior_policy.set(policy);
        self.prior_policy_rev.set(self.prior_policy_rev.get().wrapping_add(1));
        self.bump_world_epoch();
        self.mark_policy();
        let running =
            self.trip_worker.try_borrow().is_ok_and(|st| st.worker.is_some() || st.stage != TripPassStage::Idle);
        if running {
            // Taken out as the pass is, so an apply calling back into the simulator never finds it borrowed.
            let mut st = std::mem::take(&mut *self.trip_worker.borrow_mut());
            self.abandon_trip_pass(&mut st);
            if let Some(worker) = st.worker.take() {
                worker.join();
            }
            *self.trip_worker.borrow_mut() = st;
        }
        self.do_connections_changed(0, 0, self.max_cell_x(), self.max_cell_z());
        true
    }

    /// Finishes the chunk of the trip worker being applied, without waiting for the worker (a save:
    /// every source then holds all or none of its results). The pass goes on.
    pub fn flush_trip_worker_apply(&self) {
        let Ok(mut st) = self.trip_worker.try_borrow_mut() else { return };
        self.flush_trip_chunk(&mut st);
    }

    /// Cancels the worker's pass, joins its thread and forgets the pass and its results (a load, the
    /// city closing, the simulator going). Joining waits at most for the search the worker is inside.
    pub fn stop_trip_worker(&self) {
        let Ok(mut st) = self.trip_worker.try_borrow_mut() else { return };
        if let Some(worker) = st.worker.take() {
            worker.join();
        }
        if let Some(link) = &st.route {
            route_seam::lock(link).invalidate();
        }
        st.reset_pass();
    }

    /// Runs one work call of state 17 or 18 on the background worker. `Some(done)` answers the call;
    /// `None` hands it to the in-thread pass (the worker is off or just failed, or the in-thread pass
    /// is inside a source).
    fn work_on_trips_in_background(&self, timer: &::av_lib::limit_timer::LimitTimer, phase: TripPhase) -> Option<bool> {
        self.take_offered_route_port();
        if !self.trip_worker_enabled() {
            let running = self
                .trip_worker
                .try_borrow()
                .is_ok_and(|st| st.worker.is_some() || (st.stage != TripPassStage::Idle && st.inline.is_none()));
            if running {
                // Switched off mid-session (a mod began to listen to TripGoalCost): what was applied
                // stays, and the in-thread pass goes on from the next source.
                let mut st = std::mem::take(&mut *self.trip_worker.borrow_mut());
                self.abandon_trip_pass(&mut st);
                if let Some(worker) = st.worker.take() {
                    worker.join();
                }
                *self.trip_worker.borrow_mut() = st;
            }
            if self.route_seam().is_none() {
                return None;
            }
            // A bound route provider's trips never reach the in-thread search: they run inline.
            let mut st = std::mem::take(&mut *self.trip_worker.borrow_mut());
            let done = self.drive_inline_pass(&mut st, timer, phase);
            *self.trip_worker.borrow_mut() = st;
            return Some(done);
        }
        // The state is taken out while the pass runs, so a call back into the simulator from an apply
        // (a mod's commute hook) never finds it borrowed.
        let mut st = std::mem::take(&mut *self.trip_worker.borrow_mut());
        if st.inline.is_some() {
            // The worker is back on under an inline pass: that pass ends at its last committed source first.
            self.abandon_trip_pass(&mut st);
        }
        let mut result = self.drive_trip_pass(&mut st, timer, phase);
        if result.is_none() && st.route.is_some() {
            // The worker just failed, or an in-thread source was open when the provider was bound: a bound provider's
            // trips still never reach the in-thread search.
            result = Some(self.drive_inline_pass(&mut st, timer, phase));
        }
        *self.trip_worker.borrow_mut() = st;
        result
    }

    /// Runs one work call of state 17 or 18 for a bound route provider when no worker runs it (a deterministic run, a
    /// failed or switched-off worker): the worker's engine, inline ([`route_seam::inline`]). Gather A is sliced by the
    /// timer like the worker's; then each work call takes one source at a time, searches it to its end and commits its
    /// chunk whole, in source order, until the timer is up (at least one source per call). True when the pass is done.
    ///
    /// A network change between two calls makes the pass's world stale: the pass ends at its last committed source and
    /// the next one publishes the change. A source the provider faulted in, or one whose required route work is paused,
    /// is dropped whole and ends the pass, as on the worker.
    fn drive_inline_pass(
        &self,
        st: &mut TripWorkerState,
        timer: &::av_lib::limit_timer::LimitTimer,
        phase: TripPhase,
    ) -> bool {
        if st.inline.is_some() && st.phase != Some(phase) {
            self.abandon_trip_pass(st);
        }
        if st.inline.is_some() && st.pending.epoch != self.world_epoch() {
            if let Some(link) = &st.route {
                route_seam::lock(link).stats_mut().stale += 1;
            }
            self.abandon_trip_pass(st);
            return false;
        }
        if st.inline.is_none() {
            if self.need_next_source() == 0 {
                // An in-thread pass begun before the provider was bound is inside a source: it ends there, and the
                // trips of that source it had not routed wait for the next cycle.
                self.put_need_next_source(1);
                self.put_path_search_state(0);
            }
            st.reset_pass();
            st.inline = Some(route_seam::inline::InlinePass::default());
            st.inline_passes += 1;
            st.stage = TripPassStage::GatheringA;
            st.phase = Some(phase);
            st.gather_a.phase = Some(phase);
            st.pending.epoch = self.world_epoch();
            st.pending.prior_rev = self.prior_policy_rev.get();
        }
        if st.stage == TripPassStage::GatheringA {
            let Some(mut batch) =
                gather::gather_a_slice(self, &mut st.gather_a, &mut st.pending, &mut || timer.is_time_up())
            else {
                return false;
            };
            if let Some(link) = &st.route {
                let marks = std::mem::take(&mut st.pending.marks);
                let city = self.projection_city();
                batch.mirror.route = Some(route_seam::RoutePass::new(link.clone(), city, marks));
            }
            let world = Box::new(snapshot::SnapshotWorld::new(batch));
            st.inline = Some(route_seam::inline::InlinePass { world: Some(world) });
            st.stage = TripPassStage::StreamingB;
        }
        loop {
            let (sources, last) = match gather::gather_b_slice(self, &mut st.gather_b, &mut st.pending, &mut || true) {
                GatherBSlice::Sources(sources) => (sources, false),
                GatherBSlice::Last(sources) => (sources, true),
            };
            for source in sources {
                let world =
                    st.inline.as_mut().and_then(|p| p.world.as_deref_mut()).expect("the inline pass has a world");
                let Some(chunk) = route_seam::inline::search_source(world, source) else { continue };
                if chunk.seam != snapshot::ChunkSeam::Clean {
                    // Nothing of the source is applied; later sources would build on its writes in the world.
                    self.abandon_trip_pass(st);
                    return false;
                }
                st.cursor = ApplyCursor { chunk: Some(Box::new(chunk)), ..ApplyCursor::default() };
                self.apply_trip_chunk(st, &mut || false);
                if st.seam_abort {
                    self.abandon_trip_pass(st);
                    return false;
                }
            }
            if last {
                self.put_need_next_source(1);
                if phase == TripPhase::Full {
                    LiveTripWorld::new(self).finish_full_trips();
                }
                st.reset_pass();
                return true;
            }
            if timer.is_time_up() {
                return false;
            }
        }
    }

    /// Starts a pass when none runs, then runs rounds (send, apply, gather) while they make progress
    /// and the work call has time left. Each gather slice stays under [`TRIP_GATHER_SLICE_US`] and each
    /// apply under [`apply::APPLY_DEADLINE_MS`]; the main thread never waits for the worker.
    fn drive_trip_pass(
        &self,
        st: &mut TripWorkerState,
        timer: &::av_lib::limit_timer::LimitTimer,
        phase: TripPhase,
    ) -> Option<bool> {
        if st.stage != TripPassStage::Idle && st.phase != Some(phase) {
            // The cycle reached the other phase under a running pass: the pass ends, and the worker with
            // it, so none of its replies can reach the next pass.
            self.abandon_trip_pass(st);
            if let Some(worker) = st.worker.take() {
                worker.join();
            }
        }
        if st.stage == TripPassStage::Idle {
            if self.need_next_source() == 0 {
                // The in-thread pass is inside a source: it finishes the phase.
                return None;
            }
            if st.worker.is_none() {
                match TrafficWorker::spawn() {
                    Ok(worker) => st.worker = Some(worker),
                    Err(e) => return self.trip_worker_failed(st, &format!("the thread could not start: {e}")),
                }
            }
            st.reset_pass();
            st.stage = TripPassStage::GatheringA;
            st.phase = Some(phase);
            st.gather_a.phase = Some(phase);
            st.pending.epoch = self.world_epoch();
            st.pending.prior_rev = self.prior_policy_rev.get();
        }
        loop {
            match self.trip_pass_round(st, timer) {
                Err(reason) => return self.trip_worker_failed(st, &reason),
                Ok(None) => {
                    // The pass ends as the in-thread one does: the source iterator is spent and the next
                    // pass starts by asking it for a source.
                    self.put_need_next_source(1);
                    if phase == TripPhase::Full {
                        LiveTripWorld::new(self).finish_full_trips();
                    }
                    st.reset_pass();
                    return Some(true);
                }
                Ok(Some(_)) if st.seam_abort => {
                    // The seam ended the pass: what was applied stays, the rest of its sources keep their trips,
                    // and the worker goes with the pass so none of its replies reaches the next one.
                    self.abandon_trip_pass(st);
                    if let Some(worker) = st.worker.take() {
                        worker.join();
                    }
                    return Some(false);
                }
                Ok(Some(progress)) => {
                    if !progress || timer.is_time_up() {
                        return Some(false);
                    }
                }
            }
        }
    }

    /// One round of the pass: sends what waits, applies what came back, gathers the next part of the
    /// batch and sends it. `Ok(None)` when the pass is done, `Ok(Some(progress))` otherwise, `Err` with
    /// the reason when the worker failed.
    fn trip_pass_round(
        &self,
        st: &mut TripWorkerState,
        timer: &::av_lib::limit_timer::LimitTimer,
    ) -> Result<Option<bool>, String> {
        let mut progress = send_trip_outbox(st)?;
        progress |= self.apply_trip_replies(st, timer)?;
        if st.phase_done && st.cursor.chunk.is_none() {
            return Ok(None);
        }
        // A gather slice always copies at least one chunk, so even a call that starts out of time
        // moves the pass on.
        if st.outbox.is_empty() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_micros(TRIP_GATHER_SLICE_US);
            let mut out_of_time = || std::time::Instant::now() >= deadline || timer.is_time_up();
            match st.stage {
                TripPassStage::GatheringA => {
                    if let Some(mut batch) =
                        gather::gather_a_slice(self, &mut st.gather_a, &mut st.pending, &mut out_of_time)
                    {
                        if let Some(link) = &st.route {
                            let marks = std::mem::take(&mut st.pending.marks);
                            let city = self.projection_city();
                            batch.mirror.route = Some(route_seam::RoutePass::new(link.clone(), city, marks));
                        }
                        st.outbox.push_back(WorkerMsg::Start(Box::new(batch)));
                        st.stage = TripPassStage::StreamingB;
                    }
                    progress = true;
                }
                TripPassStage::StreamingB => {
                    match gather::gather_b_slice(self, &mut st.gather_b, &mut st.pending, &mut out_of_time) {
                        GatherBSlice::Sources(sources) => st.outbox.push_back(WorkerMsg::Feed(sources)),
                        GatherBSlice::Last(sources) => {
                            if !sources.is_empty() {
                                st.outbox.push_back(WorkerMsg::Feed(sources));
                            }
                            st.outbox.push_back(WorkerMsg::FeedDone);
                            st.stage = TripPassStage::Draining;
                        }
                    }
                    progress = true;
                }
                TripPassStage::Idle | TripPassStage::Draining => {}
            }
            progress |= send_trip_outbox(st)?;
        }
        Ok(Some(progress))
    }

    /// Applies the worker's replies until the apply deadline: the chunk being applied first, then the
    /// replies waiting in the channel, in order. Every call takes at least one reply and applies at
    /// least one slice of [`apply::OPS_PER_CLOCK_CHECK`] writes, so a call that starts out of time still
    /// moves the pass on. True when anything was applied or received.
    fn apply_trip_replies(
        &self,
        st: &mut TripWorkerState,
        timer: &::av_lib::limit_timer::LimitTimer,
    ) -> Result<bool, String> {
        let budget = std::time::Duration::from_secs_f32(apply::APPLY_DEADLINE_MS / 1000.0);
        let deadline = std::time::Instant::now() + budget;
        let out_of_time = || std::time::Instant::now() >= deadline || timer.is_time_up();
        let mut progress = false;
        let mut received = false;
        loop {
            if st.cursor.chunk.is_some() {
                progress = true;
                if !self.apply_trip_chunk(st, &mut || out_of_time()) {
                    return Ok(true);
                }
            }
            if st.phase_done || (received && out_of_time()) {
                return Ok(progress);
            }
            received = true;
            let Some(worker) = st.worker.as_ref() else { return Err("the worker is gone".to_string()) };
            // Read before the channel: a thread that ended before an empty read sent all it ever will.
            let alive = worker.is_alive();
            match worker.try_recv() {
                Some(WorkerReply::Chunk(chunk)) => {
                    if chunk.epoch != st.pending.epoch {
                        return Err(format!(
                            "a chunk of epoch {} came for the pass of epoch {}",
                            chunk.epoch, st.pending.epoch
                        ));
                    }
                    if chunk.seam != snapshot::ChunkSeam::Clean {
                        // A source the provider faulted in, or one whose required route work is paused: nothing
                        // of it is applied, and the pass ends here (later chunks build on its writes).
                        st.seam_abort = true;
                        return Ok(true);
                    }
                    st.cursor = ApplyCursor { chunk: Some(chunk), ..ApplyCursor::default() };
                    progress = true;
                }
                Some(WorkerReply::PhaseDone { epoch, phase }) => {
                    if epoch != st.pending.epoch || st.phase != Some(phase) {
                        return Err(format!(
                            "the worker finished a pass this thread did not start ({phase:?}, epoch {epoch})"
                        ));
                    }
                    st.phase_done = true;
                    progress = true;
                }
                Some(WorkerReply::Failed { reason, .. }) => return Err(reason),
                None if !alive => return Err("the worker thread ended".to_string()),
                None => return Ok(progress),
            }
        }
    }

    /// Applies the cursor's chunk until `out_of_time`; true when the chunk is done. A chunk is applied
    /// exactly while the network is as it was when the batch was gathered, and reconciled from the
    /// first change on.
    ///
    /// A chunk of an authoritative provider pass (one source) is committed whole in one call, so no edit, save or
    /// unload ever lands between its writes; when the network moved before its commit it is dropped instead, never
    /// reconciled.
    fn apply_trip_chunk(&self, st: &mut TripWorkerState, out_of_time: &mut dyn FnMut() -> bool) -> bool {
        if let Some(link) = &st.route {
            let mut link = route_seam::lock(link);
            if link.mode() == route_seam::SeamMode::Authoritative {
                if st.pending.epoch != self.world_epoch() {
                    // Provider answers are never salvaged: the network moved under them, so the chunk is dropped
                    // and the pass ends; the next pass publishes the change and searches the sources again.
                    link.stats_mut().stale += 1;
                    st.cursor = ApplyCursor::default();
                    st.seam_abort = true;
                    return true;
                }
                drop(link);
                return apply::apply_exact(self, &mut st.pending, &mut st.cursor, &mut || false);
            }
        }
        if st.pending.epoch != self.world_epoch() {
            st.cursor.mode = ApplyMode::Reconciled;
        }
        match st.cursor.mode {
            ApplyMode::Exact => apply::apply_exact(self, &mut st.pending, &mut st.cursor, out_of_time),
            ApplyMode::Reconciled => apply::apply_reconciled(self, &mut st.pending, &mut st.cursor, out_of_time),
        }
    }

    /// Finishes the cursor's chunk without a deadline.
    fn flush_trip_chunk(&self, st: &mut TripWorkerState) {
        if st.cursor.chunk.is_some() {
            self.apply_trip_chunk(st, &mut || false);
        }
    }

    /// Ends the running pass early. The chunk being applied is finished (every source it touched is
    /// whole); sources sent but not applied keep their trips for the next cycle. When the pass had
    /// taken sources from the iterator, the in-thread pass goes on from the next one.
    fn abandon_trip_pass(&self, st: &mut TripWorkerState) {
        self.flush_trip_chunk(st);
        if let Some(link) = &st.route {
            // The marks this pass carried may not have reached the provider: the next pass rescans.
            route_seam::lock(link).invalidate();
        }
        if st.took_sources() {
            self.put_need_next_source(1);
            self.put_path_search_state(0);
        }
        st.reset_pass();
    }

    /// The worker failed: applies the chunks it had already sent (their sources were searched in full),
    /// warns, ends the pass and routes trips on the main thread for the rest of the session. `None`:
    /// the in-thread pass takes this very call.
    fn trip_worker_failed(&self, st: &mut TripWorkerState, reason: &str) -> Option<bool> {
        let mut reason = reason.to_string();
        self.flush_trip_chunk(st);
        if let Some(worker) = st.worker.take() {
            while let Some(reply) = worker.try_recv() {
                match reply {
                    WorkerReply::Chunk(chunk) if chunk.epoch == st.pending.epoch && st.took_sources() => {
                        st.cursor = ApplyCursor { chunk: Some(chunk), ..ApplyCursor::default() };
                        self.flush_trip_chunk(st);
                    }
                    WorkerReply::Failed { reason: r, .. } => reason = r,
                    _ => {}
                }
            }
            worker.join();
        }
        eprintln!("[traffic] the trip worker failed ({reason}); trips are routed on the main thread from now on");
        st.failed = true;
        self.abandon_trip_pass(st);
        None
    }
}

/// Sends the waiting messages in order until the worker's channel is full; true when any was sent.
fn send_trip_outbox(st: &mut TripWorkerState) -> Result<bool, String> {
    let Some(worker) = st.worker.as_ref() else { return Err("the worker is gone".to_string()) };
    let mut sent = false;
    while let Some(msg) = st.outbox.pop_front() {
        match worker.try_send(msg) {
            Ok(()) => sent = true,
            Err(SendError::Full(msg)) => {
                st.outbox.push_front(msg);
                break;
            }
            Err(SendError::Gone(_)) => return Err("the worker closed its channel".to_string()),
        }
    }
    Ok(sent)
}

// ---------------------------------------------------------------------------------------------
// R-O0-11g: trip confirmation, path search setup and the ferry routes.
// ---------------------------------------------------------------------------------------------

/// sTimerHistoryConfirmTrips: a guarded local static (1024 on first use), adapted by
/// [`TimedLoop`]'s drop.
static TIMER_HISTORY_CONFIRM_TRIPS: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

impl TrafficSimulator {
    /// One of the trip counters (`off` is the byte offset within the simulator).
    fn bump_trip_counter(&self, off: usize) {
        let slot = (off - 0xb68) / 4;
        self.put_trip_counter(slot, self.trip_counter(slot).wrapping_add(1));
    }

    /// Moves an off-map cell onto its highway return tile ([`trip_engine::highway_return_tile`]), by the
    /// road driving side of the language settings.
    pub fn find_highway_return_tile(&self, x: &mut i32, z: &mut i32, b: bool) {
        let w = LiveTripWorld::new(self);
        trip_engine::highway_return_tile(w.road_driving_side(), w.highway_return_bounds(), x, z, b);
    }

    /// Prepares the trip parameters' path finders for `trip` ([`trip_engine::setup_trip`]).
    pub fn setup_trip(&self, trip: &TripData) {
        let mut w = LiveTripWorld::new(self);
        w.enter();
        trip_engine::setup_trip(&mut w, trip);
        w.leave();
    }

    /// Advances the confirmation counter and counts trips in state 0. On every fourth pass, joins each waiting trip (state 3) with the following trips of the same type and mode: adds their counts, marks them done, and removes them from the list; if the list empties, the flag is set. Then processes each trip: state 5 resets to 0; state 3 without capacity resets to 0; with capacity, the route is confirmed and applied (type 3 applies the outward route; a flag selects a variant; otherwise the return route is also confirmed and applied, and a failed return confirmation increments the failure counter). Confirmed trips become state 3. Finally state 1 and state 0 update their counters. Applying a route passes the trip count, source cells, lot coordinates and type.
    pub fn confirm_trips(&self, src: &dyn TrafficSource) {
        let list = src.get_trip_data_list();
        let tick = self.trip_counter((0xbac - 0xb68) / 4).wrapping_add(1);
        self.put_trip_counter((0xbac - 0xb68) / 4, tick);
        let zeros = list.borrow().iter().filter(|t| t.byte_37 == 0).count();
        for _ in 0..zeros {
            self.bump_trip_counter(0xbbc);
        }
        let (phase, target_phase) = (tick & 3, self.trip_counter((0xba8 - 0xb68) / 4));
        if phase == target_phase {
            let mut i = 0;
            while i < list.borrow().len() {
                if list.borrow()[i].byte_37 == 3 {
                    let mut j = i + 1;
                    while j < list.borrow().len() {
                        let (a, b) = {
                            let l = list.borrow();
                            (l[i].clone(), l[j].clone())
                        };
                        if b.byte_34 == a.byte_34 && b.byte_35 == a.byte_35 {
                            {
                                let mut l = list.borrow_mut();
                                let t = Rc::make_mut(&mut l[i]);
                                t.value_30 = t.value_30.wrapping_add(b.value_30);
                                t.byte_37 = 0;
                            }
                            // Removes again from the list returned by `get_trip_data_list`.
                            src.get_trip_data_list().borrow_mut().remove(j);
                        } else {
                            j += 1;
                        }
                    }
                    if list.borrow()[i].byte_37 == 0 {
                        self.bump_trip_counter(0xbb4);
                    }
                }
                i += 1;
            }
        }
        let set_state = |i: usize, s: u8| Rc::make_mut(&mut list.borrow_mut()[i]).byte_37 = s;
        let mut i = 0;
        while i < list.borrow().len() {
            self.bump_trip_counter(0xb68);
            let t: TripData = (*list.borrow()[i]).clone();
            let mut state = t.byte_37;
            if state == 5 {
                state = 0;
                set_state(i, state);
                self.bump_trip_counter(0xbc0);
            } else if state == 3 {
                if self.capacity_still_available(&t) {
                    state = u8::from(t.byte_34 != 3);
                    set_state(i, state);
                    let mut r0 = t.vec_0.clone();
                    if phase != target_phase && self.confirm_route(&mut r0) {
                        let apply = |route: &[u8], style: u32| {
                            let rect = src.get_source_cells();
                            self.apply_route(
                                route,
                                t.value_30,
                                rect,
                                t.short_38,
                                t.short_3a,
                                PathFinder_TrafficApplicationStyle(style),
                                t.byte_34,
                            );
                        };
                        let mut ok = true;
                        if t.byte_34 == 3 {
                            if t.byte_36 & 2 == 0 {
                                apply(&t.vec_0, 0);
                            }
                        } else if t.byte_36 & 1 == 0 {
                            let mut r18 = t.vec_18.clone();
                            if self.confirm_route(&mut r18) {
                                if t.byte_36 & 2 == 0 {
                                    apply(&t.vec_0, 0);
                                    apply(&t.vec_18, 1);
                                }
                            } else {
                                ok = false;
                                self.bump_trip_counter(0xbb8);
                            }
                        } else if t.byte_36 & 2 == 0 {
                            apply(&t.vec_0, 2);
                        }
                        if ok {
                            state = 3;
                            set_state(i, state);
                            self.bump_trip_counter(0xba0);
                        }
                    }
                } else {
                    state = 0;
                    set_state(i, state);
                    self.bump_trip_counter(0xbb0);
                }
            }
            match state {
                1 => self.bump_trip_counter(0xb98),
                0 => self.bump_trip_counter(0xb9c),
                _ => {}
            }
            i += 1;
        }
    }

    /// Releases the previous source and fetches the next from the iterator; returns true when none are left. Copies the source's x/z into the trip position, then updates the traffic volume and confirms trips on the source. The timer is checked at the top of each pass every 1024 passes (time out: false), so the first pass checks the clock too. A null source returned by a successful fetch is not expected.
    pub fn work_on_confirm_trips(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_CONFIRM_TRIPS);
        let mut src: Option<Rc<dyn TrafficSource>> = None;
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            src.take();
            let (mut x, mut z) = (0i16, 0i16);
            let more = self
                .traffic_source_iterator
                .borrow()
                .as_ref()
                .expect("+0xb50 null (the original crashes)")
                .get_next(&mut src, &mut x, &mut z);
            if !more {
                return true;
            }
            {
                let mut p = self.standard_trip_params.borrow_mut();
                p.source_x = i32::from(x);
                p.source_z = i32::from(z);
            }
            self.put_current_source_x(x.cast_unsigned());
            self.put_current_source_z(z.cast_unsigned());
            let s = src.clone().expect("TrafficSourceIterator source null (the original crashes)");
            s.update_traffic_volume();
            self.confirm_trips(&*s);
        }
    }

    /// Finds each terminal's link to the other, keyed by `x << 8 | z` from the terminal's first two bytes. Runs the water path finder between the two cells. With no path, removes the links found. With a path, creates any missing link with zeroed fields, writes the key, the path length times 0.01, the other terminal's second-end bytes, and the route forward into `a`'s link or back into `b`'s.
    pub fn route_and_link_terminals(&self, a: &mut FerryTerminal, b: &mut FerryTerminal) {
        let key_b = self.end_key(&b.end_cells, 0);
        let ia = a.terminal_links.iter().position(|l| l.other_key == key_b);
        let key_a = self.end_key(&a.end_cells, 0);
        let ib = b.terminal_links.iter().position(|l| l.other_key == key_a);
        let wpf = self.water_path_finder.borrow().clone().expect("+0x200 null (the original crashes)");
        let (mut len, mut fwd, mut rev) = (0i32, Vec::new(), Vec::new());
        if !wpf.find_path(
            i32::from(a.water_x),
            i32::from(a.water_z),
            i32::from(b.water_x),
            i32::from(b.water_z),
            &mut len,
            Some(&mut fwd),
            Some(&mut rev),
        ) {
            if let Some(i) = ia {
                a.terminal_links.remove(i);
            }
            if let Some(i) = ib {
                b.terminal_links.remove(i);
            }
            return;
        }
        let link = |t: &mut FerryTerminal, i: Option<usize>, key: u32, other: [u16; 4], route: &[u8]| {
            let i = i.unwrap_or_else(|| {
                t.terminal_links.push(FerryTerminalLink::default());
                t.terminal_links.len() - 1
            });
            let l = &mut t.terminal_links[i];
            l.other_key = key;
            l.length = len.to_f32_lossy() * 0.01f32;
            l.other_exit_x = other[2].cast_signed();
            l.other_exit_z = other[3].cast_signed();
            l.route = route.to_vec();
        };
        let (fa0, fb0) = (a.end_cells, b.end_cells);
        link(a, ia, key_b, fb0, &fwd);
        link(b, ib, key_a, fa0, &rev);
    }
}

// Functions of card R-O0-11g.
impl TrafficSimulator {
    /// Applies a compressed route of `n` travellers ([`trip_engine::apply_route`]).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_route(
        &self,
        route: &[u8],
        n: u32,
        rect: GridRect<i32>,
        x: i16,
        z: i16,
        style: PathFinder_TrafficApplicationStyle,
        ty: u8,
    ) {
        let mut w = LiveTripWorld::new(self);
        w.enter();
        trip_engine::apply_route(&mut w, route, n, rect, x, z, style.0, ty);
        w.leave();
    }

    /// Runs the trip's path search and returns its result: 0 failed, 1 found, 2 out of time
    /// ([`trip_engine::perform_path_search`]).
    pub fn perform_path_search(&self, trip: &mut TripData) -> i32 {
        let mut w = LiveTripWorld::new(self);
        w.enter();
        let status = trip_engine::perform_path_search(&mut w, trip);
        w.leave();
        status
    }

    /// Books the trips of `src` into the statistics ([`trip_engine::complete_trip_source_calculations`]).
    pub fn complete_trip_source_calculations(&self, src: &dyn TrafficSource) {
        let mut w = LiveTripWorld::for_source(self, src);
        w.enter();
        trip_engine::complete_trip_source_calculations(&mut w);
        w.leave();
    }

    /// State 17: re-routes trips within the timer's budget ([`trip_engine::work_on_re_route_trips`]);
    /// true when every source is done.
    /// In live runs with the trip worker enabled the searches run on the worker and this call only
    /// gathers and applies ([`Self::trip_worker_enabled`]).
    pub fn work_on_re_route_trips(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        self.refresh_prior_policy();
        if let Some(done) = self.work_on_trips_in_background(timer, TripPhase::ReRoute) {
            return done;
        }
        let mut clock = LiveTripClock::new(&TIMER_HISTORY_REROUTE_TRIPS, timer);
        let mut w = LiveTripWorld::new(self);
        trip_engine::work_on_re_route_trips(&mut w, &mut clock)
    }

    /// State 18: routes the waiting trips within the timer's budget ([`trip_engine::work_on_full_trips`]);
    /// true when every source is done.
    /// In live runs with the trip worker enabled the searches run on the worker and this call only
    /// gathers and applies ([`Self::trip_worker_enabled`]).
    pub fn work_on_full_trips(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        self.refresh_prior_policy();
        if let Some(done) = self.work_on_trips_in_background(timer, TripPhase::Full) {
            return done;
        }
        let mut clock = LiveTripClock::new(&TIMER_HISTORY_FULL_TRIPS, timer);
        let mut w = LiveTripWorld::new(self);
        trip_engine::work_on_full_trips(&mut w, &mut clock)
    }

    /// Releases the held source and fetches the next one (false if none). Stores its x/z in the trip position and makes it the current source, then resets the start flag and the setup flag.
    fn next_trip_source(&self, src: &mut Option<Rc<dyn TrafficSource>>) -> bool {
        src.take();
        let (mut x, mut z) = (0i16, 0i16);
        let more = self
            .traffic_source_iterator
            .borrow()
            .as_ref()
            .expect("+0xb50 null (the original crashes)")
            .get_next(src, &mut x, &mut z);
        if !more {
            return false;
        }
        {
            let mut p = self.standard_trip_params.borrow_mut();
            p.source_x = i32::from(x);
            p.source_z = i32::from(z);
            p.traffic_source = src.clone();
        }
        self.put_current_source_x(x.cast_unsigned());
        self.put_current_source_z(z.cast_unsigned());
        self.put_need_next_source(0);
        self.put_trip_split_flag(0);
        true
    }

    /// The traffic source of the standard trip parameters, with a reference added while the list is walked.
    /// A null source crashes the original game.
    fn trip_source(&self) -> Rc<dyn TrafficSource> {
        self.standard_trip_params.borrow().traffic_source.clone().expect("+0xa88 null (the original crashes)")
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-11h: WorkOnSimCycle, WorkOnFerryRoutes, DoDailySimulation, Do{Road,Rail,Tunnel}Changed, the
// neighbor connections, ReadTransitSwitchRules and the getters of TrafficSimulatorInterface
// ---------------------------------------------------------------------------------------------

/// The state that follows each of the 20 simulation-cycle states.
pub const K_NEXT_STATE: [u32; 20] = [16, 14, 4, 7, 5, 11, 10, 6, 0, 0, 12, 3, 13, 19, 15, 2, 17, 18, 15, 8];
/// Maps each lot facing and edge index to the rotated edge index.
pub const K_LOT_FACING_EDGE_TRANSLATION: [[usize; 4]; 4] = [[2, 3, 0, 1], [1, 2, 3, 0], [0, 1, 2, 3], [3, 0, 1, 2]];
/// A mensagem do buraco que some (DoRoadChanged/DoRailChanged, `movl $0x69247dc8`).
pub const MSG_POTHOLE_CHANGED: u32 = <msg::RoadDamageChange as MessageId>::ID;
/// The message at the end of the ferry routes (`WorkOnFerryRoutes`, 738638466).
pub const MSG_FERRY_ROUTES_DONE: u32 = <msg::FerryRoutesDone as MessageId>::ID;
/// The capacity of the connection on the other side (`AddNeighborConnection`, float, -896241545).
pub const PROP_NEIGHBOR_CONNECTION_CAPACITY: u32 = 0xca94_7077;
/// The coordinates of the neighboring city in the property holders.
pub const PROP_NEIGHBOR_CITY_X: u32 = 0x4a23_576b;
pub const PROP_NEIGHBOR_CITY_Z: u32 = 0x4a23_576c;
/// As redes de destino - 2 que marcam `rule_bits` (`115 >> v & 1`) e o byte `v` de 4512412917105153
/// que entra.
const TRANSIT_SWITCH_DEST_MASK: u32 = 115;
const TRANSIT_SWITCH_DEST_BITS: u64 = 4_512_412_917_105_153;
/// Developers queried by `GetBackgroundTraffic`, in order: R (3), C (5), I (4).
pub const BACKGROUND_TRAFFIC_DEVELOPERS: [&[u32]; 3] =
    [&[0x1010, 0x1020, 0x1030], &[0x3110, 0x3120, 0x3130, 0x3320, 0x3330], &[0x4100, 0x4200, 0x4300, 0x4400]];

/// sTimerHistoryFerryRoutes: a guarded local static (1024 on first use), adapted by
/// [`TimedLoop`]'s drop.
static TIMER_HISTORY_FERRY_ROUTES: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

/// The u16 of the `NeighborEdgeEntry` (the bits per connection type), kept in f0/f1.
fn edge_mask(e: &NeighborEdgeEntry) -> u16 {
    u16::from(e.connection_mask_lo) | u16::from(e.connection_mask_hi) << 8
}
fn set_edge_mask(e: &mut NeighborEdgeEntry, m: u16) {
    e.connection_mask_lo = m.trunc::<u8>();
    e.connection_mask_hi = (m >> 8) as u8;
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, int&): `GetValSint32`.
fn prop_sint32(h: &dyn PropertyHolderInterface, id: u32) -> Option<i32> {
    let p = h.get_property(id)?;
    let mut out = 0i32;
    (p.get_property_value().get_val_sint32(&mut out) & 0xff != 0).then_some(out)
}

/// Two distinct elements of the same vector (the list of terminals of `WorkOnFerryRoutes`).
fn two_mut<T>(v: &mut [T], a: usize, b: usize) -> (&mut T, &mut T) {
    assert_ne!(a, b);
    if a < b {
        let (l, r) = v.split_at_mut(b);
        (&mut l[a], &mut r[0])
    } else {
        let (l, r) = v.split_at_mut(a);
        (&mut r[0], &mut l[b])
    }
}

/// Packs the edge density key: reverse flag in bit 24, travel type in bits 16 to 23, then x in bits 8 to 15 and z in the low byte.
pub fn edge_density_key(x: u8, z: u8, travel: u32, rev: bool) -> u32 {
    u32::from(rev) << 24 | (travel << 16 & 0xff_0000) | (u32::from(x) << 8 | u32::from(z))
}

impl TrafficSimulator {
    /// O contador 0x908 + 4i (i < 13); os dois campos seguintes ficam no u64 `f918`.
    fn f908_get(&self, i: usize) -> u32 {
        match i {
            0 => self.network_count_0(),
            1 => self.network_count_1(),
            2 => self.network_count_2(),
            3 => self.network_count_3(),
            4 => self.network_count_4_5().trunc::<u32>(),
            5 => (self.network_count_4_5() >> 32) as u32,
            6 => self.network_count_6(),
            7 => self.network_count_7(),
            8 => self.network_count_8(),
            9 => self.network_count_9(),
            10 => self.network_count_10(),
            11 => self.network_count_11(),
            12 => self.network_count_12(),
            _ => panic!("+0x908 + 4 * {i}: outside the 13 counters (the original reads the next field)"),
        }
    }
    fn f908_store(&self, i: usize, v: u32) {
        match i {
            0 => self.put_network_count_0(v),
            1 => self.put_network_count_1(v),
            2 => self.put_network_count_2(v),
            3 => self.put_network_count_3(v),
            4 => self.put_network_count_4_5((self.network_count_4_5() & !0xffff_ffff) | u64::from(v)),
            5 => self.put_network_count_4_5((self.network_count_4_5() & 0xffff_ffff) | u64::from(v) << 32),
            6 => self.put_network_count_6(v),
            7 => self.put_network_count_7(v),
            8 => self.put_network_count_8(v),
            9 => self.put_network_count_9(v),
            10 => self.put_network_count_10(v),
            11 => self.put_network_count_11(v),
            12 => self.put_network_count_12(v),
            _ => panic!("+0x908 + 4 * {i}: outside the 13 counters (the original writes the next field)"),
        }
    }

    /// The count for index `i` (read with `f908_get`): +1 when inserted, -1 when removed if not
    /// zero.
    fn bump_network_count(&self, i: usize, inserted: bool) {
        let v = self.f908_get(i);
        if inserted {
            self.f908_store(i, v.wrapping_add(1));
        } else if v != 0 {
            self.f908_store(i, v.wrapping_sub(1));
        }
    }

    /// The decrement of the counter 0x31c + 4i (i < 4; the two after it are in the u64 `f324`)
    /// when a neighbor connection is removed.
    fn drop_commute_counter(&self, i: usize) {
        match i {
            0 => self.put_commute_count_0(self.commute_count_0().wrapping_sub(1)),
            1 => self.put_commute_count_1(self.commute_count_1().wrapping_sub(1)),
            2 => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & !0xffff_ffff) | u64::from((v.trunc::<u32>()).wrapping_sub(1)));
            }
            _ => {
                let v = self.commute_counts_2_3();
                self.put_commute_counts_2_3((v & 0xffff_ffff) | (u64::from(((v >> 32) as u32).wrapping_sub(1)) << 32));
            }
        }
    }

    /// The vector for each slot ([`Self::ff0`]) and the position, as in the lookup of neighbor connections
    /// and the inline copies of add and remove.
    fn neighbor_edge_slot(&self, x: i32, z: i32) -> (usize, usize) {
        if x < 0 {
            (0, i64::from(z).wrap::<usize>())
        } else if self.max_cell_x_2f0.get() < x {
            (2, i64::from(z).wrap::<usize>())
        } else if z < 0 {
            (1, i64::from(x).wrap::<usize>())
        } else {
            (3, i64::from(x).wrap::<usize>())
        }
    }

    /// Chooses one of four neighbour vectors and an index from the position. x < 0 uses the first vector, indexed by z; x > 0x2f0 uses the second, indexed by z; otherwise z < 0 uses the third and z >= 0 the fourth, indexed by x. Returns the vector and index without checking the size.
    pub fn get_traffic_neighbor_connection(&self, x: i32, z: i32) -> (usize, usize) {
        self.neighbor_edge_slot(x, z)
    }

    /// Trip capacity used for index `i`, read at slot `i + 4`.
    pub fn get_used_trip_capacity(&self, h: &dyn PropertyHolderInterface, i: u32) -> i32 {
        get_trip_capacity(h, i.wrapping_add(4))
    }

    /// Returns the edge density stored under the key, or an all-zero entry if absent. Returns a copy.
    pub fn traffic_edge_density(&self, x: u8, z: u8, travel: u32, rev: bool) -> TrafficEdgeDensity {
        self.traffic_edge_density_at(u16::from(x), u16::from(z), travel, rev)
    }

    /// [`Self::traffic_edge_density`] for a cell that may pass column or row 255: the key packs the cell with this city's shift.
    pub fn traffic_edge_density_at(&self, x: u16, z: u16, travel: u32, rev: bool) -> TrafficEdgeDensity {
        let key = self.density_key(i32::from(x), i32::from(z), travel, rev);
        self.edge_densities.borrow().get(&key).cloned().unwrap_or_default()
    }

    /// Inverse of the network's stored value: 1.0 / f0, or 0.0 when there is no network info.
    pub fn capacity(&self, ty: i32, x: i32, z: i32) -> f32 {
        match self.get_network_info(ty, x, z) {
            Some(n) => 1.0f32 / n.borrow().capacity_inverse,
            None => 0.0,
        }
    }

    /// Connection count byte of the network info at the cell, or 0 when there is none.
    pub fn connection_count(&self, ty: i32, x: i32, z: i32) -> i32 {
        self.get_network_info(ty, x, z).map_or(0, |n| i32::from(n.borrow().connection_count))
    }

    /// Returns 1.0 when the travel type does not feel traffic or there is no network info for the network mapped from that travel mode. Otherwise sums (as u32) the densities for both directions of the travel types enabled in the switch mask, multiplies by the network's value (converted from a 64-bit integer to float), and maps the result through the congestion-to-inverse-speed curve.
    pub fn travel_time_ratio(&self, x: i32, z: i32, travel: u32) -> f32 {
        if !THREAD_STATE.with(|tls| tls.travel_type_affected_by_traffic.borrow()[travel as usize]) {
            return 1.0;
        }
        let mut sum = 0u32;
        let on = *self.travel_type_traffic_flags.borrow();
        for (t, o) in on.iter().enumerate() {
            if *o {
                let a = TrafficSimulatorInterface::get_traffic_edge_density_at(
                    self,
                    self.cell_coord(x),
                    self.cell_coord(z),
                    TrafficSimulator_TravelType(t.trunc::<u32>()),
                    false,
                );
                sum = sum.wrapping_add(u32::from(a.total));
                let b = TrafficSimulatorInterface::get_traffic_edge_density_at(
                    self,
                    self.cell_coord(x),
                    self.cell_coord(z),
                    TrafficSimulator_TravelType(t.trunc::<u32>()),
                    true,
                );
                sum = sum.wrapping_add(u32::from(b.total));
            }
        }
        let Some(info) =
            self.get_network_info(K_TRAVEL_MODE_TO_TRANSIT_NETWORK_TS[travel as usize].cast_signed(), x, z)
        else {
            return 1.0;
        };
        let v = sum.to_f32_lossy() * info.borrow().capacity_inverse;
        CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| curve_output(&c.borrow(), v))
    }

    /// Resizes the output to three entries, each being the stored byte for this wealth level converted to a fraction (byte * 0.01).
    pub fn travel_strategy_percentages(&self, wealth: u32, out: &mut Vec<Percentage>) {
        out.resize(3, Percentage(0.0));
        let row = self.travel_strategies.borrow()[wealth as usize];
        for i in 0..3 {
            out[i] = Percentage(f32::from(row[i]) * 0.01f32);
        }
    }

    /// Background traffic at a cell: sums the population of each developer group, then adds each group's population times its weight, in float, in the order residential, commercial, industrial.
    pub fn background_traffic(&self, x: i32, z: i32) -> f32 {
        let bd = ctx().building_development_sim();
        let mut groups = [0i32; 3];
        for (g, types) in BACKGROUND_TRAFFIC_DEVELOPERS.iter().enumerate() {
            for t in *types {
                let dev = bd
                    .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(*t))
                    .expect("developer null (the original crashes)");
                let map = dev.get_population_map().expect("population grid null (the original crashes)");
                groups[g] = groups[g].wrapping_add(i32::from(map.get_cell_value(x, z)));
            }
        }
        let k = *self.background_traffic_factors.borrow();
        let mut acc = 0.0f32;
        for i in 0..3 {
            acc += groups[i].to_f32_lossy() * k[i];
        }
        acc
    }

    /// Collects the non-null neighbour-connection keys from the four edge vectors (each up to its scan length, [`Self::neighbor_edge_scan_len`]) into a set, then removes every property holder whose key is not in that set, in key order. Positions past the end of a vector are skipped.
    pub fn remove_unused_pools(&self) {
        let mut used = std::collections::BTreeSet::new();
        for (side, v) in self.neighbor_edges.iter().enumerate() {
            let v = v.borrow();
            for i in 0..self.neighbor_edge_scan_len(side).max(0).wrap::<usize>() {
                if let Some(e) = v.get(i)
                    && e.pool_key != 0
                {
                    used.insert(e.pool_key);
                }
            }
        }
        self.neighbor_pool_holders.borrow_mut().retain(|k, _| used.contains(k));
    }

    /// Adds a neighbour connection of the given type at (x, z): sets the type's bit in the edge flags and raises the edge capacity up to the other side's connection capacity (0xca947077), or to a stored fallback value when there is no connection. If an established city lies on the other side, the key becomes the property holder for its coordinates, or a new holder at the smallest free key >= 1. Without a city the key is 0.
    pub fn add_neighbor_connection(&self, ty: i32, x: i32, z: i32) {
        self.bump_world_epoch();
        self.mark_topology(x, z, x, z, 1);
        let ns = ctx().neighbors_sim();
        let Some(conn) = ns.find_connection(NeighborsSimulator_ConnectionType(ty.cast_unsigned()), x, z) else {
            return;
        };
        let (slot, idx) = self.neighbor_edge_slot(x, z);
        // If the vector is empty, return.
        // Unlike the original game, which writes past the end of the vector, nothing is written when the
        // index is past the size.
        {
            let mut v = self.neighbor_edges[slot].borrow_mut();
            let Some(e) = v.get_mut(idx) else { return };
            let m = u32::from(edge_mask(e)) | 1u32.wrapping_shl(ty.cast_unsigned());
            set_edge_mask(e, m.trunc::<u16>());
        }
        let mut cap = self.trip_scale();
        if let Some(other) = ns.find_connection_on_other_side_by_connection(Some(&conn))
            && let Some(h) = other.as_isc_property_holder()
        {
            prop_f32(&*h, PROP_NEIGHBOR_CONNECTION_CAPACITY, &mut cap);
        }
        {
            let mut v = self.neighbor_edges[slot].borrow_mut();
            // Only a strictly greater capacity replaces the stored one; NaN never does.
            if cap > f32::from_bits(v[idx].capacity_bits) {
                v[idx].capacity_bits = cap.to_bits();
            }
        }
        let city = conn.get_city_on_other_side_of_connection();
        let Some(city) = city.filter(|c| c.get_established()) else {
            self.neighbor_edges[slot].borrow_mut()[idx].pool_key = 0;
            return;
        };
        let (mut cx, mut cz) = (0i32, 0i32);
        city.get_position(&mut cx, &mut cz);
        let hit = self.neighbor_pool_holders.borrow().iter().find_map(|(k, h)| {
            let a = prop_sint32(&**h, PROP_NEIGHBOR_CITY_X)?;
            let b = prop_sint32(&**h, PROP_NEIGHBOR_CITY_Z)?;
            (a == cx && b == cz).then_some(*k)
        });
        if let Some(k) = hit {
            self.neighbor_edges[slot].borrow_mut()[idx].pool_key = k;
            return;
        }
        let h = ::av_lib::property::PropertyHolder::new().into_rc();
        ::av_lib::property::PropertyHelp::set_property_value_sint32(&*h, PROP_NEIGHBOR_CITY_X, cx);
        ::av_lib::property::PropertyHelp::set_property_value_sint32(&*h, PROP_NEIGHBOR_CITY_Z, cz);
        let mut map = self.neighbor_pool_holders.borrow_mut();
        let mut k: u16 = 1;
        while map.contains_key(&k) {
            k = k.wrapping_add(1);
        }
        self.neighbor_edges[slot].borrow_mut()[idx].pool_key = k;
        map.insert(k, h);
    }

    /// Removes a neighbour connection of the given type at (x, z): clears the type's bit. If other bits remain, that is all. Otherwise clears the key, removes unused pools, decrements the i-th counter for each of the low four bits of the cell's byte, and zeroes the byte.
    pub fn remove_neighbor_connection(&self, ty: i32, x: i32, z: i32) {
        self.bump_world_epoch();
        self.mark_topology(x, z, x, z, 1);
        let (slot, idx) = self.neighbor_edge_slot(x, z);
        {
            let mut v = self.neighbor_edges[slot].borrow_mut();
            let Some(e) = v.get_mut(idx) else { return };
            let m =
                (u32::from(edge_mask(e)) & 0xffff_fffeu32.rotate_left(u32::from(ty.trunc::<u8>()) & 31)).trunc::<u16>();
            set_edge_mask(e, m);
            if m != 0 {
                return;
            }
            e.pool_key = 0;
        }
        self.remove_unused_pools();
        let (r, c) = (i64::from(x + 1).wrap::<usize>(), i64::from(z + 1).wrap::<usize>());
        let b = self.commute_bits_grid.borrow()[r][c];
        for i in 0..4 {
            if b >> i & 1 != 0 {
                self.drop_commute_counter(i);
            }
        }
        self.commute_bits_grid.borrow_mut()[r][c] = 0;
    }

    /// Reads the transit switch rules from the occupant: each 4-byte rule tagged 0xe90e25a1 is read, and the switch's flag word is reset to zero. With the lot of the corner cell, each rule becomes a `TransitSwitchRule`: its first flag is set when byte 0 equals 130; bits 7..4 of byte 1 are set on the edges of the row for the orientation; bytes 2 and 3 fill further fields; for common rules, byte 3 sets bit `1 << b` in the flag word. Then the destination network's bits, and 0x40 on swaps 6 and 7, are gathered into the switch.
    pub fn read_transit_switch_rules(&self, ts: &mut TransitSwitch) {
        let occ = ts.occupant.clone().expect("TransitSwitch without an occupant (the original crashes)");
        let mut rules = Vec::new();
        if let Some(h) = occ.as_property_holder() {
            prop_u8s(&*h, PROP_TRANSIT_SWITCH_RULES, &mut rules);
        }
        ts.common_networks_mask &= 0xffff_0000;
        let mut rect = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut rect);
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot(rect.x1, rect.y1, false) else { return };
        let n = (rules.len() >> 2).trunc::<i32>();
        ts.rules.reserve(n.max(0).wrap::<usize>());
        let facing = lot.get_facing();
        let row = K_LOT_FACING_EDGE_TRANSLATION[facing.wrap::<usize>()];
        let mut rule = TransitSwitchRule::default();
        let mut i = 0;
        while i < rules.len() {
            let b0 = rules[i];
            rule.is_special = u8::from(b0 == 130);
            let b1 = rules[i | 1];
            for (k, e) in row.iter().enumerate() {
                rule.edges[*e] = b1 >> (7 - k) & 1;
            }
            rule.source_network = u16::from(rules[i | 2]);
            let b3 = rules[i | 3];
            rule.dest_network = u16::from(b3);
            if b0 != 130 {
                // `orl 0x38(%r14)` e a escrita de 16 bits.
                let m = (ts.common_networks_mask | 1u32.wrapping_shl(u32::from(b3))) & 0xffff;
                ts.common_networks_mask = (ts.common_networks_mask & 0xffff_0000) | m;
            }
            ts.rules.push(rule);
            i += 4;
        }
        ts.rule_bits = 0;
        for j in 0..n.max(0).wrap::<usize>() {
            let r = ts.rules[j];
            let v = (r.dest_network.trunc::<u8>()).wrapping_add(254);
            if v <= 6 && (TRANSIT_SWITCH_DEST_MASK >> v) & 1 != 0 {
                ts.rule_bits |= (TRANSIT_SWITCH_DEST_BITS >> (u64::from(v) * 8)).trunc::<u8>();
            }
            if (r.dest_network == 7 && r.source_network == 6) || (r.dest_network == 6 && r.source_network == 7) {
                ts.rule_bits |= 0x40;
            }
        }
    }

    /// The occupant's cell by the city (slot 95 `PositionToCell` with the x and z of the position).
    fn cell_of_position(&self, pos: &[f32; 3]) -> (i32, i32) {
        let city = self.city.borrow().clone().expect("+0x20 null (the original crashes)");
        let (mut x, mut z) = (0i32, 0i32);
        city.position_to_cell(pos[0], pos[2], &mut x, &mut z);
        (x, z)
    }

    /// The cell `z | x << 8` comes out of `holes` (a hole that has not arrived yet) or of `fixed`; from that one the counter
    /// goes down (the matching counters, including the one in `traffic_stats`) and the message 0x69247dc8 goes out
    /// (data 1 is x, data 2 is z, data 3 is 0).
    fn drop_pothole_cell(
        &self,
        holes: &RefCell<UnorderedSet<u32>>,
        fixed: &RefCell<UnorderedSet<u32>>,
        rail: bool,
        x: i32,
        z: i32,
        key: u32,
    ) {
        if holes.borrow_mut().remove(&key) {
            return;
        }
        if fixed.borrow_mut().remove(&key) {
            if rail {
                self.put_rail_applied(self.rail_applied().wrapping_sub(1));
            } else {
                self.put_road_applied(self.road_applied().wrapping_sub(1));
            }
            {
                let mut s = self.traffic_stats.borrow_mut();
                s.potholes = s.potholes.wrapping_sub(1);
            }
            let m = framework::message2::StandardMessage::with_type(MSG_POTHOLE_CHANGED);
            m.set_data(1, u64::from(x.cast_unsigned()));
            m.set_data(2, u64::from(z.cast_unsigned()));
            m.set_data(3, 0);
            self.post_to_ms2(m);
        }
    }

    /// Handles a road cell being added or removed: the per-type count changes and the road budget is updated. Types 2 and 12 stop here. Otherwise the cell joins the pothole set on insert, or leaves it on removal (via the pothole drop helper), and the pothole counter goes +1 or -1.
    pub fn do_road_changed(&self, occ: &dyn OccupantInterface, inserted: bool, ty: i32) {
        self.bump_world_epoch();
        self.mark_budget();
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (x, z) = self.cell_of_position(&pos);
        self.bump_network_count(ty.wrap::<usize>(), inserted);
        self.update_roads_budget();
        if ty == 2 || ty == 12 {
            return;
        }
        let key = self.cell_key(x, z);
        let d = if inserted {
            self.road_potholes.borrow_mut().insert(key);
            1
        } else {
            self.drop_pothole_cell(&self.road_potholes, &self.road_fixed_potholes, false, x, z, key);
            -1
        };
        self.put_road_total(self.road_total().wrapping_add(d));
    }

    /// Handles a rail cell being added or removed: the rail counter goes +1 or -1. If the occupant has network flag 9, the cell joins or leaves the rail set and the rail total goes +1 or -1. At the end the mass-transit budget is updated.
    pub fn do_rail_changed(&self, net: &dyn NetworkOccupantInterface, inserted: bool) {
        self.bump_world_epoch();
        self.mark_budget();
        let _ = net.as_occupant();
        self.bump_network_count(1, inserted);
        if !net.has_any_network_flag(9) {
            let (mut x, mut z) = (0u32, 0u32);
            net.get_occupied_cell(&mut x, &mut z);
            let key = self.cell_key(x.cast_signed(), z.cast_signed());
            let d = if inserted {
                self.rail_holes.borrow_mut().insert(key);
                1
            } else {
                self.drop_pothole_cell(&self.rail_holes, &self.rail_fixed, true, x.cast_signed(), z.cast_signed(), key);
                -1
            };
            self.put_rail_total(self.rail_total().wrapping_add(d));
        }
        self.update_mass_transit_budget();
    }

    /// Handles a tunnel mouth being added or removed. Removed: the cell leaves the tunnel map. Inserted: records a `TunnelInfo` holding the cell of the other mouth, the value 510, and nine inverse-maximum-speed values per network type scaled by 0.0625. The network is the first of the tunnel-routed types that the occupant matches ([`crate::extension::tunnel_routed_network_types`]): the original's 2, 6, 0, 1, 10, 12, 9, the rule's list when a mod set one. The position comes from the occupant's position accessor, which the trait does not expose for network occupants, and the concrete tunnel is obtained by interface query.
    pub fn do_tunnel_changed(&self, tunnel: &dyn OccupantInterface, inserted: bool) {
        self.bump_world_epoch();
        self.mark_occupant_cell(tunnel);
        let mut p0 = [0f32; 3];
        tunnel.get_position(&mut p0);
        let (x, z) = self.cell_of_position(&p0);
        let key = self.cell_key(x, z);
        if !inserted {
            self.tunnels.borrow_mut().remove(&key);
            return;
        }
        let t = tunnel.as_network_tunnel_occupant().expect("QI 0x8a4bd52b: o cSC4NetworkTunnelOccupant concreto");
        let Some(other) = t.get_other_end_occupant() else { return };
        let mut p1 = [0f32; 3];
        other.as_occupant().expect("AsOccupant null (the original crashes)").get_position(&mut p1);
        let (ox, oz) = self.cell_of_position(&p1);
        drop(other);
        let net = tunnel.as_network_occupant();
        let net = net.expect("QI cISC4NetworkOccupant of the tunnel");
        // N6: the rule's list, or with the `nam` mod's tunnels on Dirt Road (11), Street (3) and Light Rail (8)
        // following Monorail in the original's list.
        let routed = crate::extension::with_rules(|rules| crate::extension::tunnel_routed_network_types(rules, false));
        let Some(ty) = routed.into_iter().find(|t| net.is_of_type(NetworkManager_eNetworkType(*t as _))) else {
            return;
        };
        let (dx, dy, dz) = (p0[0] - p1[0], p0[1] - p1[1], p0[2] - p1[2]);
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        let mut info = TunnelInfo {
            other_x: ox.trunc::<u16>(),
            other_z: oz.trunc::<u16>(),
            travel_type_mask: 510,
            travel_costs: [0.0; 9],
            network_type: ty.trunc::<u16>(),
        };
        THREAD_STATE.with(|tls| {
            let m = &tls.inverse_maximum_speed;
            let m = m.borrow();
            for i in 0..9 {
                info.travel_costs[i] = m[i][ty as usize] * d * 0.0625f32;
            }
        });
        *self.tunnels.borrow_mut().get_or_insert_with(key, TunnelInfo::default) = info;
    }

    /// Routes a ferry terminal to a neighbour connection (x, z) outside the map. Exactly one axis must be outside, otherwise nothing happens. Finds a path from the terminal's edge cell; without a path, removes any existing link at (x, z). With a path, creates or updates the link: length * 0.01, the position, the edge cell, and the routes both ways.
    pub fn route_terminal_to_neighbor(&self, t: &mut FerryTerminal, x: i32, z: i32) {
        let (fx, fz) = (self.max_cell_x(), self.max_cell_z());
        let xo = x < 0 || fx < x;
        let (tx, tz);
        if z < 0 {
            if xo {
                return;
            }
            tx = x;
            tz = 0;
        } else {
            if (fz < z) == xo {
                return;
            }
            let (mut a, mut b) = if xo { (0, z) } else { (x, fz) };
            if x >= 0 && xo {
                a = fx;
                b = z;
            }
            tx = a;
            tz = b;
        }
        let found = t.neighbor_links.iter().position(|l| i32::from(l.conn_x) == x && i32::from(l.conn_z) == z);
        let wpf = self.water_path_finder.borrow().clone().expect("+0x200 null (the original crashes)");
        let (mut count, mut fwd, mut rev) = (0i32, Vec::new(), Vec::new());
        if !wpf.find_path(
            i32::from(t.water_x),
            i32::from(t.water_z),
            tx,
            tz,
            &mut count,
            Some(&mut fwd),
            Some(&mut rev),
        ) {
            if let Some(i) = found {
                t.neighbor_links.remove(i);
            }
            return;
        }
        let i = found.unwrap_or_else(|| {
            t.neighbor_links.push(FerryNeighborLink::default());
            t.neighbor_links.len() - 1
        });
        let l = &mut t.neighbor_links[i];
        l.length = count.to_f32_lossy() * 0.01f32;
        l.conn_x = x.trunc::<i16>();
        l.conn_z = z.trunc::<i16>();
        l.edge_x = (tx.trunc::<u16>()).cast_signed();
        l.edge_z = (tz.trunc::<u16>()).cast_signed();
        l.route_forward = fwd;
        l.route_back = rev;
    }

    /// Ferry-route state 1: links the pair of terminals at index i7. Returns true when linking ran, since that step counts against the time budget.
    fn ferry_pair_step(&self, i7: usize) -> bool {
        let end = self.ferry_terminals.borrow().len();
        let i8 = self.ferry_inner_index().wrap::<usize>();
        if i8 != end {
            let ok = {
                let l = self.ferry_terminals.borrow();
                i8 != i7 && l[i8].ferry_type == l[i7].ferry_type && l[i8].needs_routing != 0
            };
            if ok {
                let mut l = self.ferry_terminals.borrow_mut();
                let (a, b) = two_mut(&mut l, i7, i8);
                self.route_and_link_terminals(a, b);
                drop(l);
                self.put_ferry_inner_index(self.ferry_inner_index() + 1);
                return true;
            }
            self.put_ferry_inner_index(i8 as u64 + 1);
            return false;
        }
        self.ferry_terminals.borrow_mut()[i7].needs_routing = 0;
        self.put_ferry_route_state(2);
        self.put_ferry_neighbor_index(0);
        false
    }

    /// Runs the ferry-route state machine over the terminals. State 0 takes the next terminal; at the end it posts the ferry-routes-done message with this as the sender and returns true. State 1 links the terminal to those with the same ferry type and matching value. State 2 routes it to each neighbour cell and advances. The clock is read only after each step that did work, and only every 1024 steps; on timeout it returns false. A state outside 0..2 spins forever, as the `default: continue` arm does.
    pub fn work_on_ferry_routes(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_FERRY_ROUTES);
        loop {
            match self.ferry_route_state() {
                0 => {
                    let i7 = self.ferry_outer_index().wrap::<usize>();
                    if i7 >= self.ferry_terminals.borrow().len() {
                        break;
                    }
                    self.put_ferry_inner_index(0);
                    self.put_ferry_route_state(1);
                    if !self.ferry_pair_step(i7) {
                        continue;
                    }
                }
                1 => {
                    if !self.ferry_pair_step(self.ferry_outer_index().wrap::<usize>()) {
                        continue;
                    }
                }
                2 => {
                    let i = self.ferry_neighbor_index();
                    let pt = self.ferry_neighbor_cells.borrow().get(i).copied();
                    if let Some(pt) = pt {
                        let i7 = self.ferry_outer_index().wrap::<usize>();
                        let mut l = self.ferry_terminals.borrow_mut();
                        self.route_terminal_to_neighbor(&mut l[i7], pt.x, pt.y);
                        drop(l);
                        self.put_ferry_neighbor_index(i + 1);
                    } else {
                        self.put_ferry_outer_index(self.ferry_outer_index() + 1);
                        self.put_ferry_route_state(0);
                    }
                }
                _ => continue,
            }
            if timed.due() && timer.is_time_up() {
                return false;
            }
        }
        let me = self.me_rc();
        let m = framework::message2::StandardMessage::with_type(MSG_FERRY_ROUTES_DONE);
        <msg::FerryRoutesDone as MessageId>::put(
            &msg::FerryRoutesDone {
                simulator_ptr: Rc::as_ptr(&me).cast::<u8>() as u64,
                simulator: Some(me as Rc<dyn TrafficSimulatorInterface>),
            },
            &*m,
        );
        self.post_to_ms2(m);
        true
    }

    /// Runs the map-building pass in time slices, returning false on timeout. Per cell it resets the accumulators. For networks 0..5 with info, it records the maximum into the cell and, for cells outside the map, a scaled byte into the tract grid at the tract and its neighbours on the x and z sides. It adds weighted traffic; for networks 1 and 2 at level 4 or above it records potential accidents when their curve product is positive; it records statistics, scales by the traffic factor, and on network 1 adds background traffic. Transit switches then add their clamped congestion ratio into the cost-table entries for their bits. With any network, the cell's maximum is at least 1.0. Finally the averages are computed and it returns true.
    pub fn work_on_create_maps(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_CREATE_MAPS);
        // The air-polluting traffic map must exist; its cells are not used here.
        assert!(self.air_polluting_traffic_map.borrow().is_some(), "+0x48 null (the original crashes)");
        let g50_rc = self.grid_float_50.borrow().clone().expect("+0x50 null (the original crashes)");
        let g50 = g50_rc.get_grid_data();
        let g60o = self.grid_u8_60.borrow().clone().expect("+0x60 null (the original crashes)");
        let g60 = g60o.get_grid_data();
        let g2b8_rc = self.congestion_grid.borrow().clone().expect("+0x2b8 null (the original crashes)");
        let g2b8 = g2b8_rc.get_grid_data();
        let nets_rc: [Rc<dyn SimGridInterface<f32>>; 6] = {
            let v = self.traffic_grids.borrow();
            std::array::from_fn(|i| v[i].clone())
        };
        let nets: [_; 6] = std::array::from_fn(|i| nets_rc[i].get_grid_data());
        let g890_rc = self.transit_switch_key_grid.borrow().clone().expect("+0x890 null (the original crashes)");
        let g890 = g890_rc.get_grid_data();
        let (last_x, last_z) = (g60o.get_tract_count_x().wrapping_sub(1), g60o.get_tract_count_z().wrapping_sub(1));
        let scale = 128.0f32 / self.max_speed_by_network.borrow()[0];
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let Some((x, z)) = scanning_step(
                self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38 null (the original crashes)"),
            ) else {
                self.finish_create_maps();
                return true;
            };
            grid_set(&g50, x, z, 0.0f32);
            grid_set(&g2b8, x, z, 0.0f32);
            let (tx, tz) = (x >> 2, z >> 2);
            let (west, north, south, east) = border_tracts(x, z, last_x, last_z);
            let mut any = false;
            for (i, g) in nets.iter().enumerate() {
                let Some(ni) = self.get_network_info(i.trunc::<i32>(), x, z) else { continue };
                let (nf0, nf4, nf5, nf7) = {
                    let n = ni.borrow();
                    (n.capacity_inverse, n.connection_count, n.network_type, n.flags)
                };
                if (i | 1) != 3 {
                    let mut v = grid_get(g, x, z);
                    if v > grid_get(&g50, x, z) {
                        grid_set(&g50, x, z, v);
                        v = grid_get(g, x, z);
                    }
                    if v != 0.0 {
                        let r = round_magic(v * scale);
                        let b = if r >= 256 { 255u8 } else { r.trunc::<u8>() };
                        let bump = |gx: i32, gz: i32| {
                            if b > grid_get(&g60, gx, gz) {
                                grid_set(&g60, gx, gz, b);
                            }
                        };
                        bump(tx, tz);
                        if west {
                            bump(tx - 1, tz);
                        } else if east {
                            bump(tx + 1, tz);
                        }
                        if north {
                            bump(tx, tz - 1);
                        } else if south {
                            bump(tx, tz + 1);
                        }
                    }
                }
                let t = nf0 * grid_get(g, x, z);
                if t > grid_get(&g2b8, x, z) {
                    grid_set(&g2b8, x, z, t);
                }
                if (i == 1 || i == 2) && nf4 >= 4 {
                    let a = curve_output(&self.accident_traffic_curve.borrow(), t);
                    if a > 0.0 {
                        let p = a * curve_output(&self.accident_capacity_curve.borrow(), 1.0f32 / nf0);
                        if p > 0.0 {
                            self.potential_accidents_building.borrow_mut().push(PotentialAccident {
                                x,
                                z,
                                probability: p,
                            });
                        }
                    }
                }
                self.create_maps_stats(nf5 as usize, nf7 & 1 != 0, x, z, t);
                grid_set(g, x, z, self.traffic_scale() * grid_get(g, x, z));
                any = true;
                if i == 1 {
                    let bg = TrafficSimulatorInterface::get_background_traffic(self, x, z);
                    grid_set(g, x, z, bg + grid_get(g, x, z));
                }
            }
            let key = grid_get(&g890, x, z);
            if key != 0 {
                let (c, bits) = {
                    let mut m = self.transit_switches.borrow_mut();
                    let ts = m.get_or_insert_with(key, TransitSwitch::default);
                    ts.last_load_bits = ts.traffic_load_bits;
                    let r = divss_x86(f32::from_bits(ts.traffic_load_bits), ts.capacity);
                    if r > grid_get(&g2b8, x, z) {
                        grid_set(&g2b8, x, z, r);
                    }
                    // minss(1.0, r): with NaN, r stays.
                    let c = if 1.0f32 < r { 1.0f32 } else { r };
                    ts.congestion = Percentage(c);
                    (c, ts.rule_bits)
                };
                let mut s = self.work_stats.borrow_mut();
                for (k, e) in s.station_stats.iter_mut().enumerate() {
                    if (u32::from(bits) >> k) & 1 != 0 {
                        e.mean_utilization = Percentage(e.mean_utilization.0 + c);
                        e.station_count = e.station_count.wrapping_add(1);
                        if e.most_used_utilization.0 > c {
                            e.most_used_utilization = Percentage(c);
                            e.most_used_cell_x = x;
                            e.most_used_cell_y = z;
                        }
                    }
                }
                any = true;
            }
            if any && 1.0f32 > grid_get(&g50, x, z) {
                grid_set(&g50, x, z, 1.0f32);
            }
        }
    }

    /// Records one network cell's statistic for type k: adds the value to the sum, counts values above 1.0, and tracks the maximum with its cell. A u16 counter is kept per type. Special cells use their own separate accumulators.
    fn create_maps_stats(&self, k: usize, special: bool, x: i32, z: i32, t: f32) {
        let mut s = self.work_stats.borrow_mut();
        if special {
            s.bridge_row.mean_congestion += t;
            self.put_cell_count_special(self.cell_count_special().wrapping_add(1));
            if t > f32::from_bits(self.max_congestion_special_bits()) {
                self.put_max_congestion_special_bits(t.to_bits());
                s.bridge_row.worst_cell_x = x;
                s.bridge_row.worst_cell_y = z;
                s.bridge_row.worst_congestion = t;
            }
            if t > 1.0f32 {
                s.bridge_row.congested_tiles = s.bridge_row.congested_tiles.wrapping_add(1);
            }
            s.bridge_tiles = s.bridge_tiles.wrapping_add(1);
        } else {
            s.network_rows[k].mean_congestion += t;
            if k == 0 {
                self.put_cell_count_type0(self.cell_count_type0().wrapping_add(1));
            } else {
                let mut c = self.cell_counts_by_type.borrow_mut();
                c[k - 1] = c[k - 1].wrapping_add(1);
            }
            let max = if k == 0 { s.value_23c } else { self.max_congestion_by_type.borrow()[k - 1] };
            if t > max {
                if k == 0 {
                    s.value_23c = t;
                } else {
                    self.max_congestion_by_type.borrow_mut()[k - 1] = t;
                }
                s.network_rows[k].worst_cell_x = x;
                s.network_rows[k].worst_cell_y = z;
                s.network_rows[k].worst_congestion = t;
            }
            if t > 1.0f32 {
                s.network_rows[k].congested_tiles = s.network_rows[k].congested_tiles.wrapping_add(1);
            }
            s.tile_counts[k] = s.tile_counts[k].wrapping_add(1);
        }
    }

    /// Finishes the map build: divides each type's sums by its count (a zero count leaves the sum undivided) and stores the averages, along with the special averages, the transit-cost averages and the u16 counts. Then updates the road and mass-transit budgets, and moves the staged accident list into the active list, leaving the staging list empty.
    fn finish_create_maps(&self) {
        {
            let mut s = self.work_stats.borrow_mut();
            let mut d = self.traffic_stats.borrow_mut();
            for k in 0..13 {
                let n = if k == 0 { self.cell_count_type0() } else { self.cell_counts_by_type.borrow()[k - 1] };
                if n != 0 {
                    s.network_rows[k].mean_congestion /= n.to_f32_lossy();
                }
                d.network_rows[k] = s.network_rows[k];
            }
            let n = self.cell_count_special().cast_unsigned();
            if n != 0 {
                s.bridge_row.mean_congestion /= n.to_f32_lossy();
            }
            d.bridge_row = s.bridge_row;
            for k in 0..12 {
                let n = s.station_stats[k].station_count;
                if n != 0 {
                    s.station_stats[k].mean_utilization =
                        Percentage(s.station_stats[k].mean_utilization.0 / f32::from(n));
                }
                d.station_stats[k] = s.station_stats[k];
            }
            for k in 0..13 {
                let v = s.tile_counts[k];
                d.tile_counts[k] = v;
                self.set_transit_count(k, u32::from(v));
            }
        }
        self.update_roads_budget();
        self.update_mass_transit_budget();
        let v = self.potential_accidents_building.borrow().clone();
        *self.potential_accidents.borrow_mut() = v;
        self.potential_accidents_building.borrow_mut().clear();
    }

    /// Builds the finish-trip map in time slices. At the start it reads the grid data of the trip-length map and the lot manager. For each lot (timer checked before each; timeout returns false; no owner or the end returns true) it clears a flag bit and records the lot's location. For zone 8 or 9 lots without road access, the value comes from the travel designate cell or, failing that, from the search, and is applied to the whole bounding rectangle of the lot.
    pub fn work_on_finish_trip_map(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        let mut timed = TimedLoop::start(&TIMER_HISTORY_FINISH_TRIP_MAP);
        let g70_rc = self.trip_length_map.borrow().clone().expect("+0x70 null (the original crashes)");
        let g70 = g70_rc.get_grid_data();
        let lm = ctx().try_lot_manager();
        loop {
            if timed.due() && timer.is_time_up() {
                return false;
            }
            let lot = {
                let it = self.lot_iterator.borrow().clone().expect("+0xb48 null (the original crashes)");
                // No list or at the end: done.
                let Some(v) = it.next_value() else { return true };
                v.0
            };
            lot.set_flags(lot.get_flags() & !0x80);
            let (mut x, mut z) = (0i32, 0i32);
            lot.get_location(&mut x, &mut z);
            self.put_current_source_x(x.trunc::<u16>());
            self.put_current_source_z(z.trunc::<u16>());
            let zone = lot.get_zone_type();
            if zone | 1 != 9 || lot.has_road_access() {
                continue;
            }
            let value = if let Some(d) = lot.get_travel_designate() {
                let (mut dx, mut dz) = (0i32, 0i32);
                d.get_location(&mut dx, &mut dz);
                grid_get(&g70, dx, dz)
            } else {
                let (mut lx, mut lz) = (0i32, 0i32);
                lot.get_location(&mut lx, &mut lz);
                self.finish_trip_map_search(&lot, zone, lx, lz, lm.as_ref(), &g70)
            };
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            lot.get_bounding_rect(&mut r);
            for cx in r.x1..=r.x2 {
                for cz in r.y1..=r.y2 {
                    grid_set(&g70, cx, cz, value);
                }
            }
        }
    }

    /// Searches outward from a lot without road access for the nearest lot in the same zone that has road access, and returns the value of its cell. It tries the four directions at growing distances, wrapping the direction after the fourth and increasing the distance. A cell outside the map bounds, with no lot, or in another zone drops that direction. The lot itself or one without road access is passed over. Returns 0 when no direction finds anything.
    fn finish_trip_map_search(
        &self,
        lot: &Rc<dyn LotInterface>,
        zone: i32,
        lx: i32,
        lz: i32,
        lm: Option<&Rc<dyn LotManager>>,
        g70: &[Vec<std::cell::Cell<u8>>],
    ) -> u8 {
        let (mut mask, mut dir, mut dist) = (0xfu8, 3u8, 0u8);
        loop {
            dir = dir.wrapping_add(1);
            if dir == 4 {
                dir = 0;
                dist = dist.wrapping_add(1);
            }
            if (mask >> dir) & 1 == 0 {
                continue;
            }
            let nx = lx.wrapping_add(K_DX[dir as usize].wrapping_mul(i32::from(dist)));
            let nz = lz.wrapping_add(K_DZ[dir as usize].wrapping_mul(i32::from(dist)));
            let mut off = true;
            if !(self.min_cell_x() > nx
                || self.min_cell_z() > nz
                || self.max_cell_x_2f0.get() < nx
                || self.max_cell_z_2f4.get() < nz)
            {
                let lm = lm.expect("SL::spLotManager null (the original crashes)");
                if let Some(other) = lm.get_lot(nx, nz, false)
                    && other.get_zone_type() == zone
                {
                    if std::ptr::addr_eq(Rc::as_ptr(&other), Rc::as_ptr(lot)) || !other.has_road_access() {
                        off = false;
                    } else {
                        return grid_get(g70, nx, nz);
                    }
                }
            }
            if off {
                mask &= !(1u8 << dir);
            }
            if mask == 0 {
                return 0;
            }
        }
    }

    /// Runs the sim-cycle state machine in time slices. First it processes pending intersection data, then the current state's work. When that work finishes it moves to the next state and prepares it, then returns true; unfinished work returns false. A local timer is started but never read; its start still reads the clock.
    pub fn work_on_sim_cycle(&self, timer: &::av_lib::limit_timer::LimitTimer) -> bool {
        crate::land_value_simulator::idle_rz_timer_start();
        if self.intersection_dirty() != 0 {
            self.update_intersection_data(
                self.intersection_min_x(),
                self.intersection_min_z(),
                self.intersection_max_x(),
                self.intersection_max_z(),
            );
            self.put_intersection_dirty(0);
        }
        let done = match self.sim_cycle_state().cast_unsigned() {
            0 => {
                self.work_on_start_recalc(timer);
                true
            }
            2 => self.work_on_create_maps(timer),
            3 => {
                // Multiplies each transit switch's float value by the traffic scale factor.
                let k = self.traffic_scale();
                for (_, t) in self.transit_switches.borrow_mut().iter_mut() {
                    t.traffic_load_bits = (k * f32::from_bits(t.traffic_load_bits)).to_bits();
                }
                true
            }
            4 => self.work_on_create_final_map(timer),
            5 => self.work_on_clear_trip_destinations(timer),
            6 => self.work_on_reduce_edge_densities(timer),
            7 => {
                self.work_on_dump_edge_densities(timer);
                true
            }
            8 => {
                self.work_on_final_calculations(timer);
                true
            }
            10 => self.work_on_refresh_commute_map(timer),
            11 => {
                self.work_on_update_neighbor_connections(timer);
                true
            }
            12 => {
                self.update_subnetworks();
                true
            }
            13 => self.work_on_update_subnetwork_info(timer),
            15 => self.work_on_finish_trip_map(timer),
            16 => self.work_on_confirm_trips(timer),
            17 => self.work_on_re_route_trips(timer),
            18 => self.work_on_full_trips(timer),
            19 => self.work_on_ferry_routes(timer),
            _ => true,
        };
        if !done {
            return false;
        }
        self.enter_sim_cycle_state();
        true
    }

    /// Prepares the next sim-cycle state and clears the data that state starts from.
    fn enter_sim_cycle_state(&self) {
        let cur = self.sim_cycle_state().cast_unsigned();
        // A saved state outside the table restarts the cycle instead of indexing past it.
        let mut next = K_NEXT_STATE.get(cur as usize).copied().unwrap_or(0);
        if cur == 10 && self.byte_a6() == 0 {
            next = 13;
        }
        self.put_sim_cycle_state(next.cast_signed());
        let scan = || {
            reset_scanning_iterator(
                self.scanning_iterator.borrow_mut().as_mut().expect("+0xa38 null (the original crashes)"),
            );
        };
        match next {
            16..=18 => {
                self.traffic_source_iterator.borrow().as_ref().expect("+0xb50 null (the original crashes)").reset();
                self.put_current_source_x(0);
                self.put_current_source_z(0);
                self.put_need_next_source(1);
                self.put_path_search_state(0);
                if next == 18 {
                    let mut v = self.mode_stats_5a8.borrow_mut();
                    v.clear();
                    v.resize(9, 0);
                }
            }
            1 | 15 => {
                if let Some(it) = self.lot_iterator.borrow().as_ref() {
                    it.reset();
                }
                self.put_current_source_x(0);
                self.put_current_source_z(0);
                self.put_need_next_source(1);
            }
            2 => {
                scan();
                {
                    let mut s = self.work_stats.borrow_mut();
                    s.network_rows = [TrafficStatsRow::default(); 13];
                    s.value_23c = -1.0;
                    s.bridge_row = TrafficStatsRow::default();
                    for e in &mut s.station_stats {
                        e.mean_utilization = Percentage(0.0);
                        e.most_used_utilization = Percentage(f32::from_bits(0x3f81_47ae));
                        e.most_used_cell_x = 0;
                        e.most_used_cell_y = 0;
                        e.station_count = 0;
                    }
                    s.tile_counts = [0; 13];
                    s.bridge_tiles = 0;
                }
                *self.max_congestion_by_type.borrow_mut() = [-1.0; 12];
                self.put_max_congestion_special_bits((-1.0f32).to_bits());
                self.put_cell_count_type0(0);
                *self.cell_counts_by_type.borrow_mut() = [0; 12];
                self.put_cell_count_special(0);
                self.grid_u8_60.borrow().as_ref().expect("+0x60 null (the original crashes)").set_tract_values(0);
            }
            4 => {
                scan();
                let src = self.grid_u8_60.borrow().clone().expect("+0x60 null (the original crashes)");
                let dst = self.commercial_traffic_map.borrow().clone().expect("+0x58 null (the original crashes)");
                if !Rc::ptr_eq(&src, &dst) {
                    dst.assign_grid_data(&*src);
                }
            }
            5 | 6 | 10 => {
                if next == 10 {
                    self.put_commute_count_0(0);
                    self.put_commute_count_1(0);
                    self.put_commute_counts_2_3(0);
                }
                scan();
            }
            13 => {
                let n = self.next_subnetwork_id() as usize;
                {
                    let mut v = self.subnetwork_infos.borrow_mut();
                    v.clear();
                    v.resize(n, SubnetworkInfo::default());
                }
                scan();
            }
            14 => {
                // Pops the head: copies the next link into the head slot and clears the flag byte.
                let mut b = self.boundary_iterator.borrow_mut();
                let b = b.as_mut().expect("+0xb60 null (the original crashes)");
                b.cur_x = b.rect.left;
                b.cur_z = b.rect.top;
                b.state = 0;
            }
            19 => {
                let mut total = 0i32;
                for t in self.ferry_terminals.borrow_mut().iter_mut() {
                    let v = t.use_count_cur;
                    t.use_count_prev = v;
                    t.use_count_cur = 0;
                    total = total.wrapping_add(i32::from(v));
                    t.needs_routing = 1;
                    for l in &mut t.terminal_links {
                        l.use_forward_prev = l.use_forward_cur;
                        l.use_back_prev = l.use_back_cur;
                        l.use_forward_cur = 0;
                        l.use_back_cur = 0;
                    }
                    for l in &mut t.neighbor_links {
                        l.use_forward_prev = l.use_forward_cur;
                        l.use_back_prev = l.use_back_cur;
                        l.use_forward_cur = 0;
                        l.use_back_cur = 0;
                    }
                }
                self.put_value_5c0(total);
                self.ferry_neighbor_cells.borrow_mut().clear();
                let ns = ctx().neighbors_sim();
                let mut conns = Vec::new();
                ns.get_connections_of_type(NeighborsSimulator_ConnectionType(9), &mut conns);
                for c in &conns {
                    let (mut x, mut z) = (0i32, 0i32);
                    c.get_connection_cell(&mut x, &mut z);
                    self.ferry_neighbor_cells.borrow_mut().push(GridPoint { x, y: z });
                }
                self.put_ferry_outer_index(0);
                self.put_ferry_route_state(0);
            }
            _ => {}
        }
    }

    /// Runs the daily simulation under a 4 ms time budget (live decoupled runs may cap it, see [`set_live_slice_budget_us`]). On a new day, on day 1 it sets two stored totals from the sums. Every N days (N from a stored value) it gives each lot in the current key's list a random value from 0 to 99 and advances the key. Then it runs the sim-cycle work until the budget is spent, with trip counts handled in states 16..18.
    pub fn do_daily_simulation(&self) -> bool {
        // Starts the budget timer: 4 ms, or the live frame's cap when one is set (never in deterministic runs).
        let timer = ::av_lib::limit_timer::LimitTimer::start_ms(daily_slice_ms(
            live_slice_budget_us(),
            framework::clock::deterministic(),
        ));
        let sim = ctx().simulator();
        let mut day = 0i32;
        sim.get_sim_date_fields(None, None, Some(&mut day), None, None);
        if self.last_day() != day {
            self.put_last_day(day);
            if day == 1 {
                let b = self.mass_transit_budget.borrow().clone().expect("+0x8d8 null (the original crashes)");
                b.get_line_item(2)
                    .expect("item 2 null (the original crashes)")
                    .set_income(cvtt_f32_i64(self.daily_income_passengers()));
                let b = self.road_budget.borrow().clone().expect("+0x8d0 null (the original crashes)");
                b.get_line_item(5)
                    .expect("item 5 null (the original crashes)")
                    .set_income(cvtt_f32_i64(self.daily_income_transit_switch()));
                self.put_last_monthly_income(self.daily_income_passengers() + self.daily_income_transit_switch());
            }
            let n = sim.get_sim_date_number().cast_unsigned();
            if n.is_multiple_of(self.days_per_year().checked_div(self.lot_bucket_count()).unwrap_or(0)) {
                let lm = ctx().lot_manager();
                let key = self.trip_counter(6).cast_unsigned();
                let pts = self.lots_by_traffic_bucket.borrow().get(&key).cloned().unwrap_or_default();
                for p in pts {
                    if let Some(lot) = lm.get_lot(i32::from(p.x), i32::from(p.y), false) {
                        let r =
                            self.random.borrow_mut().as_mut().expect("+0x880").random_uint32_uniform(100).trunc::<u8>();
                        if let Some(h) = lot.as_property_holder() {
                            ::av_lib::property::PropertyHelp::set_property_value_uint8(&*h, PROP_LOT_TRAFFIC_RANDOM, r);
                        }
                    }
                }
                let k = (self.trip_counter(6).cast_unsigned()).wrapping_add(1);
                self.put_trip_counter(6, if k == self.lot_bucket_count() { 0 } else { k.cast_signed() });
            }
        }
        if timer.is_time_up() {
            return false;
        }
        let c = |i: usize| self.trip_counter(i).cast_unsigned();
        let set = |i: usize, v: u32| self.put_trip_counter(i, v.cast_signed());
        loop {
            let ok = self.work_on_sim_cycle(&timer);
            let st = self.sim_cycle_state().cast_unsigned();
            if !ok {
                if st.wrapping_sub(16) <= 2 && c(1) < c(7) {
                    let n = c(1).wrapping_add(1);
                    if c(0) < c(2).wrapping_mul(n) / c(7) {
                        return false;
                    }
                    set(1, n);
                    return true;
                }
                return false;
            }
            match st {
                16 => {
                    set(2, c(11));
                    set(7, if c(11) < 20 { 1 } else { c(11) / 20 });
                    set(0, 0);
                    set(1, 0);
                    set(12, 0);
                    set(13, 0);
                    set(14, 0);
                    for i in 17..24 {
                        set(i, 0);
                    }
                }
                2 | 11 => return true,
                17 => {
                    set(2, c(12));
                    set(7, if c(12) < 18 { 1 } else { c(12) / 18 });
                    set(0, 0);
                    set(1, 0);
                    set(15, 0);
                    return true;
                }
                18 => {
                    set(2, c(13));
                    set(7, if c(13) < 18 { 1 } else { c(13) / 18 });
                    set(0, 0);
                    set(1, 0);
                    set(11, 0);
                    return true;
                }
                _ => {}
            }
            if timer.is_time_up() {
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests_state_cycle_and_keys;

// ---------------------------------------------------------------------------------------------
// R-O0-11i
// ---------------------------------------------------------------------------------------------

/// Bit masks for the four borders: a 4-bit pattern shifted left by the border index.
pub const K_PRIOR_BIT_FLAGS: [u16; 4] = [0x1111, 0x2222, 0x4444, 0x8888];

/// The vector<uint32> property of a lot's sub-networks (`movl $0x2a4f9c74, %esi` in `AreLotsConnected`,
/// `GetConnected`*Count and `GetSubnetworksForLot`).
pub const PROP_LOT_SUBNETWORKS: u32 = 0x2a4f_9c74;

/// Reads the connected destination count for index i, which must be 0..=3. A negative index is invalid and panics.
fn subnetwork_destinations(info: &SubnetworkInfo, i: i32) -> u32 {
    match i {
        0..=3 => info.trip_capacities[i.wrap::<usize>()],
        -1 => 0,
        -2 => info.populations_by_key.len().trunc::<u32>(),
        _ => panic!("GetConnectedDestinationCount: index {i} reads std::map pointers"),
    }
}

impl TrafficSimulator {
    /// Maps a point just outside the city to the edge it crosses. Exactly one coordinate must be out of range (x outside 0..64, or z outside 0..68): x below 0 gives edge 0, x above the range gives edge 2, z below 0 gives edge 1, z above the range gives edge 3. If both or neither are outside, returns -1 and leaves the outputs unchanged.
    pub fn get_neighbor_connection_inner_cell(&self, x: i32, z: i32, ox: &mut i32, oz: &mut i32) -> i32 {
        let x_out = x < 0 || self.max_cell_x() < x;
        if z < 0 {
            if x_out {
                return -1;
            }
            *ox = x;
            *oz = z;
        } else {
            if !((self.max_cell_z() < z) ^ x_out) {
                return -1;
            }
            *ox = x;
            *oz = z;
            if x_out {
                if x < 0 {
                    *ox = 0;
                    return 0;
                }
                *ox = self.max_cell_x();
                return 2;
            }
        }
        if z < 0 {
            *oz = 0;
            return 1;
        }
        *oz = self.max_cell_z();
        3
    }

    /// Cost of entering a transit switch. Missing entries are created empty. The congestion is field 8 divided by field 16. Below 5, the cost is the congestion curve value times field 12 times field 0x8c8; otherwise it is the sentinel 1.7014117e38.
    pub fn transit_switch_entry_cost(&self, id: u32) -> f32 {
        let (congestion, cost_factor) = {
            let mut m = self.transit_switches.borrow_mut();
            let ts = m.get_or_insert_with(id, TransitSwitch::default);
            (divss_x86(f32::from_bits(ts.traffic_load_bits), ts.capacity), ts.entry_cost_factor)
        };
        if congestion < 5.0 {
            let r = CONGESTION_TO_INVERSE_SPEED_CURVE.with(|c| curve_output(&c.borrow(), congestion));
            return r * cost_factor * self.transit_switch_entry_cost_value();
        }
        f32::from_bits(0x7eff_ffff)
    }

    /// Finds the ferry route between two tiles. If end 1 is outside the city, it uses end 2's terminal and the link keyed to end 1, and returns the reverse route. Otherwise it uses end 1's terminal: if end 2 is outside, it links to end 2 and returns that route; if end 2 is inside with no terminal, it uses the second link keys; with a terminal, it finds the link whose key is the other's packed x/z and returns that route. Returns an owned copy of the route.
    fn ferry_route_between_tiles(&self, first_x: i32, first_z: i32, second_x: i32, second_z: i32) -> Option<Vec<u8>> {
        let in_city = |x: i32, z: i32| {
            !(self.min_cell_x() > x
                || self.min_cell_z() > z
                || self.max_cell_x_2f0.get() < x
                || self.max_cell_z_2f4.get() < z)
        };
        let list = self.ferry_terminals.borrow();
        if !in_city(first_x, first_z) {
            let key = self.cell_key(second_x, second_z);
            let i = *self.ferry_by_second_end.borrow().get(&key)?;
            for l in &list[i].neighbor_links {
                if i32::from(l.conn_x) == first_x && i32::from(l.conn_z) == first_z {
                    return Some(l.route_back.clone());
                }
            }
            return None;
        }
        let key = self.cell_key(first_x, first_z);
        let i = *self.ferry_by_first_end.borrow().get(&key)?;
        if !in_city(second_x, second_z) {
            for l in &list[i].neighbor_links {
                if i32::from(l.conn_x) == second_x && i32::from(l.conn_z) == second_z {
                    return Some(l.route_forward.clone());
                }
            }
            return None;
        }
        let key2 = self.cell_key(second_x, second_z);
        let j = self.ferry_by_second_end.borrow().get(&key2).copied();
        match j {
            None => {
                for l in &list[i].neighbor_links {
                    if i32::from(l.edge_x) == second_x && i32::from(l.edge_z) == second_z {
                        return Some(l.route_forward.clone());
                    }
                }
                None
            }
            Some(j) => {
                let k = self.end_key(&list[j].end_cells, 0);
                for l in &list[i].terminal_links {
                    if l.other_key == k {
                        return Some(l.route.clone());
                    }
                }
                None
            }
        }
    }

    /// Sets up the path finder for a lot. With no trips it returns 0. Otherwise it sums the trip counts by category into three accounts, where the first maximum wins. The type of the first trip selects: 0 to 2 are car or pedestrian (travel type 463 outside the city, 3 inside), using the initial cost from the larger account; 3 sets flag 1 and uses travel type 48; anything else returns 0.
    fn setup_path_finder_for_lot_impl(
        &self,
        pf: Option<&Rc<dyn PathFinderInterface>>,
        lot: Option<&Rc<dyn LotInterface>>,
    ) -> i32 {
        let (Some(pf), Some(lot)) = (pf, lot) else { return 0 };
        let src = lot.as_traffic_source().expect("AsTrafficSource null (the original crashes)");
        let list = src.get_trip_data_list();
        if list.borrow().is_empty() {
            src.update_traffic_volume();
            if list.borrow().is_empty() {
                return 0;
            }
        }
        let mut counts = [0u32; 3];
        for td in list.borrow().iter() {
            let i = td.byte_35 as usize;
            counts[i] = counts[i].wrapping_add(td.value_30);
        }
        let mut best = 0usize;
        for i in 1..3 {
            if counts[i] > counts[best] {
                best = i;
            }
        }
        let ty = list.borrow()[0].byte_34;
        pf.set_start_rect(src.get_source_cells());
        pf.clear_all_flags();
        pf.clear_all_travel_type_flags();
        pf.set_starting_cost_array(None);
        pf.set_max_trip_length(self.trip_scale());
        pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(0 as _));
        pf.clear_all_destination_flags();
        pf.set_destination_flag(PathFinder_DestinationFlag(1u32.wrapping_shl(u32::from(ty)) as _));
        match ty {
            0..=2 => {
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(463 as _), false);
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(3 as _), true);
                match best {
                    0 => pf.set_starting_cost_array(Some(&*self.initial_costs_f04.borrow())),
                    2 => pf.set_starting_cost_array(Some(&*self.initial_costs_ee0.borrow())),
                    _ => pf.set_starting_cost_array(Some(&*self.initial_costs_f28.borrow())),
                }
                1
            }
            3 => {
                pf.set_flag(PathFinder_TripSettings(1 as _));
                pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(48 as _), true);
                1
            }
            _ => 0,
        }
    }

    /// Shared body of the subnetworks-in-rectangle and subnetworks-in-region queries. For each cell of the inclusive rectangle that the predicate accepts and that lies in the valid range, it collects the non-zero sub-network ids from the four edges of network 1's info into a set. The output follows the set's iteration order.
    fn collect_subnetworks(&self, r: &GridRect<i32>, inside: impl Fn(i32, i32) -> bool, out: &mut Vec<u32>) {
        let mut set: UnorderedSet<u32> = UnorderedSet::new();
        if r.x1 <= r.x2 {
            let mut x = r.x1;
            loop {
                if r.y1 <= r.y2 {
                    let mut z = r.y1;
                    loop {
                        if inside(x, z)
                            && self.min_cell_x() <= x
                            && self.min_cell_z() <= z
                            && self.max_cell_x_2f0.get() >= x
                            && self.max_cell_z_2f4.get() >= z
                            && let Some(ni) = self.get_network_info(1, x, z)
                        {
                            let n = ni.borrow();
                            for e in 0..4 {
                                let id = u32::from(subnet_of(&n, e));
                                if id != 0 {
                                    set.insert(id);
                                }
                            }
                        }
                        if z >= r.y2 {
                            break;
                        }
                        z += 1;
                    }
                }
                if x >= r.x2 {
                    break;
                }
                x += 1;
            }
        }
        out.clear();
        out.extend(set.iter().copied());
    }
}

// ---------------------------------------------------------------------------------------------
// T-Sim-01: UpdateSubnetworkInfo, CheckForAccident e UpdateIntersectionData.
// ---------------------------------------------------------------------------------------------

/// Message id of the traffic-accident message.
pub const MSG_TRAFFIC_ACCIDENT: u32 = <msg::TrafficAccident as MessageId>::ID;

/// sTimerHistoryUpdateSubnetworkInfo: a guarded local static (1024 on first use), adapted by
/// [`TimedLoop`]'s drop.
static TIMER_HISTORY_UPDATE_SUBNETWORK_INFO: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory::new();

/// The visible area (x1, z1, x2, z2, in meters), the view rect of the view utilities.
fn view_visible_area() -> [f32; 4] {
    let r = ctx().view_utilities().view_rect();
    [r.x1, r.y1, r.x2, r.y2]
}

/// Posts the traffic-accident message to the back of the queue, with the cell's x and z (sign-extended) as its two data values.
fn post_accident_message(ms2: &dyn MessageServer2Interface, x: i32, z: i32) {
    let m: MessageRef = framework::message2::StandardMessage::with_type(MSG_TRAFFIC_ACCIDENT);
    m.set_data(1, i64::from(x).cast_unsigned());
    m.set_data(2, i64::from(z).cast_unsigned());
    ms2.message_post(&m, false);
}

/// The viewport of the original's era (2003): the frequency its accident tuning was balanced for.
const CLASSIC_VIEWPORT_PIXELS: f32 = 1024.0 * 768.0;

/// How many 1024x768 screens the viewport holds (at least 1). At a given zoom a pixel covers the same ground, so the visible area, and with it the number of intersections accidents can be picked from, grows with the viewport's pixel count. Invalid sizes (<= 0) give 1.
pub fn port_viewport_accident_scale(viewport_w: i32, viewport_h: i32) -> f32 {
    if viewport_w <= 0 || viewport_h <= 0 {
        return 1.0;
    }
    ((viewport_w.to_f32_lossy() * viewport_h.to_f32_lossy()) / CLASSIC_VIEWPORT_PIXELS).max(1.0)
}

/// Exists only in Avenue: the per-intersection probability that keeps the chance of an accident per
/// check what it was on a 1024x768 screen when `area_scale` times as many intersections are
/// visible: `1 - (1 - p')^(scale * N) == 1 - (1 - p)^N` for `p' = 1 - (1 - p)^(1 / scale)`. `p`
/// unchanged for `area_scale <= 1`, `p <= 0` and `p >= 1`. The power is the `x86_64` libm's `powf`
/// (`framework::x86_libm`), so the result has the same bits on every host.
pub fn port_scale_accident_probability(p: f32, area_scale: f32) -> f32 {
    if area_scale <= 1.0 || p <= 0.0 || p >= 1.0 {
        return p;
    }
    1.0 - framework::x86_libm::powf(1.0 - p, 1.0 / area_scale)
}

/// Exists only in Avenue: the switch of the live-play accident normalization of `CheckForAccident`,
/// live-play accident rule. Off by default, and with `AVENUE_CLASSIC_ACCIDENTS` set.
pub fn port_live_accidents_enabled() -> bool {
    static CLASSIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let classic = *CLASSIC.get_or_init(|| std::env::var_os("AVENUE_CLASSIC_ACCIDENTS").is_some());
    resolve_live_accidents(false, classic)
}

/// The rule of [`port_live_accidents_enabled`]: on only with the fix on and without the classic switch.
fn resolve_live_accidents(fix: bool, classic: bool) -> bool {
    fix && !classic
}

#[cfg(test)]
mod tests_accident_viewport;

/// The network occupant held in the tile info's first field.
fn tile_info_occupant(info: &Rc<TrafficNetworkMap_TileInfo>) -> Option<Rc<dyn NetworkOccupantInterface>> {
    info.network_occupant()
}

/// Creates an accident on the occupant by calling the traffic-automata manager's accident routine on the object the vehicle manager returns, reached through its traffic-manager part.
fn create_accident_on(vm: &Rc<dyn AutomataManagerInterface>, occ: &Rc<dyn OccupantInterface>, radius: i32, time: u32) {
    // The accident routine is called without a type check; receiving any other type would break an invariant.
    let v = ::av_automata::vehicle::vehicle_manager_behind(vm).expect("GetVehicleManager is not a cSC4VehicleManager");
    v.traffic.create_accident(occ, radius, time);
}

/// Floors a float using the magic-number rounding trick: rounds v - 0.5, then adds 1 when the rounded value plus one equals v exactly. NaN keeps the rounded result.
fn floor_magic(v: f32) -> i32 {
    let r = round_magic(v + -0.5f32);
    let up = r.wrapping_add(1);
    if v == up.to_f32_lossy() { up } else { r }
}

/// ceil by the magic number: r = round(v + 0.5); r - 1 when (float)(r - 1) == v.
fn ceil_magic(v: f32) -> i32 {
    let r = round_magic(v + 0.5f32);
    let dn = r.wrapping_sub(1);
    if v == dn.to_f32_lossy() { dn } else { r }
}

#[cfg(test)]
mod tests_transit_switch_query;

#[cfg(test)]
mod tests_iface_records;

#[cfg(test)]
mod tests_dynamic_limit_timer;

#[cfg(test)]
mod tests_live_slice_cap {
    use super::*;

    #[test]
    fn deterministic_mode_ignores_the_cap() {
        assert_eq!(daily_slice_ms(1500, true), 4.0);
        assert_eq!(daily_slice_ms(0, true), 4.0);
    }

    #[test]
    fn live_mode_honors_the_cap_and_defaults_to_four_ms() {
        assert_eq!(daily_slice_ms(0, false), 4.0, "unset: the default");
        assert_eq!(daily_slice_ms(1500, false), 1.5);
        assert_eq!(daily_slice_ms(2500, false), 2.5);
        assert_eq!(daily_slice_ms(9000, false), 4.0, "never above the default");
    }

    #[test]
    fn the_setter_round_trips() {
        set_live_slice_budget_us(1800);
        assert_eq!(live_slice_budget_us(), 1800);
        set_live_slice_budget_us(0);
        assert_eq!(live_slice_budget_us(), 0);
    }
}

/// Carpool Incentive's travel-strategy adjustment.
#[cfg(test)]
mod tests_carpool_incentive {
    use super::*;

    /// The tuning's bases (Traffic Simulator exemplar 0x4953e8a3..0x4953e8a6, `SimCity_1.dat)`:
    /// freight, then $, $$, $$$ (transit preferred, car preferred, fastest).
    const BASE: [[u8; 3]; 4] = [[0, 0, 100], [80, 20, 0], [30, 0, 70], [10, 80, 10]];

    /// The original skips an enacted ordinance without 0x8a612fee: Carpool Incentive does nothing.
    #[test]
    fn b0422_original_carpool_has_no_adjustment() {
        assert_eq!(community_ordinance_travel_strategy(ORDINANCE_CARPOOL_INCENTIVE), None);
    }

    /// The enacted ordinance cuts car traffic to ceil(0.8 * volume) in the original; without it the volume is unchanged.
    #[test]
    fn b0422_original_carpool_cuts_car_volume_by_a_fifth() {
        assert_eq!(carpool_car_volume(10.0, true), 8.0);
        assert_eq!(carpool_car_volume(9.0, true), 8.0);
        assert_eq!(carpool_car_volume(10.0, false), 10.0);
    }

    /// Stacked ordinance values are clamped to the range [0, 100].
    #[test]
    fn stacked_adjustments_stay_in_range() {
        let mut ts = BASE;
        for _ in 0..30 {
            apply_ordinance_travel_strategy(&mut ts, &CARPOOL_INCENTIVE_TRAVEL_STRATEGY);
        }
        assert_eq!(ts[1], [100, 0, 0]);
        assert_eq!(ts[3], [100, 0, 10]);
    }
}

#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_pure_helpers;

#[cfg(test)]
mod tests_corrupt_state_guards {
    use super::*;

    fn terminal(a: u16) -> FerryTerminal {
        FerryTerminal { end_cells: [a, 0, a, 1], ..Default::default() }
    }

    /// Bulldozing the terminal that the route state machine is currently routing resets the machine, so state 1/2
    /// never indexes a terminal past the end of the list.
    #[test]
    fn erasing_the_terminal_being_routed_resets_the_route_state() {
        let t = TrafficSimulator::new();
        t.ferry_terminals.borrow_mut().extend([terminal(1), terminal(2)]);
        t.put_ferry_outer_index(1);
        t.put_ferry_route_state(1);
        t.erase_ferry_terminal(1);
        assert_eq!(t.ferry_route_state(), 0);
        assert_eq!(t.ferry_outer_index(), 1);
        assert_eq!(t.ferry_terminals.borrow().len(), 1);
    }

    /// Erasing a terminal before the one being routed keeps the machine running (indexes just shift down).
    #[test]
    fn erasing_an_earlier_terminal_keeps_the_route_state() {
        let t = TrafficSimulator::new();
        t.ferry_terminals.borrow_mut().extend([terminal(1), terminal(2)]);
        t.put_ferry_outer_index(1);
        t.put_ferry_route_state(2);
        t.erase_ferry_terminal(0);
        assert_eq!(t.ferry_route_state(), 2);
        assert_eq!(t.ferry_outer_index(), 0);
    }

    /// A saved cycle state outside the 20-entry table restarts the cycle instead of panicking.
    #[test]
    fn out_of_range_cycle_state_restarts() {
        let t = TrafficSimulator::new();
        t.put_sim_cycle_state(200);
        t.enter_sim_cycle_state();
        assert_eq!(t.sim_cycle_state(), 0);
    }
}

#[cfg(test)]
mod tests_large_city_routing {
    use super::*;

    /// A city `size` cells wide with its cell records and every cell inside the map.
    fn sim_of_size(size: i32) -> Rc<TrafficSimulator> {
        let s = TrafficSimulator::new();
        s.put_cell_count_x(size);
        s.put_cell_count_z(size);
        s.put_min_cell_x(0);
        s.put_min_cell_z(0);
        s.max_cell_x_2f0.set(size - 1);
        s.max_cell_z_2f4.set(size - 1);
        s.alloc_cell_records();
        s
    }

    /// Behaviour: a cell coordinate keeps its low byte up to 256 cells (the byte the vanilla game stores) and nine bits
    /// above, so a lot at column 300 of a 512-cell city is filed under column 300.
    #[test]
    fn cell_coordinates_keep_the_city_bits() {
        let small = sim_of_size(256);
        assert_eq!(
            [small.cell_coord(0), small.cell_coord(255), small.cell_coord(256), small.cell_coord(-1)],
            [0, 255, 0, 255]
        );
        let big = sim_of_size(512);
        assert_eq!([big.cell_coord(300), big.cell_coord(511), big.cell_coord(512)], [300, 511, 0]);
    }
}
