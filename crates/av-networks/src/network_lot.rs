//! The network lot manager's AddRef/Release stay as `framework::refcount::` calls and keep a real count, because the observable reference counts of configurations and effects are recorded by the frozen test fixtures.
use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use ::av_lib::cell_key::CellKey;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::{LazyLock, Mutex};

use av_iface::*;
use framework::libcxx::{ByAddress, UnorderedMap, UnorderedSet};
use framework::random::RandomSuper;

use crate::lot_configuration::{LotConfiguration, LotConfigurationObject};
use crate::network_placement_utils::NetworkORFilter;

/// Salt `XORed` into the seed of `sRandom`.
pub const NETWORK_LOT_RANDOM_SALT: u32 = 0x8c09_c379;

/// `sRandom`, a random number generator.
/// Seeded lazily on first use or in [`global_init`]; the seed is the wall clock either way.
pub static RANDOM: LazyLock<Mutex<RandomSuper>> = LazyLock::new(|| {
    use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
    Mutex::new(RandomSuper::new(static_random_seed(local_now(), NETWORK_LOT_RANDOM_SALT)).game_static())
});

/// Module initialiser: sets the header constants (kept once where their types live), then seeds `sRandom` from the local time.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay builds its content
    /// ([`with_giant_replay_defer_network_lots`]).
    static PORT_GIANT_REPLAY_DEFER_NETWORK_LOTS: Cell<bool> = const { Cell::new(false) };
}

/// This exists only in Avenue: runs `f` as a giant city's first-open replay, while which the network lot manager only
/// collects the network cells its messages name ([`NetworkLotManager::do_message_impl`]) and updates nothing; the
/// replay then updates them all once ([`NetworkLotManager::flush_deferred_updates`]). A converted city's replay
/// posts one message for every piece, lot and zone it builds, and updating after each one walked the connected
/// avenues of the whole city again every time. The switch goes back to what it was when `f` returns or unwinds.
pub fn with_giant_replay_defer_network_lots<R>(f: impl FnOnce() -> R) -> R {
    /// Puts the switch back on drop, so a panicking replay never leaves it on for the city played next.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_DEFER_NETWORK_LOTS.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_DEFER_NETWORK_LOTS.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether the network lot manager only collects the cells to update: inside
/// [`with_giant_replay_defer_network_lots`], and never in deterministic runs.
pub fn giant_replay_defer_network_lots() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_DEFER_NETWORK_LOTS.with(Cell::get)
}

/// Network lot object, 40 bytes in size.
pub struct NetworkLot {
    /// Holds the lot's settings, as a shared pointer to `NetworkLotConfigurationInterface`.
    /// Declared first: the destructor releases it first.
    pub configuration: RefCell<Option<Rc<dyn NetworkLotConfigurationInterface>>>,
    /// Holds a shared pointer to `NetworkOccupantInterface`.
    pub network_occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    /// Plain-data state, see [`NetworkLotState`].
    pub(crate) st: RefCell<NetworkLotState>,
    ref_count: Cell<u32>,
}

/// Plain-data state of [`NetworkLot`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct NetworkLotState {
    /// The configuration id, loaded by Read and matched by Init.
    pub(crate) configuration_id: u32,
    /// Set when the lot is built from the next-piece configuration; the lot-update step skips such lots.
    pub(crate) from_next_piece: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NetworkLotState>();
};

impl NetworkLot {
    #[inline]
    pub(crate) fn configuration_id_get(&self) -> u32 {
        self.st.borrow().configuration_id
    }
    #[inline]
    pub(crate) fn configuration_id_set(&self, v: u32) {
        self.st.borrow_mut().configuration_id = v;
    }
    #[inline]
    pub(crate) fn from_next_piece_get(&self) -> bool {
        self.st.borrow().from_next_piece
    }
    #[inline]
    pub(crate) fn from_next_piece_set(&self, v: bool) {
        self.st.borrow_mut().from_next_piece = v;
    }
}

framework::concrete_slot!(NetworkLot);

impl NetworkLot {
    /// The fields as the network lot manager fills them (constructor inlined there).
    pub fn new(
        network_occupant: Option<Rc<dyn NetworkOccupantInterface>>,
        configuration: Option<Rc<dyn NetworkLotConfigurationInterface>>,
    ) -> Rc<Self> {
        let rc = {
            Rc::new(Self {
                configuration: RefCell::new(configuration),
                network_occupant: RefCell::new(network_occupant),
                st: RefCell::new(NetworkLotState { configuration_id: 0, from_next_piece: false }),

                ref_count: Cell::new(0),
            })
        };
        NetworkLot::publish_concrete(&rc);
        rc
    }

    /// Constructor the manager inlines: sets both pointers and the configuration id, zeroes the flag, and starts the reference count at 1.
    pub fn new_inline() -> Rc<Self> {
        let l = Self::new(None, None);
        l.ref_count.set(1);
        l
    }
}

// Dropping the lot releases its two held pointers: the later field first, then the earlier one.

thread_local! {
    /// `GetLotConfigurationObjectArray::lotConfigurationObjectArray`: the function-local empty
    /// vector (guarded, destroyed at exit).
    static EMPTY_OBJECT_ARRAY: Rc<Vec<Rc<LotConfigObject>>> = Rc::new(Vec::new());
}

/// The concrete face of the lot, used when casting the interface pointer back to the type; the interface answers no IID for it.
/// Unlike the original game, Rust has no `static_cast`, so this type answers a port-chosen IID and the casts request that IID.
impl framework::object::InterfaceId for NetworkLot {
    const IID: u32 = 0x5c4e_4c01;
}
framework::role_slot!(NetworkLot);

impl Object for NetworkLot {
    // The interface lookup returns this object for IIDs 1 and `0x89a5ba66`, plus the concrete face above.
    framework::interfaces! { NetworkLot {
        dyn Object,
        dyn NetworkLotInterface,
        struct NetworkLot,
    } }
}

impl NetworkLotInterface for NetworkLot {
    /// Returns the network occupant this lot holds.
    fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.network_occupant.borrow().clone()
    }
    /// Returns 0 when there is no configuration; otherwise the object count, computed as the array's byte size shifted right by 6 (divided by 64).
    fn get_lot_configuration_object_count(&self) -> u64 {
        match &*self.configuration.borrow() {
            None => 0,
            Some(c) => c.get_object_array().len() as u64,
        }
    }
    /// Returns the configuration's object array, or a shared empty array when there is no configuration.
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        match &*self.configuration.borrow() {
            Some(c) => c.get_object_array(),
            None => EMPTY_OBJECT_ARRAY.with(std::clone::Clone::clone),
        }
    }
}

/// `NetworkLotConfiguration` (sizeof 0xa0).
pub struct NetworkLotConfiguration {
    /// A list of configuration objects (each a [`LotConfigurationObject`]).
    pub objects: RefCell<Rc<Vec<Rc<LotConfigObject>>>>,
    /// Plain-data state, see [`NetworkLotConfigState`].
    pub(crate) st: RefCell<NetworkLotConfigState>,
    /// A string.
    pub name: RefCell<EngineString>,
    /// 8 bytes, zeroed.
    pub f48: u64,
    /// A list of bools, 16 x false (`IsLotCompatible`'s 4th argument).
    pub compatible_bits_60: RefCell<Vec<bool>>,
    /// A list of bools, 4 x false (`IsLotCompatible`'s 5th argument).
    pub compatible_bits_78: RefCell<Vec<bool>>,
}

/// Plain-data state of [`NetworkLotConfiguration`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct NetworkLotConfigState {
    pub(crate) id: u32,
    pub(crate) network_piece_id: i32,
    /// Four bytes, each `0x0f`: row `z % f58` of the cell mask, bit `x % f58`.
    pub(crate) cell_mask_rows: [u8; 4],
    /// 4, the mask period.
    pub(crate) mask_period: u8,
    /// Minimum area slope (f32).
    pub(crate) min_area_slope: f32,
    /// 64.0f (0x42800000), the maximum area slope.
    pub(crate) max_area_slope: f32,
    /// 15, the rotation mask.
    pub(crate) rotation_mask: u8,
    /// 1 needs the flip, 2 forbids it.
    pub(crate) flip_rule: u8,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NetworkLotConfigState>();
};

impl NetworkLotConfiguration {
    #[inline]
    pub fn id_get(&self) -> u32 {
        self.st.borrow().id
    }
    #[inline]
    pub fn id_set(&self, v: u32) {
        self.st.borrow_mut().id = v;
    }
    #[inline]
    pub fn network_piece_id_get(&self) -> i32 {
        self.st.borrow().network_piece_id
    }
    #[inline]
    pub fn network_piece_id_set(&self, v: i32) {
        self.st.borrow_mut().network_piece_id = v;
    }
    #[inline]
    pub fn cell_mask_rows_get(&self) -> [u8; 4] {
        self.st.borrow().cell_mask_rows
    }
    #[inline]
    pub fn cell_mask_rows_set(&self, v: [u8; 4]) {
        self.st.borrow_mut().cell_mask_rows = v;
    }
    #[inline]
    pub fn mask_period_get(&self) -> u8 {
        self.st.borrow().mask_period
    }
    #[inline]
    pub fn mask_period_set(&self, v: u8) {
        self.st.borrow_mut().mask_period = v;
    }
    #[inline]
    pub fn min_area_slope_get(&self) -> f32 {
        self.st.borrow().min_area_slope
    }
    #[inline]
    pub fn min_area_slope_set(&self, v: f32) {
        self.st.borrow_mut().min_area_slope = v;
    }
    #[inline]
    pub fn max_area_slope_get(&self) -> f32 {
        self.st.borrow().max_area_slope
    }
    #[inline]
    pub fn max_area_slope_set(&self, v: f32) {
        self.st.borrow_mut().max_area_slope = v;
    }
    #[inline]
    pub fn rotation_mask_get(&self) -> u8 {
        self.st.borrow().rotation_mask
    }
    #[inline]
    pub fn rotation_mask_set(&self, v: u8) {
        self.st.borrow_mut().rotation_mask = v;
    }
    #[inline]
    pub fn flip_rule_get(&self) -> u8 {
        self.st.borrow().flip_rule
    }
    #[inline]
    pub fn flip_rule_set(&self, v: u8) {
        self.st.borrow_mut().flip_rule = v;
    }
}

framework::concrete_slot!(NetworkLotConfiguration);

impl NetworkLotConfiguration {
    /// Creates a configuration with default fields.
    pub fn new() -> Rc<Self> {
        let rc = {
            Rc::new(Self {
                objects: RefCell::new(Rc::new(Vec::new())),
                st: RefCell::new(NetworkLotConfigState {
                    id: 0,
                    network_piece_id: 0,
                    cell_mask_rows: [0x0f; 4],
                    mask_period: 4,
                    min_area_slope: 0.0,
                    max_area_slope: f32::from_bits(0x4280_0000),
                    rotation_mask: 15,
                    flip_rule: 0,
                }),

                name: RefCell::new(EngineString::from_str("")),
                f48: 0,
                compatible_bits_60: RefCell::new(vec![false; 16]),
                compatible_bits_78: RefCell::new(vec![false; 4]),
            })
        };
        NetworkLotConfiguration::publish_concrete(&rc);
        rc
    }
}

// Dropping the configuration releases its fields, including the name and the object vector.

/// The concrete face of the configuration, used when the manager casts the interface pointer back to the type.
/// Unlike the original game, Rust has no `static_cast`, so this type answers a port-chosen IID, answered only so those casts have
/// a typed form.
impl framework::object::InterfaceId for NetworkLotConfiguration {
    const IID: u32 = 0x5c4e_4c02;
}
framework::role_slot!(NetworkLotConfiguration);

impl Object for NetworkLotConfiguration {
    // interface answers only IID 1, plus the concrete face above.
    framework::interfaces! { NetworkLotConfiguration {
        dyn Object,
        struct NetworkLotConfiguration,
    } }
}

impl NetworkLotConfigurationInterface for NetworkLotConfiguration {
    /// Returns the object array as a shared pointer to the vector.
    fn get_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        self.objects.borrow().clone()
    }
    /// Returns the configuration id.
    fn get_id(&self) -> i32 {
        self.id_get().cast_signed()
    }
    /// Writes the configuration name into `out`.
    fn get_name(&self, out: &mut EngineString) {
        *out = EngineString::from_str(self.name.borrow().as_str());
    }
    /// Returns the network piece id.
    fn get_network_piece_id(&self) -> i32 {
        self.network_piece_id_get()
    }
}

// ---------------------------------------------------------------------------------------------
// NetworkLotManager (R4-O1-03a: life cycle, configurations, save, lot creation; the rest in 03b)
// ---------------------------------------------------------------------------------------------

/// Class ID of the network lot manager.
pub const CLSID_NETWORK_LOT_MANAGER: u32 = 0xe9a6_cd3b;
/// The message-target interface ID; a match resolves to the object's message-target field.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// The six notifications registered on init and removed on shutdown, in order.
pub const NETWORK_LOT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::NetworkOccupantChanged,
    msg::OccupantRemoved,
    msg::CreateLotObjects,
    msg::ZoneChange,
    msg::LotStateChanged,
    msg::RoadDamageChange,
];
/// Exemplar type used when listing available resources, and in the low word of the lookup key.
pub const EXEMPLAR_TYPE: u32 = 1697917002;
/// Type/group pair of the key used to look up lot configurations.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const KEY_TYPE_GROUP: u64 = -8526345147058476982i64 as u64;
/// Property ids read when loading a lot configuration; the exemplar type property is `0x10`.
const P_EXEMPLAR_TYPE: u32 = 0x10;
const NETWORK_LOT_EXEMPLAR: u32 = 33;
const P_NAME: u32 = 32;
const P_ID: u32 = 33;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_VERSION: u32 = -1997682807i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_PIECE_ID: u32 = -911892034i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_F60_BITS: u32 = -1997682797i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_F78_BITS: u32 = -1997682795i32 as u32;
const P_F54_MASK: u32 = 1238718801;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_F58: u32 = -897468204i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_SLOPE_MIN: u32 = -1441658510i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_SLOPE_MAX: u32 = -1441658509i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_F98: u32 = -331623312i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const P_F99: u32 = -868333739i32 as u32;
/// Flipped-rotation lookup table, 4 x 4 ints.
pub const K_FLIPPED_ROTATION: [[i32; 4]; 4] = [[0, 3, 2, 1], [3, 2, 1, 0], [2, 1, 0, 3], [1, 0, 3, 2]];

/// The four edge neighbour offsets, then the four diagonal offsets.
pub const K_DX: [i32; 8] = [-1, 0, 1, 0, -1, -1, 1, 1];
pub const K_DZ: [i32; 8] = [0, -1, 0, 1, -1, 1, -1, 1];
/// Zone priority per zone type; the lowest value wins.
pub const K_ZONE_PRIORITY_TABLE: [i32; 16] = [18, 4, 7, 6, 5, 4, 3, 8, 2, 1, 16, 16, 16, 16, 17, 16];
/// Underlay texture ids indexed by `[zone type][wealth]`.
pub const K_NETWORK_UNDER_TEXTURE_ID: [[u32; 4]; 16] = [
    [0x0000_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0840_0000, 0x0840_0000, 0x0840_0000, 0x0840_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0820_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0820_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
    [0x0840_0000, 0x0840_0000, 0x0840_0000, 0x0840_0000],
    [0x0820_0000, 0x0810_0000, 0x0820_0000, 0x0830_0000],
];
/// Variation table indexed by `[zone type][wealth - 1, or 0 for wealth 0]`; each row is 3 bytes.
pub const K_NETWORK_VARIATION_TABLE: [[u8; 3]; 16] = [
    [0, 0, 0],
    [1, 2, 3],
    [4, 5, 6],
    [4, 5, 6],
    [1, 2, 3],
    [4, 5, 6],
    [4, 5, 6],
    [7, 7, 7],
    [1, 1, 2],
    [1, 1, 2],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [1, 1, 1],
    [7, 7, 7],
    [1, 1, 1],
];
/// `{dx, dz}` signed byte offsets indexed by the active-edge mask, scaled by 4.0.
pub const OFFSET_BY_ACTIVE_EDGES: [(i8, i8); 16] = [
    (0, 0),
    (-1, 0),
    (0, -1),
    (-1, -1),
    (1, 0),
    (0, 0),
    (1, -1),
    (0, 0),
    (0, 1),
    (-1, 1),
    (0, 0),
    (0, 0),
    (1, 1),
    (0, 0),
    (0, 0),
    (0, 0),
];
/// Network flag of avenues (`FindNetworkOccupant(x, z, 0x40, true)`, `HasNetworkFlag(0x40)`).
const NETWORK_FLAG_AVENUE: u32 = 0x40;
/// Surface network types, used by the occupant lookup, the network OR filter and the any-network-flag check.
const NETWORK_TYPES_SURFACE: u32 = 0x1f4f;
/// HasNetworkFlag(0x200000) in `DoMessage`: occupants with it are left alone.
const NETWORK_FLAG_200000: u32 = 0x0020_0000;
/// The interface lookup id `DoMessage` and `DoRoadDamageChange` ask for (0xa821ef94: the NetworkOccupantInterface).
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// Class id used to create the prop occupant visual effect through the component manager.
const CLSID_PROP_OCCUPANT_VISUAL_EFFECT: u32 = 695_708_233;

/// Creates a prop occupant visual effect instance through the component manager.
fn gzcom_create_visual_effect() -> Option<Rc<dyn PropOccupantVisualEffectInterface>> {
    ctx().create::<dyn PropOccupantVisualEffectInterface>(CLSID_PROP_OCCUPANT_VISUAL_EFFECT)
}

/// Wealth read from a building profile: its `f4` field in the interface record.
fn building_profile_wealth(p: &BuildingOccupant_BuildingProfile) -> u32 {
    p.wealth
}

/// Calls `ctx().city().get_traffic_network()`, neither tested in the original.
fn traffic_network() -> Rc<dyn TrafficNetworkMapInterface> {
    ctx().city().get_traffic_network().expect("GetTrafficNetwork null (the original does not test)")
}

/// The concrete lot behind a `NetworkLotInterface*` (the original casts): its concrete face.
fn concrete_lot(lot: &Rc<dyn NetworkLotInterface>) -> Option<Rc<NetworkLot>> {
    NetworkLot::concrete(lot)
}

/// The object a message carries, read with `get_unknown`. In the port both message kinds travel
/// through the `Object` slot (as in `underground_network_tool.rs`).
fn msg_unknown(msg: &framework::message2::MessageRef) -> Option<Rc<dyn Object>> {
    msg.get_unknown()
}

/// The `NetworkLot` of <`msg::CreateLotObjects` as `MessageId>::ID`.
fn msg_lot(msg: &framework::message2::MessageRef) -> Option<Rc<NetworkLot>> {
    NetworkLot::concrete(&msg_unknown(msg)?)
}

/// Reads the rectangle from the zone-change message's second data slot, which the sender fills with a cell region.
/// The region's bounds sit at its start, and the region is taken as the slot's object.
/// A null pointer panics here.
fn msg_rect(msg: &framework::message2::MessageRef) -> GridRect<i32> {
    let region = av_iface::zone_change_region(framework::message2::AsMessage2::as_message2(&**msg))
        .expect("GetData2 null (the original dereferences it)");

    region.region().bounds
}

/// `SL::spMS2`, as in `underground_network_tool.rs`.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

use av_iface::get_property_value as prop_u8;
use av_iface::get_property_value as prop_u32;
use av_iface::get_property_value as prop_f32;
use framework::cast::*;
/// `cSCPropertyHelp::GetPropertyValue(holder`, id, StringInterface&): `GetValString` (result unused here).
fn prop_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) {
    if let Some(p) = h.get_property(id) {
        p.get_property_value().get_val_string(out);
    }
}

/// The concrete class behind a `NetworkLotConfigurationInterface*` (the original casts): its
/// concrete face.
fn concrete(cfg: &Rc<dyn NetworkLotConfigurationInterface>) -> Option<Rc<NetworkLotConfiguration>> {
    NetworkLotConfiguration::concrete(cfg)
}

fn same<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

pub struct NetworkLotManager {
    /// Self handle: `target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// An unordered map of lots, keyed by the cell key (`x << 8 | z`, or `x << 9 | z` in a city wider than 256 cells).
    pub lots: RefCell<UnorderedMap<u32, Rc<NetworkLot>>>,
    /// An unordered map of lists of configurations, keyed by network piece id.
    pub configurations: RefCell<UnorderedMap<u32, Vec<Rc<NetworkLotConfiguration>>>>,
    /// Holds a shared pointer to `NetworkLotConfigurationInterface`, the configuration for the next piece.
    pub next_piece_configuration: RefCell<Option<Rc<dyn NetworkLotConfigurationInterface>>>,
    /// Plain-data state, see [`NetworkLotManagerState`].
    pub(crate) st: RefCell<NetworkLotManagerState>,
    /// An unordered map from 16-bit keys to `PropOccupantVisualEffectInterface` pointers.
    pub visual_effects: RefCell<UnorderedMap<u32, Rc<dyn PropOccupantVisualEffectInterface>>>,
    /// An unordered set of cell keys.
    pub update_set: RefCell<UnorderedSet<u32>>,
}

/// Plain-data state of [`NetworkLotManager`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct NetworkLotManagerState {
    /// Flags (Init: bit 1 when the cell bounds are negative).
    pub(crate) flags_70: u8,
    /// The cell bounds Init sets (x1, z1, x2, z2).
    pub(crate) value_74: i32,
    pub(crate) value_78: i32,
    #[allow(dead_code)] // reserved slot: initialised, never read
    pub(crate) value_7c: i32,
    pub(crate) cell_x1: i32,
    pub(crate) cell_z1: i32,
    pub(crate) cell_x2: i32,
    pub(crate) cell_z2: i32,
    pub(crate) initialized: bool,
    /// Bits per cell axis of the keys: 8 up to 256 cells, 9 above (see [`CellKey::shift_for`]).
    pub(crate) cell_shift: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NetworkLotManagerState>();
};

impl NetworkLotManager {
    #[inline]
    pub(crate) fn flags_70_set(&self, v: u8) {
        self.st.borrow_mut().flags_70 = v;
    }
    #[inline]
    pub(crate) fn value_74_set(&self, v: i32) {
        self.st.borrow_mut().value_74 = v;
    }
    #[inline]
    pub(crate) fn value_78_set(&self, v: i32) {
        self.st.borrow_mut().value_78 = v;
    }
    #[inline]
    pub(crate) fn cell_x1_set(&self, v: i32) {
        self.st.borrow_mut().cell_x1 = v;
    }
    #[inline]
    pub(crate) fn cell_z1_set(&self, v: i32) {
        self.st.borrow_mut().cell_z1 = v;
    }
    #[inline]
    pub(crate) fn cell_x2_get(&self) -> i32 {
        self.st.borrow().cell_x2
    }
    #[inline]
    pub(crate) fn cell_x2_set(&self, v: i32) {
        self.st.borrow_mut().cell_x2 = v;
    }
    #[inline]
    pub(crate) fn cell_z2_get(&self) -> i32 {
        self.st.borrow().cell_z2
    }
    #[inline]
    pub(crate) fn cell_z2_set(&self, v: i32) {
        self.st.borrow_mut().cell_z2 = v;
    }
    #[inline]
    pub(crate) fn initialized_get(&self) -> bool {
        self.st.borrow().initialized
    }
    #[inline]
    pub(crate) fn initialized_set(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }
    #[inline]
    pub(crate) fn cell_shift_get(&self) -> u32 {
        self.st.borrow().cell_shift
    }
    #[inline]
    pub(crate) fn cell_shift_set(&self, v: u32) {
        self.st.borrow_mut().cell_shift = v;
    }
}

framework::concrete_slot!(NetworkLotManager);

impl NetworkLotManager {
    /// Starts with empty containers (max load factor 1.0), a null pointer, zeroed counters and ref count, one field set to 1, and two pairs of fields starting at the integer minimum and maximum.
    pub fn new() -> Rc<Self> {
        let rc = {
            Rc::new_cyclic(|w| Self {
                me: w.clone(),
                lots: RefCell::new(UnorderedMap::new()),
                configurations: RefCell::new(UnorderedMap::new()),
                next_piece_configuration: RefCell::new(None),
                st: RefCell::new(NetworkLotManagerState {
                    flags_70: 0,
                    value_74: 0,
                    value_78: 0,
                    value_7c: 1,
                    cell_x1: i32::MIN,
                    cell_z1: i32::MIN,
                    cell_x2: i32::MAX,
                    cell_z2: i32::MAX,
                    initialized: false,
                    cell_shift: 8,
                }),

                visual_effects: RefCell::new(UnorderedMap::new()),
                update_set: RefCell::new(UnorderedSet::new()),
            })
        };
        NetworkLotManager::publish_concrete(&rc);
        rc
    }

    /// Sets the width of the city in cells, which picks the packing of the cell keys.
    pub fn set_city_size(&self, cells: i32) {
        self.cell_shift_set(CellKey::shift_for(cells.max(0).cast_unsigned()));
    }

    /// The key of cell (x, z): `x << 8 | z` kept to 16 bits in a city up to 256 cells wide, `x << 9 | z` kept to 18 bits above.
    pub fn cell_key(&self, x: i32, z: i32) -> u32 {
        (x << self.cell_shift_get() | z).cast_unsigned() & ((1 << (2 * self.cell_shift_get())) - 1)
    }

    /// The cell (x, z) of a key made by [`Self::cell_key`].
    pub fn key_cell(&self, key: u32) -> (i32, i32) {
        let shift = self.cell_shift_get();
        ((key >> shift).cast_signed(), (key & ((1 << shift) - 1)).cast_signed())
    }

    fn target(&self) -> framework::message2::TargetRef {
        self.me.upgrade().expect("cSC4NetworkLotManager outside its Rc") as framework::message2::TargetRef
    }

    /// Initialises the lot manager.
    pub fn init_impl(&self) -> bool {
        if self.initialized_get() {
            return true;
        }
        self.initialized_set(true);
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let t = self.target();
        NETWORK_LOT_NOTIFICATIONS.add(&*ms2, &t);
        let city = ctx().city();
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        self.set_city_size(w.max(h));
        self.cell_x1_set(0);
        self.cell_z1_set(0);
        self.cell_x2_set(if w <= 0 { 0 } else { w - 1 });
        self.cell_z2_set(if h <= 0 { 0 } else { h - 1 });
        let cell_bits = (self.cell_z2_get() | self.cell_x2_get()).cast_unsigned();
        self.value_74_set(0);
        self.value_78_set(0);
        self.flags_70_set((cell_bits >> 30) as u8 & 2);
        self.load_all_configurations();
        // Each lot is given the configuration matching its id. A missing configuration's message is built but discarded, and the key is erased after the walk without releasing the lot, so the lot is leaked.
        let lots: Vec<(u32, Rc<NetworkLot>)> = self.lots.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
        let mut missing: Vec<u32> = Vec::new();
        for (key, lot) in lots {
            let id = lot.configuration_id_get();
            let mut found: Option<Rc<NetworkLotConfiguration>> = None;
            let lists: Vec<Vec<Rc<NetworkLotConfiguration>>> = self.configurations.borrow().values().cloned().collect();
            'search: for list in &lists {
                for c in list {
                    if c.get_id().cast_unsigned() == id {
                        found = Some(c.clone());
                        break 'search;
                    }
                }
            }
            match found {
                None => missing.push(u32::from(key)),
                Some(c) => {
                    let old = lot.configuration.borrow().clone();
                    if !old.as_ref().is_some_and(|o| same(o, &c)) {
                        framework::refcount::add_ref(c.as_ref()); // Takes an extra reference on the object.
                        *lot.configuration.borrow_mut() = Some(c as Rc<dyn NetworkLotConfigurationInterface>);
                        if let Some(o) = old {
                            framework::refcount::release(o.as_ref()); // Releases the reference.
                        }
                    }
                }
            }
        }
        for k in missing {
            self.lots.borrow_mut().remove(&k);
        }
        true
    }

    /// Shuts the manager down. The lot map keeps its released entries.
    pub fn shutdown_impl(&self) -> bool {
        if !self.initialized_get() {
            return true;
        }
        self.initialized_set(false);
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let t = self.target();
        NETWORK_LOT_NOTIFICATIONS.remove(&*ms2, &t);
        let lots: Vec<Rc<NetworkLot>> = self.lots.borrow().values().cloned().collect();
        for l in lots {
            framework::refcount::release(l.as_ref()); // Releases the reference.
        }
        let lists: Vec<Vec<Rc<NetworkLotConfiguration>>> = self.configurations.borrow().values().cloned().collect();
        for list in lists {
            for c in list {
                framework::refcount::release(c.as_ref()); // Releases the reference.
            }
        }
        self.configurations.borrow_mut().clear();
        let effects: Vec<Rc<dyn PropOccupantVisualEffectInterface>> =
            self.visual_effects.borrow().values().cloned().collect();
        for e in effects {
            e.stop_effect(true);
            framework::refcount::release(e.as_ref()); // Releases the reference.
        }
        self.visual_effects.borrow_mut().clear();
        true
    }

    /// Loads every exemplar key from the resource manager, passing each to `add_lot_configuration_static`.
    pub fn load_all_configurations(&self) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(keys) = rm.get_available_resource_list_for_type(EXEMPLAR_TYPE) else { return };
        for k in &keys {
            Self::add_lot_configuration_static(k, self);
        }
    }

    /// Exemplars whose type property (0x10) is 33 become lot configurations.
    pub fn add_lot_configuration_static(key: &PersistResourceKey, this: &NetworkLotManager) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(res) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR) else { return false };
        let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource by the cISCResExemplar IID");
        let holder = ex.as_isc_property_holder();
        let mut ty = 0u32;
        if let Some(h) = &holder
            && prop_u32(&**h, P_EXEMPLAR_TYPE, &mut ty)
            && ty == NETWORK_LOT_EXEMPLAR
        {
            let cfg = NetworkLotConfiguration::new();
            framework::refcount::add_ref(cfg.as_ref()); // Takes an extra reference on the configuration.
            if this.read_lot_configuration(h, Some(&cfg)) {
                this.add_lot_configuration(&cfg);
            }
            framework::refcount::release(cfg.as_ref()); // Releases the reference on the configuration.
        }
        framework::refcount::release(ex.as_ref()) != 0 // Releases the reference on the exemplar.
    }

    /// Reads a lot configuration from a property holder into the given configuration.
    pub fn read_lot_configuration(
        &self,
        h: &Rc<dyn PropertyHolderInterface>,
        cfg: Option<&Rc<NetworkLotConfiguration>>,
    ) -> bool {
        let Some(cfg) = cfg else { return false };
        let mut version = 1u8;
        prop_u8(&**h, P_VERSION, &mut version);
        let mut piece = 0u32;
        if !prop_u32(&**h, P_PIECE_ID, &mut piece) {
            return false;
        }
        framework::refcount::add_ref(cfg.as_ref()); // Takes an extra reference on the configuration.
        cfg.network_piece_id_set(piece.cast_signed());
        prop_string(&**h, P_NAME, &mut cfg.name.borrow_mut());
        let mut id = cfg.id_get();
        prop_u32(&**h, P_ID, &mut id);
        cfg.id_set(id);
        let mut bytes: Vec<u8> = Vec::new();
        for (pid, bits) in [(P_F60_BITS, &cfg.compatible_bits_60), (P_F78_BITS, &cfg.compatible_bits_78)] {
            if crate::network_tool_placement::get_property_value_u8s(&**h, pid, &mut bytes) {
                let mut bits = bits.borrow_mut();
                // `b < size` as unsigned int, then the bit `b` of the vector<bool>.
                for &b in &bytes {
                    if (u32::from(b)) < bits.len().trunc::<u32>() {
                        bits[b as usize] = true;
                    }
                }
            }
        }
        if crate::network_tool_placement::get_property_value_u8s(&**h, P_F54_MASK, &mut bytes) && bytes.len() == 4 {
            cfg.cell_mask_rows_set([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        let mut b = cfg.mask_period_get();
        prop_u8(&**h, P_F58, &mut b);
        if b != 0 {
            cfg.mask_period_set(b);
        }
        let mut f = cfg.min_area_slope_get();
        prop_f32(&**h, P_SLOPE_MIN, &mut f);
        cfg.min_area_slope_set(f);
        let mut f = cfg.max_area_slope_get();
        prop_f32(&**h, P_SLOPE_MAX, &mut f);
        cfg.max_area_slope_set(f);
        let mut objs: Vec<LotConfigurationObject> = Vec::new();
        LotConfiguration::convert_properties_to_object_array(&**h, &mut objs, version, 3);
        // `end != capacity`: the copy-and-swap only trims the capacity.
        let mut b = cfg.rotation_mask_get();
        prop_u8(&**h, P_F98, &mut b);
        cfg.rotation_mask_set(b);
        let mut b = cfg.flip_rule_get();
        prop_u8(&**h, P_F99, &mut b);
        cfg.flip_rule_set(b);
        let r = Rect2D { right: 16.0, bottom: 16.0, left: 0.0, top: 0.0 };
        LotConfiguration::correct_object_positions(Some(&mut objs[..]), &r);
        *cfg.objects.borrow_mut() = Rc::new(objs.into_iter().map(|o| Rc::new(o) as Rc<LotConfigObject>).collect());
        if version <= 1 {
            let key = PersistResourceKey {
                type_id: KEY_TYPE_GROUP.trunc::<u32>(),
                group_id: (KEY_TYPE_GROUP >> 32) as u32,
                instance_id: cfg.get_id().cast_unsigned(),
            };
            let seg = rm_find_db_segment(&key);
            let c: Rc<dyn NetworkLotConfigurationInterface> = cfg.clone();
            NetworkLotManagerInterface::write_lot_configuration(self, Some(&c), seg.as_ref());
        }
        framework::refcount::release(cfg.as_ref()); // Releases the reference on the configuration.
        true
    }

    /// Takes a reference, then appends the configuration to the list for its network piece id.
    pub fn add_lot_configuration(&self, cfg: &Rc<NetworkLotConfiguration>) {
        framework::refcount::add_ref(cfg.as_ref()); // Takes an extra reference on the configuration.
        let piece = cfg.get_network_piece_id().cast_unsigned();
        self.configurations.borrow_mut().get_or_insert_with(piece, Vec::new).push(cfg.clone());
    }

    /// Handles removal of a network occupant.
    pub fn do_network_occupant_removed(&self, occ: &Rc<dyn NetworkOccupantInterface>) {
        let o = occ.as_occupant().expect("AsOccupant null (the original does not test)");
        let mut pos = [0f32; 3];
        o.get_position(&mut pos);
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut x, &mut z);
        ctx().prop_manager().remove_street_props_from_tile(x, z);
        let r = GridRect::<i32> { x1: x, y1: z, x2: x, y2: z };
        ctx().flora_sim().demolish_flora_in_cell_area(&r, 0);
        let key = self.cell_key(x, z);
        let lot = self.lots.borrow().get(&key).cloned();
        if let Some(lot) = lot {
            framework::refcount::release(lot.as_ref()); // Releases the reference on the lot.
            self.lots.borrow_mut().remove(&key);
        }
    }

    /// Static; the instance is unused. When flipping, rotations above 3 wrap into the table.
    pub fn get_position_for_lot_configuration_object(
        lot: &dyn NetworkLotInterface,
        obj: &LotConfigurationObject,
        pos: &mut [f32; 3],
        rotation: &mut i32,
    ) {
        let occ = || lot.get_network_occupant().expect("GetNetworkOccupant null (the original does not test)");
        let (mut cx, mut cz) = (0u32, 0u32);
        occ().get_occupied_cell(&mut cx, &mut cz);
        let x0 = (cx << 4).to_f32_lossy();
        let rot = occ().get_rotation().trunc::<u8>();
        let y = obj.y;
        if rot <= 3 {
            let z0 = (cz << 4).to_f32_lossy();
            let x1 = x0 + 16.0;
            let z1 = z0 + 16.0;
            match rot {
                0 => {
                    pos[0] = x1 - obj.x;
                    pos[2] = z1 - obj.z;
                }
                1 => {
                    pos[0] = obj.z + x0;
                    pos[2] = z1 - obj.x;
                }
                2 => {
                    pos[0] = obj.x + x0;
                    pos[2] = z0 + obj.z;
                }
                _ => {
                    pos[0] = x1 - obj.z;
                    pos[2] = z0 + obj.x;
                }
            }
        } else {
            pos[0] = 0.0;
            pos[2] = 0.0;
        }
        let alt = occ().get_altitude(pos[0], pos[2]);
        pos[1] = y + alt;
        if occ().get_flip() {
            let d = pos[0] - x0;
            pos[0] += 16.0 - (d + d);
            *rotation = K_FLIPPED_ROTATION[(obj.byte_2 & 3) as usize][(rot & 3) as usize];
        } else {
            *rotation = i32::from(rot);
            *rotation = (i32::from(obj.byte_2) + i32::from(rot)) & 3;
        }
    }

    /// Creates a lot's objects: props of type 1 whose flag bit 0 is clear go through `CreateProp`, and flora (type 4) goes through the flora simulation. One random value is drawn per object, then the traffic network map intersection is updated.
    pub fn create_lot_objects(&self, lot: &Rc<NetworkLot>) {
        let objs = lot.get_lot_configuration_object_array();
        if !objs.is_empty() {
            let flora = ctx().try_flora_sim();
            let mut i = 0usize;
            loop {
                let any: &LotConfigObject = &objs[i];
                let obj = any;
                match obj.kind {
                    1 if obj.flags_1 & 1 == 0 => {
                        let mut ids: Vec<u32> = Vec::new();
                        ctx().lot_configuration_manager().get_object_id_array(Some(any), &mut ids);
                        if !ids.is_empty() {
                            let r = RANDOM.lock().unwrap().random_uint32_uniform(ids.len().trunc::<u32>());
                            let l: Rc<dyn NetworkLotInterface> = lot.clone();
                            NetworkLotManagerInterface::create_prop(self, Some(&l), i.trunc::<u32>(), ids[r as usize]);
                        }
                    }
                    4 => {
                        let mut ids: Vec<u32> = Vec::new();
                        ctx().lot_configuration_manager().get_object_id_array(Some(any), &mut ids);
                        if !ids.is_empty() {
                            let r = RANDOM.lock().unwrap().random_uint32_uniform(ids.len().trunc::<u32>());
                            let id = ids[r as usize];
                            let mut pos = [0f32; 3];
                            let mut rot = 0i32;
                            Self::get_position_for_lot_configuration_object(&**lot, obj, &mut pos, &mut rot);
                            let f = flora.as_ref().expect("SL::spFloraSim null (the original does not test)");
                            if let Some(o) = f.add_new_flora_occupant_at(id, &mut pos, true) {
                                o.set_lot_tag(i.trunc::<u32>());
                            }
                        }
                    }
                    _ => {}
                }
                i += 1;
                if i >= objs.len() {
                    break;
                }
            }
        }
        let Some(tnm) = ctx().try_traffic_network_map() else { return };
        let Some(occ) = lot.get_network_occupant() else { return };
        tnm.update_intersection(Some(&occ));
    }

    /// Static; the instance is unused. Bit reads are bounds-checked: a mask row (`z % f58`) or a bit index past the end reads as false.
    pub fn is_lot_compatible(
        cfg: &NetworkLotConfiguration,
        x: i32,
        z: i32,
        lot_bits_60: u32,
        lot_bits_78: u32,
        rotation: u8,
        flip: bool,
    ) -> bool {
        let period = i32::from(cfg.mask_period_get()).max(1);
        let row = (z % period).trunc::<u8>();
        let col = x % period;
        let mask = u32::from(cfg.cell_mask_rows_get().get(row as usize).copied().unwrap_or(0));
        let bit = |v: &Vec<bool>, i: u32| (i >> 6) == 0 && v.get(i as usize).copied().unwrap_or(false);
        if mask.wrapping_shr(col.cast_unsigned()) & 1 == 0
            || !bit(&cfg.compatible_bits_60.borrow(), lot_bits_60)
            || !bit(&cfg.compatible_bits_78.borrow(), lot_bits_78)
            || (u32::from(cfg.rotation_mask_get())).wrapping_shr(u32::from(rotation)) & 1 == 0
        {
            return false;
        }
        match cfg.flip_rule_get() {
            1 if !flip => return false,
            2 if flip => return false,
            _ => {}
        }
        let r = GridRect::<i32> { x1: x, y1: z, x2: x, y2: z };
        let dev = ctx().building_development_sim().get_lot_developer();
        let slope = dev.expect("GetLotDeveloper null (the original does not test)").get_area_slope(&r, true);
        !(cfg.min_area_slope_get() > slope) && !(slope > cfg.max_area_slope_get())
    }

    /// Handles insertion of a network occupant.
    pub fn do_network_occupant_inserted(&self, occ: &Rc<dyn NetworkOccupantInterface>, area_min: u32, area_max: u32) {
        let piece = occ.piece_id().cast_unsigned();
        let list = self.configurations.borrow().get(&piece).cloned();
        if list.is_none() && self.next_piece_configuration.borrow().is_none() {
            return;
        }
        let o = occ.as_occupant().expect("AsOccupant null (the original does not test)");
        let mut pos = [0f32; 3];
        o.get_position(&mut pos);
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut x, &mut z);
        let mut cfg: Option<Rc<dyn NetworkLotConfigurationInterface>> = self.next_piece_configuration.borrow().clone();
        if cfg.is_none() {
            let list = list.expect("found when +0x68 is null");
            let mut ok: Vec<Rc<NetworkLotConfiguration>> = Vec::with_capacity(list.len());
            for c in &list {
                let rot = occ.get_rotation().trunc::<u8>();
                let flip = occ.get_flip();
                if Self::is_lot_compatible(c, x, z, area_min, area_max, rot, flip) {
                    ok.push(c.clone());
                }
            }
            if ok.is_empty() {
                return;
            }
            let r = RANDOM.lock().unwrap().random_uint32_uniform(ok.len().trunc::<u32>());
            cfg = Some(ok[r as usize].clone());
        }
        let lot = NetworkLot::new_inline();
        if let Some(c) = &cfg {
            framework::refcount::add_ref(c.as_ref()); // Takes an extra reference.
            *lot.configuration.borrow_mut() = Some(c.clone());
        }
        framework::refcount::add_ref(occ.as_ref()); // Takes an extra reference on the occupant.
        *lot.network_occupant.borrow_mut() = Some(occ.clone());
        let key = self.cell_key(x, z);
        {
            let mut lots = self.lots.borrow_mut();
            let slot = lots.get_or_insert_with(key, || lot.clone());
            *slot = lot.clone();
        }
        self.create_lot_objects(&lot);
        let next = self.next_piece_configuration.borrow_mut().take();
        if let Some(n) = next {
            lot.from_next_piece_set(true);
            framework::refcount::release(n.as_ref()); // Releases the reference.
        }
    }

    /// Updates the lot for a network occupant.
    pub fn update_lot(&self, occ: &Rc<dyn NetworkOccupantInterface>, x: i32, z: i32, zone: u32, wealth: u32) {
        let key = self.cell_key(x, z);
        let lot = self.lots.borrow().get(&key).cloned();
        let Some(lot) = lot else {
            if !occ.is_usable() {
                return;
            }
            self.do_network_occupant_inserted(occ, zone, wealth);
            return;
        };
        if lot.from_next_piece_get() {
            return;
        }
        let cfg = lot.configuration.borrow().clone();
        if let Some(c) = cfg {
            let rot = occ.get_rotation().trunc::<u8>();
            let flip = occ.get_flip();
            let c = concrete(&c).expect("cSC4NetworkLotConfiguration");
            let c = &*c;
            if Self::is_lot_compatible(c, x, z, zone, wealth, rot, flip) {
                return;
            }
        }
        let Some(o) = lot.network_occupant.borrow().clone() else { return };
        framework::refcount::add_ref(o.as_ref());
        self.do_network_occupant_removed(&o);
        self.do_network_occupant_inserted(&o, zone, wealth);
        framework::refcount::release(o.as_ref());
    }

    /// Writes the manager's state: format version 2, then the lots (key, occupant, configuration id) and the visual effects (key, effect), in map iteration order.
    pub fn write_impl(&self, os: &dyn OStream) -> bool {
        // A city wider than 256 cells writes version 3, whose keys are 32 bits; every other city keeps version 2.
        let wide = self.cell_shift_get() > 8;
        os.set_uint16(if wide { 3 } else { 2 });
        let put_key = |k: u32| {
            if wide {
                os.set_uint32(k);
            } else {
                os.set_uint16(k.trunc::<u16>());
            }
        };
        let lots: Vec<(u32, Rc<NetworkLot>)> = self.lots.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
        os.set_uint32(lots.len().trunc::<u32>());
        for (k, lot) in lots {
            put_key(k);
            let occ = lot.network_occupant.borrow().clone();
            ::av_lib::load_save::write_serializable_rc(os, occ.as_ref());
            let id =
                lot.configuration.borrow().as_ref().expect("lot without configuration (the original crashes)").get_id();
            os.set_uint32(id.cast_unsigned());
        }
        let effects: Vec<(u32, Rc<dyn PropOccupantVisualEffectInterface>)> =
            self.visual_effects.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
        os.set_uint32(effects.len().trunc::<u32>());
        for (k, e) in effects {
            put_key(k);
            ::av_lib::load_save::write_serializable_rc(os, Some(&e));
        }
        !os.get_error()
    }

    /// Reads the manager's state from the stream.
    pub fn read_impl(&self, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 2 && version != 3 {
            return false;
        }
        let wide = version == 3;
        let get_key = || {
            if wide {
                let mut key = 0u32;
                is.get_uint32(&mut key);
                key
            } else {
                let mut key = 0u16;
                is.get_uint16(&mut key);
                u32::from(key)
            }
        };
        let mut n = 0u32;
        is.get_uint32(&mut n);
        for _ in 0..n {
            if is.get_error() {
                return false;
            }
            let lot = NetworkLot::new_inline();
            let key = get_key();
            let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *lot.network_occupant.borrow_mut() = occ;
            let mut id = 0u32;
            is.get_uint32(&mut id);
            lot.configuration_id_set(id);
            let mut lots = self.lots.borrow_mut();
            let slot = lots.get_or_insert_with(key, || lot.clone());
            *slot = lot;
        }
        is.get_uint32(&mut n);
        for _ in 0..n {
            if is.get_error() {
                return false;
            }
            let key = get_key();
            let e: Option<Rc<dyn PropOccupantVisualEffectInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            let Some(e) = e else { return false };
            let mut fx = self.visual_effects.borrow_mut();
            let slot = fx.get_or_insert_with(key, || e.clone());
            *slot = e;
        }
        !is.get_error()
    }
}

// ---------------------------------------------------------------------------------------------
// NetworkLotManager (R4-O1-03b: road and avenue styles, update list, potholes, messages)
// ---------------------------------------------------------------------------------------------

impl NetworkLotManager {
    /// Flood fill over the avenue cells joined by avenue edges (edge-type flag 6, one byte per edge, masked with `& 7`), using the same `IsIntersection` test as the start cell. Zone type and wealth are tallied over the fill; counts start at 0, so index 0 wins only when every other count is 0. Every cell gets the winner's under texture and variation and `UpdateLot`, and leaves the update list.
    /// The sets are unordered sets: the fill pops an arbitrary first element, and the final walk follows the iteration order of the closed set. The bounds test uses `<=`, so a cell one past the last row or column passes, and uses a 16-bit sign test. Keys are `x << 8 | z` truncated to 16 bits. Returns nothing.
    pub fn update_avenue_style(&self, x: i32, z: i32) {
        let city = ctx().city();
        let tnm = city.get_traffic_network().expect("GetTrafficNetwork null (the original does not test)");
        // -0x70, -0xe0, -0xa0 (max load factor 1.0) and the two std::vector<int>.
        let mut open: UnorderedSet<u32> = UnorderedSet::new();
        let mut closed: UnorderedSet<u32> = UnorderedSet::new();
        let mut rejected: UnorderedSet<u32> = UnorderedSet::new();
        let mut zone_counts = [0i32; 16];
        let mut wealth_counts = [0i32; 4];
        let cell_count_x = city.cell_count_x();
        let cell_count_z = city.cell_count_z();
        let Some(start) = tnm.find_network_occupant_of_type(x, z, NETWORK_FLAG_AVENUE, true) else { return };
        let intersection = start.is_intersection();
        open.insert(self.cell_key(x, z));
        loop {
            let Some(key) = open.iter().next().copied() else { break };
            open.remove(&key);
            let (cx, cz) = self.key_cell(key);
            let occ = match tnm.find_network_occupant_of_type(cx, cz, NETWORK_FLAG_AVENUE, true) {
                Some(o) if o.is_intersection() == intersection => o,
                _ => {
                    rejected.insert(key);
                    continue;
                }
            };
            closed.insert(key);
            // Calls through this (`get_zone_type_for_network`, `get_wealth_for_network`); the index
            // has no bounds check.
            let zone = NetworkLotManagerInterface::get_zone_type_for_network(self, cx, cz);
            zone_counts[zone as usize] = zone_counts[zone as usize].wrapping_add(1);
            let wealth = NetworkLotManagerInterface::get_wealth_for_network(self, cx, cz);
            wealth_counts[wealth as usize] = wealth_counts[wealth as usize].wrapping_add(1);
            let mut edges = occ.get_edge_types_flag(NetworkManager_eNetworkType(6)).cast_unsigned();
            for i in 0..4 {
                if edges & 7 != 0 {
                    let nz = K_DZ[i].wrapping_add(cz);
                    if i32::from(nz.trunc::<i16>()) <= cell_count_z {
                        let nx = K_DX[i].wrapping_add(cx);
                        if i32::from(nx.trunc::<i16>()) <= cell_count_x && ((nz | nx).cast_unsigned()) & 0x8000 == 0 {
                            let k = self.cell_key(nx, nz);
                            if !closed.contains(&k) && !rejected.contains(&k) {
                                open.insert(k);
                            }
                        }
                    }
                }
                edges >>= 8;
            }
        }
        let (mut zone, mut max) = (0usize, 0i32);
        for (i, &c) in zone_counts.iter().enumerate().skip(1) {
            if c > max {
                zone = i;
                max = c;
            }
        }
        let (mut wealth, mut max) = (0usize, 0i32);
        for (i, &c) in wealth_counts.iter().enumerate().skip(1) {
            if c > max {
                wealth = i;
                max = c;
            }
        }
        let variation_index = if wealth > 0 { wealth - 1 } else { 0 };
        let keys: Vec<u32> = closed.iter().copied().collect();
        if keys.is_empty() {
            return;
        }
        let texture = K_NETWORK_UNDER_TEXTURE_ID[zone][wealth];
        let variation = K_NETWORK_VARIATION_TABLE[zone][variation_index];
        for key in keys {
            let (kx, kz) = self.key_cell(key);
            if let Some(o) = tnm.find_network_occupant_of_type(kx, kz, NETWORK_FLAG_AVENUE, true)
                && o.is_usable()
            {
                o.set_under_texture(texture);
                o.set_variation(variation);
                self.update_lot(&o, kx, kz, zone.trunc::<u32>(), wealth.trunc::<u32>());
            }
            self.update_set.borrow_mut().remove(&key);
        }
    }

    /// Updates the road style of the cell from the occupant. Returns nothing. Zone types above 15 would index past the tables; here they panic.
    pub fn update_road_style(&self, x: i32, z: i32, occ: &dyn NetworkOccupantInterface) {
        if occ.has_any_network_flag(0x4028_0004) || !occ.is_usable() {
            return;
        }
        if occ.has_network_flag(NETWORK_FLAG_AVENUE) {
            self.update_avenue_style(x, z);
            return;
        }
        let zone = self.zone_type_for_network(x, z);
        let wealth = self.wealth_for_network(x, z);
        let texture = if occ.has_any_network_flag(2) && !occ.has_any_network_flag(13) {
            if zone == 0 { 0 } else { 0x0840_0000 }
        } else {
            K_NETWORK_UNDER_TEXTURE_ID[zone as usize][wealth as usize]
        };
        occ.set_under_texture(texture);
        if texture != 0 {
            occ.set_network_flag(0x0600_0000);
        }
        let index = wealth - u32::from(wealth > 0);
        occ.set_variation(K_NETWORK_VARIATION_TABLE[zone as usize][index as usize]);
    }

    /// Looks up wealth before zone type.
    pub fn update_roads_in_cell(&self, x: i32, z: i32) {
        let Some(occ) = traffic_network().find_network_occupant_of_type(x, z, NETWORK_TYPES_SURFACE, true) else {
            return;
        };
        if occ.has_any_network_flag(0x8020_0000) {
            return;
        }
        self.update_road_style(x, z, &*occ);
        if occ.has_network_flag(NETWORK_FLAG_AVENUE) {
            return;
        }
        let wealth = self.wealth_for_network(x, z);
        let zone = self.zone_type_for_network(x, z);
        self.update_lot(&occ, x, z, zone, wealth);
    }

    /// Processes the update list, taking entries from the front until it is empty.
    pub fn process_update_list(&self) {
        loop {
            let Some(key) = self.update_set.borrow().iter().next().copied() else { break };
            let (kx, kz) = self.key_cell(key);
            self.update_roads_in_cell(kx, kz);
            self.update_set.borrow_mut().remove(&key);
        }
    }

    /// This exists only in Avenue: updates every network cell a giant city's replay collected
    /// ([`with_giant_replay_defer_network_lots`]) in one pass of the update list; how many cells were waiting. An
    /// avenue cell updates every avenue cell joined to it and takes them off the list, so each connected avenue is
    /// walked once.
    pub fn flush_deferred_updates(&self) -> usize {
        let waiting = self.update_set.borrow().len();
        self.process_update_list();
        waiting
    }

    /// This exists only in Avenue: puts the border cells of the rectangle `(x1, z1)`..=`(x2, z2)` that lie in a city
    /// of `cell_count_x` by `cell_count_z` cells into the update list, for a lot state change in a giant city's replay.
    fn defer_ring(&self, x1: i32, z1: i32, x2: i32, z2: i32, cell_count_x: i32, cell_count_z: i32) {
        let mut set = self.update_set.borrow_mut();
        let mut put = |x: i32, z: i32| {
            if z < cell_count_z && x < cell_count_x && (x | z) >= 0 {
                set.insert(self.cell_key(x, z));
            }
        };
        for x in x1..=x2 {
            put(x, z1);
            put(x, z2);
        }
        for z in z1.saturating_add(1)..z2 {
            put(x1, z);
            put(x2, z);
        }
    }

    /// Removes the cell's pothole effect, or creates one (`pothole`, or `pothole_rail` on a network whose `flag & 0x1fff` is 2) at the cell centre, offset by the active-edge helper. The query result is not checked: a null result panics here. The `AddRef` from the query and the Release of the found occupant are handled by the `Rc`.
    pub fn do_road_damage_change(&self, x: i32, z: i32, damaged: bool) {
        let key = self.cell_key(x, z);
        let om = || ctx().occupant_manager();
        if !damaged {
            let Some(effect) = self.visual_effects.borrow_mut().remove(&key) else { return };
            effect.stop_effect(true);
            om().remove_occupant(effect.as_occupant().as_ref(), true, 0);
            framework::refcount::release(effect.as_ref());
            return;
        }
        if self.visual_effects.borrow().contains(&key) {
            return;
        }
        let Some(effect) = gzcom_create_visual_effect() else { return };
        let mut pos = [0f32; 3];
        let (mut px, mut pz) = (0f32, 0f32);
        ctx().city().cell_center_to_position(x, z, &mut px, &mut pz);
        pos[0] = px;
        pos[2] = pz;
        pos[1] = ctx().terrain().get_altitude(pos[0], pos[2]);
        let mut found: Option<Rc<dyn OccupantInterface>> = None;
        let filter = NetworkORFilter::with_flags(NETWORK_TYPES_SURFACE);
        framework::refcount::add_ref(filter.as_ref());
        let f: Rc<dyn OccupantFilterInterface> = filter.clone();
        let name = if om().get_first_occupant_by_standard_city_cell_filter(&mut found, x, z, Some(&f)) {
            let o = found.as_ref().expect("GetFirstOccupantByStandardCityCell true without an occupant");
            let n =
                o.as_network_occupant().expect("InterfaceLookup(0xa821ef94) failed: the original calls through null");
            pos[1] = n.get_altitude(pos[0], pos[2]);
            let (dx, dz) = OFFSET_BY_ACTIVE_EDGES[n.get_active_edges().trunc::<u8>() as usize];
            pos[0] += f32::from(dx) * 4.0;
            pos[2] += f32::from(dz) * 4.0;
            if n.get_network_flag() & 0x1fff == 2 { "pothole_rail" } else { "pothole" }
        } else {
            "pothole"
        };
        effect.set_effect_type_name(name);
        effect.as_occupant().expect("AsOccupant null (the original does not test)").set_position(&pos);
        om().insert_occupant(effect.as_occupant().as_ref(), 0);
        effect.start_effect(true);
        {
            let mut fx = self.visual_effects.borrow_mut();
            let slot = fx.get_or_insert_with(key, || effect.clone());
            *slot = effect;
        }
        framework::refcount::release(filter.as_ref());
    }

    /// Returns the cell's own zone, else the zone of the neighbour with the lowest priority in `kZonePriorityTable`. Diagonal neighbours are considered only when the best of the four edge neighbours is 0, 7 or 14 (`0x4081`). Negative zones would index far outside the table; here they panic.
    pub fn zone_type_for_network(&self, x: i32, z: i32) -> u32 {
        let grid = ctx().zone_manager().get_zone_grid().expect("GetZoneGrid null (the original does not test)");
        let data = grid.get_grid_data();
        let at = |x: i32, z: i32| i32::from(data[x.wrap::<usize>()][z.wrap::<usize>()].get());
        let own = at(x, z);
        if own != 0 {
            return own.cast_unsigned();
        }
        let city = ctx().city();
        let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
        let mut best = 0u32;
        let mut diagonals = false;
        let mut i = 0usize;
        while i < 4 || (i <= 7 && diagonals) {
            let nx = K_DX[i].wrapping_add(x);
            if nx >= 0 {
                let nz = K_DZ[i].wrapping_add(z);
                if nz < cz && nx < cx && nz >= 0 {
                    let v = at(nx, nz).cast_unsigned();
                    if K_ZONE_PRIORITY_TABLE[v as usize] < K_ZONE_PRIORITY_TABLE[best as usize] {
                        best = v;
                    }
                }
            }
            if i == 3 && best <= 14 && (0x4081u32 >> best) & 1 != 0 {
                diagonals = true;
            }
            i += 1;
        }
        best
    }

    /// Returns the most common wealth (1..3; ties go to the higher) among nearby lots. Edge neighbours are used first; diagonals only when no edge neighbour has a lot. A livable lot with wealth 0 takes its building profile's wealth value.
    pub fn wealth_for_network(&self, x: i32, z: i32) -> u32 {
        let city = ctx().city();
        let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
        let mut counts = [0u32; 4];
        let mut diagonals = true;
        let mut i = 0usize;
        while i < 4 || (i <= 7 && diagonals) {
            let nx = K_DX[i].wrapping_add(x);
            if nx >= 0 {
                let nz = K_DZ[i].wrapping_add(z);
                if nz < cz && nx < cx && nz >= 0 {
                    let lm = ctx().lot_manager();
                    if let Some(lot) = lm.get_lot(nx, nz, false) {
                        let w = lot.get_occupant_wealth().0;
                        let livable = lot.is_in_livable_state();
                        let w = if w == 0 && livable {
                            if lot.get_building_type(false) == 0 {
                                0
                            } else {
                                let bds = ctx().building_development_sim();
                                match bds.get_building_profile_ptr(lot.get_building_type(false).cast_unsigned()) {
                                    None => 0,
                                    Some(p) => building_profile_wealth(&p),
                                }
                            }
                        } else {
                            w
                        };
                        counts[if w <= 3 { w as usize } else { 0 }] += 1;
                        if i < 4 {
                            diagonals = false;
                        }
                    }
                }
            }
            i += 1;
        }
        let mut best = 0usize;
        for c in 1..4 {
            if counts[c] != 0 && counts[c] >= counts[best] {
                best = c;
            }
        }
        best.trunc::<u32>()
    }

    /// Always returns true. The rect cases put the cells into the update list and run `ProcessUpdateList`.
    /// The `msg::LotStateChanged` case walks the border of the lot's bounding rect grown by one, but its iterator starts at (0, 0), not at the rect's corner. The first row is z = 0 from x = 0, and the side columns run from z = 1. This is kept deliberately.
    /// In a giant city's replay ([`giant_replay_defer_network_lots`]) the three update cases only collect their cells,
    /// a lot state change the border of the grown rect itself, and the replay updates them all once at the end.
    pub fn do_message_impl(&self, msg: &framework::message2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::CreateLotObjects(_) => {
                let lot = msg_lot(msg).expect("GetVoid1 is not a cSC4NetworkLot (the original casts)");
                self.create_lot_objects(&lot);
            }
            msg::RoadDamageChange(m) => {
                self.do_road_damage_change(m.x, m.z, m.damaged != 0);
            }
            msg::NetworkOccupantChanged(_) | msg::OccupantRemoved(_) => {
                // The occupant comes from the interface lookup (interface id 0xa821ef94) on the message's unknown object. For message type 0x89d3e9f3 that interface result is the network occupant, which the senders set with a network-flag update. Message type 0x99ef1143 carries an `OccupantInterface`.
                let (occ, flag_set) = if msg.get_type() == <msg::NetworkOccupantChanged as MessageId>::ID {
                    let m = framework::message2::receive::<av_iface::msg::NetworkOccupantChanged>(&**msg)
                        .expect("type checked");
                    (m.occupant, m.flag_set)
                } else {
                    let Some(o) = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg) else { return true };
                    (o.as_network_occupant(), false)
                };
                let Some(occ) = occ else { return true };
                if occ.has_any_network_flag(NETWORK_TYPES_SURFACE) && !occ.has_network_flag(NETWORK_FLAG_200000) {
                    if msg.get_type() == <msg::OccupantRemoved as MessageId>::ID || !flag_set {
                        self.do_network_occupant_removed(&occ);
                    } else {
                        let o = occ.as_occupant().expect("AsOccupant null (the original does not test)");
                        let mut p = [0f32; 3];
                        o.get_position(&mut p);
                        let (mut cx, mut cz) = (0i32, 0i32);
                        let city = ctx().city();
                        city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
                        if giant_replay_defer_network_lots() {
                            if cz < city.cell_count_z() && cx < city.cell_count_x() && (cx | cz) >= 0 {
                                self.update_set.borrow_mut().insert(self.cell_key(cx, cz));
                            }
                        } else {
                            self.update_roads_in_cell(cx, cz);
                        }
                    }
                }
            }
            msg::LotStateChanged(_) => {
                let Some(lot) = framework::message2::take_unknown::<dyn LotInterface>(&**msg) else { return true };
                let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
                lot.get_bounding_rect(&mut r);
                let (x1, z1, x2, z2) =
                    (r.x1.wrapping_sub(1), r.y1.wrapping_sub(1), r.x2.wrapping_add(1), r.y2.wrapping_add(1));
                let xmax = if x1 >= x2 { x1 } else { x2 };
                let zmax = if z2 < z1 { z1 } else { z2 };
                let city = ctx().city();
                let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
                if giant_replay_defer_network_lots() {
                    self.defer_ring(x1, z1, xmax, zmax, cx, cz);
                    return true;
                }
                let width = xmax.wrapping_sub(x1);
                let (mut x, mut z, mut step) = (0i32, 0i32, 1i32);
                let mut started = false;
                loop {
                    if started {
                        x = x.wrapping_add(step);
                        if x > xmax {
                            if z >= zmax {
                                break;
                            }
                            z += 1;
                            step = if width > 0 { width } else { 1 };
                            if z >= zmax {
                                step = 1;
                            }
                            x = x1;
                        }
                    }
                    started = true;
                    if z < cz && x < cx && (x | z) >= 0 {
                        self.update_set.borrow_mut().insert(self.cell_key(x, z));
                    }
                }
                self.process_update_list();
            }
            msg::ZoneChange(_) => {
                let r = msg_rect(msg);
                let (x1, z1, x2, z2) =
                    (r.x1.wrapping_sub(1), r.y1.wrapping_sub(1), r.x2.wrapping_add(1), r.y2.wrapping_add(1));
                let xmax = if x1 >= x2 { x1 } else { x2 };
                let zmax = if z2 < z1 { z1 } else { z2 };
                let city = ctx().city();
                let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
                let (mut x, mut z) = (x1, z1);
                loop {
                    if z < cz && x < cx && (z | x) >= 0 {
                        self.update_set.borrow_mut().insert(self.cell_key(x, z));
                    }
                    x = x.wrapping_add(1);
                    if x > xmax {
                        z = z.wrapping_add(1);
                        if z > zmax {
                            break;
                        }
                        x = x1;
                    }
                }
                if !giant_replay_defer_network_lots() {
                    self.process_update_list();
                }
            }
            _ => {}
        });
        true
    }
}

// Looks up a DB segment through the persist resource manager's `FindDBSegment`, used by `ReadLotConfiguration` for version 1 and below. The resource manager is dereferenced without a null check.
fn rm_find_db_segment(key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM is null (the original does not check)");
    rm.find_db_segment_for_key(key)
}

impl Drop for NetworkLotManager {
    /// The containers are freed with the fields. The maps hold raw pointers, so nothing is released for them. The one remaining reference-counted field is released.
    fn drop(&mut self) {
        if let Some(c) = self.next_piece_configuration.get_mut().take() {
            framework::refcount::release(c.as_ref());
        }
    }
}

/// The IID of [`NetworkLotManager`] exists only in Avenue, not in the original game.
/// Unlike the original game, the network lot editor calls the non-virtual `ReadLotConfiguration`
/// through this face.
pub const IID_PORT_NETWORK_LOT_MANAGER: u32 = 0xffff_0d87;
impl framework::object::InterfaceId for NetworkLotManager {
    const IID: u32 = IID_PORT_NETWORK_LOT_MANAGER;
}
framework::role_slot!(NetworkLotManager);

impl Object for NetworkLotManager {
    // Interface ids 0x89a5ba3f, 0xe4fda3d4, 1, and 0x452294aa are the ones the faces below answer to.
    // The `Rc` clone each face holds takes the place of an added reference.
    framework::interfaces! { NetworkLotManager {
        dyn NetworkLotManagerInterface,
        dyn Serializable,
        dyn Object,
        dyn framework::message2::MessageTarget2Interface => |o| o.target(),
        struct NetworkLotManager,
    } }
}

impl Serializable for NetworkLotManager {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        /// Returns the class id of the network lot manager.
        return CLSID_NETWORK_LOT_MANAGER
    }
}

impl framework::message2::MessageTarget2Interface for NetworkLotManager {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl NetworkLotManagerInterface for NetworkLotManager {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the lot at key `x << 8 | z`, without adding a reference.
    fn get_network_lot(&self, x: i32, z: i32) -> Option<Rc<dyn NetworkLotInterface>> {
        let key = self.cell_key(x, z);
        self.lots.borrow().get(&key).map(|l| l.clone() as Rc<dyn NetworkLotInterface>)
    }
    /// Clears the set, then inserts every configuration of every list, adding a reference to each whether or not it was already present.
    fn get_network_lot_configuration_set(
        &self,
        out_network_lot_configurations: &mut BTreeSet<ByAddress<Rc<dyn NetworkLotConfigurationInterface>>>,
    ) {
        out_network_lot_configurations.clear();
        let lists: Vec<Vec<Rc<NetworkLotConfiguration>>> = self.configurations.borrow().values().cloned().collect();
        for list in lists {
            for c in list {
                out_network_lot_configurations.insert(ByAddress(c.clone() as Rc<dyn NetworkLotConfigurationInterface>));
                framework::refcount::add_ref(c.as_ref());
            }
        }
    }
    /// Returns true when some configuration (in map order) has the given id. The out parameter is never written.
    fn get_network_lot_configuration_by_id(&self, id: u32, _a1: &dyn NetworkLotConfigurationInterface) -> bool {
        let lists: Vec<Vec<Rc<NetworkLotConfiguration>>> = self.configurations.borrow().values().cloned().collect();
        lists.iter().flatten().any(|c| c.get_id().cast_unsigned() == id)
    }
    /// Creates a street prop at the object's position, with the lot tag taken from the object's tag field, and flag 0x80 set when the network occupant is flipped. The object index is not bounds-checked.
    fn create_prop(
        &self,
        network_lot: Option<&Rc<dyn NetworkLotInterface>>,
        object_index: u32,
        prop_type: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let lot = network_lot.expect("null lot (the original dereferences it)");
        let objs = lot.get_lot_configuration_object_array();
        let any: &LotConfigObject = &objs[object_index as usize];
        let obj = any;
        // L::k_zero x3; the rotation is an uninitialised out parameter in the original.
        let mut pos = [::av_scene3d::utilities::SCENE_K_ZERO; 3];
        let mut rot = 0i32;
        Self::get_position_for_lot_configuration_object(&**lot, obj, &mut pos, &mut rot);
        if prop_type == 0 {
            return None;
        }
        let prop = ctx().prop_manager().add_street_prop(prop_type, &pos, rot)?;
        prop.set_lot_tag(obj.object_id);
        if lot.get_network_occupant().expect("GetNetworkOccupant null (the original does not test)").get_flip() {
            prop.set_flag(0x80);
        }
        Some(prop)
    }
    fn get_zone_type_for_network(&self, cx: i32, cz: i32) -> u32 {
        self.zone_type_for_network(cx, cz)
    }
    fn get_wealth_for_network(&self, cx: i32, cz: i32) -> u32 {
        self.wealth_for_network(cx, cz)
    }
    /// Calls the callback with `(key >> 8, key & 0xff)` for each entry, stopping at the first false. Returns true when the map is empty. Walks a copy of the entries, so the callback may modify the map.
    fn iterate_all_network_lots(
        &self,
        callback: fn(u32, u32, &Rc<dyn NetworkLotInterface>, *mut c_void) -> bool,
        client_data: *mut c_void,
    ) -> bool {
        let lots: Vec<(u32, Rc<NetworkLot>)> = self.lots.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
        let mut r = true;
        for (k, lot) in lots {
            let l: Rc<dyn NetworkLotInterface> = lot;
            let (kx, kz) = self.key_cell(k);
            r = callback(kx.cast_unsigned(), kz.cast_unsigned(), &l, client_data);
            if !r {
                return r;
            }
        }
        r
    }
    /// Clears the cell's street props and flora, then runs `CreateLotObjects`.
    fn redevelop_lot(&self, x: u32, z: u32, lot: Option<&Rc<dyn NetworkLotInterface>>) {
        ctx().prop_manager().remove_street_props_from_tile(x.cast_signed(), z.cast_signed());
        let r = GridRect::<i32> { x1: x.cast_signed(), y1: z.cast_signed(), x2: x.cast_signed(), y2: z.cast_signed() };
        ctx().flora_sim().demolish_flora_in_cell_area(&r, 0);
        let lot = concrete_lot(lot.expect("null lot (the original dereferences it)")).expect("cSC4NetworkLot");
        self.create_lot_objects(&lot);
    }
    /// Adds a reference to the new configuration and releases the old one. Does nothing when they are the same.
    fn set_lot_configuration_for_next_piece(&self, config: Option<&Rc<dyn NetworkLotConfigurationInterface>>) {
        let old = self.next_piece_configuration.borrow().clone();
        let unchanged = match (&old, config) {
            (None, None) => true,
            (Some(o), Some(n)) => same(o, n),
            _ => false,
        };
        if unchanged {
            return;
        }
        if let Some(n) = config {
            framework::refcount::add_ref(n.as_ref());
        }
        *self.next_piece_configuration.borrow_mut() = config.cloned();
        if let Some(o) = old {
            framework::refcount::release(o.as_ref());
        }
    }
    /// Writes a lot configuration into a persist DB segment. Adds a reference to the segment (a null segment is not checked and goes on to `SaveResource` as is) and to the configuration. Returns false when there is no resource manager.
    /// The exemplar for key (0x6534284a, 0x89ac5643) is fetched from the resource manager by type 0xa52160f5, or created new with a reference and the key set. Its property holder first has every property removed, then gets, in order: version u8 2, piece id, name, id, exemplar type 33, the u8 indices of the set bits of two index sets (each only when non-empty), a u8 field, the two slopes, 4 raw bytes of one field, two u8 fields, and the object array. The object array is converted to properties, which zeroes `y` of some objects in place, so the configuration receives the converted copy back.
    /// The exemplar is then queried for the persist-resource interface (0x456b8f1d), its key is set, and it is saved with the segment through the resource manager. The configuration is added to the manager's list for its piece id (`GetNetworkPieceId`). If an entry with the same id exists (compared on each step), it is replaced (old released, new added) unless it is the same pointer. A missing list asks for the piece id again and is created on demand. The result is `SaveResource`'s, or 1 after a new list is created.
    fn write_lot_configuration(
        &self,
        config: Option<&Rc<dyn NetworkLotConfigurationInterface>>,
        segment: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        use ::av_lib::property::PropertyHelp as P;
        let cfg_dyn = config.expect("null configuration (the original AddRefs it)");
        framework::refcount::add_ref(cfg_dyn.as_ref());
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else {
            framework::refcount::release(cfg_dyn.as_ref()); // Releases a reference to this object.
            return false;
        };
        let cfg = concrete(cfg_dyn).expect("cSC4NetworkLotConfiguration (the original casts)");
        let key = PersistResourceKey {
            type_id: KEY_TYPE_GROUP.trunc::<u32>(),
            group_id: (KEY_TYPE_GROUP >> 32) as u32,
            instance_id: cfg_dyn.get_id().cast_unsigned(),
        };
        let ex: Rc<dyn ResExemplarInterface> = if let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) {
            res.role::<dyn ResExemplarInterface>().expect("GetResource by the cISCResExemplar IID")
        } else {
            let ex = ::av_lib::sc_res_exemplar::ResExemplar::new();
            framework::refcount::add_ref(ex.as_ref()); // Adds a reference to this object.
            ResExemplarInterface::set_key(&*ex, &key);
            ex
        };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (+0x30)");
        h.remove_all_properties(false);
        P::set_property_value_uint8(&*h, P_VERSION, 2);
        P::set_property_value_uint32(&*h, P_PIECE_ID, cfg.network_piece_id_get().cast_unsigned());
        P::set_property_value_string(&*h, P_NAME, &cfg.name.borrow());
        P::set_property_value_uint32(&*h, P_ID, cfg.id_get());
        P::set_property_value_uint32(&*h, P_EXEMPLAR_TYPE, NETWORK_LOT_EXEMPLAR);
        let mut bytes: Vec<u8> = Vec::new();
        for (pid, bits) in [(P_F60_BITS, &cfg.compatible_bits_60), (P_F78_BITS, &cfg.compatible_bits_78)] {
            let bits = bits.borrow();
            if bits.is_empty() {
                continue;
            }
            bytes.clear();
            for i in 0..(bits.len().trunc::<i32>()).max(0).wrap::<usize>() {
                if bits[i] {
                    bytes.push(i.trunc::<u8>());
                }
            }
            P::set_property_value_uint8_array(&*h, pid, &bytes);
        }
        P::set_property_value_uint8(&*h, P_F58, cfg.mask_period_get());
        P::set_property_value_float32(&*h, P_SLOPE_MIN, cfg.min_area_slope_get());
        P::set_property_value_float32(&*h, P_SLOPE_MAX, cfg.max_area_slope_get());
        bytes.clear();
        bytes.extend_from_slice(&cfg.cell_mask_rows_get());
        P::set_property_value_uint8_array(&*h, P_F54_MASK, &bytes);
        P::set_property_value_uint8(&*h, P_F98, cfg.rotation_mask_get());
        P::set_property_value_uint8(&*h, P_F99, cfg.flip_rule_get());
        let mut objs: Vec<LotConfigurationObject> = cfg.objects.borrow().iter().map(|o| (**o).clone()).collect();
        LotConfiguration::convert_object_array_to_properties(&*h, &mut objs);
        *cfg.objects.borrow_mut() = Rc::new(objs.into_iter().map(|o| Rc::new(o) as Rc<LotConfigObject>).collect());
        let saved =
            match ::av_lib::sc_res_exemplar::ResExemplar::concrete(&h).map(|e| e as Rc<dyn PersistResourceInterface>) {
                None => false,
                Some(res) => {
                    res.set_key(&key);
                    rm.save_resource(&res, &key, segment)
                }
            };
        if saved {
            let piece = cfg_dyn.get_network_piece_id().cast_unsigned();
            let mut map = self.configurations.borrow_mut();
            match map.get_mut(&piece) {
                None => {
                    framework::refcount::add_ref(cfg_dyn.as_ref()); // Adds a reference to this object.
                    let piece = cfg_dyn.get_network_piece_id().cast_unsigned();
                    map.get_or_insert_with(piece, Vec::new).push(cfg.clone());
                }
                Some(list) => {
                    let mut found = None;
                    for (i, item) in list.iter().enumerate() {
                        if item.get_id() == cfg_dyn.get_id() {
                            found = Some(i);
                            break;
                        }
                    }
                    if let Some(i) = found {
                        if !same(&list[i], &cfg) {
                            framework::refcount::release(list[i].as_ref()); // Releases a reference to this object.
                            list[i] = cfg.clone();
                            framework::refcount::add_ref(cfg_dyn.as_ref()); // Adds a reference to this object.
                        }
                    } else {
                        framework::refcount::add_ref(cfg_dyn.as_ref()); // Adds a reference to this object.
                        list.push(cfg.clone());
                    }
                }
            }
        }
        drop(h);
        drop(ex);
        framework::refcount::release(cfg_dyn.as_ref()); // Releases a reference to this object.
        saved
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    /// Returns the class ID identifying this manager type.
    fn get_gzclsid(&self) -> i32 {
        CLSID_NETWORK_LOT_MANAGER.cast_signed()
    }
    /// This entry point takes the older `Message2` interface, which carries only the message type and data fields 1..3. Those are copied into an `StandardMessage` and passed to `do_message`.
    /// The object payloads (`GetVoid1`, `GetUnknown`) only arrive through the target-2 dispatch path used by the message server.
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        let m = message.expect("null message (the original dereferences it)");
        let msg = framework::message2::StandardMessage::with_type(m.get_type());
        use framework::message2::Message2 as _;
        msg.set_data(1, m.get_data1());
        msg.set_data(2, m.get_data2());
        msg.set_data(3, m.get_data3());
        let msg: framework::message2::MessageRef = msg;
        self.do_message_impl(&msg)
    }
}

#[cfg(test)]
mod t_networks_09;

#[cfg(test)]
mod tests_zone_change_rect;

#[cfg(test)]
mod tests_manager_state;

#[cfg(test)]
mod tests_giant_replay_defer;

#[cfg(test)]
mod tests_malformed_input {
    use super::*;
    use crate::fakes::FakeIStream;

    #[test]
    fn zero_mask_period_does_not_divide_by_zero() {
        let cfg = NetworkLotConfiguration::new();
        *cfg.compatible_bits_60.borrow_mut() = vec![true; 16];
        *cfg.compatible_bits_78.borrow_mut() = vec![true; 4];
        cfg.mask_period_set(0);
        // An empty cell mask rejects before the terrain service is asked, so no mock is needed.
        cfg.cell_mask_rows_set([0; 4]);
        assert!(!NetworkLotManager::is_lot_compatible(&cfg, 5, 7, 1, 1, 0, false));
    }

    #[test]
    fn truncated_save_with_huge_count_fails_fast() {
        let m = NetworkLotManager::new();
        let is = FakeIStream::new("is");
        is.core.on("7", |c| c.out(0, 2));
        is.core.on("9", |c| c.out(0, u64::from(u32::MAX)));
        is.core.ret("18", true);
        assert!(!m.read_impl(&*is));
        assert!(m.lots.borrow().is_empty());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn states_are_send_sync() {
        assert_send_sync::<NetworkLotState>();
        assert_send_sync::<NetworkLotConfigState>();
        assert_send_sync::<NetworkLotManagerState>();
    }

    #[test]
    fn new_configuration_has_the_default_masks_and_slopes() {
        let c = NetworkLotConfiguration::new();
        assert_eq!(c.cell_mask_rows_get(), [0x0f; 4]);
        assert_eq!(c.mask_period_get(), 4);
        assert_eq!(c.rotation_mask_get(), 15);
        assert_eq!(c.max_area_slope_get().to_bits(), 0x4280_0000);
        assert_eq!(c.min_area_slope_get(), 0.0);
    }

    #[test]
    fn new_manager_starts_with_the_unbounded_cell_window_and_shift_8() {
        let m = NetworkLotManager::new();
        assert_eq!(m.st.borrow().cell_x1, i32::MIN);
        assert_eq!(m.st.borrow().cell_z1, i32::MIN);
        assert_eq!(m.cell_x2_get(), i32::MAX);
        assert_eq!(m.cell_z2_get(), i32::MAX);
        assert_eq!(m.cell_shift_get(), 8);
        assert!(!m.initialized_get());
    }
}
